//! On-screen controls, FPS meter and settings panel: layout and hit testing only.
//! Everything is a list of quads, so the renderer needs a single tiny pipeline.

pub const ROWS: [(&str, &[&str]); N] = [
    ("TIME", &["DAY", "SUNRISE", "NOON", "GOLDEN", "SUNSET", "NIGHT"]),
    ("WEATHER", &["CLEAR", "FAIR", "CLOUDY", "OVERCAST", "RAIN", "STORM", "FOG", "RAINBOW", "LIVE"]),
    ("QUALITY", &["FAST", "BALANCED", "SHARP"]),
    ("REFLECTION", &["ON", "OFF"]),
    ("FLY SPEED", &["X1", "X2", "X3", "X4"]),
    ("LOOK", &["SLOW", "NORMAL", "FAST"]),
    ("FPS METER", &["ON", "OFF"]),
    ("SOUND", &["ON", "OFF"]),
    ("GO TO", &["SHORE", "SEA", "START"]),
];
pub const TIME: usize = 0;
pub const WEATHER: usize = 1;
pub const QUALITY: usize = 2;
pub const REFLECTION: usize = 3;
pub const FLY_SPEED: usize = 4;
pub const LOOK: usize = 5;
pub const FPS: usize = 6;
pub const SOUND: usize = 7;
pub const GO: usize = 8;
/// Number of settings rows.
pub const N: usize = 9;
/// Index of the LIVE weather option (the ones before it are `sim::PRESETS`).
pub const LIVE: usize = 8;
/// Selected option per row at start (GO is an action and keeps no selection).
pub const DEFAULTS: [usize; N] = [0, 1, 1, 0, 0, 1, 0, 0, 0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action { Jump, Down, Run, Fly, Menu, Set(usize, usize), Panel }

#[derive(Clone, Copy)]
pub struct Quad { pub rect: [f32; 4], pub color: [f32; 4], pub round: f32 }

pub struct View { pub open: bool, pub sel: [usize; N], /// short status line (live weather)
    pub note: String, pub fps: f32, pub running: bool, pub flying: bool, pub swimming: bool,
    /// joystick touch: (start, current)
    pub stick: Option<([f32; 2], [f32; 2])> }

#[derive(Default)]
pub struct Frame { pub quads: Vec<Quad>, pub zones: Vec<([f32; 4], Action)> }

impl Frame {
    /// Topmost zone under the point.
    pub fn hit(&self, x: f32, y: f32) -> Option<Action> {
        self.zones.iter().rev().find(|(r, _)| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]).map(|z| z.1)
    }
    fn quad(&mut self, rect: [f32; 4], color: [f32; 4], round: f32) { self.quads.push(Quad { rect, color, round }); }
    /// Text centred on (cx, cy); `s` = size of one font pixel.
    fn text(&mut self, t: &str, cx: f32, cy: f32, s: f32, color: [f32; 4]) {
        let mut x = cx - (t.len() as f32 * 6.0 - 1.0) * s / 2.0;
        for ch in t.chars() {
            for (row, bits) in glyph(ch).iter().enumerate() {
                // one quad per horizontal run of lit pixels
                let mut col = 0;
                while col < 5 {
                    let start = col;
                    while col < 5 && bits & (16 >> col) != 0 { col += 1; }
                    if col > start {
                        self.quad([x + start as f32 * s, cy - 3.5 * s + row as f32 * s, (col - start) as f32 * s, s], color, 0.0);
                    } else {
                        col += 1;
                    }
                }
            }
            x += 6.0 * s;
        }
    }
    fn button(&mut self, rect: [f32; 4], label: &str, on: bool, s: f32, action: Action) {
        let (bg, fg) = if on { ([0.85, 0.85, 0.85, 0.9], [0.01, 0.01, 0.01, 1.0]) } else { ([0.005, 0.008, 0.015, 0.55], [1.0; 4]) };
        self.quad(rect, bg, 0.3);
        self.text(label, rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0, s, fg);
        self.zones.push((rect, action));
    }
}

pub fn layout(w: f32, h: f32, v: &View) -> Frame {
    let mut f = Frame::default();
    let u = h / 100.0;
    let (margin, s) = (6.0 * u, 0.55 * u);
    if v.sel[FPS] == 0 {
        let r = [margin, 3.0 * u, 26.0 * u, 9.0 * u];
        f.quad(r, [0.005, 0.008, 0.015, 0.6], 0.3);
        f.text(&format!("{:.0} FPS", v.fps), r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, 0.65 * u, [1.0; 4]);
    }
    if !v.note.is_empty() {
        f.text(&v.note, w / 2.0, 7.0 * u, 0.5 * u, [1.0, 1.0, 1.0, 0.9]);
    }
    f.button([w - margin - 30.0 * u, 3.0 * u, 30.0 * u, 10.0 * u], if v.open { "CLOSE" } else { "SETTINGS" }, v.open, s, Action::Menu);
    if v.open {
        let (row_h, gap, label_w, opt_w) = (8.2 * u, 1.0 * u, 36.0 * u, 18.5 * u);
        let pw = (label_w + 9.0 * (opt_w + gap) + 4.0 * u).min(w - 2.0 * u);
        let opt_w = (pw - label_w - 4.0 * u) / 9.0 - gap;
        let ph = ROWS.len() as f32 * (row_h + gap) + 3.0 * u;
        let (px, py) = ((w - pw) / 2.0, 14.0 * u);
        f.quad([px, py, pw, ph], [0.005, 0.008, 0.015, 0.82], 0.08);
        f.zones.push(([px, py, pw, ph], Action::Panel));
        for (i, &(name, options)) in ROWS.iter().enumerate() {
            let y = py + 2.0 * u + i as f32 * (row_h + gap);
            f.text(name, px + label_w / 2.0, y + row_h / 2.0, s, [0.7, 0.75, 0.85, 1.0]);
            for (k, option) in options.iter().enumerate() {
                let r = [px + label_w + k as f32 * (opt_w + gap), y, opt_w, row_h];
                // shrink the letters on narrow screens so the longest word still fits
                f.button(r, option, i != GO && v.sel[i] == k, (0.36 * u).min(opt_w / 50.0), Action::Set(i, k));
            }
        }
        return f;
    }
    // joystick: rests bottom-left, jumps under the thumb while touched
    let radius = 17.0 * u;
    let (base, mut knob) = match v.stick {
        Some((a, b)) => (a, [b[0] - a[0], b[1] - a[1]]),
        None => ([margin + radius, h - margin - radius], [0.0, 0.0]),
    };
    let len = knob[0].hypot(knob[1]);
    let reach = 12.0 * u;
    if len > reach { knob = [knob[0] * reach / len, knob[1] * reach / len]; }
    f.quad([base[0] - radius, base[1] - radius, 2.0 * radius, 2.0 * radius], [0.005, 0.008, 0.015, 0.4], 1.0);
    let k = 7.0 * u;
    f.quad([base[0] + knob[0] - k, base[1] + knob[1] - k, 2.0 * k, 2.0 * k], [0.8, 0.8, 0.8, 0.65], 1.0);
    let b = 15.0 * u;
    let free = v.flying || v.swimming;
    let right = w - margin - b;
    let bottom = h - margin - b;
    f.button([right, bottom, b, b], if free { "UP" } else { "JUMP" }, false, s, Action::Jump);
    if free {
        f.button([right - b - 3.0 * u, bottom, b, b], if v.swimming { "DIVE" } else { "DOWN" }, false, s, Action::Down);
    }
    f.button([right, bottom - b - 3.0 * u, b, b], "RUN", v.running, s, Action::Run);
    f.button([right, bottom - 2.0 * (b + 3.0 * u), b, b], "FLY", v.flying, s, Action::Fly);
    f
}

/// 5x7 font, one byte per row.
fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17], 'B' => [30, 17, 17, 30, 17, 17, 30], 'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30], 'E' => [31, 16, 16, 30, 16, 16, 31], 'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15], 'H' => [17, 17, 17, 31, 17, 17, 17], 'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12], 'K' => [17, 18, 20, 24, 20, 18, 17], 'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17], 'N' => [17, 25, 21, 19, 17, 17, 17], 'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16], 'Q' => [14, 17, 17, 17, 21, 18, 13], 'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30], 'T' => [31, 4, 4, 4, 4, 4, 4], 'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4], 'W' => [17, 17, 17, 21, 21, 21, 10], 'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4], 'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14], '1' => [4, 12, 4, 4, 4, 4, 14], '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [31, 2, 4, 2, 1, 17, 14], '4' => [2, 6, 10, 18, 31, 2, 2], '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14], '7' => [31, 1, 2, 4, 8, 8, 8], '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn view(open: bool) -> View {
        View { open, sel: DEFAULTS, note: "MANILA 31C CLOUDY".into(), fps: 60.0, running: false, flying: true, swimming: false, stick: None }
    }
    #[test]
    fn every_control_can_be_hit_on_screen() {
        for (w, h) in [(2400.0, 1080.0), (1600.0, 720.0), (1280.0, 960.0)] {
            for open in [false, true] {
                let f = layout(w, h, &view(open));
                for &(r, a) in f.zones.iter().filter(|z| z.1 != Action::Panel) {
                    assert!(r[0] >= 0.0 && r[1] >= 0.0 && r[0] + r[2] <= w && r[1] + r[3] <= h, "{a:?} {r:?}");
                    assert_eq!(f.hit(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0), Some(a));
                }
                assert!(f.quads.len() < 4096);
            }
        }
    }
}
