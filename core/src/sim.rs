//! Scene state ported from living-sky-map.html: weather, time presets, per-frame light,
//! vertex normals, foam lace texture and "go to sea".
use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather { pub cover: f64, pub fog: f64, pub rain: f64, pub haze: f64, pub high: f64, pub wind: f64, pub storm: f64, pub wet: f64 }

const fn wx(cover: f64, fog: f64, rain: f64, haze: f64, high: f64, wind: f64, storm: f64, wet: f64) -> Weather {
    Weather { cover, fog, rain, haze, high, wind, storm, wet }
}

pub const PRESETS: [(&str, Weather); 8] = [
    ("Clear", wx(0.08, 0.0, 0.0, 0.3, 0.25, 1.0, 0.0, 0.0)),
    ("Fair", wx(0.45, 0.0, 0.0, 0.5, 0.55, 1.5, 0.0, 0.0)),
    ("Cloudy", wx(0.68, 0.0, 0.0, 0.6, 0.4, 2.0, 0.0, 0.0)),
    ("Overcast", wx(0.96, 0.05, 0.0, 1.0, 0.0, 2.0, 0.0, 0.0)),
    ("Rain", wx(0.93, 0.12, 0.55, 1.4, 0.0, 2.5, 0.0, 0.0)),
    ("Storm", wx(1.0, 0.1, 1.0, 1.5, 0.0, 5.0, 1.0, 0.0)),
    ("Fog", wx(0.3, 0.8, 0.0, 1.5, 0.2, 0.6, 0.0, 0.0)),
    ("Rainbow", wx(0.42, 0.0, 0.12, 0.8, 0.3, 1.5, 0.0, 1.0)),
];

/// (name, sun elevation, sun azimuth) in degrees; "Real time" uses `ephemeris`.
pub const TIMES: [(&str, f64, f64); 5] =
    [("Sunrise", 3.0, 95.0), ("Noon", 68.0, 140.0), ("Golden", 9.0, 268.0), ("Sunset", 1.2, 262.0), ("Night", -20.0, 100.0)];

impl Weather {
    /// Ease toward the target (k = min(1, dt * 1.6) in the original).
    pub fn ease(&mut self, to: &Weather, k: f64) {
        for (a, b) in [(&mut self.cover, to.cover), (&mut self.fog, to.fog), (&mut self.rain, to.rain), (&mut self.haze, to.haze),
            (&mut self.high, to.high), (&mut self.wind, to.wind), (&mut self.storm, to.storm), (&mut self.wet, to.wet)] {
            *a += (b - *a) * k;
        }
    }
    /// Wave roughness.
    pub fn rough(&self) -> f64 { 1.0 + self.rain * 0.5 + (self.wind - 1.5).max(0.0) * 0.1 }
    pub fn overcast(&self) -> f64 { ((self.cover - 0.68) / 0.3).clamp(0.0, 1.0) }
}

/// Fields of the Open-Meteo "current" block.
pub struct Observation { pub code: u32, pub precipitation: f64, pub cloud: f64, pub cloud_low: f64, pub cloud_high: f64,
    pub wind_speed: f64, pub humidity: f64, pub visibility: Option<f64> }

impl Observation {
    pub fn weather(&self) -> Weather {
        let c = self.code;
        let (fog, storm) = (c == 45 || c == 48, c >= 95);
        let wet = self.precipitation > 0.0 || (51..=67).contains(&c) || (80..=82).contains(&c) || storm;
        let vis = self.visibility.unwrap_or(20000.0);
        wx(((self.cloud_low * 0.75 + self.cloud * 0.35) / 100.0).clamp(0.05, 1.0),
            if fog { 0.75 } else { ((6000.0 - vis) / 8000.0).clamp(0.0, 0.5) },
            if wet { (self.precipitation / 4.0).clamp(0.18, 1.0) } else { 0.0 },
            0.2 + ((self.humidity - 50.0) / 50.0).max(0.0) + ((20000.0 - vis) / 30000.0).max(0.0),
            0.15 + 0.6 * self.cloud_high / 100.0,
            (self.wind_speed / 8.0).min(8.0),
            storm as u8 as f64, 0.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Light { pub dir: [f64; 3], pub sun_e: f64, pub night: f64, pub moonlit: bool, pub tint: [f64; 3], pub exposure: f64 }

/// Which body lights the scene, how strongly, and the camera exposure. Angles in degrees.
pub fn light(sun: (f64, f64), moon: (f64, f64), phase: f64) -> Light {
    let rad = PI / 180.0;
    let (sel, saz) = sun;
    let moonlit = sel < -6.0;
    let moon_up = moon.0 > 2.0;
    let el = rad * if moonlit { if moon_up { moon.0.max(12.0) } else { 40.0 } } else { sel };
    let az = rad * if moonlit && moon_up { moon.1 } else { saz };
    let day = (sel / 30.0).clamp(0.0, 1.0);
    Light {
        dir: [az.sin() * el.cos(), el.sin(), az.cos() * el.cos()],
        sun_e: if !moonlit { 20.0 } else if moon_up { 0.05 + 0.2 * (1.0 - (phase * 2.0 - 1.0).abs()) } else { 0.03 },
        night: ((-sel - 3.0) / 5.0).clamp(0.0, 1.0),
        moonlit,
        tint: if moonlit { [0.55, 0.72, 1.0] } else { [1.0; 3] },
        exposure: if moonlit { 3.2 } else if sel > 0.0 { 1.45 - 0.75 * day.sqrt() } else { 1.45 + (-sel / 6.0).min(1.0) * 4.5 },
    }
}

/// Smooth vertex normals (snorm8 xyzw) over the full-detail land; equal x,z share one sum.
/// `tiles` is META.tiles flattened, `TILE` values each.
pub fn vertex_normals(p: &[u16], idx: &[u32], tiles: &[f64], mn: [f64; 3], mx: [f64; 3]) -> Vec<i8> {
    let nv = p.len() / 3;
    let s: [f64; 3] = std::array::from_fn(|c| (mx[c] - mn[c]) / 65535.0);
    let mut seen = HashMap::new();
    let id: Vec<usize> = (0..nv).map(|i| *seen.entry((p[i * 3], p[i * 3 + 2])).or_insert(i)).collect();
    let mut sum = vec![0.0f32; nv * 3];
    for t in tiles.chunks(TILE) {
        if t[2] != 0.0 { continue; }
        let (first, full) = (t[0] as usize, t[12] as usize);
        for tri in idx[first..first + full].chunks_exact(3) {
            let v: [[f64; 3]; 3] = std::array::from_fn(|e| std::array::from_fn(|c| p[tri[e] as usize * 3 + c] as f64 * s[c]));
            let u: [f64; 3] = std::array::from_fn(|c| v[1][c] - v[0][c]);
            let w: [f64; 3] = std::array::from_fn(|c| v[2][c] - v[0][c]);
            let mut n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            if n[1] < 0.0 { n = n.map(|x| -x); }
            for &e in tri {
                let j = id[e as usize] * 3;
                for c in 0..3 { sum[j + c] = (sum[j + c] as f64 + n[c]) as f32; }
            }
        }
    }
    let mut out = vec![0i8; nv * 4];
    for i in 0..nv {
        let n: [f64; 3] = std::array::from_fn(|c| sum[id[i] * 3 + c] as f64);
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let l = if l == 0.0 { 1.0 } else { l };
        for c in 0..3 { out[i * 4 + c] = (n[c] / l * 127.0 + 0.5).floor() as i8; }
    }
    out
}

pub const LACE: usize = 512;

/// 512x512 RGBA foam texture: R,G = normally distributed lace, B = grain.
pub fn bake_lace() -> Vec<u8> {
    let mut seed = 11u64;
    let mut rnd = move || { seed = seed * 16807 % 2147483647; seed as f64 / 2147483647.0 };
    let mut grid = |n: usize| (n, (0..n * n).map(|_| [rnd(), rnd()]).collect::<Vec<_>>());
    let (big, mid, small, grain) = (grid(9), grid(23), grid(57), grid(64));
    // (nearest distance, second minus nearest)
    let cell = |g: &(usize, Vec<[f64; 2]>), x: f64, y: f64| {
        let n = g.0 as isize;
        let (gx, gy) = (x * n as f64, y * n as f64);
        let (ix, iy) = (gx.floor() as isize, gy.floor() as isize);
        let (mut a, mut b) = (9.0f64, 9.0f64);
        for j in -1..=1 {
            for i in -1..=1 {
                let q = g.1[((iy + j + n) % n * n + (ix + i + n) % n) as usize];
                let d = ((ix + i) as f64 + q[0] - gx).hypot((iy + j) as f64 + q[1] - gy);
                if d < a { b = a; a = d; } else if d < b { b = d; }
            }
        }
        (a, b - a)
    };
    let mut v = vec![0.0f32; LACE * LACE];
    let mut px = vec![0u8; LACE * LACE * 4];
    let tau = 6.2832;
    for y in 0..LACE {
        for x in 0..LACE {
            let (u, w) = (x as f64 / LACE as f64, y as f64 / LACE as f64);
            let wx = 0.018 * (w * tau * 5.0 + (u * tau * 3.0).sin() * 2.0).sin();
            let wy = 0.018 * (u * tau * 4.0 + (w * tau * 2.0).sin() * 2.0).sin();
            let a = cell(&big, (u + wx + 1.0) % 1.0, (w + wy + 1.0) % 1.0).1;
            let b = cell(&mid, (u + wy + 1.0) % 1.0, (w + wx + 1.0) % 1.0).1;
            let c = cell(&small, u, w).1;
            let k = y * LACE + x;
            v[k] = ((a * 1.2).min(0.9) * 0.55 + b.min(0.8) * 0.33 + c.min(0.7) * 0.22) as f32;
            px[k * 4 + 2] = (255.0 * (1.05 - cell(&grain, u, w).0 * 1.15).clamp(0.0, 1.0)) as u8;
            px[k * 4 + 3] = 255;
        }
    }
    let mut order: Vec<usize> = (0..v.len()).collect();
    order.sort_by(|&i, &j| v[i].total_cmp(&v[j]));
    for (r, &i) in order.iter().enumerate() {
        let p = (r as f64 + 0.5) / order.len() as f64;
        let t = (-2.0 * p.min(1.0 - p).ln()).sqrt();
        let z = if p < 0.5 { -1.0 } else { 1.0 } * (t - (2.30753 + 0.27061 * t) / (1.0 + 0.99229 * t + 0.04481 * t * t));
        let g = ((z / 2.2 * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
        px[i * 4] = g;
        px[i * 4 + 1] = g;
    }
    px
}

/// Teleport to the nearest sea about `want` metres from land, facing the land.
/// `ground` is the 2200x3950 grid. Returns false if there is no such spot.
pub fn go_sea(p: &mut Player, w: &World, ground: &[u16], want: f64) -> bool {
    let mut best: Option<(f64, f64, f64)> = None;
    for k in (4..SH - 4).step_by(3) {
        for i in (4..SW - 4).step_by(3) {
            let d = (w.shore[k * SW + i] as f64 / 255.0).powi(2) * 1500.0;
            if d < want * 0.8 || d > want * 1.3 { continue; }
            let (x, z) = (GX + (i as f64 + 0.5) * 16.0, GZ + (k as f64 + 0.5) * 16.0);
            let q = (x - p.px).powi(2) + (z - p.pz).powi(2);
            if best.map_or(true, |b| q < b.0) { best = Some((q, x, z)); }
        }
    }
    let Some((_, bx, bz)) = best else { return false };
    let land = |x: f64, z: f64| {
        let (i, k) = (((x - GX) / CELL).floor(), ((z - GZ) / CELL).floor());
        i >= 0.0 && k >= 0.0 && i < GW as f64 && k < GH as f64 && ground[k as usize * GW + i as usize] != 0
    };
    let (mut ang, mut near) = (p.yaw, 1e9);
    for a in 0..64 {
        let t = a as f64 / 64.0 * 6.2832;
        if let Some(r) = (1..100).map(|n| n as f64 * 16.0).find(|r| land(bx + t.sin() * r, bz + t.cos() * r)) {
            if r < near { near = r; ang = t; }
        }
    }
    (p.px, p.pz, p.yaw, p.pitch, p.flying) = (bx, bz, ang, -0.03, false);
    p.enter_water(w, 1e9);
    p.ease = 0.0;
    p.h = p.bob + FLOAT;
    p.bend();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn storm_from_code() {
        let o = Observation { code: 95, precipitation: 2.0, cloud: 100.0, cloud_low: 80.0, cloud_high: 50.0,
            wind_speed: 16.0, humidity: 75.0, visibility: None };
        let w = o.weather();
        assert!(w.storm == 1.0 && w.rain == 0.5 && w.wind == 2.0 && w.cover == 0.95);
    }
    #[test]
    fn night_uses_moon() {
        let l = light((-20.0, 100.0), (26.0, 110.0), 0.5);
        assert!(l.moonlit && l.night == 1.0 && (l.sun_e - 0.25).abs() < 1e-9);
    }
    #[test]
    fn flat_quad_points_up() {
        let p = [0, 0, 0, 100, 0, 0, 0, 0, 100];
        let mut t = [0.0; TILE];
        (t[1], t[12]) = (3.0, 3.0);
        assert_eq!(vertex_normals(&p, &[0, 1, 2], &t, [0.0; 3], [65535.0; 3])[..4], [0, 127, 0, 0]);
    }
    #[test]
    fn goes_to_sea() {
        let w = World { heights: vec![-1000.0; TW * TH], shore: vec![51; SW * SH], wave_t: 40.0, rough: 1.0 };
        let mut p = spawn();
        assert!(go_sea(&mut p, &w, &vec![0; GW * GH], 60.0) && p.swimming);
    }
}

/// Cut the water tiles (one mesh covering the whole map) into `cell`-metre pieces so culling can skip them.
/// Reorders `idx` inside each water tile's own range and returns the new tile list.
pub fn split_water(p: &[u16], idx: &mut [u32], tiles: &[f64], mn: [f64; 3], mx: [f64; 3], cell: f64) -> Vec<f64> {
    let mut out = Vec::new();
    for t in tiles.chunks(TILE) {
        if t[2] == 0.0 { out.extend_from_slice(t); continue; }
        let at = |v: u32, c: usize| mn[c] + p[v as usize * 3 + c] as f64 / 65535.0 * (mx[c] - mn[c]);
        let (first, count) = (t[0] as usize, t[1] as usize);
        let key = |tri: &[u32; 3]| {
            let mid = |c: usize| (at(tri[0], c) + at(tri[1], c) + at(tri[2], c)) / 3.0;
            ((mid(2) / cell).floor() as i64, (mid(0) / cell).floor() as i64)
        };
        let mut tris: Vec<[u32; 3]> = idx[first..first + count].chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        tris.sort_by_cached_key(key);
        let mut start = first;
        for group in tris.chunk_by(|a, b| key(a) == key(b)) {
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            for (n, &v) in group.iter().flatten().enumerate() {
                idx[start + n] = v;
                for c in 0..3 { lo[c] = lo[c].min(at(v, c)); hi[c] = hi[c].max(at(v, c)); }
            }
            let len = group.len() * 3;
            // first, count, water, min, max, unused, no far LOD, full count
            out.extend_from_slice(&[start as f64, len as f64, t[2], lo[0], lo[1], lo[2], hi[0], hi[1], hi[2], t[9], 0.0, 0.0, len as f64]);
            start += len;
        }
    }
    out
}

#[cfg(test)]
mod split_tests {
    use super::*;
    #[test]
    fn water_keeps_every_triangle() {
        let p = [0, 0, 0, 1, 0, 0, 0, 0, 1, 900, 0, 900, 901, 0, 900, 900, 0, 901];
        let mut idx = [3, 4, 5, 0, 1, 2];
        let mut t = [0.0; TILE];
        (t[1], t[2]) = (6.0, 1.0);
        let out = split_water(&p, &mut idx, &t, [0.0; 3], [65535.0; 3], 500.0);
        assert_eq!(out.len(), 2 * TILE);
        assert_eq!(idx, [0, 1, 2, 3, 4, 5]);
        assert_eq!((out[TILE], out[TILE + 1], out[TILE + 6]), (3.0, 3.0, 901.0));
    }
}

/// Orthographic sun camera (column-major): `half` metres each side of `centre`, `range` metres of depth.
/// Depth grows away from the sun.
pub fn light_matrix(sun: [f64; 3], centre: [f64; 3], half: f64, range: f64) -> [f32; 16] {
    let norm = |v: [f64; 3]| { let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(); v.map(|x| x / l) };
    let s = norm(sun);
    let right = norm(if s[0].abs() + s[2].abs() < 1e-6 { [1.0, 0.0, 0.0] } else { [s[2], 0.0, -s[0]] });
    let up = [s[1] * right[2] - s[2] * right[1], s[2] * right[0] - s[0] * right[2], s[0] * right[1] - s[1] * right[0]];
    let rows = [right.map(|v| v / half), up.map(|v| v / half), s.map(|v| -v / (2.0 * range))];
    let mut m = [0.0f32; 16];
    for (r, row) in rows.iter().enumerate() {
        for c in 0..3 { m[c * 4 + r] = row[c] as f32; }
        let at = row[0] * centre[0] + row[1] * centre[1] + row[2] * centre[2];
        m[12 + r] = (if r == 2 { 0.5 - at } else { -at }) as f32;
    }
    m[15] = 1.0;
    m
}

/// Can this box cast into the map? Its projection along the sun must overlap the square.
pub fn in_light_box(m: &[f32; 16], lo: [f64; 3], hi: [f64; 3]) -> bool {
    let (mut min, mut max) = ([f64::MAX; 2], [f64::MIN; 2]);
    for k in 0..8 {
        let p = [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }];
        for r in 0..2 {
            let v = m[r] as f64 * p[0] + m[4 + r] as f64 * p[1] + m[8 + r] as f64 * p[2] + m[12 + r] as f64;
            min[r] = min[r].min(v);
            max[r] = max[r].max(v);
        }
    }
    (0..2).all(|r| max[r] >= -1.0 && min[r] <= 1.0)
}

#[cfg(test)]
mod light_tests {
    use super::*;
    #[test]
    fn sun_camera() {
        let m = light_matrix([0.0, 1.0, 1.0], [100.0, 0.0, 200.0], 50.0, 1000.0);
        let at = |p: [f64; 3]| -> [f32; 3] { std::array::from_fn(|r| m[r] * p[0] as f32 + m[4 + r] * p[1] as f32 + m[8 + r] * p[2] as f32 + m[12 + r]) };
        let c = at([100.0, 0.0, 200.0]);
        assert!(c[0].abs() < 1e-4 && c[1].abs() < 1e-4 && (c[2] - 0.5).abs() < 1e-4);
        // a point toward the sun lands on the same texel, nearer
        let up = at([100.0, 30.0, 230.0]);
        assert!(up[0].abs() < 1e-4 && up[1].abs() < 1e-4 && up[2] < 0.5);
        assert!(in_light_box(&m, [90.0, 0.0, 190.0], [110.0, 5.0, 210.0]));
        assert!(!in_light_box(&m, [500.0, 0.0, 190.0], [600.0, 5.0, 210.0]));
    }
}
