struct U { vp: mat4x4<f32>, mn: vec4<f32>, ext: vec4<f32>, eye: vec4<f32>, r: vec4<f32>, up: vec4<f32>, f: vec4<f32> }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var refl: texture_2d<f32>;
const SEA = 3.285;
const SUN = vec3<f32>(0.42, 0.7, 0.58);

@group(0) @binding(2) var pano: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
fn sky(d: vec3<f32>) -> vec3<f32> {
    let uv = vec2(fract(atan2(d.x, d.z) / 6.2831853), sqrt(asin(clamp(d.y, 0.0, 1.0)) / 1.5707963));
    let c = textureSampleLevel(pano, samp, vec2(uv.x, clamp(uv.y, 0.002, 0.998)), 0.0).rgb * 0.35;
    return c / (1.0 + c);
}

struct S { @builtin(position) clip: vec4<f32>, @location(0) ndc: vec2<f32> }
@vertex fn sky_vs(@builtin(vertex_index) i: u32) -> S {
    let p = vec2(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return S(vec4(p, 1.0, 1.0), p);
}
@fragment fn sky_fs(v: S) -> @location(0) vec4<f32> {
    return vec4(sky(normalize(u.f.xyz + u.r.xyz * v.ndc.x + u.up.xyz * v.ndc.y)), 1.0);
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
    return vec3(0.5) * (0.35 + 0.8 * max(dot(n, normalize(SUN)), 0.0));
}
@fragment fn mirror_fs(v: V) -> @location(0) vec4<f32> {
    let c = land(v, vec3(u.eye.x, 2.0 * SEA - u.eye.y, u.eye.z));
    if v.world.y < SEA { discard; }
    return vec4(c, 1.0);
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> {
    let gray = land(v, u.eye.xyz);
    let view = v.world - u.eye.xyz;
    if v.water > 0.5 {
        let d = normalize(view);
        let wn = wave_normal(v.world.xz, length(view));
        var r = reflect(d, wn); r.y = abs(r.y);
        let fres = 0.02 + 0.98 * pow(1.0 - max(dot(-d, wn), 0.0), 5.0);
        let glint = pow(max(dot(r, normalize(SUN)), 0.0), 400.0) * 2.0;
        let size = vec2<i32>(textureDimensions(refl));
        // ripple offset as a share of the screen height, so it looks the same at any render size
        let at = vec2<i32>(v.clip.xy + wn.xz * (f32(size.y) * 0.055));
        let t = textureLoad(refl, clamp(at, vec2(0), size - 1), 0);
        return vec4(mix(vec3(0.02, 0.09, 0.12), mix(sky(r), t.rgb, t.a), fres) + vec3(glint), 1.0);
    }
    return vec4(gray, 1.0);
}

@group(0) @binding(4) var scene: texture_2d<f32>;
@fragment fn blit_fs(v: S) -> @location(0) vec4<f32> {
    let half = 0.5 / vec2<f32>(textureDimensions(scene));
    let uv = clamp(vec2(v.ndc.x * 0.5 + 0.5, 0.5 - v.ndc.y * 0.5), half, vec2(1.0) - half);
    return textureSampleLevel(scene, samp, uv, 0.0);
}

// FPS meter: three 7-segment digits, top-left (f.w = frames per second)
fn box_in(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> bool { return all(p >= a) && all(p < b); }
@fragment fn hud_fs(v: S) -> @location(0) vec4<f32> {
    let px = v.clip.xy - vec2(24.0, 24.0);
    var seg = array<u32, 10>(63u, 6u, 91u, 79u, 102u, 109u, 125u, 7u, 127u, 111u);
    var n = u32(min(u.f.w, 999.0));
    for (var i = 2; i >= 0; i--) {
        let p = (px - vec2(f32(i) * 30.0, 0.0)) / 4.0;
        let s = seg[n % 10u];
        let on = ((s & 1u) != 0u && box_in(p, vec2(0.0, 0.0), vec2(5.0, 1.0))) || ((s & 2u) != 0u && box_in(p, vec2(4.0, 0.0), vec2(5.0, 5.0)))
            || ((s & 4u) != 0u && box_in(p, vec2(4.0, 4.0), vec2(5.0, 9.0))) || ((s & 8u) != 0u && box_in(p, vec2(0.0, 8.0), vec2(5.0, 9.0)))
            || ((s & 16u) != 0u && box_in(p, vec2(0.0, 4.0), vec2(1.0, 9.0))) || ((s & 32u) != 0u && box_in(p, vec2(0.0, 0.0), vec2(1.0, 5.0)))
            || ((s & 64u) != 0u && box_in(p, vec2(0.0, 4.0), vec2(5.0, 5.0)));
        if on { return vec4(1.0); }
        n /= 10u;
    }
    discard;
}
