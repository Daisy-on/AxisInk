//! All limits are in GRBL machine millimetres relative to a physical fiducial.
//! Never persist the controller position of that fiducial across connections.
use super::{
    now_ms, FirmwareSettings, MachineProfileConfig, MachineType, SerialDialect, SerialManager,
};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, time::Duration};

pub(crate) mod lab;

type Pt = [f64; 2];
type Rect = [Pt; 2];
fn sub(a: Pt, b: Pt) -> Pt {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: Pt, b: Pt) -> Pt {
    [a[0] + b[0], a[1] + b[1]]
}
fn valid(r: Rect) -> Result<(), String> {
    if (0..2).any(|i| (r[0][i] - r[1][i]).abs() < 0.1) {
        return Err("请选择对角的两个点，宽和高都必须至少为 0.1 mm".into());
    }
    Ok(())
}
fn inside(r: Rect, p: Pt, name: &str) -> Result<(), String> {
    for i in 0..2 {
        let low = r[0][i].min(r[1][i]);
        let high = r[0][i].max(r[1][i]);
        if !(p[i] >= low - 1e-7 && p[i] <= high + 1e-7) {
            return Err(format!("超出{name}边界，机器轴 {} 目标 {:.3} mm，允许 {low:.3} 至 {high:.3} mm（相对导轨基准）",["X","Y"][i],p[i]));
        }
    }
    Ok(())
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub enabled: bool,
    pub margin: f64,
    pub paper_check: bool,
    pub from_tip: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: true,
            margin: 3.,
            paper_check: true,
            from_tip: true,
        }
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Limits {
    #[serde(default)]
    prefs: Preferences,
    rail: Option<Pt>,
    // Legacy two-corner limits, also used transiently for the current job.
    paper: Option<Rect>,
    #[serde(default)]
    paper_origin: Option<Pt>,
}
impl Limits {
    fn rail(&self) -> Result<Rect, String> {
        Ok([[0., 0.], self.rail.ok_or("请先完成导轨两点标定")?])
    }
    fn safe_end(&self) -> Option<Pt> {
        self.rail
            .map(|end| end.map(|v| v.signum() * (v.abs() - self.prefs.margin).max(0.)))
    }
    fn safe_rect(&self) -> Result<Rect, String> {
        let end = self.safe_end().ok_or("尚未标定导轨")?;
        if end.iter().any(|n| n.abs() < 0.1) {
            return Err("安全余量过大，请减小右侧和底部的余量".into());
        }
        Ok([[0., 0.], end])
    }
    fn top_left(&self) -> Option<Pt> {
        self.paper_origin.or_else(|| self.paper.map(|r| r[0]))
    }
    fn validate(&self) -> Result<(), String> {
        if self.rail.is_some() {
            valid(self.rail()?)?
        }
        if let Some(p) = self.paper_origin {
            inside(self.rail()?, p, "导轨")?;
        }
        if let Some(r) = self.paper {
            valid(r)?;
            for p in r {
                inside(self.rail()?, p, "导轨")?
            }
        }
        Ok(())
    }
    fn check(&self, p: Pt, writing: bool) -> Result<(), String> {
        if !self.prefs.enabled {
            return Ok(());
        }
        inside(self.safe_rect()?, p, "导轨安全")?;
        if let (true, Some(r)) = (writing, self.paper) {
            inside(r, p, "纸张")?
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Bounds {
    path: Option<PathBuf>,
    limits: Limits,
    error: Option<String>,
    anchor: Option<Pt>,
    first: Option<Pt>,
}
impl Bounds {
    fn path(p: &MachineProfileConfig) -> Option<PathBuf> {
        if p.machine.kind.unwrap_or(MachineType::Grbl) != MachineType::Grbl {
            return None;
        }
        let name = p
            .machine
            .name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or("默认Grbl机器");
        Some(
            bh_config::ConfigDir::user_default()?
                .machine_dir(name)
                .join("MotionBounds.json"),
        )
    }
    pub(super) fn sync(&mut self, p: &MachineProfileConfig) {
        if self.path != Self::path(p) {
            *self = Self::load(p)
        }
    }
    pub(super) fn load(p: &MachineProfileConfig) -> Self {
        let mut b = Self {
            path: Self::path(p),
            ..Default::default()
        };
        if let Some(path) = &b.path {
            match fs::read(path) {
                Ok(bytes) => match serde_json::from_slice::<Limits>(&bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|l| {
                        l.validate()?;
                        Ok(l)
                    }) {
                    Ok(l) => b.limits = l,
                    Err(e) => b.error = Some(e),
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => b.error = Some(e.to_string()),
            }
        }
        b
    }
    fn save(&mut self, l: Limits) -> Result<(), String> {
        l.validate()?;
        if !l.prefs.margin.is_finite() || l.prefs.margin < 0. {
            return Err("安全余量必须为非负数".into());
        }
        if l.rail.is_some() {
            l.safe_rect()?;
        }
        let path = self.path.as_ref().ok_or("无法定位机器配置目录")?;
        let temp = path.with_extension("json.tmp");
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::write(
            &temp,
            serde_json::to_vec_pretty(&l).map_err(|e| e.to_string())?,
        )
        .and_then(|_| fs::rename(temp, path))
        .map_err(|e| format!("保存标定失败 {e}"))?;
        self.limits = l;
        self.error = None;
        Ok(())
    }
    pub fn invalidate(&mut self) {
        self.anchor = None;
        self.first = None;
    }
    pub fn aligned(&self) -> bool {
        self.anchor.is_some()
    }
    pub fn active(&self) -> bool {
        self.limits.rail.is_some() || self.first.is_some() || self.error.is_some()
    }
    pub fn protected(&self) -> bool {
        self.limits.prefs.enabled
            && self.limits.rail.is_some()
            && self.aligned()
            && self.first.is_none()
            && self.error.is_none()
    }
    pub fn status(&self) -> serde_json::Value {
        serde_json::json!({
            "rail":self.limits.rail, "safe":self.limits.safe_end(), "prefs":self.limits.prefs,
            "paperOrigin":self.limits.top_left(), "aligned":self.aligned(),
            "railPending":self.first.is_some(), "error":self.error, "protected":self.protected()
        })
    }
    fn ready(&self) -> Result<Pt, String> {
        if self.error.is_some() {
            return Err("边界文件异常，请清除后重新标定".into());
        }
        if self.first.is_some() {
            return Err("请完成或取消导轨标定".into());
        }
        self.anchor
            .ok_or("请在坐标系与原点中重新对准导轨基准点".into())
    }
    fn apply(&mut self, op: &str, p: Pt) -> Result<(), String> {
        match op {
            "rail1" => {
                self.anchor = None;
                self.first = Some(p);
            }
            "rail2" => {
                let a = self.first.ok_or("请先记录导轨基准点")?;
                self.save(Limits {
                    rail: Some(sub(p, a)),
                    prefs: self.limits.prefs,
                    ..Default::default()
                })?;
                self.invalidate();
                self.anchor = Some(a);
            }
            "release" => self.invalidate(),
            "anchor" => {
                self.limits.rail()?;
                self.invalidate();
                self.anchor = Some(p);
            }
            "paper1" => {
                let q = sub(p, self.ready()?);
                self.limits.check(q, false)?;
                self.save(Limits {
                    rail: self.limits.rail,
                    prefs: self.limits.prefs,
                    paper_origin: Some(q),
                    paper: None,
                })?;
            }
            "cancel" => {
                self.first = None;
            }
            "clearPaper" => {
                self.save(Limits {
                    rail: self.limits.rail,
                    prefs: self.limits.prefs,
                    ..Default::default()
                })?;
            }
            "clear" => {
                self.save(Limits {
                    prefs: self.limits.prefs,
                    ..Default::default()
                })?;
                self.invalidate();
            }
            _ => return Err("未知标定操作".into()),
        }
        Ok(())
    }
}
fn pair(s: &str) -> Option<Pt> {
    let mut v = s.split(',');
    let p: Pt = [v.next()?.parse().ok()?, v.next()?.parse().ok()?];
    p.iter().all(|n| n.is_finite()).then_some(p)
}
pub(super) fn idle_hint(state: &str) -> String {
    let hint = match state.split(':').next().unwrap_or("") {
        "Alarm" => "控制器报警锁定。确认停稳、排除碰撞或限位问题后，按需点「解锁」，再重新定位。",
        "Hold" if state == "Hold:1" => "正在减速暂停，请等机器停稳。",
        "Hold" => "控制器已暂停，可能还有未执行的动作。放弃任务可点「软复位」，停稳后重新定位。",
        "Run" => "仍在执行指令，请等状态变为「空闲」再试。",
        "Jog" => "上次点动尚未结束，请等停稳再试，或点「终止点动」。",
        "Home" => "正在机械归零，请等归零完成。",
        "Door" => "安全门保护中，请先检查设备。",
        "Sleep" => "设备休眠中，唤醒后请重新定位。",
        _ => "暂时无法操作，请在指令监控台查看控制器状态。",
    };
    format!("{state} · {hint}")
}

fn report(s: &str) -> Result<(Pt, Option<Pt>), String> {
    let mut fields = s.strip_suffix('>').ok_or("状态报告不完整")?.split('|');
    let state = fields.next().and_then(|s| s.strip_prefix('<')).ok_or("状态报告不完整")?;
    if state != "Idle" {
        return Err(idle_hint(state));
    }
    let mut pos = None;
    let mut offset = None;
    for f in fields {
        if let Some(v) = f.strip_prefix("MPos:") {
            pos = pair(v)
        }
        if let Some(v) = f.strip_prefix("WCO:") {
            offset = pair(v)
        }
    }
    Ok((
        pos.ok_or("缺少有效 MPos，请检查 GRBL 状态报告设置")?,
        offset,
    ))
}

// Only accept the application's absolute, linear GRBL output. A rectangle
// contains a whole straight segment if it contains both endpoints.
fn number(s: &str) -> Option<f64> {
    if !s
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return None;
    }
    s.parse::<f64>().ok().filter(|n| n.is_finite())
}
fn first_stroke(code: &str) -> Result<Pt, String> {
    for line in code.lines() {
        let compact = line.replace(' ', "");
        if let Some(xy) = compact.strip_prefix("G0X") {
            if let Some((x, y)) = xy.split_once('F').and_then(|(xy, _)| xy.split_once('Y')) {
                if let (Some(x), Some(y)) = (number(x), number(y)) {
                    return Ok([x, y]);
                }
            }
            break;
        }
        if compact.starts_with("G1X") || compact.starts_with("G90G0") {
            break;
        }
    }
    Err("未找到笔记首笔，请检查稿件或起始宏".into())
}

fn check_lines(l: &Limits, origin: Pt, code: &str) -> Result<(), String> {
    check_page(l, origin, code, None)
}

// Only a tip-aligned page translates when the user jogs the pen.
fn check_page(l: &Limits, origin: Pt, code: &str, swap: Option<bool>) -> Result<(), String> {
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    let mut violation = None;
    let mut mm = false;
    let mut absolute = false;
    for (i, line) in code.lines().enumerate() {
        let bad = || format!("G-code 第 {} 条指令无法验证边界，已阻止发送：{}", i + 1, line);
        let s = line.replace(' ', "");
        match s.as_str() {
            "" | "M5" => continue,
            "G21" => {
                mm = true;
                continue;
            }
            "G90" => {
                absolute = true;
                continue;
            }
            "G90G0X0Y0" if mm && absolute => {
                l.check(origin, false).map_err(|e| format!("回零点时{e}"))?;
                continue;
            }
            _ => (),
        }
        if ["F", "G4P", "M3S"]
            .iter()
            .any(|prefix| s.strip_prefix(prefix).and_then(number).is_some())
        {
            continue;
        }
        if !mm || !absolute {
            return Err(bad());
        }
        let (move_part, feed) = s.split_once('F').ok_or_else(bad)?;
        number(feed).ok_or_else(bad)?;
        if let Some(z) = move_part.strip_prefix("G1G90Z") {
            number(z).ok_or_else(bad)?;
            continue;
        }
        let xy = move_part
            .strip_prefix("G0X")
            .or_else(|| move_part.strip_prefix("G1X"))
            .ok_or_else(bad)?;
        let (x, y) = xy.split_once('Y').ok_or_else(bad)?;
        let p = add(origin, [number(x).ok_or_else(bad)?, number(y).ok_or_else(bad)?]);
        if violation.is_none() {
            violation = l.check(p, true).err();
        }
        for j in 0..2 {
            low[j] = low[j].min(p[j]);
            high[j] = high[j].max(p[j]);
        }
    }
    if let Some(err) = violation {
        let Some(swapped) = swap else { return Err(format!("轨迹{err}")); };
        let rail = l.safe_rect()?;
        let mut hints = Vec::new();
        for j in 0..2 {
            let mut min = rail[0][j].min(rail[1][j]);
            let mut max = rail[0][j].max(rail[1][j]);
            if let Some(paper) = l.paper {
                min = min.max(paper[0][j].min(paper[1][j]));
                max = max.min(paper[0][j].max(paper[1][j]));
            }
            let (a, b) = (min - low[j], max - high[j]);
            let horizontal = (j == 0) != swapped;
            let (neg, pos, dim) = if horizontal { ("左", "右", "宽") } else { ("上", "下", "高") };
            if a > b + 1e-7 {
                hints.push(format!("整页过{dim}，平移放不下，请缩小排版或调整纸张位置后重新记录纸角"));
            } else if a > 1e-7 || b < -1e-7 {
                let delta = if a > 0. { a } else { b };
                let dir = if delta * rail[1][j] > 0. { pos } else { neg };
                let mm = ((delta.abs() - 1e-7) * 10.).ceil() / 10.;
                let step = mm.copysign(delta);
                if step < a - 1e-7 || step > b + 1e-7 {
                    hints.push(format!("可调范围不足 0.1 mm，请缩小排版{dim}度"));
                } else {
                    hints.push(format!("向{dir}点动 {mm:.1} mm"));
                }
            }
        }
        let kind = if err.starts_with("超出导轨安全") { "导轨安全" } else { "纸张" };
        return Err(format!("本页超出{kind}边界。{}。调整后核对首笔再开始。", hints.join("，")));
    }
    Ok(())
}

// Scale the whole vector, including diagonal keyboard jogs. When the
// tool is already inside the reserve, allow only travel back toward safety.
fn clip_delta(rect: Rect, q: Pt, d: Pt) -> Result<(Pt, bool), String> {
    let mut scale = 1.0_f64;
    for i in 0..2 {
        if d[i] == 0. {
            continue;
        }
        let edge = if d[i] > 0. {
            rect[0][i].max(rect[1][i])
        } else {
            rect[0][i].min(rect[1][i])
        };
        scale = scale.min((edge - q[i]) / d[i]);
    }
    if scale <= 0. {
        return Err("已到导轨安全边界，请向内移动".into());
    }
    if scale >= 1. - 1e-9 {
        return Ok((d, false));
    }
    let clipped = d.map(|v| ((v * scale * 1000.).abs() + 1e-7).floor() * v.signum() / 1000.);
    if clipped == [0., 0.] {
        return Err("已到导轨安全边界".into());
    }
    Ok((clipped, true))
}

impl SerialManager {
    fn read_idle(&mut self, need_offset: bool) -> Result<(Pt, Option<Pt>), String> {
        if !self.machine.port.is_open() || self.machine.controller.dialect != SerialDialect::Grbl {
            return Err("请先连接 GRBL 写字机".into());
        }
        // A delayed startup banner can still be queued when the user clicks.
        for _ in 0..20 {
            let ev = self.machine.poll(now_ms());
            self.absorb_events(ev);
            if self.machine.controller.is_connected() && !self.machine.controller.is_reading_settings() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !self.machine.controller.is_connected() {
            return Err("串口已打开，但未收到 GRBL 握手。请确认设备停稳后重新连接。".into());
        }
        if self.machine.controller.is_reading_settings() {
            return Err("GRBL 参数尚未读完，暂不能确认坐标单位，请检查通信日志。".into());
        }
        let mut got_position = false;
        self.machine.controller.position_report = None;
        // Let a just-sent jog reach the planner before requesting a fresh sample.
        std::thread::sleep(Duration::from_millis(45));
        for _ in 0..if need_offset { 20 } else { 8 } {
            self.machine.port.write_byte(b'?');
            for _ in 0..10 {
                std::thread::sleep(Duration::from_millis(15));
                let ev = self.machine.poll(now_ms());
                self.absorb_events(ev);
                if let Some(raw) = self.machine.controller.position_report.take() {
                    if raw.starts_with("<Alarm") {
                        self.bounds.invalidate()
                    }
                    let (m, w) = report(&raw)?;
                    let FirmwareSettings::Grbl(fw) = &self.machine.controller.firmware else {
                        return Err("需要 GRBL".into());
                    };
                    if fw.kv.get(&13) != Some(&0.) || self.machine.controller.is_reading_settings()
                    {
                        return Err("尚未确认毫米单位，请读回固件参数并确认 $13=0".into());
                    }
                    if !need_offset || w.is_some() {
                        return Ok((m, w));
                    }
                    got_position = true;
                    break;
                }
            }
        }
        let reason = if got_position {
            "已收到机器坐标，但缺少工作偏移 WCO，请检查状态报告。"
        } else {
            "控制板未响应坐标查询，未发送移动指令。请确认 USB 连接和设备状态后重试。"
        };
        self.push_log(format!("[位置查询] {reason}"));
        Err(reason.into())
    }
    pub fn set_preferences(&mut self, prefs: Preferences) -> Result<serde_json::Value, String> {
        if let Some(e) = self.busy_reason() {
            return Err(e.into());
        }
        if self.bounds.error.is_some() {
            return Err("标定文件异常，请先处理标定文件".into());
        }
        self.bounds.save(Limits {
            prefs,
            ..self.bounds.limits.clone()
        })?;
        Ok(self.bounds.status())
    }
    pub fn confirm_start(&self, confirmed: bool) -> Result<(), String> {
        if self.machine.controller.dialect != SerialDialect::Grbl {
            return Ok(());
        }
        if !self.machine.port.is_open() {
            return Err("请先连接写字机".into());
        }
        if self.bounds.error.is_some() {
            return Err("标定文件异常，无法开始书写".into());
        }
        if self.bounds.first.is_some() {
            return Err("请先完成或取消导轨标定".into());
        }
        if !self.bounds.protected() && !confirmed {
            return Err("CONFIRM_UNPROTECTED".into());
        }
        Ok(())
    }
    pub fn calibrate(&mut self, op: &str) -> Result<serde_json::Value, String> {
        if op != "status" {
            if let Some(e) = self.busy_reason() {
                return Err(e.into());
            }
            let p = match op {
                "clear" | "cancel" | "clearPaper" | "release" => [0., 0.],
                _ => {
                    if self.port_name.starts_with("MOCK") {
                        return Err("模拟端口不能保存实机标定".into());
                    }
                    self.read_idle(false)?.0
                }
            };
            self.bounds.apply(op, p)?;
        }
        Ok(self.bounds.status())
    }
    pub fn calibration_jog(&mut self, x: f32, y: f32, jog_speed: f32) -> Result<(), String> {
        let (x, y) = self.check_calibration_jog(x, y)?;
        let speed = if x.abs().max(y.abs()) <= 1.0 {
            jog_speed.min(1000.)
        } else {
            (jog_speed * 0.8).round().max(1.)
        };
        self.machine.jog(x, y, 0., speed).map_err(|e| e.to_string())
    }
    fn check_calibration_jog(&mut self, x: f32, y: f32) -> Result<(f32, f32), String> {
        if x * y != 0. || x.abs() + y.abs() > 50. {
            return Err("标定只允许单轴移动，每次最多 50 mm".into());
        }
        self.limit_jog(x, y)
    }
    pub fn limit_jog(&mut self, x: f32, y: f32) -> Result<(f32, f32), String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("无效点动距离".into());
        }
        if self.machine.controller.dialect != SerialDialect::Grbl || (x == 0. && y == 0.) {
            return Ok((x, y));
        }
        if self.bounds.error.is_some() {
            return Err("标定文件异常，请重新标定".into());
        }
        let guarded = self.bounds.protected();
        let (m, _) = self.read_idle(false)?;
        if !guarded {
            return Ok((x, y));
        }
        let a = self.bounds.anchor.ok_or("基准已失效，请重新定位")?;
        let q = sub(m, a);
        let rect = self.bounds.limits.safe_rect()?;
        let (delta, clipped) = clip_delta(rect, q, [x as f64, y as f64])?;
        if clipped {
            self.last_alert = Some(format!(
                "已按导轨安全边界缩短点动，本次移动 {:.2} mm",
                delta[0].hypot(delta[1])
            ));
        }
        Ok((delta[0] as f32, delta[1] as f32))
    }
    pub fn check_home(&mut self) -> Result<(), String> {
        if !self.bounds.active() {
            return Ok(());
        }
        let a = self.bounds.ready()?;
        let (m, w) = self.read_idle(true)?;
        self.bounds.ready()?;
        self.bounds.limits.check(sub(m, a), false)?;
        self.bounds
            .limits
            .check(sub(w.ok_or("缺少工作偏移")?, a), false)
    }
    pub fn check_job(
        &mut self,
        full: &mut String,
        tc: super::StreamTraceContext,
    ) -> Result<(), String> {
        if self.machine.controller.dialect != SerialDialect::Grbl {
            return Ok(());
        }
        let guard = self.bounds.protected();
        if tc.is_external {
            return if self.bounds.active() && self.bounds.limits.prefs.enabled {
                Err("保护开启时不执行未经验证的外部 G-code".into())
            } else {
                Ok(())
            };
        }
        let mut limits = self.bounds.limits.clone();
        let tip = tc.note.is_some() && limits.prefs.from_tip;
        if !guard && !tip {
            if tc.note.is_some() {
                return Err("纸张起点需要先定位导轨并开启保护，或改用当前笔尖".into());
            }
            return Ok(());
        }
        let (m, w) = self.read_idle(!self.auto_set_zero && !tip)?;
        let q = if guard {
            sub(m, self.bounds.ready()?)
        } else {
            [0., 0.]
        };
        limits.prefs.enabled = guard;
        limits.check(q, false)?;
        let mut paper_zero = None;
        if let Some(frame) = tc.note {
            if let Some(top) = limits.top_left() {
                let rect = [top, add(top, frame.span)];
                valid(rect)?;
                limits.paper = Some(rect);
                paper_zero = Some(add(top, frame.zero));
            } else if !tip {
                return Err("请先在坐标设置中记录③纸张左上角，或改用当前笔尖".into());
            }
        }
        if !limits.prefs.paper_check {
            limits.paper = None
        }
        let body = if self.auto_set_zero {
            full.split_once('\n').ok_or("缺少设零指令")?.1
        } else {
            full.as_str()
        };
        if tip {
            // Keep the generated XY values intact for the live trace. L20 sets
            // the current pen to the coordinates of the first rapid move.
            let first = first_stroke(body)?;
            let origin = sub(q, first);
            let [x, y] = first;
            let z = if self.auto_set_zero { "Z0" } else { "" };
            let mut out = format!("G21\nG10 P0 L20 X{x:.3}Y{y:.3}{z}\n");
            let start = out.len();
            for line in body.lines() {
                if line.replace(' ', "") == "G90G0X0Y0" {
                    // Return to the actual starting pen point, even when the
                    // template origin would be outside the machine travel.
                    out.push_str(&format!(
                        "G0 X{x:.3}Y{y:.3}F{}\n",
                        self.machine.controller.app.jog_speed
                    ));
                } else {
                    out.push_str(line);
                    out.push('\n')
                }
            }
            let swap = matches!(&self.machine.controller.firmware, FirmwareSettings::Grbl(g) if g.swap_xy);
            check_page(&limits, origin, &out[start..], Some(swap))?;
            *full = out;
            return Ok(());
        }
        let (origin, code) = if self.auto_set_zero {
            let app = &self.machine.controller.app;
            let end = full.find('\n').ok_or("缺少设零指令")?;
            let mut offset = [app.offset_x as f64, app.offset_y as f64];
            if let Some(zero) = paper_zero {
                offset = add(sub(q, zero), offset).map(|v| (v * 1000.).round() / 1000.);
                let [x, y] = offset;
                full.replace_range(..end, &format!("G10 P0 L20 X{x:.3}Y{y:.3}Z0"));
            }
            (
                sub(q, offset),
                full.split_once('\n').ok_or("缺少设零指令")?.1,
            )
        } else {
            let zero = sub(w.ok_or("缺少工作偏移")?, self.bounds.ready()?);
            if let Some(target) = paper_zero {
                if sub(zero, target).iter().any(|d| d.abs() > 0.01) {
                    return Err("工作原点与标定纸张不一致，请开启自动设零或重新设置工作原点".into());
                }
            }
            (zero, full.as_str())
        };
        limits.check(origin, false)?;
        check_lines(&limits, origin, code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tip_hint_uses_whole_page_and_checks_opposite_edge() {
        let l = Limits { rail: Some([300., 210.4]), ..Default::default() };
        let code = "G21\nG90\nG0 X15Y20F4000\nG1 X25Y207.498F4000\nG1 X30Y209.62F4000";
        let msg = check_page(&l, [0., 0.], code, Some(true)).unwrap_err();
        assert!(msg.contains("向左点动 2.3 mm"), "{msg}");
        check_page(&l, [0., -2.3], code, Some(true)).unwrap();
        let wide = format!("{code}\nG1 X30Y1F4000");
        assert!(check_page(&l, [0., 0.], &wide, Some(true)).unwrap_err().contains("平移放不下"));
    }

    #[test]
    fn bounds_paths() {
        let l = Limits {
            rail: Some([-200., 150.]),
            prefs: Preferences::default(),
            paper_origin: None,
            paper: Some([[-100., 80.], [-10., 5.]]),
        };
        l.validate().unwrap();
        let code="G21\nG90\nF10000\nG1G90 Z0.0F2500\nG0 X10Y5F5000\nG1G90 Z6F2500\nG4 P0.1\nG1 X90Y80F10000\nG1G90 Z0F2500\nG90G0 X0Y0";
        check_lines(&l, [-100., 0.], code).unwrap();
        assert!(check_lines(&l, [-99., 0.], code)
            .unwrap_err()
            .contains("纸张"));
        assert!(check_lines(&l, [-201., 0.], code)
            .unwrap_err()
            .contains("导轨"));
        for bad in [
            "G91",
            "G2 X1Y2F500",
            "G10L20",
            "G1XNaNY1F2",
            "G20",
            "G1X0Y1F2M3",
        ] {
            assert!(check_lines(&l, [-100., 0.], &format!("{code}\n{bad}")).is_err())
        }
    }
    #[test]
    fn blocked_motion_names_state_and_next_step() {
        for (state, hint) in [("Alarm", "解锁"), ("Hold:1", "减速"), ("Hold:0", "软复位"),
                              ("Run", "空闲"), ("Jog", "终止点动"), ("Other", "监控台")] {
            let msg = report(&format!("<{state}|MPos:1,2,0>")).unwrap_err();
            assert!(msg.contains(state) && msg.contains(hint), "{msg}");
        }
    }

    #[test]
    fn bounds_report() {
        assert_eq!(
            report("<Idle|MPos:-4,3,0,0|FS:0,0|WCO:10,6,0,0>").unwrap(),
            ([-4., 3.], Some([10., 6.]))
        );
        for s in [
            "<Run|MPos:1,1,0>",
            "<Idle|WPos:0,0,0>",
            "<Idle|MPos:NaN,3,0>",
        ] {
            assert!(report(s).is_err())
        }
    }
    #[test]
    fn bounds_calibrate() {
        let path = std::env::temp_dir().join(format!("bh-test-bounds-{}.json", std::process::id()));
        let mut b = Bounds {
            path: Some(path.clone()),
            ..Default::default()
        };
        b.apply("rail1", [10., -30.]).unwrap();
        assert!(b.apply("rail2", [10., 100.]).is_err());
        b.apply("rail2", [280., 170.]).unwrap();
        b.apply("paper1", [15., -20.]).unwrap();
        assert!(b.apply("paper1", [290., 100.]).is_err());
        let saved: Limits = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(saved.paper_origin, Some([5., 10.]));
        b.invalidate();
        assert!(b.ready().is_err());
        b.apply("anchor", [-40., 30.]).unwrap();
        saved
            .check(sub([-35., 40.], b.ready().unwrap()), true)
            .unwrap();
    }
    #[test]
    fn emergency_stop_only_sends_reset() {
        let mut mgr = SerialManager::new(&super::super::tests::test_profile(MachineType::Grbl));
        assert!(mgr.emergency_stop().is_err());
        let transport = bh_serial::MockTransport::new();
        mgr.machine.port.attach(Box::new(transport.clone()));
        mgr.bounds.anchor = Some([1., 2.]);
        mgr.bounds.first = Some([3., 4.]);
        mgr.queue_running = true;
        mgr.machine.port.queue("G0 X99 Y99");
        mgr.emergency_stop().unwrap();
        mgr.tick();
        assert_eq!(transport.written(), vec![0x18]);
        assert!(mgr.machine.port.is_open() && mgr.machine.port.pending_tx().is_empty());
        transport.push_rx("ALARM:3\r\n");
        mgr.tick();
        assert_eq!(transport.written(), vec![0x18]);
        assert!(!mgr.queue_running && !mgr.bounds.aligned());
        assert!(mgr.bounds.first.is_none());
    }

    #[test]
    fn jog_cancel_keeps_port_and_reference() {
        let mut mgr = SerialManager::new(&super::super::tests::test_profile(MachineType::Grbl));
        let t = bh_serial::MockTransport::new();
        mgr.machine.port.attach(Box::new(t.clone()));
        t.set_responder(|bytes| match bytes {
            b"$$\n" => b"$13=0\r\nok\r\n".to_vec(),
            b"?" => b"<Idle|MPos:0,0,0>\r\n".to_vec(),
            _ => vec![],
        });
        t.push_rx("Grbl 1.1h ['$' for help]\r\n");
        mgr.tick();
        mgr.tick();
        mgr.bounds.first = Some([0., 0.]);
        mgr.calibration_jog(50., 0., 10000.).unwrap();
        assert!(t.written_string().contains("F8000"));
        mgr.emergency_stop().unwrap();
        assert_eq!(t.written().last(), Some(&0x85));
        assert!(mgr.machine.port.is_open());
        assert_eq!(mgr.bounds.first, Some([0., 0.]));
        mgr.calibration_jog(0., 1., 10000.).unwrap();
        assert!(t.written_string().contains("F1000"));
        mgr.emergency_stop().unwrap();
        mgr.emergency_stop().unwrap();
        assert!(t.written().ends_with(&[0x85, 0x18]));
        assert!(mgr.bounds.first.is_none() && mgr.machine.port.is_open());
    }

    #[test]
    fn note_template_uses_paper_corner_and_checks_actual_travel() {
        use crate::porting_ext::{NoteFrame, StreamTraceContext};
        let mut profile = super::super::tests::test_profile(MachineType::Grbl);
        profile.axes.revxy = true;
        profile.axes.x_axe_rev = true;
        profile.axes.y_axe_rev = false;
        profile.axes.pos = bh_config::model::Position::LeftUp;
        let mut mgr = SerialManager::new(&profile);
        mgr.connect(super::super::MOCK_PORT_LABEL, 115200).unwrap();
        for _ in 0..8 {
            mgr.tick();
            std::thread::sleep(Duration::from_millis(20))
        }
        mgr.bounds = Bounds {
            limits: Limits {
                prefs: Preferences {
                    margin: 0.,
                    from_tip: false,
                    ..Default::default()
                },
                rail: Some([300., 210.4]),
                paper_origin: Some([10., 5.]),
                paper: None,
            },
            anchor: Some([-50., -30.]),
            ..Default::default()
        };
        mgr.auto_set_zero = true;
        let frame = |w, h, angle| StreamTraceContext {
            note: Some(NoteFrame::new(&profile, (w, h), angle)),
            ..Default::default()
        };
        let a4 = frame(210., 297., 0.);
        let small = frame(100., 150., 0.);
        let job = |x, y| format!("G10 P0 L20 X0Y0Z0\nG21\nG90\nG0 X{x}Y{y}F3000\nG90G0 X0Y0\n");
        let mut ok = job(289., 205.);
        mgr.check_job(&mut ok, a4).unwrap();
        assert!(ok.starts_with("G10 P0 L20 X40.000Y25.000Z0"));
        assert!(mgr
            .check_job(&mut job(291., 205.), a4)
            .unwrap_err()
            .contains("导轨"));
        assert!(mgr
            .check_job(&mut job(151., 80.), small)
            .unwrap_err()
            .contains("纸张"));
        assert!(mgr
            .check_job(&mut job(1., -1.), a4)
            .unwrap_err()
            .contains("纸张"));
        mgr.check_job(&mut job(95., 130.), frame(100., 150., 90.))
            .unwrap();
        let saved = serde_json::to_string(&small).unwrap();
        let restored: StreamTraceContext = serde_json::from_str(&saved).unwrap();
        mgr.queue_add_items_with_ctx(vec![(
            "小信纸".into(),
            None,
            "G21\nG90\nG0 X151Y80F3000".into(),
            1,
            Some(restored),
        )]);
        assert!(mgr.queue_start(false).unwrap_err().contains("纸张"));
        assert!(!mgr.snapshot_is_streaming());
        mgr.auto_set_zero = false;
        assert!(mgr
            .check_job(&mut job(95., 90.), a4)
            .unwrap_err()
            .contains("工作原点"));
    }

    #[test]
    fn margin_is_asymmetric_and_jog_only_clips_outward() {
        let old: Limits = serde_json::from_str(r#"{"rail":[300,210.4],"paper":null}"#).unwrap();
        assert!(old.prefs.enabled && old.prefs.from_tip);
        let r = old.safe_rect().unwrap();
        assert_eq!(r, [[0., 0.], [297., 207.4]]);
        assert_eq!(
            clip_delta(r, [100., 195.4], [0., 50.]).unwrap(),
            ([0., 12.], true)
        );
        assert_eq!(
            clip_delta(r, [300., 210.4], [-5., 0.]).unwrap(),
            ([-5., 0.], false)
        );
        assert!(clip_delta(r, [297., 100.], [1., 0.]).is_err());
        assert!(clip_delta(r, [0., 0.], [-1., 0.]).is_err());
        let reversed = Limits {
            rail: Some([-300., -210.4]),
            ..old
        };
        assert_eq!(reversed.safe_end(), Some([-297., -207.4]));
        assert_eq!(
            clip_delta(reversed.safe_rect().unwrap(), [-296., -100.], [-10., -10.]).unwrap(),
            ([-1., -1.], true)
        );
    }

    #[test]
    fn tip_first_stroke_and_protection_are_independent() {
        use crate::porting_ext::{NoteFrame, StreamTraceContext};
        let mut mgr = SerialManager::new(&super::super::tests::test_profile(MachineType::Grbl));
        mgr.connect(super::super::MOCK_PORT_LABEL, 115200).unwrap();
        for _ in 0..8 {
            mgr.tick();
            std::thread::sleep(Duration::from_millis(20))
        }
        mgr.auto_set_zero = true;
        mgr.bounds = Bounds {
            limits: Limits {
                rail: Some([300., 210.4]),
                ..Default::default()
            },
            ..Default::default()
        };
        let tc = StreamTraceContext {
            note: Some(NoteFrame {
                span: [297., 210.],
                zero: [0., 0.],
            }),
            ..Default::default()
        };
        let body="G21\nG90\nG1G90 Z0F1000\nG0 X25.5Y31.8F8000\nG1G90 Z6F1000\nG1 X35.5Y35F2000\nG1G90 Z0F1000\nG90G0 X0Y0\n";
        assert_eq!(
            mgr.start_stream_with_ctx(body, tc, false).unwrap_err(),
            "CONFIRM_UNPROTECTED"
        );
        assert!(!mgr.snapshot_is_streaming());
        mgr.confirm_start(true).unwrap();
        assert!(mgr.confirm_start(false).is_err());
        assert_eq!(mgr.limit_jog(50., 0.).unwrap(), (50., 0.));
        mgr.bounds.anchor = Some([-150., -20.]);
        mgr.confirm_start(false).unwrap();
        let job = || mgr.build_framed_stream_gcode(body, true).unwrap();
        let raw = job();
        let mut code = raw.clone();
        mgr.check_job(&mut code, tc).unwrap();
        assert!(code.starts_with("G21\nG10 P0 L20 X25.500Y31.800Z0\n"));
        assert!(code.contains("G0 X25.5Y31.8F8000"));
        assert!(code
            .lines()
            .last()
            .unwrap()
            .starts_with("G0 X25.500Y31.800F"));
        mgr.bounds.limits.paper_origin = Some([155., 5.]);
        assert!(mgr
            .check_job(&mut raw.clone(), tc)
            .unwrap_err()
            .contains("纸张"));
        mgr.bounds.limits.prefs.paper_check = false;
        mgr.check_job(&mut raw.clone(), tc).unwrap();
        mgr.bounds.anchor = Some([-288., -20.]);
        assert!(mgr
            .check_job(&mut raw.clone(), tc)
            .unwrap_err()
            .contains("导轨"));
        assert_eq!(mgr.limit_jog(50., 0.).unwrap(), (9., 0.));
        mgr.bounds.limits.prefs.enabled = false;
        assert!(mgr.confirm_start(false).is_err());
        assert_eq!(mgr.limit_jog(50., 0.).unwrap(), (50., 0.));
        mgr.check_job(&mut raw.clone(), tc).unwrap();
        mgr.bounds.invalidate();
        mgr.start_stream_with_ctx(body, tc, true).unwrap();
        assert!(mgr.snapshot_is_streaming());
        mgr.emergency_stop().unwrap();
    }

    #[test]
    fn delayed_position_after_handshake_is_fresh() {
        let mut mgr = SerialManager::new(&super::super::tests::test_profile(MachineType::Grbl));
        let port = bh_serial::MockTransport::new();
        mgr.machine.connect(Box::new(port.clone()), "mock", 115200, now_ms());
        port.push_rx("Grbl 1.1h ['$' for help]\r\n$13=0\r\nok\r\n<Idle|MPos:1,2,0>\r\n");
        let mut count = 0;
        port.set_responder(move |bytes| {
            if bytes == b"?" {
                count += 1;
                if count == 4 { return b"<Idle|MPos:42,33,0>\r\n".to_vec() }
            }
            vec![]
        });
        assert_eq!(mgr.read_idle(false).unwrap().0, [42., 33.]);
        assert!(port.written_string().ends_with("????"));
    }

    #[test]
    fn bounds_mock() {
        let mut mgr = SerialManager::new(&super::super::tests::test_profile(MachineType::Grbl));
        mgr.connect(super::super::MOCK_PORT_LABEL, 115200).unwrap();
        for _ in 0..8 {
            mgr.tick();
            std::thread::sleep(Duration::from_millis(20))
        }
        mgr.bounds = Bounds {
            limits: Limits {
                rail: Some([100., 100.]),
                prefs: Preferences::default(),
                paper_origin: None,
                paper: Some([[5., 5.], [90., 90.]]),
            },
            anchor: Some([0., 0.]),
            ..Default::default()
        };
        mgr.auto_set_zero = true;
        mgr.check_calibration_jog(50., 0.).unwrap();
        mgr.check_calibration_jog(0., 50.).unwrap();
        assert!(mgr.check_calibration_jog(50.1, 0.).is_err());
        assert!(mgr.check_calibration_jog(1., 1.).is_err());
        assert!(mgr
            .check_calibration_jog(-50., 0.)
            .unwrap_err()
            .contains("导轨"));
        mgr.bounds.invalidate();
        assert_eq!(mgr.check_calibration_jog(50., 0.).unwrap(), (50., 0.));
        mgr.bounds.anchor = Some([0., 0.]);
        mgr.limit_jog(50., 30.).unwrap();
        assert!(mgr.limit_jog(-1., 0.).is_err());
        mgr.check_home().unwrap();
        let bad = "G21\nG90\nG0 X92Y10F3000";
        assert!(mgr.start_stream(bad).unwrap_err().contains("纸张"));
        mgr.queue_add_items(vec![("test".into(), None, bad.into(), 1)]);
        assert!(mgr.queue_start(false).is_err());
        assert!(!mgr.queue_running && !mgr.snapshot_is_streaming());
        let profile = super::super::tests::test_profile(MachineType::Grbl);
        let (gs, d) = crate::build_gcode_params(&profile);
        let mut path = crate::GcodePath::new();
        path.move_to(10., 10.);
        path.line_to(15., 20.);
        let code = crate::generate(
            &[path],
            crate::GcodeOpts {
                near_dst: 0.3,
                sort: false,
            },
            &gs,
            &d,
        );
        mgr.machine.controller.app.offset_x = 8.;
        assert!(mgr.start_stream(&code).is_err());
        mgr.machine.controller.app.offset_x = 0.;
        mgr.start_stream(&code).unwrap();
        mgr.emergency_stop().unwrap();
        assert!(!mgr.snapshot_is_streaming());
        assert!(mgr.bounds.ready().is_err());
    }
}
