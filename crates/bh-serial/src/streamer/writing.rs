//! Only the internal GRBL stepper writer opts into this wire encoding.
//! Queue, preview, preflight and line numbers retain their original semantics.
use crate::{Controller, Dialect, FirmwareSettings, GrblPenType};

#[derive(Clone, Debug)]
pub(super) struct Writing {
    up: String,
    down: String,
    short_up: Option<String>,
    pub(super) raised: bool,
    pub(super) compact: bool,
    dry: bool,
    absolute: bool,
    previous: Option<[String; 3]>,
}

fn decimal(n: &str) -> Option<&str> {
    let body = n.strip_prefix('-').unwrap_or(n);
    let digits = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
    if let Some((whole, frac)) = body.split_once('.') {
        if !digits(whole) || !digits(frac) {
            return None;
        }
        Some(n.trim_end_matches('0').trim_end_matches('.'))
    } else {
        digits(body).then_some(n)
    }
}

fn xy(line: &str) -> Option<[&str; 3]> {
    let (x, rest) = line.strip_prefix("G1 X")?.split_once('Y')?;
    let (y, f) = rest.split_once('F')?;
    Some([decimal(x)?, decimal(y)?, decimal(f)?])
}

impl Writing {
    pub(super) fn new(ctrl: &Controller, compact: bool, dry: bool) -> Option<Self> {
        if ctrl.dialect != Dialect::Grbl
            || !matches!(&ctrl.firmware,FirmwareSettings::Grbl(g) if matches!(g.pen_type,GrblPenType::Stepper) && g.z_on!=g.z_off)
        {
            return None;
        }
        Some(Self {
            up: ctrl.pen_command(true),
            down: ctrl.pen_command(false),
            short_up: None,
            raised: true,
            compact,
            dry,
            absolute: dry,
            previous: None,
        })
    }
    pub(super) fn pen(&self, up: bool) -> &str {
        if up {
            &self.up
        } else {
            &self.down
        }
    }

    // Only rewrite generated transitions between strokes, never injected
    // pause/stop commands, the initial approach, or the final return.
    pub(super) fn set_lift(
        &mut self,
        ctrl: &Controller,
        lines: &mut [crate::GcodeLine],
        lift: f32,
    ) {
        let FirmwareSettings::Grbl(g) = &ctrl.firmware else {
            return;
        };
        let span = g.z_off - g.z_on;
        if !span.is_finite() || !lift.is_finite() || lift < 0.1 || lift >= span.abs() {
            return;
        }
        let mut settings = g.clone();
        settings.z_off = g.z_on + span.signum() * lift;
        let short = crate::commands::grbl::pen(&settings, true);
        let mut down = false;
        for i in 0..lines.len() {
            let line = &lines[i].text;
            if line == &self.down {
                down = true;
                continue;
            }
            if line != &self.up {
                continue;
            }
            let was_down = std::mem::take(&mut down);
            if !was_down || i == 0 || xy(&lines[i - 1].text).is_none() {
                continue;
            }
            let mut tail = lines[i + 1..].iter().map(|l| l.text.as_str());
            let mut travel = tail.next();
            if travel.is_some_and(|s| s.starts_with("G4 P")) {
                travel = tail.next();
            }
            if travel.is_some_and(|s| s.starts_with("G0 X"))
                && tail.next() == Some(self.down.as_str())
            {
                lines[i].text = short.clone();
                self.short_up = Some(short.clone());
            }
        }
    }

    pub(super) fn guarded(&self) -> bool {
        self.compact || self.short_up.is_some()
    }

    pub(super) fn barrier(&mut self) {
        self.previous = None;
    }
    // Only commit after the actual window check. A blocked line may be interrupted by pause.
    pub(super) fn encode(&self, line: &str) -> Option<String> {
        if !self.compact || !self.absolute || (self.raised && !self.dry) {
            return None;
        }
        let [x, y, f] = xy(line)?;
        let [px, py, pf] = self.previous.as_ref()?;
        if pf != f {
            return None;
        }
        match (px == x, py == y) {
            (true, true) => None, // keep even a quantized zero-length command
            (true, false) => Some(format!("Y{y}")),
            (false, true) => Some(format!("X{x}")),
            _ => Some(format!("X{x}Y{y}")),
        }
    }
    pub(super) fn sent(&mut self, line: &str) {
        self.barrier();
        if line == self.up || line == self.down || self.short_up.as_deref() == Some(line) {
            self.raised = line != self.down;
            self.absolute = true; // generated stepper commands include G90
        } else if line == "G90" {
            self.absolute = true;
        } else if let Some(coords) = xy(line) {
            // Dry laboratory moves between strokes use a dedicated F3000.
            if self.dry && coords[2] == "3000" {
                return;
            }
            if self.compact && (self.dry || !self.raised) && self.absolute {
                self.previous = Some(coords.map(str::to_owned));
            }
        } else if !(line.starts_with("G4 P") || line.starts_with("G0 X") || line.starts_with('F')) {
            self.absolute = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Streamer;
    use crate::{
        AppSettings, Controller, Dialect, FirmwareSettings, GrblSettings, MockTransport, Port,
    };

    fn setup(single: bool) -> (Controller, Port, MockTransport, Streamer) {
        let settings = GrblSettings {
            z_on: 6.,
            z_off: 0.,
            z_speed: 15000,
            ..Default::default()
        };
        let ctrl = Controller::new(
            Dialect::Grbl,
            AppSettings {
                single_step: single,
                ..Default::default()
            },
            FirmwareSettings::Grbl(settings),
        );
        let mut port = Port::new(Dialect::Grbl.rx_delimiter());
        let mock = MockTransport::new();
        assert!(port.attach(Box::new(mock.clone())));
        (ctrl, port, mock, Streamer::new(true, true))
    }

    #[test]
    fn short_lift_pause_resume_and_stop() {
        for compact in [false, true] {
            for sent in [4, 6, 7] {
                for stop in [false, true] {
                    let (mut c, mut p, m, mut s) = setup(true);
                    let up = c.pen_command(true);
                    let down = c.pen_command(false);
                    let job=format!("{up}\nG0 X1Y1F3000\n{down}\nG1 X2Y1F4000\nG1 X3Y1F4000\n{up}\nG0 X4Y4F3000\n{down}\nG1 X5Y5F4000\n{up}\n");
                    s.load_writing(&c, &job, compact, false);
                    s.set_note_lift(&c, 3.);
                    s.start(&mut c, &mut p, 0);
                    for _ in 1..sent {
                        s.on_ok(&mut c, &mut p, 1);
                    }
                    let prefix = m.take_written_string();
                    assert_eq!(prefix.lines().next(), Some(up.as_str()));
                    if sent >= 6 {
                        assert!(prefix.lines().nth(5).unwrap().contains("Z3.0F"));
                    }
                    s.toggle_pause(&mut c, &mut p, 2);
                    s.on_ok(&mut c, &mut p, 3);
                    s.on_ok(&mut c, &mut p, 4);
                    assert_eq!(m.take_written_string(), format!("{up}\n"));
                    if stop {
                        s.stop_in_place(&mut c, &mut p, 5, false);
                    } else {
                        s.toggle_pause(&mut c, &mut p, 5);
                    }
                    for _ in 0..12 {
                        if s.is_running() {
                            s.on_ok(&mut c, &mut p, 6);
                        }
                    }
                    let wire = m.take_written_string();
                    if stop {
                        assert!(wire.lines().all(|l| l == up));
                    } else {
                        let restore = if sent == 4 { &down } else { &up };
                        assert_eq!(wire.lines().next(), Some(restore.as_str()));
                        assert_eq!(wire.lines().nth(1), job.lines().nth(sent));
                        assert_eq!(wire.lines().last(), Some(up.as_str()));
                    }
                }
            }
        }
    }

    #[test]
    fn window_lines_and_boundaries() {
        let (mut c, mut p, m, mut s) = setup(false);
        let up = c.pen_command(true);
        let down = c.pen_command(false);
        let prefix = format!("G21\nG90\n{up}\nG0 X1Y2F3000\n{down}\nG4 P0.1\n");
        let mut src = prefix.clone();
        let mut expected = prefix;
        for i in 0..200 {
            src += &format!("G1 X{i}.000Y-1.200F6000\n");
            if i == 0 {
                expected += "G1 X0.000Y-1.200F6000\n"
            } else {
                expected += &format!("X{i}\n")
            }
        }
        src += "G1 X199Y2.010F6000\nG1 X201Y0.020F6000\n";
        expected += "Y2.01\nX201Y0.02\n";
        let tail=format!("G1 X201Y0.020F6000\nG1 X202Y4F4000\n{up}\nG0 X3Y4F3000\n{down}\nG1 X3Y4F4000\n{up}\nG91\nG1 X1Y1F300\nG1 X1Y1F300\n");
        src += &tail;
        expected += &tail;
        s.load_writing(&c, &src, true, false);
        s.start(&mut c, &mut p, 0);
        let mut count = 0;
        while s.is_running() {
            assert!((1..100).contains(&s.in_flight_bytes()));
            assert_eq!(
                s.in_flight_bytes(),
                s.in_flight
                    .iter()
                    .map(|l| l.text.len() as i32 + 1)
                    .sum::<i32>()
            );
            count += 1;
            assert!(count <= src.lines().count());
            s.on_ok(&mut c, &mut p, 1);
        }
        assert_eq!(count, src.lines().count());
        assert_eq!(s.in_flight_bytes(), 0);
        assert_eq!(m.take_written_string(), expected);
        s.load_text(&c, &src);
        s.start(&mut c, &mut p, 2);
        while s.is_running() {
            s.on_ok(&mut c, &mut p, 3)
        }
        assert_eq!(m.written_string(), src);
    }

    #[test]
    fn pause_preserves_actual_sent_pen_state() {
        for compact in [false, true] {
            for raised in [true, false] {
                for quick in [true, false] {
                    let (mut c, mut p, m, mut s) = setup(true);
                    let pen = c.pen_command(raised);
                    let up = c.pen_command(true);
                    let first = "G1 X1Y2F4000";
                    let after = "G1 X1Y3F4000";
                    let job = format!("{pen}\n{first}\n{after}\n{up}\n");
                    s.load_writing(&c, &job, compact, false);
                    s.start(&mut c, &mut p, 0);
                    s.on_ok(&mut c, &mut p, 1);
                    s.toggle_pause(&mut c, &mut p, 2);
                    if !quick {
                        s.on_ok(&mut c, &mut p, 3);
                        s.on_ok(&mut c, &mut p, 4);
                    }
                    s.toggle_pause(&mut c, &mut p, 5);
                    for _ in 0..6 {
                        if s.is_running() {
                            s.on_ok(&mut c, &mut p, 6)
                        }
                    }
                    let inserted = if quick {
                        String::new()
                    } else {
                        format!("{up}\n{pen}\n")
                    };
                    assert_eq!(
                        m.written_string(),
                        format!("{pen}\n{first}\n{inserted}{after}\n{up}\n")
                    );
                }
            }
        }
    }

    #[test]
    fn stop_discards_remaining_points_and_new_job_starts_full() {
        let (mut c, mut p, m, mut s) = setup(true);
        let down = c.pen_command(false);
        let up = c.pen_command(true);
        let job = format!("{down}\nG1 X1Y2F4000\nG1 X1Y3F4000\n");
        s.load_writing(&c, &job, true, false);
        s.start(&mut c, &mut p, 0);
        s.on_ok(&mut c, &mut p, 1);
        s.stop_in_place(&mut c, &mut p, 2, false);
        s.on_ok(&mut c, &mut p, 3);
        s.on_ok(&mut c, &mut p, 4);
        assert_eq!(
            m.take_written_string(),
            format!("{down}\nG1 X1Y2F4000\n{up}\n")
        );
        s.load_writing(&c, &job, true, false);
        s.start(&mut c, &mut p, 5);
        s.on_ok(&mut c, &mut p, 6);
        s.on_ok(&mut c, &mut p, 7);
        assert_eq!(m.written_string(), format!("{down}\nG1 X1Y2F4000\nY3\n"));
    }
}
