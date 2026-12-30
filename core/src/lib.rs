//! RunGo v0.16 core logic: Rust port of the non-rendering parts of living-sky-map.html.
use std::f64::consts::PI;

pub const SEA: f64 = 3.285;
pub const SW: usize = 1100;
pub const SH: usize = 1975;
pub const TW: usize = 1434;
pub const TH: usize = 2634;
pub const GW: usize = 2200;
pub const GH: usize = 3950;
pub const GX: f64 = -13200.0;
pub const GZ: f64 = -13600.0;
pub const CELL: f64 = 8.0;
pub const EYE: f64 = 1.65;
const SWIM_IN: f64 = 1.3;
const SWIM_OUT: f64 = 1.15;
const FLOAT: f64 = 0.45;
/// (length, weight, dir x, dir z, phase)
pub const WAVES: [[f64; 5]; 7] = [
    [140.0, 0.3, 0.86, 0.51, 1.3], [61.0, 0.26, 0.62, 0.78, 0.0], [37.0, 0.18, 0.97, -0.24, 2.1],
    [23.0, 0.12, 0.31, 0.95, 4.0], [13.0, 0.07, -0.45, 0.89, 5.2], [7.5, 0.045, 0.99, 0.12, 0.7],
    [4.3, 0.025, 0.2, -0.98, 3.1],
];

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Decode the gunzipped "mesh" block: delta positions, then high-water-mark indices.
pub fn decode_mesh(raw: &[u8], nv: usize, ni: usize) -> (Vec<u16>, Vec<u32>) {
    let n = nv * 3;
    let mut p = vec![0u16; n];
    for c in 0..3 {
        let mut acc = 0u16;
        for i in 0..nv {
            let k = c * nv + i;
            acc = acc.wrapping_add(u16::from_le_bytes([raw[k], raw[n + k]]));
            p[i * 3 + c] = acc;
        }
    }
    let o = n * 2;
    let mut high = 0u32;
    let idx = (0..ni).map(|i| {
        let code = u32::from_le_bytes([raw[o + i], raw[o + ni + i], raw[o + 2 * ni + i], raw[o + 3 * ni + i]]);
        let v = high.wrapping_sub(code);
        if code == 0 { high += 1; }
        v
    }).collect();
    (p, idx)
}

/// `tiles` = (first index, index count, is_water) from META.tiles.
pub fn build_heights(p: &[u16], idx: &[u32], tiles: &[(usize, usize, bool)], mn: [f64; 3], mx: [f64; 3]) -> Vec<f32> {
    let ext = [mx[0] - mn[0], mx[1] - mn[1], mx[2] - mn[2]];
    let mut h = vec![-1000.0f32; TW * TH];
    for &(first, count, water) in tiles {
        if water { continue; }
        for &ix in &idx[first..first + count] {
            let v = ix as usize * 3;
            let at = |c: usize| mn[c] + p[v + c] as f64 / 65535.0 * ext[c];
            let i = ((4200.0 - at(0)) / 12.0 + 0.5).floor();
            let k = ((at(2) + 13600.0) / 12.0 + 0.5).floor();
            if i >= 0.0 && k >= 0.0 && i < TW as f64 && k < TH as f64 {
                h[k as usize * TW + i as usize] = at(1) as f32;
            }
        }
    }
    h
}

/// Distance-to-land texture; `ground` is the 2200x3950 grid.
pub fn build_shore(ground: &[u16]) -> Vec<u8> {
    let mut d = vec![1500.0f32; SW * SH];
    for k in 0..GH {
        for i in 0..GW {
            if ground[k * GW + i] != 0 { d[(k >> 1).min(SH - 1) * SW + (i >> 1)] = 0.0; }
        }
    }
    fn relax(d: &mut [f32], k: usize, i: usize, dk: isize, di: isize, c: f64) {
        let (y, x) = (k as isize + dk, i as isize + di);
        if y < 0 || y >= SH as isize || x < 0 || x >= SW as isize { return; }
        let v = d[y as usize * SW + x as usize] as f64 + c;
        if v < d[k * SW + i] as f64 { d[k * SW + i] = v as f32; }
    }
    for k in 0..SH {
        for i in 0..SW {
            for (dk, di, c) in [(0, -1, 16.0), (-1, 0, 16.0), (-1, -1, 22.6), (-1, 1, 22.6)] { relax(&mut d, k, i, dk, di, c); }
        }
    }
    for k in (0..SH).rev() {
        for i in (0..SW).rev() {
            for (dk, di, c) in [(0, 1, 16.0), (1, 0, 16.0), (1, 1, 22.6), (1, -1, 22.6)] { relax(&mut d, k, i, dk, di, c); }
        }
    }
    d.iter().map(|&v| ((v as f64 / 1500.0).sqrt() * 255.0).round() as u8).collect()
}

pub struct World { pub heights: Vec<f32>, pub shore: Vec<u8>, pub wave_t: f64, pub rough: f64 }

impl World {
    pub fn mesh_y(&self, x: f64, z: f64) -> f64 {
        let (u, v) = ((4200.0 - x) / 12.0, (z + 13600.0) / 12.0);
        let (i, k) = (u.floor(), v.floor());
        if i < 0.0 || k < 0.0 || i >= (TW - 1) as f64 || k >= (TH - 1) as f64 { return -1000.0; }
        let (f, g) = (u - i, v - k);
        let n = k as usize * TW + i as usize;
        let up = g >= f;
        let h = |m: usize| self.heights[m] as f64;
        let (a, d, c) = (h(n), h(n + TW + 1), h(if up { n + TW } else { n + 1 }));
        if a.min(c).min(d) < -900.0 { return -1000.0; }
        if up { a + (c - a) * g + (d - c) * f } else { a + (c - a) * f + (d - c) * g }
    }
    pub fn shore_dist(&self, x: f64, z: f64) -> f64 {
        let (u, v) = ((x - GX) / 16.0 - 0.5, (z - GZ) / 16.0 - 0.5);
        if u < -0.5 || v < -0.5 || u > SW as f64 - 0.5 || v > SH as f64 - 0.5 { return 1500.0; }
        let (i, k) = (u.floor(), v.floor());
        let (a, b) = (u - i, v - k);
        let at = |p: isize, q: isize| {
            self.shore[q.clamp(0, SH as isize - 1) as usize * SW + p.clamp(0, SW as isize - 1) as usize] as f64 / 255.0
        };
        let (i, k) = (i as isize, k as isize);
        let s = (at(i, k) * (1.0 - a) + at(i + 1, k) * a) * (1.0 - b) + (at(i, k + 1) * (1.0 - a) + at(i + 1, k + 1) * a) * b;
        s * s * 1500.0
    }
    pub fn wave_amp(&self, x: f64, z: f64) -> f64 {
        let d = self.shore_dist(x, z);
        (0.07 + 0.55 * smooth(15.0, 250.0, d) + 1.25 * smooth(150.0, 1200.0, d)) * self.rough
    }
    pub fn water_y(&self, x: f64, z: f64, n: usize) -> f64 {
        let d = self.shore_dist(x, z);
        let calm = smooth(0.0, 60.0, d);
        let mut h = 0.0;
        for (i, &[len, w, dx, dz, ph]) in WAVES.iter().take(n).enumerate() {
            let k = 6.2831853 / len;
            let s = 0.5 + 0.5 * ((x * dx + z * dz) * k - (9.81 * k).sqrt() * self.wave_t + ph).sin();
            h += (if i < 3 { 1.0 } else { calm }) * w * (2.0 * s.powf(1.6) - 0.76);
        }
        SEA + self.wave_amp(x, z) * h * 1.5
            + 0.06 * self.rough * (self.wave_t * 0.8 + x * 0.013 + z * 0.017).sin() * (1.0 - smooth(0.0, 80.0, d))
    }
    pub fn floor_y(&self, x: f64, z: f64) -> f64 {
        let h = self.mesh_y(x, z);
        if h > -900.0 { h } else { SEA - (0.04 + (self.shore_dist(x, z) * 0.04).min(38.0)) }
    }
    fn ride_y(&self, x: f64, z: f64) -> f64 {
        self.water_y(x, z, 3) + 0.25 * (self.wave_amp(x, z) - 0.1).max(0.0)
    }
}

/// move_x/move_y = joystick (include WASD here), up = -1..1 from Up/Down, Q/E, Space.
#[derive(Default, Clone, Copy)]
pub struct Input { pub move_x: f64, pub move_y: f64, pub up: f64, pub jump: bool, pub running: bool }

#[derive(Clone)]
pub struct Player {
    pub px: f64, pub pz: f64, pub h: f64, pub alt: f64, pub yaw: f64, pub pitch: f64,
    pub flying: bool, pub swimming: bool, pub dive: f64, pub fly_mul: f64,
    jy: f64, vy: f64, feet: Option<f64>, ease: f64, bob: f64,
}

impl Player {
    pub fn new(px: f64, pz: f64, h: f64) -> Self {
        Player { px, pz, h, alt: h, yaw: 0.0, pitch: 0.0, flying: false, swimming: false, dive: 0.0, fly_mul: 1.0,
            jy: 0.0, vy: 0.0, feet: None, ease: 0.0, bob: SEA }
    }
    pub fn jump(&mut self) { if self.jy == 0.0 { self.vy = 4.6; } }
    fn bend(&mut self) { self.alt = self.h - (self.px * self.px + self.pz * self.pz) / 12720000.0; }
    fn step_xz(&mut self, dx: f64, dz: f64) {
        self.px = (self.px + dx).clamp(GX, GX + GW as f64 * CELL - 1.0);
        self.pz = (self.pz + dz).clamp(GZ, GZ + GH as f64 * CELL - 1.0);
    }
    fn enter_water(&mut self, w: &World, eye_y: f64) {
        self.swimming = true;
        self.bob = w.ride_y(self.px, self.pz);
        self.dive = (self.bob + FLOAT - eye_y).max(0.0);
        self.ease = (eye_y - self.bob - FLOAT).max(0.0);
        self.vy = 0.0; self.jy = 0.0; self.feet = None;
    }
    pub fn set_fly(&mut self, w: &World, on: bool) {
        self.flying = on; self.vy = 0.0; self.ease = 0.0;
        if on { self.swimming = false; return; }
        let g = w.floor_y(self.px, self.pz);
        if SEA - g > SWIM_IN && self.h < w.water_y(self.px, self.pz, 7) + 1.2 {
            self.enter_water(w, self.h);
        } else {
            self.swimming = false; self.feet = Some(g); self.jy = (self.h - EYE - g).max(0.0);
        }
    }
    pub fn walk(&mut self, w: &World, inp: Input, dt: f64) {
        let (mut f, mut r) = (inp.move_y, inp.move_x);
        let l = f.hypot(r);
        if l > 1.0 { f /= l; r /= l; }
        let step = if inp.running { 11.0 } else { 4.5 } * dt;
        let (s, c) = self.yaw.sin_cos();
        let (mut dx, mut dz) = ((s * f + c * r) * step, (c * f - s * r) * step);
        let u = inp.up;
        if self.flying {
            let fast = if inp.running { 8.0 } else { 2.2 } * 3.0 * self.fly_mul;
            self.step_xz(dx * fast, dz * fast);
            let g = w.floor_y(self.px, self.pz);
            let wet = SEA - g > SWIM_IN;
            let floor = (g + EYE).max(if g < SEA { w.water_y(self.px, self.pz, 7) + 0.5 } else { -1e9 });
            self.h = floor.max((self.h + u * (self.h * 0.8).max(25.0) * self.fly_mul * dt).min(3000.0));
            if wet && u < 0.0 && self.h <= floor + 0.05 {
                self.flying = false; // the held Down button keeps diving
                self.enter_water(w, self.h - 0.4);
            }
            self.bend();
            return;
        }
        if self.swimming {
            let k = if inp.running { 0.85 } else { 0.55 };
            let under = self.dive > 0.6;
            dx *= k; dz *= k;
            if under {
                let c = self.pitch.cos();
                dx *= c; dz *= c;
                self.dive -= self.pitch.sin() * f * step * k;
            }
            self.step_xz(dx, dz);
            self.bob += (w.ride_y(self.px, self.pz) - self.bob) * (dt * 3.0).min(1.0);
            self.dive += -u * 4.5 * dt;
            if u == 0.0 && f == 0.0 { self.dive -= 0.35 * dt; }
            let surf = SEA + (self.bob - SEA) * (-self.dive.max(0.0) / 5.0).exp();
            let g = w.floor_y(self.px, self.pz);
            self.dive = self.dive.min(surf + FLOAT - g - 0.45).max(0.0);
            self.ease *= (-6.0 * dt).exp();
            self.h = (surf + FLOAT - self.dive + self.ease).max(g + 0.4);
            if SEA - g < SWIM_OUT {
                self.swimming = false; self.feet = Some(g); self.jy = 0.0; self.vy = 0.0;
                self.ease = self.h - g - EYE;
            }
            self.bend();
            return;
        }
        self.step_xz(dx, dz);
        if inp.jump { self.jump(); }
        let g = w.floor_y(self.px, self.pz);
        if self.jy > 0.0 || self.vy > 0.0 {
            if let Some(feet) = self.feet { self.jy = (self.jy + feet - g).max(0.0); }
            self.vy = (self.vy - 12.0 * dt).max(-60.0);
            self.jy += self.vy * dt;
            if self.jy <= 0.0 { self.jy = 0.0; self.vy = 0.0; }
        }
        self.feet = Some(g);
        self.ease *= (-6.0 * dt).exp();
        self.h = g + EYE + self.jy + self.ease;
        if SEA - g > SWIM_IN && self.h <= w.ride_y(self.px, self.pz) + FLOAT + 0.02 { self.enter_water(w, self.h); }
        self.bend();
    }
}

/// Returns ((sun elevation, azimuth), (moon elevation, azimuth), moon phase), degrees.
pub fn ephemeris(unix_ms: f64, lat: f64, lon: f64) -> ((f64, f64), (f64, f64), f64) {
    let rad = PI / 180.0;
    let d = unix_ms / 864e5 - 10957.5;
    let (e, phi) = (23.4397 * rad, lat * rad);
    let place = |l: f64, b: f64| {
        let ra = (l.sin() * e.cos() - b.tan() * e.sin()).atan2(l.cos());
        let dec = (b.sin() * e.cos() + b.cos() * e.sin() * l.sin()).asin();
        let h = (280.16 + 360.9856235 * d + lon) * rad - ra;
        let el = (phi.sin() * dec.sin() + phi.cos() * dec.cos() * h.cos()).asin();
        let az = h.sin().atan2(h.cos() * phi.sin() - dec.tan() * phi.cos()) + PI;
        (el / rad, (az / rad + 540.0) % 360.0 - 180.0)
    };
    let m = (357.5291 + 0.98560028 * d) * rad;
    let ls = m + (1.9148 * m.sin() + 0.02 * (2.0 * m).sin() + 102.9372 + 180.0) * rad;
    let lm = (218.316 + 13.176396 * d) * rad;
    let mm = (134.963 + 13.064993 * d) * rad;
    let f = (93.272 + 13.22935 * d) * rad;
    let moon_l = lm + 6.289 * rad * mm.sin();
    let phase = (((moon_l - ls) / (2.0 * PI)) % 1.0 + 1.0) % 1.0;
    (place(ls, 0.0), place(moon_l, 5.128 * rad * f.sin()), phase)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn flat(y: f32) -> World {
        World { heights: vec![y; TW * TH], shore: vec![0; SW * SH], wave_t: 40.0, rough: 1.0 }
    }
    #[test]
    fn walks_on_land() {
        let w = flat(10.0);
        let mut p = Player::new(0.0, 0.0, 0.0);
        p.walk(&w, Input { move_y: 1.0, ..Default::default() }, 0.1);
        assert!((p.pz - 0.45).abs() < 1e-9 && (p.h - 11.65).abs() < 1e-6);
    }
    #[test]
    fn swims_in_deep_water() {
        let w = flat(-20.0);
        let mut p = Player::new(0.0, 0.0, 0.0);
        p.walk(&w, Input::default(), 0.016);
        assert!(p.swimming);
    }
    #[test]
    fn mesh_decode() {
        let raw = [5, 6, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(decode_mesh(&raw, 1, 2), (vec![5, 6, 7], vec![0, 1]));
    }
}

/// Values per tile: META.tiles[i][0..13].
pub const TILE: usize = 13;

pub fn heights_from_tiles(p: &[u16], idx: &[u32], tiles: &[f64], mn: [f64; 3], mx: [f64; 3]) -> Vec<f32> {
    let t: Vec<_> = tiles.chunks(TILE).map(|t| (t[0] as usize, t[12] as usize, t[2] != 0.0)).collect();
    build_heights(p, idx, &t, mn, mx)
}

/// (first index, count, is_water) of one tile, using the far LOD past 1700 m.
pub fn tile_draw(t: &[f64], p: &Player) -> (u32, u32, bool) {
    let dx = (t[3] - p.px).max(p.px - t[6]).max(0.0);
    let dz = (t[5] - p.pz).max(p.pz - t[8]).max(0.0);
    let far = t[11] > 0.0 && dx.hypot(dz).hypot((p.h - t[7]).max(0.0)) > 1700.0;
    let (first, count) = if far { (t[10], t[11]) } else { (t[0], t[1]) };
    (first as u32, count as u32, t[2] != 0.0)
}

/// Frustum test for a tile's box; skips what the camera cannot see (no visual change).
pub fn visible(t: &[f64], m: &[f32; 16], mirror: bool) -> bool {
    let mut outside = [0u8; 6];
    for k in 0..8 {
        let at = |lo: usize, bit: usize| t[if k & bit == 0 { lo } else { lo + 3 }];
        let (x, mut y, z) = (at(3, 1), at(4, 2), at(5, 4));
        if mirror { y = 2.0 * SEA - y; }
        y -= (x * x + z * z) / 12720000.0;
        let c: [f64; 4] = std::array::from_fn(|r| m[r] as f64 * x + m[4 + r] as f64 * y + m[8 + r] as f64 * z + m[12 + r] as f64);
        for (i, out) in [c[0] < -c[3], c[0] > c[3], c[1] < -c[3], c[1] > c[3], c[2] < 0.0, c[2] > c[3]].into_iter().enumerate() {
            outside[i] += out as u8;
        }
    }
    !outside.contains(&8)
}

/// Column-major view-projection (depth 0..1), same basis as `Player::walk`.
pub fn view_proj(p: &Player, aspect: f64) -> [f32; 16] {
    let (sy, cy) = p.yaw.sin_cos();
    let (sp, cp) = p.pitch.sin_cos();
    let f = [sy * cp, sp, cy * cp];
    let r = [cy, 0.0, -sy];
    let u = [-sy * sp, cp, -cy * sp];
    let eye = [p.px, p.alt, p.pz];
    let dot = |a: [f64; 3]| a[0] * eye[0] + a[1] * eye[1] + a[2] * eye[2];
    let (s, near, far) = (1.5, 0.5, 60000.0);
    let a = far / (far - near);
    let mut m = [0.0f32; 16];
    for c in 0..3 {
        m[c * 4] = (r[c] * s / aspect) as f32;
        m[c * 4 + 1] = (u[c] * s) as f32;
        m[c * 4 + 2] = (f[c] * a) as f32;
        m[c * 4 + 3] = f[c] as f32;
    }
    m[12] = (-dot(r) * s / aspect) as f32;
    m[13] = (-dot(u) * s) as f32;
    m[14] = (-dot(f) * a - near * a) as f32;
    m[15] = -dot(f) as f32;
    m
}

pub fn spawn() -> Player {
    let mut p = Player::new(3076.0, -12012.0, 12.0);
    p.yaw = 6.021;
    p.pitch = 0.04;
    p
}

#[cfg(target_arch = "wasm32")]
mod web;

pub mod sim;
pub mod ui;
pub mod audio;
