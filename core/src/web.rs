//! C ABI used by the HTML viewer (no wasm-bindgen).
use super::*;
use std::cell::RefCell;

thread_local!(static APP: RefCell<Option<(World, Player)>> = RefCell::new(None));

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::leak(vec![0u64; len / 8 + 1].into_boxed_slice()).as_mut_ptr() as *mut u8
}
/// # Safety
/// Pointers must come from `alloc` and hold TW*TH heights and SW*SH shore bytes.
#[no_mangle]
pub unsafe extern "C" fn init(heights: *const f32, shore: *const u8) {
    let w = World { heights: std::slice::from_raw_parts(heights, TW * TH).to_vec(),
        shore: std::slice::from_raw_parts(shore, SW * SH).to_vec(), wave_t: 40.0, rough: 1.0 };
    APP.with(|a| *a.borrow_mut() = Some((w, spawn())));
}
/// # Safety
/// `b` points to 15 f64 values (see rust.js).
#[no_mangle]
pub unsafe extern "C" fn step(b: *mut f64) {
    let v = std::slice::from_raw_parts_mut(b, 15);
    APP.with(|a| {
        let mut a = a.borrow_mut();
        let (w, p) = a.as_mut().unwrap();
        (p.yaw, p.pitch, p.px, p.pz, p.h) = (v[6], v[7], v[8], v[9], v[10]);
        (p.fly_mul, w.wave_t, w.rough) = (v[12], v[13], v[14]);
        if p.flying != (v[11] != 0.0) { let on = !p.flying; p.set_fly(w, on); }
        let inp = Input { move_x: v[1], move_y: v[2], up: v[3], jump: v[4] != 0.0, running: v[5] != 0.0 };
        p.walk(w, inp, v[0]);
        v[..7].copy_from_slice(&[p.px, p.pz, p.h, p.alt, p.flying as u8 as f64, p.swimming as u8 as f64, p.dive]);
    })
}
