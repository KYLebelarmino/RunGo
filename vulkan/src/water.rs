//! The camera-following water grid and the final (post-processing) passes.
use crate::{clouds, shadow, HDR};
use wgpu::util::DeviceExt;

/// Half width of the displaced water around the camera, in metres.
pub const RADIUS: f64 = 400.0;
const N: i32 = 80;

pub struct Water { pub grid: wgpu::RenderPipeline, pub flat: wgpu::RenderPipeline, pub bind: [wgpu::BindGroup; 2], vb: wgpu::Buffer,
    ib: wgpu::Buffer, count: u32 }

/// Bind groups for (grid, flat water). Their layouts differ because the shaders use different bindings.
pub fn bind(d: &wgpu::Device, grid: &wgpu::RenderPipeline, flat: &wgpu::RenderPipeline, refl: &wgpu::TextureView, ub: &wgpu::Buffer,
    cl: &clouds::Clouds, sh: &shadow::Shadows) -> [wgpu::BindGroup; 2] {
    [grid, flat].map(|pipe| d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(refl) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&cl.pano) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&cl.sampler) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&sh.maps[0]) },
            wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&sh.maps[1]) },
            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&sh.compare) },
            wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(&sh.shore) },
            wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(&sh.lace) }] }))
}

impl Water {
    pub fn new(d: &wgpu::Device, shader: &wgpu::ShaderModule, refl: &wgpu::TextureView, ub: &wgpu::Buffer, cl: &clouds::Clouds,
        sh: &shadow::Shadows) -> Self {
        let pipeline = |vs: &str, fs: &str, buffers: &[wgpu::VertexBufferLayout]| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: None,
            vertex: wgpu::VertexState { module: shader, entry_point: Some(vs), compilation_options: Default::default(), buffers },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth32Float, depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: shader, entry_point: Some(fs), compilation_options: Default::default(),
                targets: &[Some(HDR.into())] }),
            multiview: None, cache: None,
        });
        let grid = pipeline("grid_vs", "grid_fs", &[wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x2] }]);
        let flat = pipeline("vs", "water_fs", &[wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Unorm16x4] },
            wgpu::VertexBufferLayout { array_stride: 4, step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![1 => Snorm8x4] }]);
        // fine near the camera, coarse toward the rim
        let along = |i: i32| {
            let s = i as f64 / N as f64;
            (RADIUS * (0.15 * s + 0.85 * s * s * s)) as f32
        };
        let verts: Vec<f32> = (-N..=N).flat_map(|k| (-N..=N).flat_map(move |i| [along(i), along(k)])).collect();
        let row = (2 * N + 1) as u32;
        let idx: Vec<u32> = (0..row - 1).flat_map(|k| (0..row - 1).flat_map(move |i| {
            let a = k * row + i;
            [a, a + row, a + 1, a + 1, a + row, a + row + 1]
        })).collect();
        let buf = |data: &[u8], usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: data, usage });
        let bind = bind(d, &grid, &flat, refl, ub, cl, sh);
        Water { vb: buf(bytemuck::cast_slice(&verts), wgpu::BufferUsages::VERTEX), ib: buf(bytemuck::cast_slice(&idx), wgpu::BufferUsages::INDEX),
            count: idx.len() as u32, grid, flat, bind }
    }

    /// Leaves the grid's own buffers bound, so draw it after the map.
    pub fn draw_grid(&self, pass: &mut wgpu::RenderPass) {
        pass.set_pipeline(&self.grid);
        pass.set_bind_group(0, &self.bind[0], &[]);
        pass.set_vertex_buffer(0, self.vb.slice(..));
        pass.set_index_buffer(self.ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.count, 0, 0..1);
    }
}

/// HDR scene, two bloom levels and the pass that puts them on screen.
pub struct Post { pub scene: wgpu::TextureView, bloom: [wgpu::TextureView; 2], down: wgpu::RenderPipeline, last: wgpu::RenderPipeline,
    down_bind: [wgpu::BindGroup; 2], last_bind: wgpu::BindGroup }

fn pipeline(d: &wgpu::Device, shader: &wgpu::ShaderModule, fs: &str, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: None,
        vertex: wgpu::VertexState { module: shader, entry_point: Some("sky_vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: shader, entry_point: Some(fs), compilation_options: Default::default(),
            targets: &[Some(format.into())] }),
        multiview: None, cache: None,
    })
}

fn tex(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }
}

type Targets = (wgpu::TextureView, [wgpu::TextureView; 2], [wgpu::BindGroup; 2], wgpu::BindGroup);

fn targets(d: &wgpu::Device, c: &wgpu::SurfaceConfiguration, down: &wgpu::RenderPipeline, last: &wgpu::RenderPipeline,
    cl: &clouds::Clouds, ub: &wgpu::Buffer) -> Targets {
    let target = |div: u32| d.create_texture(&wgpu::TextureDescriptor {
        label: None, size: wgpu::Extent3d { width: (c.width / div).max(1), height: (c.height / div).max(1), depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: HDR,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
    }).create_view(&Default::default());
    let (scene, a, b) = (target(1), target(4), target(8));
    let sampler = || wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&cl.sampler) };
    let down_bind = [&scene, &a].map(|src| d.create_bind_group(&wgpu::BindGroupDescriptor { label: None,
        layout: &down.get_bind_group_layout(0), entries: &[sampler(), tex(4, src)] }));
    let last_bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &last.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }, sampler(), tex(4, &scene), tex(10, &a), tex(11, &b)] });
    (scene, [a, b], down_bind, last_bind)
}

impl Post {
    pub fn new(d: &wgpu::Device, shader: &wgpu::ShaderModule, screen: wgpu::TextureFormat, c: &wgpu::SurfaceConfiguration,
        cl: &clouds::Clouds, ub: &wgpu::Buffer) -> Self {
        let (down, last) = (pipeline(d, shader, "down_fs", HDR), pipeline(d, shader, "blit_fs", screen));
        let (scene, bloom, down_bind, last_bind) = targets(d, c, &down, &last, cl, ub);
        Post { scene, bloom, down, last, down_bind, last_bind }
    }

    pub fn resize(&mut self, d: &wgpu::Device, c: &wgpu::SurfaceConfiguration, cl: &clouds::Clouds, ub: &wgpu::Buffer) {
        (self.scene, self.bloom, self.down_bind, self.last_bind) = targets(d, c, &self.down, &self.last, cl, ub);
    }

    pub fn bloom(&self, enc: &mut wgpu::CommandEncoder) {
        for (view, bind) in self.bloom.iter().zip(&self.down_bind) {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            pass.set_pipeline(&self.down);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    pub fn finish(&self, pass: &mut wgpu::RenderPass) {
        pass.set_pipeline(&self.last);
        pass.set_bind_group(0, &self.last_bind, &[]);
        pass.draw(0..3, 0..1);
    }
}
