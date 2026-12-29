//! RunGo stage 1: terrain on Vulkan (wgpu). Keys: WASD, Space, Q/E, Shift, F = fly, arrows = look.
mod clouds;
mod occlusion;
use base64::Engine;
use rungo_core::{sim::{go_sea, split_water, vertex_normals}, *};
use std::{collections::{HashMap, HashSet}, io::Read, sync::Arc, time::Instant};
use wgpu::util::DeviceExt;
use winit::{application::ApplicationHandler, event::{ElementState, TouchPhase, WindowEvent}, event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey}, window::{Window, WindowId}};

struct Map { w: World, pos: Vec<u16>, idx: Vec<u32>, tiles: Vec<f64>, mn: [f64; 3], mx: [f64; 3], noise: Vec<u8>, glsl: (String, String), ground: Vec<u16>, normals: Vec<i8> }

fn block<'a>(html: &'a str, id: &str) -> &'a str {
    let at = html.find(&format!("<script id=\"{id}\"")).expect("missing block");
    let s = &html[at + html[at..].find('>').unwrap() + 1..];
    s[..s.find("</script>").unwrap()].trim()
}
fn unzip(b64: &str) -> Vec<u8> {
    let z = base64::engine::general_purpose::STANDARD.decode(b64).expect("bad base64");
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(&z[..]).read_to_end(&mut out).expect("bad gzip");
    out
}
fn load(html: &str) -> Map {
    let meta: serde_json::Value = serde_json::from_str(block(&html, "meta")).unwrap();
    let num = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0);
    let v3 = |k: &str| [num(&meta[k][0]), num(&meta[k][1]), num(&meta[k][2])];
    let (mn, mx) = (v3("mn"), v3("mx"));
    let tiles: Vec<f64> = meta["tiles"].as_array().unwrap().iter().flat_map(|t| (0..TILE).map(move |i| num(&t[i]))).collect();
    let (pos, mut idx) = decode_mesh(&unzip(block(&html, "mesh")), num(&meta["nv"]) as usize, num(&meta["ni"]) as usize);
    let ground: Vec<u16> = unzip(block(&html, "ground")).chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let heights = heights_from_tiles(&pos, &idx, &tiles, mn, mx);
    let w = World { heights, shore: build_shore(&ground), wave_t: 40.0, rough: 1.0 };
    let normals = vertex_normals(&pos, &idx, &tiles, mn, mx);
    // water is one map-sized mesh; in pieces it can be culled like the land
    let tiles = split_water(&pos, &mut idx, &tiles, mn, mx, 1500.0);
    let noise = base64::engine::general_purpose::STANDARD.decode(block(&html, "noise")).expect("bad noise");
    Map { w, pos, idx, tiles, mn, mx, noise, glsl: clouds::sources(&html), ground, normals }
}

struct Gpu {
    window: Arc<Window>, surface: wgpu::Surface<'static>, device: wgpu::Device, queue: wgpu::Queue,
    cfg: wgpu::SurfaceConfiguration, depth: wgpu::TextureView, pipe: wgpu::RenderPipeline, sky: wgpu::RenderPipeline, sky_bind: wgpu::BindGroup, mirror: wgpu::RenderPipeline, mirror_bind: wgpu::BindGroup, cl: clouds::Clouds, occ: occlusion::Occlusion, scene: wgpu::TextureView, blit: wgpu::RenderPipeline, blit_bind: wgpu::BindGroup, hud: wgpu::RenderPipeline, hud_bind: wgpu::BindGroup, refl: wgpu::TextureView,
    vb: wgpu::Buffer, nb: wgpu::Buffer, ib: wgpu::Buffer, ub: wgpu::Buffer, bind: wgpu::BindGroup,
}

/// The 3D scene is drawn at no more than this many pixels, then upscaled (the web version does the same).
/// Raise it for a sharper picture, lower it for more speed.
const MAX_PIXELS: f64 = 1.4e6;

fn render_cfg(c: &wgpu::SurfaceConfiguration) -> wgpu::SurfaceConfiguration {
    let k = (MAX_PIXELS / (c.width as f64 * c.height as f64)).sqrt().min(1.0);
    let mut r = c.clone();
    r.width = ((c.width as f64 * k).round() as u32).max(1);
    r.height = ((c.height as f64 * k).round() as u32).max(1);
    r
}

/// Colour target of the scene, plus the bind group that upscales it to the screen.
fn scene_target(d: &wgpu::Device, c: &wgpu::SurfaceConfiguration, blit: &wgpu::RenderPipeline, cl: &clouds::Clouds)
    -> (wgpu::TextureView, wgpu::BindGroup) {
    let view = d.create_texture(&wgpu::TextureDescriptor {
        label: None, size: wgpu::Extent3d { width: c.width, height: c.height, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: c.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
    }).create_view(&Default::default());
    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &blit.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&cl.sampler) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&view) }] });
    (view, bind)
}

/// Offscreen target for the mirrored terrain, plus the bind group that reads it.
fn reflection(d: &wgpu::Device, c: &wgpu::SurfaceConfiguration, pipe: &wgpu::RenderPipeline, ub: &wgpu::Buffer, cl: &clouds::Clouds)
    -> (wgpu::TextureView, wgpu::BindGroup) {
    let view = d.create_texture(&wgpu::TextureDescriptor {
        label: None, size: wgpu::Extent3d { width: c.width, height: c.height, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: c.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
    }).create_view(&Default::default());
    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&cl.pano) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&cl.sampler) }] });
    (view, bind)
}

fn depth_view(d: &wgpu::Device, c: &wgpu::SurfaceConfiguration) -> wgpu::TextureView {
    d.create_texture(&wgpu::TextureDescriptor {
        label: None, size: wgpu::Extent3d { width: c.width, height: c.height, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float, usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[],
    }).create_view(&Default::default())
}

async fn init(window: Arc<Window>, map: &Map) -> Gpu {
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN, ..Default::default() });
    let surface = inst.create_surface(window.clone()).unwrap();
    let adapter = inst.request_adapter(&wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() })
        .await.expect("no Vulkan adapter");
    let (device, queue) = adapter.request_device(&Default::default(), None).await.unwrap();
    let size = window.inner_size();
    let mut cfg = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).unwrap();
    if let Some(f) = surface.get_capabilities(&adapter).formats.into_iter().find(|f| f.is_srgb()) { cfg.format = f; }
    surface.configure(&device, &cfg);
    let buf = |data: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: data, usage });
    let packed: Vec<u16> = map.pos.chunks(3).flat_map(|p| [p[0], p[1], p[2], 0]).collect();
    let vb = buf(bytemuck::cast_slice(&packed), wgpu::BufferUsages::VERTEX);
    let nb = buf(bytemuck::cast_slice(&map.normals), wgpu::BufferUsages::VERTEX);
    let ib = buf(bytemuck::cast_slice(&map.idx), wgpu::BufferUsages::INDEX);
    let ub = buf(&[0u8; 160], wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
    let shader = device.create_shader_module(wgpu::include_wgsl!("terrain.wgsl"));
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(),
            buffers: &[wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Unorm16x4] },
                wgpu::VertexBufferLayout { array_stride: 4, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![1 => Snorm8x4] }] },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth32Float, depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Less, stencil: Default::default(), bias: Default::default() }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"), compilation_options: Default::default(),
            targets: &[Some(cfg.format.into())] }),
        multiview: None, cache: None,
    });
    let mirror = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(),
            buffers: &[wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Unorm16x4] },
                wgpu::VertexBufferLayout { array_stride: 4, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![1 => Snorm8x4] }] },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth32Float, depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Less, stencil: Default::default(), bias: Default::default() }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("mirror_fs"), compilation_options: Default::default(),
            targets: &[Some(cfg.format.into())] }),
        multiview: None, cache: None,
    });
    let sky = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("sky_vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth32Float, depth_write_enabled: false,
            depth_compare: wgpu::CompareFunction::LessEqual, stencil: Default::default(), bias: Default::default() }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("sky_fs"), compilation_options: Default::default(),
            targets: &[Some(cfg.format.into())] }),
        multiview: None, cache: None,
    });
    let cl = clouds::Clouds::new(&device, &queue, &map.noise, &map.glsl);
    let sky_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &sky.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&cl.pano) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&cl.sampler) }] });
    let mirror_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &mirror.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }] });
    let hud = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("sky_vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("hud_fs"), compilation_options: Default::default(),
            targets: &[Some(cfg.format.into())] }),
        multiview: None, cache: None,
    });
    let blit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("sky_vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("blit_fs"), compilation_options: Default::default(),
            targets: &[Some(cfg.format.into())] }),
        multiview: None, cache: None,
    });
    let hud_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &hud.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }] });
    let rc = render_cfg(&cfg);
    let depth = depth_view(&device, &rc);
    let (refl, bind) = reflection(&device, &rc, &pipe, &ub, &cl);
    let (scene, blit_bind) = scene_target(&device, &rc, &blit, &cl);
    let bounds: Vec<f32> = map.tiles.chunks(TILE).flat_map(|t| t[3..9].iter().map(|&v| v as f32)).collect();
    let occ = occlusion::Occlusion::new(&device, cfg.format, &ub, &bounds);
    Gpu { occ, scene, blit, blit_bind, hud, hud_bind, cl, mirror_bind, mirror, refl, sky, sky_bind, window, surface, device, queue, cfg, depth, pipe, vb, nb, ib, ub, bind }
}

struct App { map: Map, p: Player, gpu: Option<Gpu>, keys: HashSet<KeyCode>, last: Instant, fps: (u32, f64), shown: f32,
    /// finger id -> (start, current) position
    touch: HashMap<u64, ((f64, f64), (f64, f64))> }

impl App {
    fn draw(&mut self) {
        let Some(g) = &mut self.gpu else { return };
        let dt = self.last.elapsed().as_secs_f64().min(0.1);
        self.fps = (self.fps.0 + 1, self.fps.1 + self.last.elapsed().as_secs_f64());
        if self.fps.1 >= 0.5 {
            self.shown = (self.fps.0 as f64 / self.fps.1) as f32;
            g.window.set_title(&format!("RunGo Vulkan | {:.0} FPS", self.shown));
            self.fps = (0, 0.0);
        }
        self.last = Instant::now();
        let k = |c| self.keys.contains(&c) as i32 as f64;
        use KeyCode::*;
        self.p.yaw += (k(ArrowRight) - k(ArrowLeft)) * 1.8 * dt;
        self.p.pitch = (self.p.pitch + (k(ArrowUp) - k(ArrowDown)) * 1.2 * dt).clamp(-1.5, 1.45);
        let mut inp = Input { move_x: k(KeyD) - k(KeyA), move_y: k(KeyW) - k(KeyS), up: (k(KeyE) + k(Space)).min(1.0) - k(KeyQ),
            jump: k(Space) > 0.0, running: k(ShiftLeft) > 0.0 };
        // left half = joystick; right edge: middle = up, bottom = down; elsewhere on the right = look
        let (w, h) = (g.cfg.width as f64, g.cfg.height as f64);
        for (start, now) in self.touch.values() {
            if start.0 < w * 0.5 {
                inp.move_x = ((now.0 - start.0) / (h * 0.12)).clamp(-1.0, 1.0);
                inp.move_y = ((start.1 - now.1) / (h * 0.12)).clamp(-1.0, 1.0);
            } else if start.0 > w * 0.85 && start.1 > h * 0.33 {
                if start.1 < h * 0.66 { inp.up = 1.0; inp.jump = true; } else { inp.up = -1.0; }
            }
        }
        self.map.w.wave_t += dt;
        self.p.walk(&self.map.w, inp, dt);
        let vp = view_proj(&self.p, g.cfg.width as f64 / g.cfg.height as f64);
        let mut u = [0.0f32; 40];
        u[..16].copy_from_slice(&vp);
        for c in 0..3 { u[16 + c] = self.map.mn[c] as f32; u[20 + c] = (self.map.mx[c] - self.map.mn[c]) as f32; }
        let (sy, cy) = self.p.yaw.sin_cos();
        let (sp, cp) = self.p.pitch.sin_cos();
        let kx = g.cfg.width as f64 / g.cfg.height as f64 / 1.5;
        let cam = [self.p.px, self.p.alt, self.p.pz, self.map.w.wave_t,
            cy * kx, 0.0, -sy * kx, 0.0,
            -sy * sp / 1.5, cp / 1.5, -cy * sp / 1.5, 0.0,
            sy * cp, sp, cy * cp, 0.0];
        for (d, s) in u[24..].iter_mut().zip(cam) { *d = s as f32; }
        u[39] = self.shown;
        g.queue.write_buffer(&g.ub, 0, bytemuck::cast_slice(&u));
        // nearest tiles first, so hidden pixels are rejected before shading
        let mut order: Vec<(f64, usize, &[f64])> = self.map.tiles.chunks(TILE).enumerate().map(|(id, t)| {
            let dx = (t[3] - self.p.px).max(self.p.px - t[6]).max(0.0);
            let dz = (t[5] - self.p.pz).max(self.p.pz - t[8]).max(0.0);
            (dx * dx + dz * dz, id, t)
        }).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        g.occ.update(&g.device, [self.p.px, self.p.alt, self.p.pz]);
        let Ok(frame) = g.surface.get_current_texture() else { g.surface.configure(&g.device, &g.cfg); return };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = g.device.create_command_encoder(&Default::default());
        g.cl.bake(&g.queue, &mut enc, [self.p.px, self.p.h, self.p.pz], self.map.w.wave_t);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &g.refl, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &g.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                ..Default::default()
            });
            pass.set_pipeline(&g.mirror);
            pass.set_bind_group(0, &g.mirror_bind, &[]);
            pass.set_vertex_buffer(0, g.vb.slice(..));
            pass.set_vertex_buffer(1, g.nb.slice(..));
            pass.set_index_buffer(g.ib.slice(..), wgpu::IndexFormat::Uint32);
            // no land reflection from high up (same cut-off as the web version); the pass still clears
            if self.p.h < 700.0 {
                for &(_, _, t) in &order {
                    let (first, count, water) = tile_draw(t, &self.p);
                    if water || !visible(t, &vp, true) { continue; }
                    // coarse mesh where the tile has one: the reflection is broken up by waves anyway
                    let (first, count) = if t[11] > 0.0 { (t[10] as u32, t[11] as u32) } else { (first, count) };
                    pass.draw_indexed(first..first + count, 0, 2..3);
                }
            }
        }
        let mut queried = Vec::new();
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                occlusion_query_set: Some(&g.occ.set),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &g.scene, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.35, g: 0.55, b: 0.8, a: 1.0 }), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &g.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                ..Default::default()
            });
            pass.set_pipeline(&g.pipe);
            pass.set_bind_group(0, &g.bind, &[]);
            pass.set_vertex_buffer(0, g.vb.slice(..));
            pass.set_vertex_buffer(1, g.nb.slice(..));
            pass.set_index_buffer(g.ib.slice(..), wgpu::IndexFormat::Uint32);
            let ask = g.occ.idle();
            for &(near, id, t) in &order {
                if !visible(t, &vp, false) { continue; }
                // close tiles are always drawn (the camera can be inside their box)
                let close = near < 100.0 * 100.0;
                if ask && !close { queried.push(id); }
                if !close && g.occ.hidden(id) { continue; }
                let (first, count, water) = tile_draw(t, &self.p);
                let i = water as u32;
                pass.draw_indexed(first..first + count, 0, i..i + 1);
            }
            g.occ.query(&mut pass, &queried);
            pass.set_pipeline(&g.sky);
            pass.set_bind_group(0, &g.sky_bind, &[]);
            pass.draw(0..3, 0..1);
        }
        g.occ.resolve(&mut enc, queried);
        {
            // upscale to the screen, then the FPS meter at full resolution
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            pass.set_pipeline(&g.blit);
            pass.set_bind_group(0, &g.blit_bind, &[]);
            pass.draw(0..3, 0..1);
            pass.set_pipeline(&g.hud);
            pass.set_bind_group(0, &g.hud_bind, &[]);
            pass.draw(0..3, 0..1);
        }
        g.queue.submit([enc.finish()]);
        g.occ.map();
        frame.present();
        g.window.request_redraw();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let w = Arc::new(el.create_window(Window::default_attributes().with_title("RunGo Vulkan")).unwrap());
        self.gpu = Some(pollster::block_on(init(w.clone(), &self.map)));
        self.last = Instant::now();
        w.request_redraw();
    }
    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.gpu = None; // Android destroys the surface in the background
        self.touch.clear();
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        match e {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => if let Some(g) = &mut self.gpu {
                if s.width > 0 && s.height > 0 {
                    g.cfg.width = s.width;
                    g.cfg.height = s.height;
                    g.surface.configure(&g.device, &g.cfg);
                    let rc = render_cfg(&g.cfg);
                    g.depth = depth_view(&g.device, &rc);
                    (g.refl, g.bind) = reflection(&g.device, &rc, &g.pipe, &g.ub, &g.cl);
                    (g.scene, g.blit_bind) = scene_target(&g.device, &rc, &g.blit, &g.cl);
                }
            },
            WindowEvent::KeyboardInput { event, .. } => if let PhysicalKey::Code(c) = event.physical_key {
                if event.state == ElementState::Pressed {
                    if c == KeyCode::KeyF && !event.repeat { let on = !self.p.flying; self.p.set_fly(&self.map.w, on); }
                    if c == KeyCode::KeyG && !event.repeat { go_sea(&mut self.p, &self.map.w, &self.map.ground, 200.0); }
                    self.keys.insert(c);
                } else {
                    self.keys.remove(&c);
                }
            },
            WindowEvent::Touch(t) => {
                let at = (t.location.x, t.location.y);
                match t.phase {
                    TouchPhase::Started => {
                        if let Some(g) = &self.gpu {
                            // top-left corner: go to the sea
                            if at.0 < g.cfg.width as f64 * 0.15 && at.1 < g.cfg.height as f64 * 0.33 {
                                go_sea(&mut self.p, &self.map.w, &self.map.ground, 200.0);
                                return;
                            }
                            if at.0 > g.cfg.width as f64 * 0.85 && at.1 < g.cfg.height as f64 * 0.33 {
                                let on = !self.p.flying;
                                self.p.set_fly(&self.map.w, on);
                            }
                        }
                        self.touch.insert(t.id, (at, at));
                    }
                    TouchPhase::Moved => if let (Some(f), Some(g)) = (self.touch.get_mut(&t.id), &self.gpu) {
                        let (w, k) = (g.cfg.width as f64, 1.3 / g.cfg.height as f64);
                        if f.0 .0 >= w * 0.5 && f.0 .0 <= w * 0.85 {
                            self.p.yaw += (at.0 - f.1 .0) * k;
                            self.p.pitch = (self.p.pitch - (at.1 - f.1 .1) * k).clamp(-1.5, 1.45);
                        }
                        f.1 = at;
                    },
                    _ => { self.touch.remove(&t.id); }
                }
            }
            WindowEvent::RedrawRequested => self.draw(),
            _ => {}
        }
    }
}

fn run(event_loop: EventLoop<()>, html: &str) {
    let mut app = App { map: load(html), p: spawn(), gpu: None, keys: HashSet::new(), last: Instant::now(),
        fps: (0, 0.0), shown: 0.0, touch: HashMap::new() };
    event_loop.run_app(&mut app).unwrap();
}

pub fn run_desktop() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "web/living-sky-map.html".into());
    let html = std::fs::read_to_string(path).expect("cannot read living-sky-map.html");
    run(EventLoop::new().unwrap(), &html);
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    let event_loop = EventLoop::builder().with_android_app(app).build().unwrap();
    run(event_loop, include_str!("../../data/living-sky-map.html"));
}
