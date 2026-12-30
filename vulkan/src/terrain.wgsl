struct U { vp: mat4x4<f32>, mn: vec4<f32>, ext: vec4<f32>, eye: vec4<f32>, r: vec4<f32>, up: vec4<f32>, f: vec4<f32>, sun: vec4<f32>, lit: vec4<f32>,
    // wx: fog density, rain, night, moonlit
    wx: vec4<f32>, shore: vec4<f32>, shadow_near: mat4x4<f32>, shadow_far: mat4x4<f32>,
    // eye under water, wave roughness, centre x and z of the water grid
    sea: vec4<f32>,
    // water grid radius (0 = no grid), rainbow strength, wind
    more: vec4<f32> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var refl: texture_2d<f32>;
const SEA = 3.285;

@group(0) @binding(2) var pano: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
fn sky(d: vec3<f32>) -> vec3<f32> {
    let uv = vec2(fract(atan2(d.x, d.z) / 6.2831853), sqrt(asin(clamp(d.y, 0.0, 1.0)) / 1.5707963));
    let c = textureSampleLevel(pano, samp, vec2(uv.x, clamp(uv.y, 0.002, 0.998)), 0.0).rgb * u.sun.w;
    return c;
}
fn hash(p: vec2<f32>) -> f32 { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
// sun or moon disc and stars, dimmed by the cloud transmittance kept in the panorama's alpha
fn heavens(d: vec3<f32>) -> vec3<f32> {
    let uv = vec2(fract(atan2(d.x, d.z) / 6.2831853), sqrt(asin(clamp(d.y, 0.0, 1.0)) / 1.5707963));
    let clear = textureSampleLevel(pano, samp, vec2(uv.x, clamp(uv.y, 0.002, 0.998)), 0.0).a * step(0.0, d.y);
    let disc = smoothstep(0.99996, 0.999985, dot(d, normalize(u.sun.xyz)));
    var c = mix(vec3(1.0, 0.92, 0.75), vec3(0.6, 0.65, 0.75), u.wx.w) * disc;
    let cell = vec2(atan2(d.x, d.z), asin(clamp(d.y, -1.0, 1.0))) * 260.0;
    let star = hash(floor(cell));
    if star > 0.996 { c += vec3((star - 0.996) * 220.0 * u.wx.z * smoothstep(0.35, 0.05, length(fract(cell) - 0.5))); }
    return c * clear;
}
// fog thickens with distance and thins with height; it takes the colour of the horizon
// colour of deep water seen from inside it
fn deep() -> vec3<f32> { return vec3(0.02, 0.13, 0.17) * (u.lit.rgb * 0.9 + vec3(u.lit.w)); }
fn under_fog(c: vec3<f32>, dist: f32) -> vec3<f32> {
    return mix(c * vec3(0.55, 0.85, 0.95), deep(), 1.0 - exp(-dist / 16.0));
}
fn fogged(c: vec3<f32>, view: vec3<f32>, world_y: f32) -> vec3<f32> {
    if u.sea.x > 0.5 { return under_fog(c, length(view)); }
    let height = max((world_y + u.eye.y) * 0.5, 0.0);
    let f = 1.0 - exp(-length(view) * u.wx.x * exp(-height / 70.0));
    return mix(c, sky(normalize(vec3(view.x, 0.02 * length(view.xz) + 1.0, view.z))), f);
}
@group(0) @binding(5) var near_map: texture_depth_2d;
@group(0) @binding(6) var far_map: texture_depth_2d;
@group(0) @binding(7) var compare: sampler_comparison;
fn shadow(p: vec3<f32>, n: vec3<f32>) -> f32 {
    let a = u.shadow_near * vec4(p + n * 0.6, 1.0);
    if max(abs(a.x), abs(a.y)) < 0.98 {
        let uv = vec2(a.x * 0.5 + 0.5, 0.5 - a.y * 0.5);
        let t = 0.7 / 2048.0;
        let z = a.z - 1.0 / 16000.0;
        return 0.25 * (textureSampleCompareLevel(near_map, compare, uv + vec2(-t, -t), z)
            + textureSampleCompareLevel(near_map, compare, uv + vec2(t, -t), z)
            + textureSampleCompareLevel(near_map, compare, uv + vec2(-t, t), z)
            + textureSampleCompareLevel(near_map, compare, uv + vec2(t, t), z));
    }
    let b = u.shadow_far * vec4(p + n * 25.0, 1.0);
    return textureSampleCompareLevel(far_map, compare, vec2(b.x * 0.5 + 0.5, 0.5 - b.y * 0.5), b.z - 0.0001);
}

struct S { @builtin(position) clip: vec4<f32>, @location(0) ndc: vec2<f32> }
@vertex fn sky_vs(@builtin(vertex_index) i: u32) -> S {
    let p = vec2(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return S(vec4(p, 1.0, 1.0), p);
}
@fragment fn sky_fs(v: S) -> @location(0) vec4<f32> {
    let d = normalize(u.f.xyz + u.r.xyz * v.ndc.x + u.up.xyz * v.ndc.y);
    // fog veils the low sky as it does the land
    if u.sea.x > 0.5 { return vec4(deep() * (1.0 + 0.8 * max(d.y, 0.0)), 1.0); }
    let veil = (1.0 - exp(-u.wx.x * 700.0)) * (1.0 - smoothstep(0.02, 0.35, d.y));
    return vec4(mix(sky(d) + heavens(d), sky(normalize(vec3(d.x, 0.03, d.z))), veil), 1.0);
}

struct V { @builtin(position) clip: vec4<f32>, @location(0) world: vec3<f32>, @location(1) water: f32, @location(2) n: vec3<f32> }
@vertex fn vs(@location(0) p: vec4<f32>, @location(1) vn: vec4<f32>, @builtin(instance_index) kind: u32) -> V {
    let w = u.mn.xyz + p.xyz * u.ext.xyz;
    var m = w;
    if (kind & 2u) != 0u { m.y = 2.0 * SEA - w.y; }
    let bent = m - vec3(0.0, dot(w.xz, w.xz) / 12720000.0, 0.0);
    return V(u.vp * vec4(bent, 1.0), w, f32(kind & 1u), vn.xyz);
}
fn wave_normal(p: vec2<f32>, dist: f32) -> vec3<f32> {
    var w = array<vec4<f32>, 5>(vec4(37.0, 0.18, 0.97, -0.24), vec4(23.0, 0.12, 0.31, 0.95), vec4(13.0, 0.07, -0.45, 0.89),
        vec4(7.5, 0.045, 0.99, 0.12), vec4(4.3, 0.025, 0.2, -0.98));
    var g = vec2(0.0);
    for (var i = 0; i < 5; i++) {
        let k = 6.2831853 / w[i].x;
        let phase = dot(p, w[i].zw) * k - sqrt(9.81 * k) * u.eye.w;
        g += w[i].zw * (w[i].y * k * cos(phase)) * (1.0 - smoothstep(w[i].x * 20.0, w[i].x * 60.0, dist));
    }
    return normalize(vec3(-g.x, 1.0, -g.y));
}
// smooth vertex normal, on the side of the face that the eye sees (as in the web version)
fn land(v: V, eye: vec3<f32>) -> vec3<f32> {
    var n = normalize(cross(dpdx(v.world), dpdy(v.world)));
    if dot(n, v.world - eye) > 0.0 { n = -n; }
    if dot(v.n, v.n) > 0.25 {
        let s = normalize(v.n);
        n = select(s, -s, dot(s, n) < 0.0);
    }
    let facing = max(dot(n, u.sun.xyz), 0.0);
    var lit = 0.0;
    if facing > 0.0 { lit = shadow(v.world, n); }
    // wet ground is darker
    var c = vec3(0.72) * (1.0 - 0.3 * u.wx.y) * (vec3(u.lit.w) + u.lit.rgb * (0.8 * facing * lit));
    // wet sand by height above the sea: one wide, gradual band
    if v.world.y < SEA + 1.5 {
        let wet = 1.0 - smoothstep(SEA - 0.05, SEA + 0.6, v.world.y);
        let damp = 1.0 - smoothstep(SEA, SEA + 1.5, v.world.y);
        c *= mix(vec3(1.0), vec3(0.62, 0.64, 0.68), wet * 0.72 + damp * 0.28);
    }
    return c;
}
@fragment fn mirror_fs(v: V) -> @location(0) vec4<f32> {
    let c = land(v, vec3(u.eye.x, 2.0 * SEA - u.eye.y, u.eye.z));
    if v.world.y < SEA { discard; }
    return vec4(c, 1.0);
}
@group(0) @binding(8) var shore_map: texture_2d<f32>;
@group(0) @binding(9) var lace: texture_2d<f32>;
// surf: lace pattern that drifts and breathes, strongest at the waterline
fn foam(p: vec2<f32>) -> f32 {
    let at = (p - u.shore.xy) / u.shore.zw;
    if any(at < vec2(0.0)) || any(at > vec2(1.0)) { return 0.0; }
    let s = textureSampleLevel(shore_map, samp, at, 0.0).r;
    let d = s * s * 1500.0;
    if d > 30.0 { return 0.0; }
    let t = u.eye.w;
    let a = textureSampleLevel(lace, samp, p / 23.0 + vec2(t * 0.011, t * 0.007), 0.0).r;
    let b = textureSampleLevel(lace, samp, p / 9.0 - vec2(t * 0.019, t * 0.013), 0.0).r;
    let surge = 0.5 + 0.5 * sin(d * 0.55 + t * 1.3 + a * 4.0);
    let cover = (1.0 - smoothstep(2.0, 30.0, d)) * (0.45 + 0.55 * surge);
    return smoothstep(1.0 - cover, 1.25 - cover, (a + b) * 0.5) * 0.9 + (1.0 - smoothstep(0.0, 3.0, d)) * 0.5;
}
// light patterns on whatever is under water
fn caustic(p: vec2<f32>) -> f32 {
    let t = u.eye.w;
    let a = textureSampleLevel(lace, samp, p / 7.0 + vec2(t * 0.021, t * 0.013), 0.0).r;
    let b = textureSampleLevel(lace, samp, p / 5.0 - vec2(t * 0.017, t * 0.025), 0.0).r;
    return min(a, b);
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> {
    var gray = land(v, u.eye.xyz);
    let view = v.world - u.eye.xyz;
    if u.sea.x > 0.5 && v.world.y < SEA {
        gray += u.lit.rgb * caustic(v.world.xz) * 0.5 * exp((v.world.y - SEA) / 14.0);
    }
    return vec4(fogged(gray, view, v.world.y), 1.0);
}
// colour of the water surface at `world`; `wn` points up
fn water(world: vec3<f32>, clip: vec2<f32>, wn: vec3<f32>, crest: f32) -> vec4<f32> {
    let view = world - u.eye.xyz;
    let d = normalize(view);
    if u.sea.x > 0.5 {
        // from below: the sky shows through a round window, total reflection outside it
        let o = refract(d, -wn, 1.333);
        var c = deep() * 1.5;
        if dot(o, o) > 0.5 { c = sky(normalize(vec3(o.x, max(o.y, 0.01), o.z))) * 0.9; }
        return vec4(under_fog(c, length(view) * 0.6), 1.0);
    }
    var r = reflect(d, wn); r.y = abs(r.y);
    let fres = 0.02 + 0.98 * pow(1.0 - max(dot(-d, wn), 0.0), 5.0);
    let sunlit = shadow(world, vec3(0.0, 1.0, 0.0));
    let glint = u.lit.rgb * (pow(max(dot(r, u.sun.xyz), 0.0), 400.0) * 2.5 * sunlit);
    let size = vec2<i32>(textureDimensions(refl));
    // ripple offset as a share of the screen height, so it looks the same at any render size
    let at = vec2<i32>(clip + wn.xz * (f32(size.y) * 0.055));
    let t = textureLoad(refl, clamp(at, vec2(0), size - 1), 0);
    let light = u.lit.rgb * 0.8 + vec3(u.lit.w * 0.6);
    // shallow water near the shore is lighter and greener
    let s = textureSampleLevel(shore_map, samp, (world.xz - u.shore.xy) / u.shore.zw, 0.0).r;
    let shallow = 1.0 - smoothstep(0.0, 45.0, s * s * 1500.0);
    var body = mix(vec3(0.028, 0.13, 0.17), vec3(0.13, 0.33, 0.29), shallow) * light;
    // sunlight shining through the wave crests
    body += vec3(0.0, 0.16, 0.12) * u.lit.rgb * (crest * sunlit);
    let surface = mix(body, mix(sky(r), t.rgb, t.a), fres) + glint;
    let white = vec3(1.05) * (vec3(u.lit.w) + u.lit.rgb * (0.7 * sunlit));
    return vec4(fogged(mix(surface, white, clamp(foam(world.xz), 0.0, 1.0)), view, world.y), 1.0);
}
// flat water, far from the camera; the displaced grid covers the middle
@fragment fn water_fs(v: V) -> @location(0) vec4<f32> {
    let c = water(v.world, v.clip.xy, wave_normal(v.world.xz, length(v.world - u.eye.xyz)), 0.0);
    if max(abs(v.world.x - u.sea.z), abs(v.world.z - u.sea.w)) < u.more.x { discard; }
    return c;
}

struct G { @builtin(position) clip: vec4<f32>, @location(0) world: vec3<f32>, @location(1) slope: vec2<f32>, @location(2) crest: f32 }
// the same waves the player swims on (core water_y)
@vertex fn grid_vs(@location(0) offset: vec2<f32>) -> G {
    var waves = array<vec4<f32>, 7>(vec4(140.0, 0.3, 0.86, 0.51), vec4(61.0, 0.26, 0.62, 0.78), vec4(37.0, 0.18, 0.97, -0.24),
        vec4(23.0, 0.12, 0.31, 0.95), vec4(13.0, 0.07, -0.45, 0.89), vec4(7.5, 0.045, 0.99, 0.12), vec4(4.3, 0.025, 0.2, -0.98));
    var phase = array<f32, 7>(1.3, 0.0, 2.1, 4.0, 5.2, 0.7, 3.1);
    let p = u.sea.zw + offset;
    let at = (p - u.shore.xy) / u.shore.zw;
    var d = 1500.0;
    if all(at >= vec2(0.0)) && all(at <= vec2(1.0)) {
        let s = textureSampleLevel(shore_map, samp, at, 0.0).r;
        d = s * s * 1500.0;
    }
    let t = u.eye.w;
    let fade = 1.0 - smoothstep(0.6, 1.0, max(abs(offset.x), abs(offset.y)) / max(u.more.x, 1.0));
    let amp = (0.07 + 0.55 * smoothstep(15.0, 250.0, d) + 1.25 * smoothstep(150.0, 1200.0, d)) * u.sea.y;
    let calm = smoothstep(0.0, 60.0, d);
    var h = 0.0;
    var big = 0.0;
    var slope = vec2(0.0);
    for (var i = 0; i < 7; i++) {
        let w = waves[i];
        let k = 6.2831853 / w.x;
        let a = dot(p, w.zw) * k - sqrt(9.81 * k) * t + phase[i];
        let s = 0.5 + 0.5 * sin(a);
        let weight = select(calm, 1.0, i < 3) * w.y;
        let term = weight * (2.0 * pow(s, 1.6) - 0.76);
        h += term;
        if i < 2 {
            big += term;
            slope += w.zw * (weight * 1.6 * pow(s, 0.6) * cos(a) * k);
        }
    }
    let y = SEA + (amp * h * 1.5 + 0.06 * u.sea.y * sin(t * 0.8 + p.x * 0.013 + p.y * 0.017) * (1.0 - smoothstep(0.0, 80.0, d))) * fade;
    let world = vec3(p.x, y, p.y);
    let bent = world - vec3(0.0, dot(p, p) / 12720000.0, 0.0);
    return G(u.vp * vec4(bent, 1.0), world, slope * (amp * 1.5 * fade), clamp(big * 1.6, 0.0, 1.0) * min(amp, 1.0) * fade);
}
@fragment fn grid_fs(v: G) -> @location(0) vec4<f32> {
    let ripple = wave_normal(v.world.xz, length(v.world - u.eye.xyz));
    let wn = normalize(vec3(ripple.x / ripple.y - v.slope.x, 1.0, ripple.z / ripple.y - v.slope.y));
    return water(v.world, v.clip.xy, wn, v.crest);
}

// final image: anti-aliasing, bloom, rainbow, rain, tone mapping
@group(0) @binding(4) var scene: texture_2d<f32>;
@group(0) @binding(10) var bloom_a: texture_2d<f32>;
@group(0) @binding(11) var bloom_b: texture_2d<f32>;
fn tap(uv: vec2<f32>) -> vec3<f32> { return textureSampleLevel(scene, samp, uv, 0.0).rgb; }
// compressed range: edges of bright things are smoothed as evenly as dark ones
fn squash(c: vec3<f32>) -> vec3<f32> { return c / (1.0 + max(c.r, max(c.g, c.b))); }
fn unsquash(c: vec3<f32>) -> vec3<f32> { return c / max(1.0 - max(c.r, max(c.g, c.b)), 0.02); }
fn luma(c: vec3<f32>) -> f32 { return dot(c, vec3(0.299, 0.587, 0.114)); }
// FXAA
fn smooth_edges(uv: vec2<f32>) -> vec3<f32> {
    let px = 1.0 / vec2<f32>(textureDimensions(scene));
    let m = squash(tap(uv));
    let nw = luma(squash(tap(uv + px * vec2(-0.5, -0.5))));
    let ne = luma(squash(tap(uv + px * vec2(0.5, -0.5))));
    let sw = luma(squash(tap(uv + px * vec2(-0.5, 0.5))));
    let se = luma(squash(tap(uv + px * vec2(0.5, 0.5))));
    let lm = luma(m);
    let lo = min(lm, min(min(nw, ne), min(sw, se)));
    let hi = max(lm, max(max(nw, ne), max(sw, se)));
    if hi - lo < max(0.04, hi * 0.125) { return unsquash(m); }
    var dir = vec2((sw + se) - (nw + ne), (nw + sw) - (ne + se));
    let shrink = max((nw + ne + sw + se) * 0.03125, 0.0078125);
    dir = clamp(dir / (min(abs(dir.x), abs(dir.y)) + shrink), vec2(-8.0), vec2(8.0)) * px;
    let a = 0.5 * (squash(tap(uv - dir / 6.0)) + squash(tap(uv + dir / 6.0)));
    let b = 0.5 * a + 0.25 * (squash(tap(uv - dir * 0.5)) + squash(tap(uv + dir * 0.5)));
    let lb = luma(b);
    if lb < lo || lb > hi { return unsquash(a); }
    return unsquash(b);
}
@fragment fn down_fs(v: S) -> @location(0) vec4<f32> {
    let px = 1.0 / vec2<f32>(textureDimensions(scene));
    let uv = vec2(v.ndc.x * 0.5 + 0.5, 0.5 - v.ndc.y * 0.5);
    var c = vec3(0.0);
    for (var i = 0; i < 4; i++) {
        let o = vec2(f32(i & 1) * 2.0 - 1.0, f32(i >> 1) * 2.0 - 1.0);
        // capped so that the sun does not flare
        c += min(tap(uv + px * o), vec3(3.0));
    }
    return vec4(c * 0.25, 1.0);
}
fn soft(t: texture_2d<f32>, uv: vec2<f32>) -> vec3<f32> {
    let px = 1.0 / vec2<f32>(textureDimensions(t));
    var c = vec3(0.0);
    for (var i = 0; i < 4; i++) {
        let o = vec2(f32(i & 1) * 2.0 - 1.0, f32(i >> 1) * 2.0 - 1.0);
        c += textureSampleLevel(t, samp, uv + px * o * 0.75, 0.0).rgb;
    }
    return c * 0.25;
}
// ACES filmic curve (Stephen Hill's fit, as in the web version)
fn aces(x: vec3<f32>) -> vec3<f32> {
    let a = mat3x3<f32>(vec3(0.59719, 0.07600, 0.02840), vec3(0.35458, 0.90834, 0.13383), vec3(0.04823, 0.01566, 0.83777));
    let b = mat3x3<f32>(vec3(1.60475, -0.10208, -0.00327), vec3(-0.53108, 1.10813, -0.07276), vec3(-0.07367, -0.00605, 1.07602));
    let v = a * x;
    return clamp(b * ((v * (v + 0.0245786) - 0.000090537) / (v * (0.983729 * v + 0.4329510) + 0.238081)), vec3(0.0), vec3(1.0));
}
@fragment fn blit_fs(v: S) -> @location(0) vec4<f32> {
    let half = 0.5 / vec2<f32>(textureDimensions(scene));
    var uv = vec2(v.ndc.x * 0.5 + 0.5, 0.5 - v.ndc.y * 0.5);
    // under water the view sways
    if u.sea.x > 0.5 { uv += 0.004 * vec2(sin(uv.y * 23.0 + u.eye.w * 2.1), sin(uv.x * 19.0 + u.eye.w * 1.7)); }
    uv = clamp(uv, half, vec2(1.0) - half);
    var c = smooth_edges(uv);
    c = mix(c, 0.5 * (soft(bloom_a, uv) + soft(bloom_b, uv)), 0.09);
    if u.more.y > 0.0 {
        // rainbow, 42 degrees around the point opposite the sun, with a faint second bow
        let d = normalize(u.f.xyz + u.r.xyz * v.ndc.x + u.up.xyz * v.ndc.y);
        let angle = degrees(acos(clamp(dot(d, -u.sun.xyz), -1.0, 1.0)));
        for (var k = 0; k < 2; k++) {
            let x = select((53.5 - angle) / 3.2, (angle - 40.4) / 2.2, k == 0);
            if x > 0.0 && x < 1.0 {
                let hue = clamp(vec3(1.5) - abs(vec3(x * 4.0) - vec3(3.0, 2.0, 1.0)), vec3(0.0), vec3(1.0));
                c += hue * (sin(x * 3.14159) * u.more.y * select(0.08, 0.22, k == 0) * smoothstep(-0.02, 0.05, d.y));
            }
        }
    }
    if u.wx.y > 0.0 && u.sea.x < 0.5 {
        // two layers of falling streaks
        for (var i = 0; i < 2; i++) {
            let k = f32(i);
            let p = vec2(v.ndc.x * (70.0 + 50.0 * k) + v.ndc.y * 6.0, v.ndc.y * (5.0 + 3.0 * k) + u.eye.w * (13.0 + 5.0 * k));
            let h = hash(floor(p) + vec2(k * 17.0, 0.0));
            if h > 1.0 - 0.22 * u.wx.y {
                let q = fract(p);
                c += vec3(0.16) * (1.0 - smoothstep(0.05, 0.2, abs(q.x - 0.5))) * sin(q.y * 3.14159) * (u.lit.rgb * 0.6 + vec3(u.lit.w));
            }
        }
    }
    let q = vec2(v.ndc.x, v.ndc.y) * 0.5;
    c *= 1.0 - 0.25 * dot(q, q);
    return vec4(aces(c), 1.0);
}
