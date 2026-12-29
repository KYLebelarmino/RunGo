// tile bounding boxes for the occlusion queries: depth test only, nothing is written
struct U { vp: mat4x4<f32> }
@group(0) @binding(0) var<uniform> u: U;
@vertex fn vs(@builtin(vertex_index) i: u32, @location(0) lo: vec3<f32>, @location(1) hi: vec3<f32>) -> @builtin(position) vec4<f32> {
    var corner = array<u32, 36>(0u,1u,3u, 0u,3u,2u, 4u,5u,7u, 4u,7u,6u, 0u,1u,5u, 0u,5u,4u, 2u,3u,7u, 2u,7u,6u, 0u,2u,6u, 0u,6u,4u, 1u,3u,7u, 1u,7u,5u);
    let k = corner[i];
    let w = select(lo - vec3(2.0), hi + vec3(2.0), vec3<bool>((k & 1u) != 0u, (k & 2u) != 0u, (k & 4u) != 0u));
    return u.vp * vec4(w.x, w.y - dot(w.xz, w.xz) / 12720000.0, w.z, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> { return vec4(0.0); }
