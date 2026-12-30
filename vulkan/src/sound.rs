//! Plays `rungo_core::audio` through Android's AAudio. Silent on other systems.
#[cfg(target_os = "android")]
mod imp {
    use rungo_core::audio::{Mix, Synth};
    use std::{ffi::c_void, sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}};

    #[repr(C)] pub struct Builder { _p: [u8; 0] }
    #[repr(C)] pub struct Stream { _p: [u8; 0] }
    type Callback = extern "C" fn(*mut Stream, *mut c_void, *mut c_void, i32) -> i32;
    const FORMAT_FLOAT: i32 = 2;
    const RATE: i32 = 48000;

    #[link(name = "aaudio")]
    extern "C" {
        fn AAudio_createStreamBuilder(out: *mut *mut Builder) -> i32;
        fn AAudioStreamBuilder_setFormat(b: *mut Builder, format: i32);
        fn AAudioStreamBuilder_setChannelCount(b: *mut Builder, count: i32);
        fn AAudioStreamBuilder_setSampleRate(b: *mut Builder, rate: i32);
        fn AAudioStreamBuilder_setDataCallback(b: *mut Builder, callback: Callback, data: *mut c_void);
        fn AAudioStreamBuilder_openStream(b: *mut Builder, out: *mut *mut Stream) -> i32;
        fn AAudioStreamBuilder_delete(b: *mut Builder) -> i32;
        fn AAudioStream_requestStart(s: *mut Stream) -> i32;
        fn AAudioStream_requestStop(s: *mut Stream) -> i32;
        fn AAudioStream_close(s: *mut Stream) -> i32;
    }

    /// Levels written by the game, read by the audio thread.
    #[derive(Default)]
    struct Shared { rain: AtomicU32, wind: AtomicU32, surf: AtomicU32, under: AtomicBool, thunder: AtomicBool }
    /// `synth` belongs to the audio thread alone while the stream is open.
    struct State { shared: Shared, synth: std::cell::UnsafeCell<Synth> }

    extern "C" fn render(_: *mut Stream, data: *mut c_void, audio: *mut c_void, frames: i32) -> i32 {
        // SAFETY: `data` is the State that lives until after the stream is closed, and only this thread touches `synth`;
        // `audio` holds `frames` mono float samples, as requested from the builder.
        unsafe {
            let state = &*(data as *const State);
            let synth = &mut *state.synth.get();
            let s = &state.shared;
            if s.thunder.swap(false, Relaxed) { synth.thunder(); }
            let level = |a: &AtomicU32| f32::from_bits(a.load(Relaxed));
            let mix = Mix { rain: level(&s.rain), wind: level(&s.wind), surf: level(&s.surf), under: s.under.load(Relaxed) };
            synth.fill(std::slice::from_raw_parts_mut(audio as *mut f32, frames.max(0) as usize), mix);
        }
        0
    }

    pub struct Sound { stream: *mut Stream, state: *mut State }

    impl Sound {
        pub fn start() -> Option<Sound> {
            let state = Box::into_raw(Box::new(State { shared: Shared::default(), synth: std::cell::UnsafeCell::new(Synth::new(RATE as f32)) }));
            // SAFETY: plain AAudio set-up; every pointer is checked before use and `state` outlives the stream.
            unsafe {
                let mut builder = std::ptr::null_mut();
                let mut stream = std::ptr::null_mut();
                if AAudio_createStreamBuilder(&mut builder) == 0 {
                    AAudioStreamBuilder_setFormat(builder, FORMAT_FLOAT);
                    AAudioStreamBuilder_setChannelCount(builder, 1);
                    AAudioStreamBuilder_setSampleRate(builder, RATE);
                    AAudioStreamBuilder_setDataCallback(builder, render, state as *mut c_void);
                    if AAudioStreamBuilder_openStream(builder, &mut stream) != 0 { stream = std::ptr::null_mut(); }
                    AAudioStreamBuilder_delete(builder);
                }
                if stream.is_null() {
                    drop(Box::from_raw(state));
                    return None;
                }
                let sound = Sound { stream, state };
                if AAudioStream_requestStart(stream) != 0 { return None; }
                Some(sound)
            }
        }
        fn shared(&self) -> &Shared {
            // SAFETY: valid until drop.
            unsafe { &(*self.state).shared }
        }
        pub fn set(&self, rain: f32, wind: f32, surf: f32, under: bool) {
            let s = self.shared();
            s.rain.store(rain.to_bits(), Relaxed);
            s.wind.store(wind.to_bits(), Relaxed);
            s.surf.store(surf.to_bits(), Relaxed);
            s.under.store(under, Relaxed);
        }
        pub fn thunder(&self) { self.shared().thunder.store(true, Relaxed); }
    }

    impl Drop for Sound {
        fn drop(&mut self) {
            // SAFETY: closing waits for the callback to finish, after which nothing else refers to `state`.
            unsafe {
                AAudioStream_requestStop(self.stream);
                AAudioStream_close(self.stream);
                drop(Box::from_raw(self.state));
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    pub struct Sound;
    impl Sound {
        pub fn start() -> Option<Sound> { None }
        pub fn set(&self, _rain: f32, _wind: f32, _surf: f32, _under: bool) {}
        pub fn thunder(&self) {}
    }
}

pub use imp::Sound;
