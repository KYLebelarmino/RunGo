//! Sun shadow maps (whole map + sharp one around the camera) and the two textures the water uses for foam.
use rungo_core::{sim::{self, in_light_box, light_matrix}, GX, GZ, SH, SW, TILE};
use wgpu::util::DeviceExt;

const SIZE: [u32; 2] = [2048, 4096]; // near, far
const NEAR_HALF: f64 = 400.0;

pub struct Shadows {
    pub maps: [wgpu::TextureView; 2], pub compare: wgpu::Sampler, pub shore: wgpu::TextureView, pub lace: wgpu::TextureView,
    pub matrices: [[f32; 16]; 2], pipe: wgpu::RenderPipeline, ubs: [wgpu::Buffer; 2], binds: [wgpu::BindGroup; 2],
    drawn: [[f64; 6]; 2], dirty: [bool; 2],
}

/// Where the shore grid sits in the world: origin and size in metres.
pub fn shore_rect() -> [f32; 4] { [GX as f32, GZ as f32, (SW * 16) as f32, (SH * 16) as f32] }

fn texture(d: &wgpu::Device, q: &wgpu::Queue, w: u32, h: u32, format: wgpu::TextureFormat, bpp: u32, data: &[u8]) -> wgpu::TextureView {
    d.create_texture_with_data(q, &wgpu::TextureDescriptor {
        label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
        dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
    }, wgpu::util::TextureDataOrder::LayerMajor, &data[..(w * h * bpp) as usize]).create_view(&Default::default())
}

impl Shadows {
    pub fn new(d: &wgpu::Device, q: &wgpu::Queue, shore: &[u8], mn: [f64; 3], mx: [f64; 3]) -> Self {
        let shader = d.create_shader_module(wgpu::include_wgsl!("shadow.wgsl"));
        let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Unorm16x4] }] },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth32Float, depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less, stencil: Default::default(),
                bias: wgpu::DepthBiasState { constant: 2, slope_scale: 2.0, clamp: 0.0 } }),
            multisample: Default::default(), fragment: None, multiview: None, cache: None,
        });
        let maps = SIZE.map(|n| d.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
        }).create_view(&Default::default()));
        // matrix, then the vertex decode offset and scale
        let ubs = [0, 1].map(|_| {
            let mut data = [0.0f32; 24];
            for c in 0..3 { data[16 + c] = mn[c] as f32; data[20 + c] = (mx[c] - mn[c]) as f32; }
            d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&data),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST })
        });
        let binds = [0, 1].map(|i: usize| d.create_bind_group(&wgpu::BindGroupDescriptor { label: None,
            layout: &pipe.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: ubs[i].as_entire_binding() }] }));
        let compare = d.create_sampler(&wgpu::SamplerDescriptor { compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        Shadows {
            maps, compare,
            shore: texture(d, q, SW as u32, SH as u32, wgpu::TextureFormat::R8Unorm, 1, shore),
            lace: texture(d, q, sim::LACE as u32, sim::LACE as u32, wgpu::TextureFormat::Rgba8Unorm, 4, &sim::bake_lace()),
            matrices: [[0.0; 16]; 2], pipe, ubs, binds, drawn: [[f64::NAN; 6]; 2], dirty: [false; 2],
        }
    }

    /// Decide which maps are stale. The far one follows the sun, the near one the camera too.
    pub fn plan(&mut self, q: &wgpu::Queue, sun: [f64; 3], cam: [f64; 2], mn: [f64; 3], mx: [f64; 3]) {
        let snap = |v: f64| (v / 100.0).round() * 100.0;
        let mid = [(mn[0] + mx[0]) / 2.0, 0.0, (mn[2] + mx[2]) / 2.0];
        let half = (mx[0] - mn[0]).hypot(mx[2] - mn[2]) / 2.0;
        let boxes = [([snap(cam[0]), 0.0, snap(cam[1])], NEAR_HALF, 8000.0), (mid, half, half + 3000.0)];
        for (i, (centre, half, range)) in boxes.into_iter().enumerate() {
            let key = [sun[0], sun[1], sun[2], centre[0], centre[2], half];
            self.dirty[i] = self.drawn[i] != key;
            if !self.dirty[i] { continue; }
            self.drawn[i] = key;
            self.matrices[i] = light_matrix(sun, centre, half, range);
            q.write_buffer(&self.ubs[i], 0, bytemuck::cast_slice(&self.matrices[i]));
        }
    }

    /// Redraw the stale maps.
    pub fn render(&self, enc: &mut wgpu::CommandEncoder, tiles: &[f64], vb: &wgpu::Buffer, ib: &wgpu::Buffer) {
        for i in 0..2 {
            if !self.dirty[i] { continue; }
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &self.maps[i],
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipe);
            pass.set_bind_group(0, &self.binds[i], &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            for t in tiles.chunks(TILE) {
                if t[2] != 0.0 || !in_light_box(&self.matrices[i], [t[3], t[4], t[5]], [t[6], t[7], t[8]]) { continue; }
                // full mesh close up, coarse mesh for the whole-map one
                let (first, count) = if i == 1 && t[11] > 0.0 { (t[10] as u32, t[11] as u32) } else { (t[0] as u32, t[1] as u32) };
                pass.draw_indexed(first..first + count, 0, 0..1);
            }
        }
    }
}
