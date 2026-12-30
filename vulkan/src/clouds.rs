//! Original sky and clouds: GLSL functions are cut out of living-sky-map.html and baked to a panorama.
use wgpu::util::DeviceExt;

const PW: u32 = 1536;
const PH: u32 = 384;
const SLICES: u32 = 16;
const HEAD: &str = "#version 450
#define PI 3.14159265359
const float RE=6360000., RA=6460000.;
layout(set=0,binding=0) uniform P { vec4 p0; vec4 p1; vec4 p2; vec4 p3; };
#define sunDir p0.xyz
#define sunE p0.w
#define sunCol p1.xyz
#define time p1.w
#define wind p2.xyz
#define cover p2.w
#define camAlt p3.y
#define STEPS int(p3.w)
layout(location=0) out vec4 o;
";

fn cut<'a>(s: &'a str, from: &str, to: &str) -> &'a str {
    let a = s.find(from).expect("shader start not found");
    &s[a..a + s[a..].find(to).expect("shader end not found")]
}

/// (atmosphere shader, cloud panorama shader)
pub fn sources(html: &str) -> (String, String) {
    let sphere = cut(html, "vec2 sphere(", "\n");
    let lut = format!("{HEAD}{sphere}\n{}", cut(html, "const vec3 BR=", "`"));
    let res = "layout(set=0,binding=1) uniform texture3D noiseT;
layout(set=0,binding=2) uniform sampler samp;
layout(set=0,binding=3) uniform texture2D lutT;
float tLimit=1e9; float stepK=1.; int lightN=6;\n";
    let body = cut(html, "const float BASE=1500.", "// can sunlight reach")
        .replace("textureLod(lut,", "textureLod(sampler2D(lutT,samp),")
        .replace("textureLod(noiseTex,", "textureLod(sampler3D(noiseT,samp),");
    let main = format!("void main(){{
  vec2 uv=gl_FragCoord.xy/vec2({PW}.,{PH}.);
  float az=uv.x*2.*PI, el=uv.y*uv.y*PI*.5;
  vec3 rd=vec3(cos(el)*sin(az),sin(el),cos(el)*cos(az));
  float jit=fract(52.98*fract(dot(gl_FragCoord.xy,vec2(.0671,.00584)))), dist;
  vec4 c=clouds(vec3(p3.x,RE+p3.y,p3.z),rd,jit,dist);
  o=vec4(skyAt(rd)*c.a+c.rgb,c.a);
}}\n");
    (lut, format!("{HEAD}{res}{sphere}\n{body}{main}"))
}

/// What the sky is lit and filled with. Changed from the settings panel.
#[derive(Clone, Copy)]
pub struct Sky { pub sun: [f64; 3], pub sun_e: f64, pub tint: [f64; 3], pub cover: f64, pub wind: f64 }

/// Sunlight colour after the atmosphere (port of `transmit`).
pub fn transmit(sy: f64, alt: f64) -> [f64; 3] {
    let big = 6360000.0;
    let r: f64 = big + alt;
    let b = r * sy;
    let dt = (-b + (b * b - r * r + 6460000.0f64.powi(2)).sqrt()) / 60.0;
    let (mut a, mut m, mut o) = (0.0, 0.0, 0.0);
    for i in 0..60 {
        let t = (i as f64 + 0.5) * dt;
        let h = ((r * r + t * t + 2.0 * r * t * sy).sqrt() - big).max(0.0);
        a += (-h / 8000.0).exp() * dt;
        m += (-h / 1200.0).exp() * dt;
        o += (1.0 - (h - 25000.0).abs() / 15000.0).max(0.0) * dt;
    }
    let horizon = -(1.0 - (big / r).powi(2)).max(0.0).sqrt();
    let x = ((sy - horizon + 0.015) / 0.06).clamp(0.0, 1.0);
    let vis = x * x * (3.0 - 2.0 * x);
    [(5.8e-6, 0.65e-6), (13.5e-6, 1.88e-6), (33.1e-6, 0.085e-6)].map(|(br, bo)| (-(br * a + 4.62e-6 * m + bo * o)).exp() * vis)
}

pub struct Clouds {
    pub pano: wgpu::TextureView, back: wgpu::TextureView, pano_tex: wgpu::Texture, back_tex: wgpu::Texture,
    slice: std::cell::Cell<Option<u32>>, lut_key: std::cell::Cell<[f32; 4]>, pub sampler: wgpu::Sampler,
    lut: wgpu::TextureView, lut_pipe: wgpu::RenderPipeline, lut_bind: wgpu::BindGroup,
    pipe: wgpu::RenderPipeline, bind: wgpu::BindGroup, ub: wgpu::Buffer,
}

const VS: &str = "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0); }";

impl Clouds {
    pub fn new(d: &wgpu::Device, q: &wgpu::Queue, noise: &[u8], src: &(String, String)) -> Self {
        let format = wgpu::TextureFormat::Rgba16Float;
        let target = |w, h| d.create_texture(&wgpu::TextureDescriptor { label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST, view_formats: &[],
        });
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (lut, pano_tex, back_tex) = (view(&target(256, 160)), target(PW, PH), target(PW, PH));
        let (pano, back) = (view(&pano_tex), view(&back_tex));

        // 96^3 noise with box-filtered mips (WebGL generateMipmap)
        let (mut data, mut level, mut n, mut mips) = (noise.to_vec(), noise.to_vec(), 96usize, 1);
        while n > 1 {
            let h = n / 2;
            let mut next = vec![0u8; h * h * h * 4];
            for (i, out) in next.iter_mut().enumerate() {
                let (c, v) = (i % 4, i / 4);
                let (x, y, z) = (v % h, v / h % h, v / h / h);
                let sum: u32 = (0..8).map(|k| level[(((2 * z + (k >> 2)) * n + 2 * y + (k >> 1 & 1)) * n + 2 * x + (k & 1)) * 4 + c] as u32).sum();
                *out = ((sum + 4) / 8) as u8;
            }
            data.extend_from_slice(&next);
            level = next;
            n = h;
            mips += 1;
        }
        let tex = d.create_texture_with_data(q, &wgpu::TextureDescriptor { label: None,
            size: wgpu::Extent3d { width: 96, height: 96, depth_or_array_layers: 96 }, mip_level_count: mips, sample_count: 1,
            dimension: wgpu::TextureDimension::D3, format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
        }, wgpu::util::TextureDataOrder::LayerMajor, &data).create_view(&Default::default());
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat, address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat, mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear, mipmap_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let ub = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });

        let vs = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(VS.into()) });
        let pipeline = |code: &str| {
            let fs = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Glsl {
                shader: code.to_owned().into(), stage: wgpu::naga::ShaderStage::Fragment, defines: Default::default() } });
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None, layout: None,
                vertex: wgpu::VertexState { module: &vs, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &fs, entry_point: Some("main"), compilation_options: Default::default(),
                    targets: &[Some(format.into())] }),
                multiview: None, cache: None })
        };
        let (lut_pipe, pipe) = (pipeline(&src.0), pipeline(&src.1));
        let uniform = || wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() };
        let lut_bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &lut_pipe.get_bind_group_layout(0),
            entries: &[uniform()] });
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0),
            entries: &[uniform(),
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&tex) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&lut) }] });
        Clouds { slice: std::cell::Cell::new(None), lut_key: std::cell::Cell::new([f32::NAN; 4]), pano_tex, back_tex, back, pano, sampler, lut, lut_pipe, lut_bind, pipe, bind, ub }
    }

    pub fn bake(&self, q: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, cam: [f64; 3], time: f64, sky: &Sky) {
        let sun = sky.sun;
        let t = transmit(sun[1], 2800.0);
        let col: [f32; 3] = std::array::from_fn(|c| (t[c] * sky.sun_e * sky.tint[c]) as f32);
        let (wd, speed) = (250f64.to_radians(), sky.wind * 14.0);
        let u: [f32; 16] = [sun[0] as f32, sun[1] as f32, sun[2] as f32, sky.sun_e as f32, col[0], col[1], col[2], time as f32,
            (-wd.sin() * speed) as f32, 0.0, (-wd.cos() * speed) as f32, sky.cover as f32,
            cam[0] as f32, cam[1].max(2.0) as f32, cam[2] as f32, 48.0];
        // 1/16 of the panorama per frame; uniforms stay frozen for a whole cycle so there are no seams.
        let (first, i) = (self.slice.get().is_none(), self.slice.get().unwrap_or(0));
        if i == 0 {
            q.write_buffer(&self.ub, 0, bytemuck::cast_slice(&u));
            let key = [u[13].max(300.0), u[0], u[1], u[3]];
            if self.lut_key.replace(key) != key { self.pass(enc, &self.lut, &self.lut_pipe, &self.lut_bind, None); }
        }
        let w = PW / SLICES;
        for s in if first { 0..SLICES } else { i..i + 1 } {
            self.pass(enc, &self.back, &self.pipe, &self.bind, Some((s * w, w)));
        }
        if first || i == SLICES - 1 {
            enc.copy_texture_to_texture(self.back_tex.as_image_copy(), self.pano_tex.as_image_copy(), self.pano_tex.size());
        }
        self.slice.set(Some(if first { 0 } else { (i + 1) % SLICES }));
    }

    /// Rebake the whole panorama on the next frame (after a settings change).
    pub fn reset(&self) { self.slice.set(None); }

    fn pass(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, pipe: &wgpu::RenderPipeline,
        bind: &wgpu::BindGroup, column: Option<(u32, u32)>) {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            ..Default::default() });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, bind, &[]);
        if let Some((x, w)) = column { pass.set_scissor_rect(x, 0, w, PH); }
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn original_cloud_glsl_is_valid() {
        use wgpu::naga::{front::glsl, valid, ShaderStage};
        let html = std::fs::read_to_string(std::env::var("RUNGO_HTML").expect("set RUNGO_HTML")).unwrap();
        let (a, b) = super::sources(&html);
        for code in [a, b] {
            let m = glsl::Frontend::default().parse(&glsl::Options::from(ShaderStage::Fragment), &code)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&code)));
            valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty()).validate(&m)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&code)));
        }
    }
}
