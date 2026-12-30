// screen-space quads for the controls; `round` = corner radius as a share of half the short side
@group(0) @binding(0) var<uniform> screen: vec4<f32>;
struct V { @builtin(position) clip: vec4<f32>, @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>, @location(2) @interpolate(flat) round: f32 }
@vertex fn vs(@builtin(vertex_index) i: u32, @location(0) rect: vec4<f32>, @location(1) color: vec4<f32>, @location(2) round: f32) -> V {
    var corner = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0));
    let px = rect.xy + corner[i] * rect.zw;
    let ndc = vec2(px.x / screen.x * 2.0 - 1.0, 1.0 - px.y / screen.y * 2.0);
    return V(vec4(ndc, 0.0, 1.0), rect, color, round);
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> {
    let half = v.rect.zw * 0.5;
    let r = min(half.x, half.y) * v.round;
    let q = abs(v.clip.xy - v.rect.xy - half) - half + vec2(r);
    let d = length(max(q, vec2(0.0))) - r;
    let edge = select(1.0, clamp(0.5 - d, 0.0, 1.0), r > 0.0);
    return vec4(v.color.rgb, v.color.a * edge);
}
