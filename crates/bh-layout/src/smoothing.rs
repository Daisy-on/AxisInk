//! AxisInk v3 interpolation with optional bounded v4 turn smoothing.
use crate::geom;
use bh_config::model::FontsSetData;
use bh_gcode::{Path, LINE, MOVE};
type P = [f32; 2];
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn norm(a: P) -> f32 {
    a[0].hypot(a[1])
}
fn unit(a: P) -> P {
    let l = norm(a);
    if l > 0.0 {
        [a[0] / l, a[1] / l]
    } else {
        [0.0; 2]
    }
}
fn cross(a: P, b: P) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
fn mix(a: P, b: P, t: f32) -> P {
    [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
}
fn ramp(x: f32, a: f32, b: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub fn finish(p: &mut Path, fs: &FontsSetData, dpi: i32) {
    if fs.smoothing == 0 {
        return geom::simplify(p, fs.simple);
    }
    let r = geom::bounds(p);
    let scale = r.width().max(r.height()) / 100.;
    if !scale.is_finite()
        || scale <= 0.
        || p.coords.len() != 2 * p.types.len()
        || p.types.first() != Some(&MOVE)
        || p.types.iter().any(|&t| t != MOVE && t != LINE)
    {
        return;
    }
    let mm = scale * 25.4 / dpi.max(1) as f32;
    let mut out = Path::new();
    let mut start = 0;
    for end in 1..=p.types.len() {
        if end == p.types.len() || p.types[end] == MOVE {
            let pts: Vec<P> = p.coords[2 * start..2 * end]
                .chunks_exact(2)
                .map(|a| [a[0], a[1]])
                .collect();
            let first = out.coords.len();
            let mut anchors = Vec::new();
            out.types.push(MOVE);
            out.coords.extend(pts[0]);
            stroke(
                &pts,
                scale,
                mm,
                fs.smoothing.min(100) as f32 / 100.,
                &mut out,
                fs.smooth_turns.then_some(&mut anchors),
            );
            if fs.smooth_turns {
                fair(
                    &mut out.coords[first..],
                    &anchors,
                    scale,
                    mm,
                    fs.smoothing.min(100) as f32 / 100.,
                );
            }
            start = end;
        }
    }
    *p = out;
}

// Signed turns accumulate over an arc length of 5% of the glyph span.
fn weights(d: &[P], l: &[f32]) -> Vec<f32> {
    let n = d.len();
    let mut arc = vec![0.; n + 1];
    let mut turn = vec![0.; n + 1];
    for i in 0..n {
        arc[i + 1] = arc[i] + l[i];
        if i > 0 {
            let (a, b) = (d[i - 1], d[i]);
            turn[i] = cross(a, b).atan2(a[0] * b[0] + a[1] * b[1]).to_degrees();
        }
    }
    let mut left = turn.clone();
    let mut right = turn.clone();
    for i in 1..=n {
        for (sum, j, h) in [(&mut left, i, i - 1), (&mut right, n - i, n - i + 1)] {
            if turn[j] * sum[h] >= 0. {
                sum[j] += (-(arc[j] - arc[h]).abs() / 5.).exp() * sum[h].clamp(-85., 85.);
            }
        }
    }
    (0..=n)
        .map(|i| {
            if i == 0 || i == n || l[i - 1] == 0. || l[i] == 0. {
                return 1.;
            }
            let t = turn[i].abs();
            let nearby = (left[i] + right[i] - turn[i]).abs();
            let tip = arc[i].min(arc[n] - arc[i]);
            let mismatch = 1. - l[i - 1].min(l[i]) / l[i - 1].max(l[i]);
            let cluster = ramp(nearby, 47., 99.) * ramp(t, 10., 40.);
            let flick = (1. - ramp(tip, 2., 9.)) * ramp(t, 32., 65.);
            let shoulder = if arc[n] > 35. {
                (1. - ramp(tip, 8., 19.)) * ramp(nearby, 22., 39.) * ramp(t, 12., 26.)
            } else {
                0.
            };
            ramp(t, 36., 104.)
                .max(0.76 * cluster)
                .max(0.86 * flick)
                .max(0.65 * mismatch * ramp(t, 16., 58.))
                .max(0.46 * shoulder)
        })
        .collect()
}

fn stroke(
    s: &[P],
    scale: f32,
    mm: f32,
    k: f32,
    out: &mut Path,
    mut anchors: Option<&mut Vec<usize>>,
) {
    let base = out.types.len() - 1;
    if s.len() < 3 {
        for p in &s[1..] {
            out.line_to(p[0], p[1]);
        }
        return;
    }
    let chords: Vec<_> = s.windows(2).map(|p| sub(p[1], p[0])).collect();
    let l: Vec<_> = chords.iter().map(|&p| norm(p) / scale).collect();
    let dirs: Vec<_> = chords.into_iter().map(unit).collect();
    let w = weights(&dirs, &l);
    for (i, &d) in dirs.iter().enumerate() {
        let (a, b) = (s[i], s[i + 1]);
        let handle = |j: usize, sign: f32| {
            let (t, span) = if j == 0 || j == dirs.len() {
                (d, l[i])
            } else {
                let bis = unit(sub(dirs[j], [-dirs[j - 1][0], -dirs[j - 1][1]]));
                (
                    unit(mix(bis, d, w[j])),
                    l[i] - (l[i] - l[j - 1].min(l[j])) * w[j],
                )
            };
            let h = sign * scale * (span / 3.).min(1.2 / cross(t, d).abs());
            [s[j][0] + h * t[0], s[j][1] + h * t[1]]
        };
        let (c, e) = (handle(i, 1.), handle(i + 1, -1.));
        let u = cross(d, sub(c, a)) * k / scale;
        let v = cross(d, sub(e, a)) * k / scale;
        let bend = (v - 2. * u).abs().max((u - 2. * v).abs());
        // Limit GRBL traffic. Skip sub-resolution deviations, never discard a source knot.
        let tolerance = 0.018_f32.max(0.006 / mm);
        let steps = ((0.75 * bend / tolerance).sqrt().ceil() as usize).min(8);
        let gap = 0.06 * scale / mm;
        let mut last = a;
        for j in 1..steps {
            let t = j as f32 / steps as f32;
            let mid = mix(c, e, t);
            let q = mix(mix(mix(a, c, t), mid, t), mix(mid, mix(e, b, t), t), t);
            let p = mix(mix(a, b, t), q, k);
            if norm(sub(p, last)) >= gap && norm(sub(p, b)) >= gap {
                out.line_to(p[0], p[1]);
                last = p;
            }
        }
        if w[i + 1] >= 0.45 && i + 1 < dirs.len() {
            if let Some(indices) = anchors.as_mut() {
                indices.push(out.types.len() - base);
            }
        }
        out.line_to(b[0], b[1]);
    }
}

// Fair a single pen-down polyline after interpolation. Keep the point
// correspondence so the displacement bound applies to the entire polyline.
fn turn(a: P, b: P, c: P) -> f32 {
    let u = sub(b, a);
    let v = sub(c, b);
    cross(u, v).atan2(u[0] * v[0] + u[1] * v[1])
}

fn turn_cost(s: &[P]) -> (f32, f32) {
    s.windows(3).fold((0., 0.), |(total, peak), p| {
        let t = turn(p[0], p[1], p[2]).abs();
        (total + t, peak.max(t))
    })
}

fn fair(coords: &mut [f32], anchors: &[usize], scale: f32, mm: f32, strength: f32) {
    let n = coords.len() / 2;
    if n < 5 {
        return;
    }
    let original: Vec<P> = coords.chunks_exact(2).map(|p| [p[0], p[1]]).collect();
    let mut pinned = vec![false; n];
    // First and last tangents, sharp reversals, concentrated bends and
    // degenerate edges are anchors. Never smooth across a lift.
    for &i in anchors {
        pinned[i - 1..=i + 1].fill(true);
    }
    pinned[..2].fill(true);
    pinned[n - 2..].fill(true);
    let mut angles = vec![0.; n];
    for i in 1..n - 1 {
        angles[i] = turn(original[i - 1], original[i], original[i + 1]).to_degrees();
    }
    for i in 1..n - 1 {
        let t = angles[i].abs();
        if t >= 36. || (t >= 16. && (angles[i - 1] + angles[i] + angles[i + 1]).abs() >= 58.) {
            pinned[i - 1..=i + 1].fill(true);
        }
    }
    // No more than 0.7% of glyph span or 0.04 mm, and only a fraction
    // of either incident edge. Two adjacent updates cannot reverse an edge.
    let cap = scale * 0.7_f32.min(0.04 / mm);
    let mut radius = vec![0.; n];
    for i in 2..n - 2 {
        if pinned[i] {
            continue;
        }
        let left = norm(sub(original[i], original[i - 1]));
        let right = norm(sub(original[i + 1], original[i]));
        let short = left.min(right);
        // Share the available clearance between both ends of the edge.
        let clearance = (short - 0.06 * scale / mm).max(0.) * 0.5;
        radius[i] = strength * cap.min(0.22 * short).min(clearance);
    }
    let mut best = original.clone();
    let mut current = original.clone();
    let mut next = original.clone();
    let (mut total, peak) = turn_cost(&original);
    for _ in 0..5 {
        for i in 2..n - 2 {
            if radius[i] <= 0. {
                continue;
            }
            let (a, b, c) = (current[i - 1], current[i], current[i + 1]);
            let (l, r) = (norm(sub(b, a)), norm(sub(c, b)));
            if l + r <= 0. {
                continue;
            }
            // Use arc-length weights so uneven sampling does not slide a
            // point along a straight line. Favor alternating signed turns.
            let t = turn(a, b, c);
            let reversal =
                t * turn(current[i - 2], a, b) < 0. || t * turn(b, c, current[i + 2]) < 0.;
            let factor = if reversal { 0.48 } else { 0.12 };
            let target = mix(b, mix(a, c, l / (l + r)), factor * strength);
            let shift = norm(sub(target, original[i]));
            next[i] = if shift > radius[i] {
                mix(original[i], target, radius[i] / shift)
            } else {
                target
            };
        }
        std::mem::swap(&mut current, &mut next);
        let (cost, max_turn) = turn_cost(&current);
        if cost < total && max_turn <= peak + 1e-5 {
            total = cost;
            best.copy_from_slice(&current);
        }
    }
    for (p, v) in coords.chunks_exact_mut(2).zip(best) {
        p.copy_from_slice(&v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(p: Path) -> usize {
        let mut fs = FontsSetData::defaults(&bh_config::DefaultConfig::default());
        let mut raw = serde_json::to_value(&fs).unwrap();
        raw.as_object_mut().unwrap().remove("smoothing");
        assert_eq!(
            serde_json::from_value::<FontsSetData>(raw)
                .unwrap()
                .smoothing,
            0
        );
        let mut q = p.clone();
        finish(&mut q, &fs, 254);
        assert_eq!(p.coords, q.coords);
        fs.smoothing = 100;
        fs.simple = 10.;
        finish(&mut q, &fs, 254);
        let mut i = 0;
        for (j, (t, x, y)) in q.iter().enumerate() {
            assert!(x.is_finite() && y.is_finite());
            if i < p.types.len() && (t, x, y) == (p.types[i], p.coords[2 * i], p.coords[2 * i + 1])
            {
                i += 1;
            } else {
                assert_eq!(t, LINE);
                assert!(j > 0 && i < p.types.len() && p.types[i] == LINE);
                assert!(norm(sub([x, y], [q.coords[2 * j - 2], q.coords[2 * j - 1]])) >= 0.599);
                assert!(norm(sub([x, y], [p.coords[2 * i], p.coords[2 * i + 1]])) >= 0.599);
            }
        }
        assert_eq!(i, p.types.len());
        let gc = |mut path: Path| {
            geom::scale(&mut path, 0.1, 0.1);
            let settings = bh_gcode::GenSettings {
                feed_rate: 3000,
                jog_speed: 6000,
                tool_on_delay: 0.,
                tool_off_delay: 0.,
                rotate: 0.,
                offset_x: 0.,
                offset_y: 0.,
                start_gcode: String::new(),
                end_gcode: String::new(),
            };
            bh_gcode::generate(
                &[path],
                bh_gcode::Options {
                    near_dst: 0.,
                    sort: false,
                },
                &settings,
                &bh_gcode::Dialect::Grbl(bh_serial::GrblSettings::default()),
            )
        };
        let mut smooth = p.clone();
        let mut zero = fs.clone();
        zero.smooth_turns = true;
        zero.smoothing = 0;
        zero.simple = 0.;
        finish(&mut smooth, &zero, 254);
        assert_eq!(smooth.coords, p.coords);
        fs.smooth_turns = true;
        finish(&mut smooth, &fs, 254);
        assert_eq!(smooth.types, q.types);
        for (i, (_, x, y)) in smooth.iter().enumerate() {
            let dx = norm(sub([x, y], [q.coords[2 * i], q.coords[2 * i + 1]]));
            assert!(dx <= 0.401);
            if q.types[i] == MOVE || q.types.get(i + 1) != Some(&LINE) {
                assert_eq!(dx, 0.);
            }
        }
        for i in 1..smooth.types.len() {
            if smooth.types[i] == LINE {
                let len = |path: &Path| {
                    let p = &path.coords[2 * i - 2..2 * i + 2];
                    norm([p[2] - p[0], p[3] - p[1]])
                };
                assert!(len(&smooth) + 0.001 >= len(&q).min(0.6));
            }
        }
        let flow = gc(smooth);
        let before = gc(p);
        let after = gc(q);
        let control = |g: &str| {
            g.lines()
                .filter(|l| !l.starts_with("G1 X"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(control(&before), control(&after));
        assert_eq!(control(&before), control(&flow));
        after.matches("G1 X").count() - before.matches("G1 X").count()
    }
    #[test]
    fn preserves_corner_and_reduces_alternating_turns() {
        let mut pts = [
            0., 0., 1., 0., 2., 0.12, 3., -0.12, 4., 0.1, 5., 0., 6., 0., 7., 0., 7., 1., 7., 2.,
        ];
        let old = pts;
        fair(&mut pts, &[], 1., 0.1, 1.);
        assert_eq!(&pts[..4], &old[..4]);
        assert_eq!(&pts[12..], &old[12..]);
        assert!(pts[7].abs() < old[7].abs());
    }
    #[test]
    fn pen_commands_unchanged() {
        let mut p = Path::new();
        p.move_to(0., 0.);
        p.line_to(10., 2.);
        p.line_to(20., 10.);
        p.line_to(20., 10.);
        p.move_to(30., 0.);
        p.line_to(30., 30.);
        p.line_to(30., 31.);
        assert!(check(p) > 0);
    }
    #[test]
    #[ignore = "set AXISINK_TEST_FONTS to a local V4 font directory"]
    fn real_fonts() {
        fn metric(p: &Path) -> f32 {
            let mut total = 0.;
            let mut points = Vec::new();
            for (t, x, y) in p.iter() {
                if t == MOVE {
                    total += turn_cost(&points).0;
                    points.clear();
                }
                points.push([x, y]);
            }
            (total + turn_cost(&points).0).to_degrees()
        }
        // 254 dpi gives 10 path units per mm. Average four placements
        // relative to a 0.01 mm step grid to avoid a lucky origin.
        fn stepped(p: &Path) -> f32 {
            let mut sum = 0.;
            for (x, y) in [(0., 0.), (0.5, 0.), (0., 0.5), (0.5, 0.5)] {
                let mut q = p.clone();
                for v in q.coords.chunks_exact_mut(2) {
                    v[0] = (v[0] * 10. + x).round();
                    v[1] = (v[1] * 10. + y).round();
                }
                sum += metric(&q);
            }
            sum / 4.
        }
        let mut sums = [0.; 4];
        let mut worse = 0;
        for entry in std::fs::read_dir(std::env::var("AXISINK_TEST_FONTS").unwrap()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|v| v.to_str()) != Some("gfont") {
                continue;
            }
            let mut font = bh_gfont::GFont::open(&path).unwrap();
            let mut count = 0;
            for ch in "心永风我水道之雨一十藏赢警繁馨".chars() {
                if let Some(g) = font.real_glyph(ch as u16).unwrap() {
                    let mut p = Path {
                        coords: g.coords,
                        types: g.types,
                    };
                    let r = geom::bounds(&p);
                    let scale = 60. / r.width().max(r.height()).max(1.);
                    geom::scale(&mut p, scale, scale);
                    let n = p.types.len();
                    let mut fs = FontsSetData::defaults(&bh_config::DefaultConfig::default());
                    fs.smoothing = 100;
                    let mut old = p.clone();
                    let mut new = p.clone();
                    finish(&mut old, &fs, 254);
                    fs.smooth_turns = true;
                    finish(&mut new, &fs, 254);
                    let (a, b) = (metric(&old), metric(&new));
                    assert!(b <= a + 0.01);
                    sums[0] += a;
                    sums[1] += b;
                    let (c, d) = (stepped(&old), stepped(&new));
                    if d > c + 0.01 {
                        worse += 1;
                    }
                    sums[2] += c;
                    sums[3] += d;
                    if "心永风".contains(ch) {
                        println!(
                            "TURN {} {ch} {a:.2} {b:.2} grid {c:.2} {d:.2}",
                            path.display()
                        );
                    }
                    let extra = check(p);
                    if "心永风".contains(ch) {
                        println!("{} {ch} {n} +{extra}", path.display());
                    }
                    count += 1;
                }
            }
            assert!(count > 0);
            println!("verified {count} glyphs");
        }
        println!("TOTAL {sums:?} worse {worse}");
    }
}
