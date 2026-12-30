// depth-only pass from the sun; positions are the unbent world, as the sampling side uses
struct U { vp: mat4x4<f32>, mn: vec4<f32>, ext: vec4<f32> }
@group(0) @binding(0) var<uniform> u: U;
@vertex fn vs(@location(0) p: vec4<f32>) -> @builtin(position) vec4<f32> {
    return u.vp * vec4(u.mn.xyz + p.xyz * u.ext.xyz, 1.0);
}
