//! RunGo stage 1: terrain on Vulkan (wgpu). Keys: WASD, Space, Q/E, Shift, F = fly, arrows = look.
mod clouds;
mod live;
mod sound;
mod water;
mod occlusion;
mod overlay;
mod shadow;
use base64::Engine;
use rungo_core::{sim::{self, go_sea, split_water, vertex_normals}, ui, *};
use std::{collections::{HashMap, HashSet}, io::Read, sync::Arc, time::Instant};
use wgpu::util::DeviceExt;
use winit::{application::ApplicationHandler, event::{ElementState, TouchPhase, WindowEvent}, event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey}, window::{Window, WindowId}};

struct Map { w: World, pos: Vec<u16>, idx: Vec<u32>, tiles: Vec<f64>, mn: [f64; 3], mx: [f64; 3], noise: Vec<u8>, glsl: (String, String), shore: Vec<u8>, ground: Vec<u16>, normals: Vec<i8> }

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
    let shore = build_shore(&ground);
    let w = World { heights, shore: shore.clone(), wave_t: 40.0, rough: 1.0 };
    let normals = vertex_normals(&pos, &idx, &tiles, mn, mx);
    // water is one map-sized mesh; in pieces it can be culled like the land
    let tiles = split_water(&pos, &mut idx, &tiles, mn, mx, 1500.0);
    let noise = base64::engine::general_purpose::STANDARD.decode(block(&html, "noise")).expect("bad noise");
    Map { w, pos, idx, tiles, mn, mx, noise, glsl: clouds::sources(&html), shore, ground, normals }
}

struct Gpu {
    window: Arc<Window>, surface: wgpu::Surface<'static>, device: wgpu::Device, queue: wgpu::Queue,
    cfg: wgpu::SurfaceConfiguration, depth: wgpu::TextureView, pipe: wgpu::RenderPipeline, wet: water::Water, post: water::Post, sky: wgpu::RenderPipeline, sky_bind: wgpu::BindGroup, mirror: wgpu::RenderPipeline, mirror_bind: wgpu::BindGroup, cl: clouds::Clouds, sh: shadow::Shadows, overlay: overlay::Overlay, occ: occlusion::Occlusion, max_pixels: f64, refl: wgpu::TextureView,
    vb: wgpu::Buffer, nb: wgpu::Buffer, ib: wgpu::Buffer, ub: wgpu::Buffer, bind: wgpu::BindGroup,
}

/// The scene is rendered in linear HDR and tone mapped at the end.
pub(crate) const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Pixel limits of the 3D scene for the FAST, BALANCED and SHARP settings; it is upscaled to the screen.
const QUALITY: [f64; 3] = [1.0e6, 1.4e6, 1.0e9];

fn render_cfg(c: &wgpu::SurfaceConfiguration, max_pixels: f64) -> wgpu::SurfaceConfiguration {
    let k = (max_pixels / (c.width as f64 * c.height as f64)).sqrt().min(1.0);
    let mut r = c.clone();
    r.width = ((c.width as f64 * k).round() as u32).max(1);
    r.height = ((c.height as f64 * k).round() as u32).max(1);
    r
}

/// (Re)create everything whose size follows the render resolution.
fn retarget(g: &mut Gpu) {
    let rc = render_cfg(&g.cfg, g.max_pixels);
    g.depth = depth_view(&g.device, &rc);
    (g.refl, g.bind) = reflection(&g.device, &rc, &g.pipe, &g.ub, &g.cl, &g.sh);
    g.wet.bind = water::bind(&g.device, &g.wet.grid, &g.wet.flat, &g.refl, &g.ub, &g.cl, &g.sh);
    g.post.resize(&g.device, &rc, &g.cl, &g.ub);
}

/// What a finger is doing.
#[derive(Clone, Copy)]
enum Finger { Stick([f32; 2], [f32; 2]), Look([f32; 2]), Hold(ui::Action), Done }

/// Sun, sky and terrain light for the TIME and CLOUDS settings.
fn scene_light(sel: &[usize; ui::N], weather: &sim::Weather, time: f64) -> (clouds::Sky, [f32; 12]) {
    let rad = std::f64::consts::PI / 180.0;
    let dir = |el: f64, az: f64| [(el * rad).cos() * (az * rad).sin(), (el * rad).sin(), (el * rad).cos() * (az * rad).cos()];
    // DAY is the look the app always had
    let (mut sun, mut sun_e, mut tint, mut exposure) = (dir(35.0, 28.0), 20.0, [1.0; 3], 0.35);
    let mut terrain = [0.42, 0.7, 0.58];
    let (mut lit, mut ambient) = ([1.0f64; 3], 0.35);
    if sel[ui::TIME] > 0 {
        let (_, el, az) = sim::TIMES[sel[ui::TIME] - 1];
        let l = sim::light((el, az), (26.0, az + 10.0), 0.42);
        (sun, sun_e, tint, exposure, terrain) = (l.dir, l.sun_e, l.tint, 0.5 * l.exposure, l.dir);
        if l.moonlit {
            (lit, ambient) = ([0.10, 0.14, 0.24], 0.06);
        } else {
            let (now, day) = (clouds::transmit(l.dir[1], 300.0), clouds::transmit((35.0 * rad).sin(), 300.0));
            lit = std::array::from_fn(|c| (now[c] / day[c]).clamp(0.0, 1.2));
            ambient = 0.12 + 0.23 * (el / 35.0).clamp(0.0, 1.0);
        }
    }
    let sky = clouds::Sky { sun, sun_e, tint, cover: weather.cover, wind: weather.wind };
    // under a full cover only a little direct sun is left
    let over = weather.overcast();
    lit = lit.map(|c| c * (1.0 - 0.85 * over));
    // lightning: a short double flash every few seconds of a storm
    let beat = (time / 7.0).fract() * 7.0;
    if weather.storm > 0.5 && (beat < 0.08 || (0.18..0.24).contains(&beat)) { exposure *= 3.0; ambient += 0.7; }
    let night = if sel[ui::TIME] > 0 { sim::light((sim::TIMES[sel[ui::TIME] - 1].1, 0.0), (26.0, 0.0), 0.42).night } else { 0.0 };
    let fog = weather.fog * 0.0032 + weather.rain * 0.0004;
    let moon = if night > 0.0 { 1.0 } else { 0.0 };
    let u = [terrain[0], terrain[1], terrain[2], exposure, lit[0], lit[1], lit[2], ambient, fog, weather.rain, night, moon]
        .map(|v| v as f32);
    (sky, u)
}

/// Offscreen target for the mirrored terrain, plus the land pipeline's bind group.
fn reflection(d: &wgpu::Device, c: &wgpu::SurfaceConfiguration, pipe: &wgpu::RenderPipeline, ub: &wgpu::Buffer, cl: &clouds::Clouds,
    sh: &shadow::Shadows)
    -> (wgpu::TextureView, wgpu::BindGroup) {
    let view = d.create_texture(&wgpu::TextureDescriptor {
        label: None, size: wgpu::Extent3d { width: c.width, height: c.height, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: HDR,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
    }).create_view(&Default::default());
    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&cl.pano) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&cl.sampler) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&sh.maps[0]) },
            wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&sh.maps[1]) },
            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&sh.compare) },
            wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(&sh.lace) }] });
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
    let ub = buf(&[0u8; 384], wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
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
            targets: &[Some(HDR.into())] }),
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
            targets: &[Some(HDR.into())] }),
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
            targets: &[Some(HDR.into())] }),
        multiview: None, cache: None,
    });
    let cl = clouds::Clouds::new(&device, &queue, &map.noise, &map.glsl);
    let sky_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &sky.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&cl.pano) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&cl.sampler) }] });
    let sh = shadow::Shadows::new(&device, &queue, &map.shore, map.mn, map.mx);
    let mirror_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &mirror.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&sh.maps[0]) },
            wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&sh.maps[1]) },
            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&sh.compare) }] });
    let max_pixels = QUALITY[ui::DEFAULTS[ui::QUALITY]];
    let rc = render_cfg(&cfg, max_pixels);
    let depth = depth_view(&device, &rc);
    let (refl, bind) = reflection(&device, &rc, &pipe, &ub, &cl, &sh);
    let wet = water::Water::new(&device, &shader, &refl, &ub, &cl, &sh);
    let post = water::Post::new(&device, &shader, cfg.format, &rc, &cl, &ub);
    let bounds: Vec<f32> = map.tiles.chunks(TILE).flat_map(|t| t[3..9].iter().map(|&v| v as f32)).collect();
    let occ = occlusion::Occlusion::new(&device, HDR, &ub, &bounds);
    let overlay = overlay::Overlay::new(&device, cfg.format);
    Gpu { sh, overlay, max_pixels, occ, wet, post, cl, mirror_bind, mirror, refl, sky, sky_bind, window, surface, device, queue, cfg, depth, pipe, vb, nb, ib, ub, bind }
}

struct App { map: Map, p: Player, gpu: Option<Gpu>, keys: HashSet<KeyCode>, last: Instant, fps: (u32, f64), shown: f32,
    touch: HashMap<u64, Finger>, sel: [usize; ui::N], open: bool, running: bool, ui: ui::Frame,
    weather: sim::Weather, live: live::Live, sound: Option<sound::Sound>, beat: f64 }

impl App {
    /// A button or a settings option was tapped.
    fn tap(&mut self, a: ui::Action) {
        match a {
            ui::Action::Run => self.running = !self.running,
            ui::Action::Fly => { let on = !self.p.flying; self.p.set_fly(&self.map.w, on); }
            ui::Action::Menu => { self.open = !self.open; self.touch.clear(); }
            ui::Action::Set(ui::GO, k) => {
                match k {
                    0 => { go_sea(&mut self.p, &self.map.w, &self.map.ground, 60.0); }
                    1 => { go_sea(&mut self.p, &self.map.w, &self.map.ground, 1200.0); }
                    _ => self.p = spawn(),
                }
                self.p.fly_mul = (self.sel[ui::FLY_SPEED] + 1) as f64;
                self.open = false;
            }
            ui::Action::Set(row, k) => {
                self.sel[row] = k;
                self.p.fly_mul = (self.sel[ui::FLY_SPEED] + 1) as f64;
                if row == ui::WEATHER && k == ui::LIVE { self.live.fetch(); }
                if row == ui::SOUND { self.sound = if k == 0 { sound::Sound::start() } else { None }; }
                if let Some(g) = &mut self.gpu {
                    if row == ui::TIME || row == ui::WEATHER { g.cl.reset(); }
                    if row == ui::QUALITY { g.max_pixels = QUALITY[k]; retarget(g); }
                }
            }
            ui::Action::Jump => self.p.jump(),
            ui::Action::Down | ui::Action::Panel => {}
        }
    }

    fn draw(&mut self) {
        let Some(g) = &mut self.gpu else { return };
        let dt = self.last.elapsed().as_secs_f64().min(0.1);
        self.fps = (self.fps.0 + 1, self.fps.1 + self.last.elapsed().as_secs_f64());
        if self.fps.1 >= 0.5 {
            self.shown = (self.fps.0 as f64 / self.fps.1) as f32;
            #[cfg(not(target_os = "android"))]
            g.window.set_title(&format!("RunGo Vulkan | {:.0} FPS", self.shown));
            self.fps = (0, 0.0);
        }
        self.last = Instant::now();
        let k = |c| self.keys.contains(&c) as i32 as f64;
        use KeyCode::*;
        self.p.yaw += (k(ArrowRight) - k(ArrowLeft)) * 1.8 * dt;
        self.p.pitch = (self.p.pitch + (k(ArrowUp) - k(ArrowDown)) * 1.2 * dt).clamp(-1.5, 1.45);
        let mut inp = Input { move_x: k(KeyD) - k(KeyA), move_y: k(KeyW) - k(KeyS), up: (k(KeyE) + k(Space)).min(1.0) - k(KeyQ),
            jump: k(Space) > 0.0, running: k(ShiftLeft) > 0.0 || self.running };
        let mut stick = None;
        for f in self.touch.values() {
            match *f {
                Finger::Stick(start, now) => {
                    let reach = g.cfg.height as f32 * 0.12;
                    inp.move_x = ((now[0] - start[0]) / reach).clamp(-1.0, 1.0) as f64;
                    inp.move_y = ((start[1] - now[1]) / reach).clamp(-1.0, 1.0) as f64;
                    stick = Some((start, now));
                }
                Finger::Hold(ui::Action::Jump) => { inp.up = 1.0; inp.jump = true; }
                Finger::Hold(ui::Action::Down) => inp.up = -1.0,
                _ => {}
            }
        }
        let target = match self.sel[ui::WEATHER] {
            ui::LIVE => self.live.weather().unwrap_or(sim::PRESETS[1].1),
            k => sim::PRESETS[k].1,
        };
        self.weather.ease(&target, (dt * 1.6).min(1.0));
        let (sky, light) = scene_light(&self.sel, &self.weather, self.map.w.wave_t);
        self.map.w.wave_t += dt;
        self.map.w.rough = self.weather.rough();
        self.p.walk(&self.map.w, inp, dt);
        let vp = view_proj(&self.p, g.cfg.width as f64 / g.cfg.height as f64);
        let mut u = [0.0f32; 96];
        u[..16].copy_from_slice(&vp);
        for c in 0..3 { u[16 + c] = self.map.mn[c] as f32; u[20 + c] = (self.map.mx[c] - self.map.mn[c]) as f32; }
        let (sy, cy) = self.p.yaw.sin_cos();
        let (sp, cp) = self.p.pitch.sin_cos();
        let kx = g.cfg.width as f64 / g.cfg.height as f64 / 1.5;
        let cam = [self.p.px, self.p.alt, self.p.pz, self.map.w.wave_t,
            cy * kx, 0.0, -sy * kx, 0.0,
            -sy * sp / 1.5, cp / 1.5, -cy * sp / 1.5, 0.0,
            sy * cp, sp, cy * cp, 0.0];
        for (d, s) in u[24..40].iter_mut().zip(cam) { *d = s as f32; }
        u[40..52].copy_from_slice(&light);
        u[52..56].copy_from_slice(&shadow::shore_rect());
        let sun = [light[0] as f64, light[1] as f64, light[2] as f64];
        g.sh.plan(&g.queue, sun, [self.p.px, self.p.pz], self.map.mn, self.map.mx);
        u[56..72].copy_from_slice(&g.sh.matrices[0]);
        u[72..88].copy_from_slice(&g.sh.matrices[1]);
        let under = self.p.h < self.map.w.water_y(self.p.px, self.p.pz, 7) && self.map.w.floor_y(self.p.px, self.p.pz) < self.p.h;
        // the displaced water grid follows the camera while it is low
        let near_water = if self.p.h < 250.0 { water::RADIUS } else { 0.0 };
        let (gx, gz) = ((self.p.px / 2.0).round() * 2.0, (self.p.pz / 2.0).round() * 2.0);
        let moonlit = light[11] as f64;
        let bow = (sun[1] / 0.1).clamp(0.0, 1.0) * (1.0 - self.weather.overcast()) * self.weather.wet.max((self.weather.rain * 3.0).min(1.0))
            * (1.0 - moonlit);
        for (d, v) in u[88..].iter_mut().zip([under as u8 as f64, self.map.w.rough, gx, gz, near_water, if under { 0.0 } else { bow },
            self.weather.wind, 0.0]) { *d = v as f32; }
        if let Some(s) = &self.sound {
            let surf = (1.0 - self.map.w.shore_dist(self.p.px, self.p.pz) / 120.0).max(0.0) * (1.0 - (self.p.h - SEA) / 60.0).clamp(0.0, 1.0);
            s.set(self.weather.rain as f32, (self.weather.wind / 6.0 + (self.p.h / 900.0).min(0.6)) as f32, surf as f32, under);
            // thunder follows each lightning flash
            let beat = (self.map.w.wave_t / 7.0).floor();
            if self.weather.storm > 0.5 && beat != self.beat { self.beat = beat; s.thunder(); }
        }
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
        g.cl.bake(&g.queue, &mut enc, [self.p.px, self.p.h, self.p.pz], self.map.w.wave_t, &sky);
        g.sh.render(&mut enc, &self.map.tiles, &g.vb, &g.ib);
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
            if !under && self.p.h < 700.0 && self.sel[ui::REFLECTION] == 0 {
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
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &g.post.scene, resolve_target: None,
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
            let mut water_tiles = Vec::new();
            for &(near, id, t) in &order {
                if !visible(t, &vp, false) { continue; }
                // close tiles are always drawn (the camera can be inside their box)
                let close = near < 100.0 * 100.0;
                if ask && !close { queried.push(id); }
                if !close && g.occ.hidden(id) { continue; }
                let (first, count, water) = tile_draw(t, &self.p);
                if water { water_tiles.push((first, count)); } else { pass.draw_indexed(first..first + count, 0, 0..1); }
            }
            // water after land, with its own pipeline so that its `discard` does not cost the land early depth tests
            pass.set_pipeline(&g.wet.flat);
            pass.set_bind_group(0, &g.wet.bind[1], &[]);
            for (first, count) in water_tiles { pass.draw_indexed(first..first + count, 0, 1..2); }
            if near_water > 0.0 { g.wet.draw_grid(&mut pass); }
            g.occ.query(&mut pass, &queried);
            pass.set_pipeline(&g.sky);
            pass.set_bind_group(0, &g.sky_bind, &[]);
            pass.draw(0..3, 0..1);
        }
        g.occ.resolve(&mut enc, queried);
        let note = if self.sel[ui::WEATHER] == ui::LIVE { self.live.note() } else { String::new() };
        self.ui = ui::layout(g.cfg.width as f32, g.cfg.height as f32, &ui::View { open: self.open, sel: self.sel, note, fps: self.shown,
            running: self.running, flying: self.p.flying, swimming: self.p.swimming, stick });
        g.overlay.upload(&g.queue, (g.cfg.width, g.cfg.height), &self.ui.quads);
        g.post.bloom(&mut enc);
        {
            // tone map and upscale to the screen, then the controls at full resolution
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            g.post.finish(&mut pass);
            g.overlay.draw(&mut pass);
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
        if self.sel[ui::SOUND] == 0 { self.sound = sound::Sound::start(); }
        w.request_redraw();
    }
    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.gpu = None; // Android destroys the surface in the background
        self.sound = None;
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
                    retarget(g);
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
                let at = [t.location.x as f32, t.location.y as f32];
                let (w, h) = self.gpu.as_ref().map_or((1.0, 1.0), |g| (g.cfg.width as f32, g.cfg.height as f32));
                match t.phase {
                    TouchPhase::Started => {
                        let finger = match self.ui.hit(at[0], at[1]) {
                            Some(a) => {
                                self.tap(a);
                                if matches!(a, ui::Action::Jump | ui::Action::Down) { Finger::Hold(a) } else { Finger::Done }
                            }
                            None if self.open => { self.open = false; Finger::Done }
                            None if at[0] < w * 0.45 => Finger::Stick(at, at),
                            None => Finger::Look(at),
                        };
                        self.touch.insert(t.id, finger);
                    }
                    TouchPhase::Moved => if let Some(f) = self.touch.get_mut(&t.id) {
                        match f {
                            Finger::Stick(_, now) => *now = at,
                            Finger::Look(last) => {
                                let k = [0.8, 1.3, 2.0][self.sel[ui::LOOK]] / h as f64;
                                self.p.yaw += (at[0] - last[0]) as f64 * k;
                                self.p.pitch = (self.p.pitch - (at[1] - last[1]) as f64 * k).clamp(-1.5, 1.45);
                                *last = at;
                            }
                            _ => {}
                        }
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
        fps: (0, 0.0), shown: 0.0, touch: HashMap::new(), sel: ui::DEFAULTS, open: false, running: false, ui: Default::default(),
        weather: sim::PRESETS[ui::DEFAULTS[ui::WEATHER]].1, live: Default::default(), sound: None, beat: 0.0 };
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
