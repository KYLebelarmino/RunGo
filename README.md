# RunGo Rust

## Android APK (GitHub Actions)
I-upload ang lahat ng laman nito (kasama ang `.github/`) sa isang GitHub repo. Actions tab -> apk -> Run workflow -> i-download ang `RunGo-apk`.
Arm64, Android 9+, may Vulkan.

Controls: joystick (kaliwa), drag sa kanan = tingin, FLY / RUN / JUMP / DOWN na button, SETTINGS sa kanang taas.

## PC
`cargo run --release -p rungo_vulkan -- data/living-sky-map.html`

## Status ng Rust/Vulkan port
Vulkan (wgpu) ang Android at PC app. Ang `data/living-sky-map.html` ay pinagkukunan pa ng map data at sky/cloud GLSL.

**Nakakabit na sa app:** mesh, lakad/langoy/lipad, settings at FPS, clouds, time presets, weather (kasama RAINBOW at LIVE para sa Manila), sun shadow map, araw/buwan/bituin, HDR + bloom + ACES, FXAA, malalaking alon malapit sa camera, ilalim ng tubig (fog, caustics, Snell window), basang buhangin, foam, rainbow, at tunog (ulan, hangin, alon, kulog; AAudio). Hindi pa nasusubukan sa totoong device.

**Optimize:** tile na malapit muna ang dino-draw; sky pagkatapos ng terrain; atmosphere LUT binabago lang kapag nagbago ang taas; walang reflection pass lampas 700 m; walang wgpu validation sa APK; scene hanggang 1.4 MP lang tapos ina-upscale (`MAX_PIXELS` sa `vulkan/src/lib.rs`); coarse mesh sa reflection; hinati ang tubig sa 1.5 km na tile; hardware occlusion queries (`vulkan/src/occlusion.rs`). Walang backface culling: nagkakabutas ang map kapag naka-on.

**Wala pa kumpara sa web:** totoong refraction (kulay lang ng mababaw ang meron), TAA (FXAA ang gamit), mataas na cirrus, volumetric light at light shafts (kasama sa glare na pinatanggal).

Test ng core: `cargo test -p rungo_core`
