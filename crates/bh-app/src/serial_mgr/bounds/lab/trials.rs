use super::*;
use std::f64::consts::TAU;

pub(crate) fn preview(r: Request, axes: &AxesData) -> Result<Value, String> {
    let mut limits = Limits::default();
    limits.prefs.enabled = false;
    let frame = Frame {
        axes,
        limits,
        anchor: [0.; 2],
        m: [0.; 2],
        w: [0.; 2],
        up: "UP".into(),
        down: "DOWN".into(),
        trace: Some(Default::default()),
    };
    let legs = frame.plan(&r)?;
    let labels: Vec<_> = legs
        .iter()
        .filter(|l| l.measure)
        .map(|l| &l.label)
        .collect();
    Ok(json!({"points":frame.trace.unwrap().into_inner(),"labels":labels}))
}

fn path(shape: usize, d: f64) -> Vec<Pt> {
    let steps = match shape {
        0..=4 => 1,
        7 => 12,
        _ => ((d * 10.).ceil() as usize).max(72) * if shape >= 8 { 3 } else { 1 },
    };
    (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let a = t * TAU;
            match shape {
                0 => [t, 0.5],
                1 => [0.5, t],
                2 => [t, 1. - t],
                3 => [t, 0.5 + (0.5 - t) * 15f64.to_radians().tan()],
                4 => [0.5 + (t - 0.5) * 15f64.to_radians().tan(), 1. - t],
                5 => [0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()],
                6 => [t, 0.5 + 0.25 * (a * 3.).sin()],
                7 => [t, 0.25 + 0.5 * (i % 2) as f64],
                8 => [
                    0.5 + 0.5 * t * (3. * a).cos(),
                    0.5 + 0.5 * t * (3. * a).sin(),
                ],
                _ => [0.5 + 0.5 * a.cos(), 0.5 + 0.25 * (2. * a).sin()],
            }
            .map(|x| x * d)
        })
        .collect()
}

impl Frame<'_> {
    pub(super) fn trials(
        &self,
        r: &Request,
        rep: u32,
        row: &mut usize,
        legs: &mut VecDeque<Leg>,
    ) -> Result<(), String> {
        let d = r.distance as f64;
        let names: &[&str] = match r.mode.as_str() {
            "micro" => &[
                "X 同向连续",
                "X 同向独立",
                "X 往复连续",
                "X 往复独立",
                "Y 同向连续",
                "Y 同向独立",
                "Y 往复连续",
                "Y 往复独立",
            ],
            "shape" => &[
                "水平",
                "垂直",
                "45°",
                "15°",
                "75°",
                "圆",
                "正弦",
                "三角波",
                "螺旋",
                "双环",
            ],
            "repeat" => &["左侧接近", "右侧接近", "上方接近", "下方接近"],
            _ => return Err("未知实验".into()),
        };
        if d > 20.
            || !(1..=100).contains(&r.cycles)
            || ![0.1, 0.2, 0.5, 1., 2., 5.].contains(&r.step)
        {
            return Err("请检查范围、步距和循环次数".into());
        }
        for (i, name) in names.iter().enumerate() {
            if !r.selected(i) {
                continue;
            }
            let mut code = String::new();
            let mut end = self.m;
            let feed = r.feed;
            let mut point = |code: &mut String, p: Pt, draw: bool| -> Result<(), String> {
                let ([x, y], pos) = self.target(p[0], p[1], r.ink, draw)?;
                end = pos;
                writeln!(code, "G1 X{x:.3}Y{y:.3}F{feed}").unwrap();
                Ok(())
            };
            let mut label = format!("{name} F{feed} #{rep}");
            match r.mode.as_str() {
                "micro" => {
                    let n = r.cycles;
                    if i % 4 < 2 && r.step * n as f64 > 20.00001 {
                        return Err("同向累计行程超过 20 mm，请减少次数或步距".into());
                    }
                    let axis = i / 4;
                    let mut start = [0.; 2];
                    if r.ink {
                        start[1 - axis] = *row as f64 * 2.;
                        start[axis] = if axis == 0 || r.group.is_some() {
                            0.
                        } else {
                            22.
                        };
                    }
                    legs.push_back(self.travel(start[0], start[1], "微动定位")?);
                    point(&mut code, start, false)?;
                    if r.ink {
                        writeln!(code, "{}", self.down).unwrap()
                    }
                    for k in 1..=n {
                        let mut p = start;
                        p[axis] += r.step * if i % 4 >= 2 { (k % 2) as f64 } else { k as f64 };
                        point(&mut code, p, true)?;
                        if i % 2 == 1 && k < n {
                            code.push_str("G4 P0.2\n")
                        }
                    }
                    label = format!("{name} {}mm ×{n} F{feed} #{rep}", r.step);
                }
                "shape" => {
                    let col = if r.ink { *row % 4 } else { 0 };
                    let line = if r.ink { *row / 4 } else { 0 };
                    for (j, [x, y]) in path(i, d).into_iter().enumerate() {
                        point(
                            &mut code,
                            [x + col as f64 * (d + 2.), y + line as f64 * (d + 2.)],
                            j != 0,
                        )?;
                        if j == 0 && r.ink {
                            writeln!(code, "{}", self.down).unwrap()
                        }
                    }
                }
                "repeat" => {
                    let center = [d / 2.; 2];
                    let mut edge = center;
                    edge[i / 2] = if i % 2 == 0 { 0. } else { d };
                    legs.push_back(self.travel(center[0], center[1], "中心定位")?);
                    for _ in 0..r.cycles {
                        point(&mut code, edge, false)?;
                        point(&mut code, center, false)?;
                    }
                    point(&mut code, center, true)?;
                    if r.ink {
                        writeln!(code, "{}\nG4 P0.08", self.down).unwrap()
                    }
                    label = format!("{name} ×{} F{feed} #{rep}", r.cycles);
                }
                _ => unreachable!(),
            }
            if r.ink {
                writeln!(code, "{}", self.up).unwrap()
            }
            *row += 1;
            legs.push_back(Leg {
                label,
                code,
                end,
                measure: true,
            });
            legs.push_back(self.travel(0., 0., "返回起点")?);
        }
        Ok(())
    }
}
