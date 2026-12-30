struct U { vp: mat4x4<f32>, mn: vec4<f32>, ext: vec4<f32>, eye: vec4<f32>, r: vec4<f32>, up: vec4<f32>, f: vec4<f32>, sun: vec4<f32>, lit: vec4<f32>,
    // wx: fog density, rain, night, moonlit
    wx: vec4<f32>, shore: vec4<f32>, shadow_near: mat4x4<f32>, shadow_far: mat4x4<f32> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var refl: texture_2d<f32>;
const SEA = 3.285;

@group(0) @binding(2) var pano: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
fn sky(d: vec3<f32>) -> vec3<f32> {
    let uv = vec2(fract(atan2(d.x, d.z) / 6.2831853), sqrt(asin(clamp(d.y, 0.0, 1.0)) / 1.5707963));
    let c = textureSampleLevel(pano, samp, vec2(uv.x, clamp(uv.y, 0.002, 0.998)), 0.0).rgb * u.sun.w;
    return c / (1.0 + c);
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
fn fogged(c: vec3<f32>, view: vec3<f32>, world_y: f32) -> vec3<f32> {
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
    return vec3(0.5) * (1.0 - 0.3 * u.wx.y) * (vec3(u.lit.w) + u.lit.rgb * (0.8 * facing * lit));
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
@fragment fn fs(v: V) -> @location(0) vec4<f32> {
    let gray = land(v, u.eye.xyz);
    let view = v.world - u.eye.xyz;
    if v.water > 0.5 {
        let d = normalize(view);
        let wn = wave_normal(v.world.xz, length(view));
        var r = reflect(d, wn); r.y = abs(r.y);
        let fres = 0.02 + 0.98 * pow(1.0 - max(dot(-d, wn), 0.0), 5.0);
        let sunlit = shadow(v.world, vec3(0.0, 1.0, 0.0));
        let glint = u.lit.rgb * (pow(max(dot(r, u.sun.xyz), 0.0), 400.0) * 2.0 * sunlit);
        let size = vec2<i32>(textureDimensions(refl));
        // ripple offset as a share of the screen height, so it looks the same at any render size
        let at = vec2<i32>(v.clip.xy + wn.xz * (f32(size.y) * 0.055));
        let t = textureLoad(refl, clamp(at, vec2(0), size - 1), 0);
        let water = mix(vec3(0.02, 0.09, 0.12) * (u.lit.rgb * 0.8 + vec3(u.lit.w * 0.6)), mix(sky(r), t.rgb, t.a), fres) + glint;
        let white = vec3(0.75) * (vec3(u.lit.w) + u.lit.rgb * (0.7 * sunlit));
        return vec4(fogged(mix(water, white, clamp(foam(v.world.xz), 0.0, 1.0)), view, v.world.y), 1.0);
    }
    return vec4(fogged(gray, view, v.world.y), 1.0);
}

@group(0) @binding(4) var scene: texture_2d<f32>;
@fragment fn blit_fs(v: S) -> @location(0) vec4<f32> {
    let half = 0.5 / vec2<f32>(textureDimensions(scene));
    let uv = clamp(vec2(v.ndc.x * 0.5 + 0.5, 0.5 - v.ndc.y * 0.5), half, vec2(1.0) - half);
    var c = textureSampleLevel(scene, samp, uv, 0.0).rgb;
    if u.wx.y > 0.0 {
        // two layers of falling streaks
        for (var i = 0; i < 2; i++) {
            let k = f32(i);
            let p = vec2(v.ndc.x * (70.0 + 50.0 * k) + v.ndc.y * 6.0, v.ndc.y * (5.0 + 3.0 * k) + u.eye.w * (13.0 + 5.0 * k));
            let h = hash(floor(p) + vec2(k * 17.0, 0.0));
            if h > 1.0 - 0.22 * u.wx.y {
                let q = fract(p);
                c += vec3(0.12) * (1.0 - smoothstep(0.05, 0.2, abs(q.x - 0.5))) * sin(q.y * 3.14159) * (u.lit.rgb * 0.6 + vec3(u.lit.w));
            }
        }
    }
    return vec4(c, 1.0);
}
