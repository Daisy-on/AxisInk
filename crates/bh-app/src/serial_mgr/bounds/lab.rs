//! GRBL-only motion experiments. All positions in machine mm, all motion
//! preflighted before the first command. No homing or G10 between trials.
use super::*;
use bh_config::model::AxesData;
use bh_layout::{geom, FontLib};
use serde_json::{json, Value};
use std::{collections::VecDeque, fmt::Write, time::Instant};

#[derive(Deserialize, serde::Serialize)]
pub(crate) struct Request {
    #[serde(default)]
    compact: bool,
    #[serde(default)]
    smooth_turns: bool,
    mode: String,
    axis: String,
    distance: u32,
    feed: u32,
    repeats: u32,
    back: bool,
    font: String,
    text: String,
    size: f32,
    ink: bool,
    speeds: Vec<u32>,
    levels: Vec<u8>,
    segment: f64,
    paper: [f32; 2],
}
struct Leg {
    label: String,
    code: String,
    end: Pt,
    measure: bool,
}
#[derive(Default)]
pub(crate) struct Lab {
    request: Option<Request>,
    metadata: Option<Value>,
    samples: Vec<Value>,
    last_sample: f64,
    pending: VecDeque<Leg>,
    current: Option<Leg>,
    ack: Option<f64>,
    sent: f64,
    next_query: f64,
    pub(crate) message: String,
    rows: Vec<Value>,
    pub(crate) monitor: Monitor,
    heartbeat: Option<Instant>,
    waiting: bool,
}
#[derive(Default)]
pub(crate) struct Monitor {
    frozen: Option<f64>,
    pub active: bool,
    start: Option<Instant>,
    tx: usize,
    lines: usize,
    acks: usize,
    times: VecDeque<f64>,
    latency: f64,
    matched: usize,
    fs: Option<f64>,
    bf: Option<[u32; 2]>,
}
impl Monitor {
    fn freeze(&mut self) {
        self.frozen = Some(self.elapsed());
        self.active = false;
    }
    fn elapsed(&self) -> f64 {
        if let Some(ms) = self.frozen {
            return ms;
        }
        self.start.map_or(0., |t| t.elapsed().as_secs_f64() * 1000.)
    }
    fn event(&mut self, s: &str) {
        if !self.active {
            return;
        }
        let t = self.elapsed();
        if let Some(line) = s.strip_prefix(">>> ") {
            self.tx += line.len() + 1;
            self.lines += 1;
            if self.times.len() < 1024 {
                self.times.push_back(t);
            }
        } else if s.trim() == "<<< ok" {
            self.acks += 1;
            if let Some(x) = self.times.pop_front() {
                self.latency += t - x;
                self.matched += 1;
            }
        }
    }
    pub fn status(&mut self, s: &str) {
        for field in s.trim_end_matches('>').split('|') {
            if let Some(v) = field
                .strip_prefix("FS:")
                .or_else(|| field.strip_prefix("F:"))
            {
                self.fs = v.split(',').next().and_then(|x| x.parse().ok());
            }
            if let Some(v) = field.strip_prefix("Bf:") {
                self.bf = v
                    .split_once(',')
                    .and_then(|(p, r)| Some([p.parse().ok()?, r.parse().ok()?]));
            }
        }
    }
    fn reset(&mut self) {
        *self = Self {
            active: true,
            start: Some(Instant::now()),
            ..Self::default()
        };
    }
}
impl Lab {
    pub fn sample(&mut self, flight: usize, force: bool) {
        let m = &self.monitor;
        let ms = m.elapsed();
        if !m.active || (!force && ms - self.last_sample < 200.) || self.samples.len() >= 18000 {
            return;
        }
        self.last_sample = ms;
        self.samples.push(json!([
            self.message,
            ms,
            m.tx,
            m.lines,
            m.acks,
            flight,
            m.fs,
            m.bf.map(|a| a[0]),
            m.bf.map(|a| a[1])
        ]));
    }
    pub fn export(&self) -> String {
        let mut text =
            String::from("\u{feff}组别,指令数,字节数,末次入队ms,确认ms,空闲ms,平均确认延迟ms\r\n");
        for r in &self.rows {
            for (i, k) in ["label", "lines", "bytes", "send", "ack", "idle", "latency"]
                .iter()
                .enumerate()
            {
                if i > 0 {
                    text.push(',')
                }
                text.push_str(&r[k].to_string());
            }
            text.push_str("\r\n");
        }
        text.push_str(
            "\r\n阶段,阶段耗时ms,累计字节,累计指令,累计确认,在途,进给,规划空位,接收空位\r\n",
        );
        for v in &self.samples {
            let line = v.to_string();
            text.push_str(&line[1..line.len() - 1]);
            text.push_str("\r\n");
        }
        if let Some(metadata) = &self.metadata {
            text.push_str("\r\n实验参数 JSON\r\n\"");
            text.push_str(&metadata.to_string().replace('"', "\"\""));
            text.push_str("\"\r\n");
        }
        text
    }

    pub fn active(&self) -> bool {
        self.current.is_some()
    }
    pub fn cancel(&mut self, s: &str) {
        if self.active() {
            self.message = s.into();
            self.pending.clear();
            self.current = None;
            self.monitor.freeze();
        }
    }
    pub fn event(&mut self, s: &str) {
        self.monitor.event(s);
        if self.active() && s.starts_with(">>> ") {
            self.sent = self.monitor.elapsed();
        }
    }
    pub fn watch(&mut self, on: bool) {
        if !self.active() {
            if on {
                self.samples.clear();
                self.metadata = None;
                self.request = None;
                self.rows.clear();
                self.last_sample = 0.;
                self.monitor.reset();
                self.message = "监控中，可关闭面板进行正常书写".into()
            } else {
                self.monitor.freeze();
                self.message = "监控已停止".into()
            }
        }
    }
}
fn close(a: Pt, b: Pt) -> bool {
    (a[0] - b[0]).abs() < 0.06 && (a[1] - b[1]).abs() < 0.06
}
struct Frame<'a> {
    axes: &'a AxesData,
    limits: Limits,
    anchor: Pt,
    m: Pt,
    w: Pt,
    up: String,
    down: String,
}
impl Frame<'_> {
    fn xy(&self, x: f64, y: f64, ink: bool) -> Result<(Pt, Pt), String> {
        let (a, b) = self.axes.to_machine_delta(x as f32, y as f32);
        let work =
            add(sub(self.m, self.w), [a as f64, b as f64]).map(|x| (x * 1000.).round() / 1000.);
        let pos = add(work, self.w);
        if !pos.iter().chain(work.iter()).all(|v| v.is_finite()) {
            return Err("坐标异常".into());
        }
        self.limits.check(sub(pos, self.anchor), ink)?;
        Ok((work, pos))
    }
    fn travel(&self, x: f64, y: f64, name: &str) -> Result<Leg, String> {
        let ([a, b], end) = self.xy(x, y, false)?;
        Ok(Leg {
            label: name.into(),
            code: format!("G1 X{a:.3}Y{b:.3}F3000\n"),
            end,
            measure: false,
        })
    }
    fn line(&self, r: &Request, n: u32, style: usize, label: String) -> Result<Leg, String> {
        let mut code = String::new();
        let mut end = self.m;
        for i in 1..=n {
            let v = r.distance as f64 * i as f64 / n as f64;
            let ([x, y], p) = if r.axis == "X" {
                self.xy(v, 0., false)?
            } else {
                self.xy(0., v, false)?
            };
            end = p;
            let style = if i == 1 { 0 } else { style };
            match style {
                0 => writeln!(code, "G1 X{x:.3}Y{y:.3}F{}", r.feed),
                1 => writeln!(code, "G1 X{x:.3}Y{y:.3}"),
                2 => writeln!(code, "X{x:.3}Y{y:.3}"),
                _ => {
                    if (self.axes.revxy) == (r.axis == "X") {
                        writeln!(code, "Y{y:.3}")
                    } else {
                        writeln!(code, "X{x:.3}")
                    }
                }
            }
            .unwrap();
        }
        Ok(Leg {
            label,
            code,
            end,
            measure: true,
        })
    }
    fn plan(&self, r: &Request) -> Result<VecDeque<Leg>, String> {
        if !(1..=5).contains(&r.repeats)
            || !(5..=150).contains(&r.distance)
            || !(300..=10000).contains(&r.feed)
            || !matches!(r.axis.as_str(), "X" | "Y")
        {
            return Err("请检查距离、速度、方向和重复次数".into());
        }
        let mut legs = VecDeque::new();
        legs.push_back(Leg {
            label: "准备 · 抬笔".into(),
            code: format!("G21 G90 G94\n{}\n", self.up),
            end: self.m,
            measure: false,
        });
        let mut row = 0;
        let mut budget = 0;
        let mut glyphs = Vec::new();
        if r.mode == "font" {
            if !(3.0..=12.0).contains(&r.size)
                || !(1..=12).contains(&r.text.chars().count())
                || r.speeds.is_empty()
                || r.speeds.len() > 5
                || r.levels.is_empty()
                || r.levels.len() > 3
                || r.speeds.iter().any(|f| !(300..=10000).contains(f))
                || r.levels.iter().any(|v| *v > 100)
            {
                return Err("请检查字数、字号、速度及平滑档位".into());
            }
            let mut fonts = FontLib::open(
                crate::locate_app_dir()
                    .ok_or("未找到程序目录")?
                    .join("gcodeFonts"),
            )
            .map_err(|e| e.to_string())?;
            let id = fonts.load(&r.font).ok_or("请选择本机字库")?;
            for c in r.text.chars() {
                let mut p = fonts
                    .font(id)
                    .glyph_path(u16::try_from(c as u32).map_err(|_| "仅支持基本平面字符")?)
                    .ok_or_else(|| format!("缺字 {c}"))?;
                let rect = geom::bounds(&p);
                let side = rect.width().max(rect.height());
                if !side.is_finite() || side <= 0. || p.types.len() > 2000 {
                    return Err(format!("字形异常 {c}"));
                }
                geom::translate(&mut p, -rect.a, -rect.b);
                let scale = 10. * r.size / side;
                geom::scale(&mut p, scale, scale);
                glyphs.push(p);
            }
        }
        for rep in 1..=r.repeats {
            match r.mode.as_str() {
                "density" => {
                    for n in [
                        1,
                        r.distance,
                        r.distance * 2,
                        r.distance * 5,
                        r.distance * 10,
                        r.distance * 20,
                    ] {
                        legs.push_back(self.line(
                            r,
                            n,
                            0,
                            format!(
                                "{}轴 {}mm · {}段 F{} #{}",
                                r.axis, r.distance, n, r.feed, rep
                            ),
                        )?);
                        legs.push_back(self.travel(0., 0., "返回起点")?);
                    }
                }
                "compact" => {
                    if ![0.05, 0.1, 0.2, 0.5, 1.].contains(&r.segment) {
                        return Err("分段距离无效".into());
                    }
                    let n = (r.distance as f64 / r.segment).round() as u32;
                    for (i, name) in ["完整", "省 F", "省 G1/F", "仅变化轴"].iter().enumerate()
                    {
                        legs.push_back(self.line(
                            r,
                            n,
                            i,
                            format!("{name} {}轴 {}段 F{} #{rep}", r.axis, n, r.feed),
                        )?);
                        legs.push_back(self.travel(0., 0., "返回起点")?);
                    }
                }
                "font" => {
                    for &feed in &r.speeds {
                        for &level in &r.levels {
                            let pitch = r.size as f64 + 2.;
                            let y0 = if r.ink { row as f64 * pitch } else { 0. };
                            let mut code = String::new();
                            let mut end = self.m;
                            legs.push_back(self.travel(0., y0, "行首定位")?);
                            for (j, src) in glyphs.iter().enumerate() {
                                let mut p = src.clone();
                                let mut fs = bh_config::model::FontsSetData::defaults(
                                    &bh_config::DefaultConfig::default(),
                                );
                                fs.smoothing = level;
                                fs.smooth_turns = r.smooth_turns;
                                fs.simple = 0.;
                                bh_layout::smoothing::finish(&mut p, &fs, 254);
                                let mut down = false;
                                for (t, x, y) in p.iter() {
                                    let ([a, b], pos) = self.xy(
                                        j as f64 * pitch + x as f64 / 10.,
                                        y0 + y as f64 / 10.,
                                        r.ink,
                                    )?;
                                    end = pos;
                                    if t == bh_gcode::MOVE {
                                        if down && r.ink {
                                            writeln!(code, "{}", self.up).unwrap();
                                        }
                                        writeln!(code, "G1 X{a:.3}Y{b:.3}F3000").unwrap();
                                        down = false;
                                    } else {
                                        if !down && r.ink {
                                            writeln!(code, "{}", self.down).unwrap();
                                        }
                                        down = true;
                                        writeln!(code, "G1 X{a:.3}Y{b:.3}F{feed}").unwrap();
                                    }
                                }
                                if down && r.ink {
                                    writeln!(code, "{}", self.up).unwrap();
                                }
                            }
                            budget += code.len();
                            if budget > 4_000_000 {
                                return Err("任务过大，请减少档位或重复数".into());
                            }
                            row += 1;
                            legs.push_back(Leg {
                                code,
                                end,
                                label: format!(
                                    "第{row}组 {} {} F{feed} · {level}% #{rep}",
                                    if r.smooth_turns { "V4" } else { "V3" },
                                    if r.compact { "压缩" } else { "完整" }
                                ),
                                measure: true,
                            });
                            legs.push_back(self.travel(0., 0., "返回起点")?);
                        }
                    }
                }
                _ => return Err("未知实验".into()),
            }
        }
        if !r.back {
            legs.pop_back();
        }
        Ok(legs)
    }
}

impl SerialManager {
    pub(crate) fn lab_start(&mut self, p: &MachineProfileConfig, r: Request) -> Result<(), String> {
        if let Some(e) = self.busy_reason() {
            return Err(e.into());
        }
        if self.lab.monitor.active {
            return Err("请先结束监控".into());
        }
        if self.machine.streamer.in_flight() > 0 || self.machine.streamer.queued() > 0 {
            return Err("请等待上一任务彻底结束".into());
        }
        if !p.axes.paper_axes || !self.bounds.protected() {
            return Err("请启用纸面轴向、定位导轨并开启导轨保护".into());
        }
        let FirmwareSettings::Grbl(g) = &self.machine.controller.firmware else {
            return Err("仅支持 GRBL".into());
        };
        if !matches!(g.pen_type, bh_serial::GrblPenType::Stepper)
            || !g.z_off.is_finite()
            || !g.z_on.is_finite()
            || g.z_speed <= 0
        {
            return Err("仅支持已设置抬落笔的步进写字机".into());
        }
        let (m, w) = self.read_idle(true)?;
        if !self.bounds.protected() {
            return Err("定位已失效".into());
        }
        let anchor = self.bounds.ready()?;
        let mut limits = self.bounds.limits.clone();
        if !limits.prefs.paper_check {
            limits.paper = None
        }
        if r.ink && r.mode == "font" && limits.prefs.paper_check {
            let top = limits
                .top_left()
                .ok_or("请先标定纸张左上角，或确认手动放纸后在主界面关闭纸张保护")?;
            if r.paper.iter().any(|v| !(1.0..=2000.).contains(v)) {
                return Err("信纸尺寸异常".into());
            }
            let (x, y) = p.axes.to_machine_delta(r.paper[0], r.paper[1]);
            limits.paper = Some([top, add(top, [x as f64, y as f64])]);
        }
        limits.check(sub(m, anchor), false)?;
        let frame = Frame {
            axes: &p.axes,
            limits,
            anchor,
            m,
            w: w.ok_or("缺少工作偏移")?,
            up: self.machine.controller.pen_command(true),
            down: self.machine.controller.pen_command(false),
        };
        let pending = frame.plan(&r)?;
        let metadata = json!({
            "version":env!("CARGO_PKG_VERSION"),"build":"AxisInk-Flow-20261216",
            "request":r,"axes":p.axes,"baud":self.baud,"zUp":frame.up,"zDown":frame.down,
            "singleStep":p.settings.single_step,"spacingMm":2,"simple":0,
            "startMPos":m,"wco":frame.w
        });
        self.lab = Lab {
            request: Some(r),
            metadata: Some(metadata),
            pending,
            heartbeat: Some(Instant::now()),
            ..Default::default()
        };
        self.lab_next();
        Ok(())
    }
    fn lab_next(&mut self) {
        let l = &mut self.lab;
        l.current = l.pending.pop_front();
        let Some(leg) = &l.current else {
            l.message = "实验完成，已核对终点".into();
            l.monitor.freeze();
            return;
        };
        l.message = leg.label.clone();
        l.monitor.reset();
        l.last_sample = 0.;
        l.sent = 0.;
        l.ack = None;
        l.next_query = 0.;
        l.waiting = false;
        self.machine.controller.position_report = None;
        if let Some(r) = l
            .request
            .as_ref()
            .filter(|r| r.mode == "font" && leg.measure)
        {
            self.machine
                .stream_writing(&leg.code, now_ms(), r.compact, !r.ink);
        } else {
            self.machine.stream_text(&leg.code, now_ms());
        }
    }
    pub(crate) fn lab_tick(&mut self) {
        self.lab.sample(self.machine.streamer.in_flight(), false);
        if !self.lab.active() {
            return;
        }
        let l = &mut self.lab;
        let ms = l.monitor.elapsed();
        if !self.bounds.protected()
            || !self.machine.controller.is_connected()
            || ms > 180000.
            || l.heartbeat.is_some_and(|t| t.elapsed().as_secs() > 8)
        {
            let _ = self.emergency_stop();
            self.lab.message = "超时、定位失效或连接异常，已中止，请检查机器".into();
            return;
        }
        if l.ack.is_none() {
            if self.machine.streamer.is_running() {
                if ms >= l.next_query && ms >= 200. {
                    self.machine.port.write_byte(b'?');
                    l.next_query = ms + 200.;
                }
                return;
            }
            l.ack = Some(ms);
            l.next_query = 0.;
            self.machine.controller.position_report = None;
        }
        if let Some(raw) = self.machine.controller.position_report.take() {
            if l.waiting && raw.starts_with("<Idle|") {
                let leg = l.current.as_ref().unwrap();
                if !report(&raw).is_ok_and(|(pos, _)| close(pos, leg.end)) {
                    self.bounds.invalidate();
                    l.cancel("终点坐标不符，已取消后续运动，请重新定位");
                    return;
                }
                if leg.measure {
                    let m = &l.monitor;
                    l.rows.push(json!({"label":leg.label,"lines":m.lines,"bytes":m.tx,"send":l.sent,"ack":l.ack,"idle":ms,
 "latency":if m.matched>0{Some(m.latency/m.matched as f64)}else{None}}));
                }
                l.sample(self.machine.streamer.in_flight(), true);
                self.lab_next();
                return;
            }
        }
        if ms >= l.next_query {
            self.machine.port.write_byte(b'?');
            l.waiting = true;
            l.next_query = ms + 100.;
        }
    }
    pub(crate) fn lab_info(&mut self) -> Value {
        let l = &mut self.lab;
        l.heartbeat = Some(Instant::now());
        let m = &l.monitor;
        json!({"samples":l.samples.len(),"running":l.active(),"watch":m.active,"message":l.message,"rows":l.rows,"tx":m.tx,"sent":m.lines,"acks":m.acks,
 "baud":self.baud,"elapsed":m.elapsed(),"inflight":self.machine.streamer.in_flight(),"latency":if m.matched>0{Some(m.latency/m.matched as f64)}else{None},"fs":m.fs,"bf":m.bf,
 "remaining":l.pending.iter().filter(|a|a.measure).count()+usize::from(l.current.as_ref().is_some_and(|a|a.measure))})
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{tests::test_profile, MOCK_PORT_LABEL};
    use super::*;
    fn cfg() -> Request {
        Request {
            compact: false,
            smooth_turns: false,
            mode: "density".into(),
            axis: "X".into(),
            distance: 10,
            feed: 3000,
            repeats: 1,
            back: true,
            font: String::new(),
            text: "心风永".into(),
            size: 6.,
            ink: false,
            speeds: vec![2000, 4000],
            levels: vec![0, 100],
            segment: 0.1,
            paper: [210., 297.],
        }
    }
    fn frame(axes: &AxesData) -> Frame<'_> {
        Frame {
            axes,
            limits: Limits {
                rail: Some([-300., 210.]),
                ..Default::default()
            },
            anchor: [3., 4.],
            m: [-2., 10.],
            w: [-4., -2.],
            up: "G1 Z0".into(),
            down: "G1 Z5".into(),
        }
    }
    fn axes() -> AxesData {
        let mut a = test_profile(MachineType::Grbl).axes;
        a.revxy = true;
        a.x_axe_rev = true;
        a.y_axe_rev = false;
        a.paper_axes = true;
        a
    }
    #[test]
    fn density_and_compression() {
        let a = axes();
        let f = frame(&a);
        let mut r = cfg();
        let plan = f.plan(&r).unwrap();
        assert_eq!(plan.len(), 13);
        let lines = plan
            .iter()
            .filter(|x| x.measure)
            .map(|l| {
                assert_eq!(l.end, [-2., 20.]);
                l.code.lines().count()
            })
            .collect::<Vec<_>>();
        assert_eq!(lines, [1, 10, 20, 50, 100, 200]);
        r.mode = "compact".into();
        for axis in ["X", "Y"] {
            r.axis = axis.into();
            let p = f.plan(&r).unwrap();
            let mut prev = usize::MAX;
            for l in p.iter().filter(|x| x.measure) {
                assert!(l.code.len() < prev);
                prev = l.code.len();
                assert_eq!(l.code.lines().count(), 100);
                assert!(l.code.starts_with("G1 X"));
                assert_eq!(l.end, if axis == "X" { [-2., 20.] } else { [-12., 10.] });
            }
            assert!(p[7]
                .code
                .lines()
                .last()
                .unwrap()
                .starts_with(if axis == "X" { "Y" } else { "X" }));
        }
        let mut bad = frame(&a);
        bad.limits.rail = Some([-16., 20.]);
        assert!(bad.plan(&r).is_err());
    }
    #[test]
    fn idle_gate_and_abort() {
        let mut m = SerialManager::new(&test_profile(MachineType::Grbl));
        m.connect(MOCK_PORT_LABEL, 115200).unwrap();
        for _ in 0..10 {
            m.tick();
            std::thread::sleep(Duration::from_millis(20))
        }
        m.bounds = Bounds {
            limits: Limits {
                rail: Some([-300., 210.]),
                ..Default::default()
            },
            anchor: Some([0., 0.]),
            ..Default::default()
        };
        let a = axes();
        let mut f = frame(&a);
        f.anchor = [0., 0.];
        f.m = [0., 0.];
        f.w = [0., 0.];
        m.lab.pending = f.plan(&cfg()).unwrap();
        m.lab_next();
        assert!(m.start_stream("G1 X1").is_err());
        for _ in 0..80 {
            m.tick();
            if !m.lab.active() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10))
        }
        // Mock firmware always reports (0,0), so the measured move must fail.
        assert!(m.lab.message.contains("终点"), "{}", m.lab.message);
        assert!(m.lab.rows.is_empty() && m.lab.pending.is_empty());
        assert!(!m.bounds.aligned());
        m.bounds.anchor = Some([0., 0.]);
        m.lab.pending = f.plan(&cfg()).unwrap();
        for leg in &mut m.lab.pending {
            leg.end = [0., 0.];
        }
        m.lab_next();
        for _ in 0..4500 {
            m.lab_info();
            m.tick();
            if !m.lab.active() {
                break;
            }
            std::thread::sleep(Duration::from_millis(3))
        }
        assert_eq!(m.lab.rows.len(), 6, "{}", m.lab.message);
        assert_eq!(m.lab.rows[5]["lines"], 200);
        assert!(m.lab.rows[5]["latency"].is_number());
        m.lab.pending = f.plan(&cfg()).unwrap();
        m.lab_next();
        m.stop_stream();
        assert!(!m.lab.active() && m.lab.pending.is_empty());
    }
    #[test]
    fn monitor() {
        let mut l = Lab::default();
        l.watch(true);
        l.event(">>> G1 X1");
        l.event("<<< ok");
        l.monitor.status("<Run|Bf:10,11|FS:1234,0>");
        assert_eq!(l.monitor.bf, Some([10, 11]));
        assert_eq!(l.monitor.fs, Some(1234.));
        assert_eq!(l.monitor.tx, 6);
        assert_eq!(l.monitor.matched, 1);
        l.sample(0, true);
        assert!(l.export().contains("1234"));
    }
    #[test]
    #[ignore = "requires local fonts"]
    fn fonts() {
        let a = axes();
        let f = frame(&a);
        let mut r = cfg();
        r.mode = "font".into();
        let fonts = FontLib::open(crate::locate_app_dir().unwrap().join("gcodeFonts")).unwrap();
        r.font = fonts.file_names().find(|v| v.contains("陈继世")).unwrap();
        let plan = f.plan(&r).unwrap();
        assert!(plan.iter().all(|l| !l.code.contains("Z5")));
        assert!(plan[5].code.len() > plan[2].code.len());
        r.ink = true;
        let plan = f.plan(&r).unwrap();
        assert!(plan[2].code.contains("Z5"));
        assert_ne!(plan[2].end, plan[5].end);
    }
    #[test]
    #[ignore = "requires local fonts"]
    fn compact_font_wire() {
        use bh_serial::{Dialect, GrblSettings, Machine, MockTransport};
        let a = axes();
        let mut f = frame(&a);
        let mut r = cfg();
        r.mode = "font".into();
        r.speeds = vec![2000, 4000, 6000, 8000, 10000];
        r.levels = vec![0, 50, 100];
        r.text = "一心永风藏".into();
        let fonts = FontLib::open(crate::locate_app_dir().unwrap().join("gcodeFonts")).unwrap();
        let mut m = Machine::new(
            Dialect::Grbl,
            Default::default(),
            FirmwareSettings::Grbl(GrblSettings {
                z_on: 6.,
                z_speed: 15000,
                ..Default::default()
            }),
        );
        let t = MockTransport::new();
        assert!(m.connect(Box::new(t.clone()), "MOCK", 115200, 0));
        t.push_rx("Grbl 1.1h ['$' for help]\r\n");
        m.poll(0);
        t.push_rx("ok\r\n");
        m.poll(0);
        t.take_writes();
        f.up = m.controller.pen_command(true);
        f.down = m.controller.pen_command(false);
        for font in ["3500", "陈继世2"] {
            r.font = fonts.file_names().find(|v| v.contains(font)).unwrap();
            for (ink, v4) in [(false, false), (true, false), (false, true), (true, true)] {
                r.smooth_turns = v4;
                r.ink = ink;
                let mut totals = [0usize; 2];
                for leg in f.plan(&r).unwrap().iter().filter(|l| l.measure) {
                    let mut wires = Vec::new();
                    for compact in [false, true] {
                        m.stream_writing(&leg.code, 1, compact, !ink);
                        for _ in leg.code.lines() {
                            assert!(m.streamer.is_running());
                            m.handle_line("ok", 2);
                        }
                        assert!(!m.streamer.is_running());
                        assert_eq!(m.streamer.in_flight_bytes(), 0);
                        m.take_events();
                        wires.push(t.take_written_string());
                    }
                    assert_eq!(wires[0], leg.code);
                    assert_eq!(wires[0].lines().count(), wires[1].lines().count());
                    let mut xyf = [None; 3];
                    let mut lifted = ink;
                    for (raw, wire) in wires[0].lines().zip(wires[1].lines()) {
                        if wire == f.up || wire == f.down {
                            assert_eq!(wire, raw);
                            lifted = wire == f.up;
                            xyf = [None; 3];
                            continue;
                        }
                        if lifted || xyf[2].is_none() || raw.ends_with("F3000") {
                            assert_eq!(wire, raw);
                        }
                        let mut rest = wire.strip_prefix("G1 ").unwrap_or(wire);
                        for (i, key) in ['X', 'Y', 'F'].into_iter().enumerate() {
                            if let Some(num) = rest.strip_prefix(key) {
                                let end = num.find(['Y', 'F']).unwrap_or(num.len());
                                xyf[i] = Some(num[..end].parse::<f64>().unwrap());
                                rest = &num[end..];
                            }
                        }
                        assert!(rest.is_empty());
                        let (x, yf) = raw.strip_prefix("G1 X").unwrap().split_once('Y').unwrap();
                        let (y, feed) = yf.split_once('F').unwrap();
                        assert_eq!(xyf, [x, y, feed].map(|v| Some(v.parse().unwrap())));
                    }
                    assert_eq!(ink, lifted);
                    assert!(wires[1].len() < wires[0].len());
                    for i in 0..2 {
                        totals[i] += wires[i].len();
                    }
                }
                println!("FONT {font} ink={ink} v4={v4} {totals:?}");
            }
        }
    }
}
