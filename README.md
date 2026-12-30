# RunGo Rust

## Android APK (GitHub Actions)
I-upload ang lahat ng laman nito (kasama ang `.github/`) sa isang GitHub repo. Actions tab -> apk -> Run workflow -> i-download ang `RunGo-apk`.
Arm64, Android 9+, may Vulkan.

Controls: joystick (kaliwa), drag sa kanan = tingin, FLY / RUN / JUMP / DOWN na button, SETTINGS sa kanang taas.

## PC
`cargo run --release -p rungo_vulkan -- data/living-sky-map.html`

## Status ng Rust/Vulkan port
Vulkan (wgpu) ang Android at PC app. Ang `data/living-sky-map.html` ay pinagkukunan pa ng map data at sky/cloud GLSL.

**Nasa Rust na at gumagana sa app:** pag-load ng mesh, lakad/langoy/lipad, ephemeris, camera, terrain, simpleng tubig at reflection, clouds (fixed na araw), FPS.

**Nasa Rust na pero HINDI pa nakakabit sa app** (`core/src/sim.rs`): weather presets at live-weather mapping, time presets, ilaw/exposure, vertex normals, foam texture.

**Bagong nakakabit (hindi pa na-compile):** "pumunta sa dagat", smooth vertex normals.

**Optimize:** tile na malapit muna ang dino-draw; sky pagkatapos ng terrain; atmosphere LUT binabago lang kapag nagbago ang taas; walang reflection pass lampas 700 m; walang wgpu validation sa APK; scene hanggang 1.4 MP lang tapos ina-upscale (`MAX_PIXELS` sa `vulkan/src/lib.rs`); coarse mesh sa reflection; hinati ang tubig sa 1.5 km na tile; hardware occlusion queries (`vulkan/src/occlusion.rs`). Walang backface culling: nagkakabutas ang map kapag naka-on.

**Nakakabit na rin:** sun shadow map, weather (hanggang ulan, bagyo, fog), araw/buwan/bituin, foam sa baybayin.

**Wala pa:** buong dagat (displaced waves, refraction, caustics, underwater, basang buhangin), TAA, bloom, ACES tonemap, mataas na ulap na gaya ng web, volumetric light, rainbow, live weather, tunog.

**Susunod:** G-buffer + vertex normals + shadow map, tapos scene shader, tapos bloom/tonemap, tapos UI.

Test ng core: `cargo test -p rungo_core`
