//! Hardware occlusion queries: a tile whose box had no visible pixel is skipped until it shows again.
//! Results arrive a frame or two late, so a tile is hidden only after two empty results in a row.
use std::sync::{atomic::{AtomicU8, Ordering}, Arc};
use wgpu::util::DeviceExt;

const IDLE: u8 = 0;
const PENDING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

pub struct Occlusion {
    pub set: wgpu::QuerySet, pipe: wgpu::RenderPipeline, bind: wgpu::BindGroup, boxes: wgpu::Buffer,
    resolve: wgpu::Buffer, read: wgpu::Buffer, state: Arc<AtomicU8>,
    ids: Vec<usize>, miss: Vec<u8>, last: [f64; 3], copied: bool,
}

impl Occlusion {
    /// `bounds` = min xyz, max xyz per tile; `ub` starts with the view-projection matrix.
    pub fn new(d: &wgpu::Device, format: wgpu::TextureFormat, ub: &wgpu::Buffer, bounds: &[f32]) -> Self {
        let n = bounds.len() / 6;
        let shader = d.create_shader_module(wgpu::include_wgsl!("box.wgsl"));
        let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout { array_stride: 24, step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3] }] },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth32Float, depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual, stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::empty() })] }),
            multiview: None, cache: None,
        });
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }] });
        let boxes = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(bounds),
            usage: wgpu::BufferUsages::VERTEX });
        let buffer = |usage| d.create_buffer(&wgpu::BufferDescriptor { label: None, size: n as u64 * 8, usage, mapped_at_creation: false });
        Occlusion {
            set: d.create_query_set(&wgpu::QuerySetDescriptor { label: None, ty: wgpu::QueryType::Occlusion, count: n as u32 }),
            pipe, bind, boxes,
            resolve: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            state: Arc::new(AtomicU8::new(IDLE)), ids: Vec::new(), miss: vec![0; n], last: [0.0; 3], copied: false,
        }
    }

    /// Collect finished results. Call once at the start of a frame.
    pub fn update(&mut self, d: &wgpu::Device, eye: [f64; 3]) {
        let _ = d.poll(wgpu::Maintain::Poll);
        match self.state.load(Ordering::Acquire) {
            READY => {
                {
                    let data = self.read.slice(..self.ids.len() as u64 * 8).get_mapped_range();
                    for (&id, samples) in self.ids.iter().zip(data.chunks_exact(8)) {
                        self.miss[id] = if samples.iter().all(|&b| b == 0) { self.miss[id].saturating_add(1) } else { 0 };
                    }
                }
                self.read.unmap();
                self.state.store(IDLE, Ordering::Release);
            }
            FAILED => self.state.store(IDLE, Ordering::Release),
            _ => {}
        }
        // after a teleport the old results mean nothing
        let jump: f64 = (0..3).map(|c| (eye[c] - self.last[c]).powi(2)).sum();
        if jump > 50.0 * 50.0 { self.miss.fill(0); }
        self.last = eye;
    }

    pub fn hidden(&self, id: usize) -> bool { self.miss[id] >= 2 }
    pub fn idle(&self) -> bool { self.state.load(Ordering::Acquire) == IDLE }

    /// Draw one box per id inside the main pass, after the terrain.
    pub fn query(&self, pass: &mut wgpu::RenderPass, ids: &[usize]) {
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_vertex_buffer(0, self.boxes.slice(..));
        for (q, &id) in ids.iter().enumerate() {
            pass.begin_occlusion_query(q as u32);
            pass.draw(0..36, id as u32..id as u32 + 1);
            pass.end_occlusion_query();
        }
    }

    /// After the pass: copy the results out. `ids` are the ones given to `query`.
    pub fn resolve(&mut self, enc: &mut wgpu::CommandEncoder, ids: Vec<usize>) {
        if ids.is_empty() { return; }
        // tiles that left the view start as visible when they come back
        let mut queried = vec![false; self.miss.len()];
        for &id in &ids { queried[id] = true; }
        for (m, q) in self.miss.iter_mut().zip(queried) { if !q { *m = 0; } }
        enc.resolve_query_set(&self.set, 0..ids.len() as u32, &self.resolve, 0);
        enc.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, ids.len() as u64 * 8);
        self.ids = ids;
        self.copied = true;
    }

    /// Call after `queue.submit`.
    pub fn map(&mut self) {
        if !std::mem::take(&mut self.copied) { return; }
        self.state.store(PENDING, Ordering::Release);
        let state = self.state.clone();
        self.read.slice(..self.ids.len() as u64 * 8).map_async(wgpu::MapMode::Read, move |r| {
            state.store(if r.is_ok() { READY } else { FAILED }, Ordering::Release);
        });
    }
}
