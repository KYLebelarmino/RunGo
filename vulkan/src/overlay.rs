//! Draws the quads from `rungo_core::ui`.
use rungo_core::ui::Quad;

const MAX: usize = 4096;

pub struct Overlay { pipe: wgpu::RenderPipeline, bind: wgpu::BindGroup, screen: wgpu::Buffer, quads: wgpu::Buffer, count: u32 }

impl Overlay {
    pub fn new(d: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = d.create_shader_module(wgpu::include_wgsl!("ui.wgsl"));
        let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout { array_stride: 36, step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32] }] },
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })] }),
            multiview: None, cache: None,
        });
        let buffer = |size, usage| d.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false });
        let screen = buffer(16, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let quads = buffer(MAX as u64 * 36, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST);
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: screen.as_entire_binding() }] });
        Overlay { pipe, bind, screen, quads, count: 0 }
    }

    pub fn upload(&mut self, q: &wgpu::Queue, size: (u32, u32), quads: &[Quad]) {
        let data: Vec<f32> = quads.iter().take(MAX).flat_map(|k| {
            let (r, c) = (k.rect, k.color);
            [r[0], r[1], r[2], r[3], c[0], c[1], c[2], c[3], k.round]
        }).collect();
        self.count = (data.len() / 9) as u32;
        q.write_buffer(&self.screen, 0, bytemuck::cast_slice(&[size.0 as f32, size.1 as f32, 0.0, 0.0]));
        q.write_buffer(&self.quads, 0, bytemuck::cast_slice(&data));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_vertex_buffer(0, self.quads.slice(..));
        pass.draw(0..6, 0..self.count);
    }
}
