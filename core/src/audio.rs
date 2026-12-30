//! Rain, wind, surf and thunder made from filtered noise; no sound files.

#[derive(Clone, Copy, Default)]
pub struct Mix { pub rain: f32, pub wind: f32, pub surf: f32, pub under: bool }

pub struct Synth { rate: f32, seed: u32, rain: [f32; 2], wind: f32, surf: f32, boom: f32, deep: f32, t: f32, thunder: f32, now: Mix }

impl Synth {
    pub fn new(rate: f32) -> Self {
        Synth { rate, seed: 0x2545_f491, rain: [0.0; 2], wind: 0.0, surf: 0.0, boom: 0.0, deep: 0.0, t: 0.0, thunder: 9.0, now: Mix::default() }
    }
    /// Start a roll of thunder, heard about a second later.
    pub fn thunder(&mut self) { self.thunder = -0.9; }
    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / 8_388_608.0 - 1.0
    }
    /// One-pole low pass coefficient for a cut-off in hertz.
    fn pole(&self, hz: f32) -> f32 { 1.0 - (-6.283_185 * hz / self.rate).exp() }
    /// Mono samples in -1..1; levels glide toward `to` so changes do not click.
    pub fn fill(&mut self, out: &mut [f32], to: Mix) {
        let dt = 1.0 / self.rate;
        let (hi, lo, air, wave, low, muffled) =
            (self.pole(4000.0), self.pole(700.0), self.pole(380.0), self.pole(900.0), self.pole(150.0), self.pole(450.0));
        for s in out {
            let glide = dt * 3.0;
            self.now.rain += (to.rain - self.now.rain) * glide;
            self.now.wind += (to.wind - self.now.wind) * glide;
            self.now.surf += (to.surf - self.now.surf) * glide;
            self.t += dt;
            if self.t > 1000.0 * 6.283_185 { self.t = 0.0; }
            let n = self.noise();
            self.rain[0] += (n - self.rain[0]) * hi;
            self.rain[1] += (n - self.rain[1]) * lo;
            self.wind += (n - self.wind) * air;
            self.surf += (n - self.surf) * wave;
            let gust = 0.7 + 0.3 * (self.t * 0.7).sin() * (self.t * 0.23).sin();
            // waves come in roughly every seven seconds
            let swell = 0.5 + 0.5 * (self.t * 0.9).sin();
            let mut v = (self.rain[0] - self.rain[1]) * self.now.rain * 0.35
                + self.wind * self.now.wind * gust * 0.5
                + self.surf * self.now.surf * (0.12 + swell * swell * swell * 0.55);
            if self.thunder < 4.0 {
                self.thunder += dt;
                if self.thunder > 0.0 {
                    self.boom += (n - self.boom) * low;
                    v += self.boom * 6.0 * (self.thunder / 0.08).min(1.0) * (-self.thunder * 1.3).exp();
                }
            }
            self.deep += (v - self.deep) * muffled;
            *s = if to.under { self.deep + self.wind * 0.08 } else { v }.clamp(-1.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn loudness(mix: Mix, thunder: bool) -> f32 {
        let mut s = Synth::new(48000.0);
        if thunder { s.thunder(); }
        let mut out = vec![0.0; 96000];
        s.fill(&mut out, mix);
        assert!(out.iter().all(|v| v.abs() <= 1.0));
        (out[48000..].iter().map(|v| v * v).sum::<f32>() / 48000.0).sqrt()
    }
    #[test]
    fn each_source_is_heard_and_silence_is_silent() {
        let off = Mix::default();
        assert_eq!(loudness(off, false), 0.0);
        for m in [Mix { rain: 1.0, ..off }, Mix { wind: 1.0, ..off }, Mix { surf: 1.0, ..off }] {
            let l = loudness(m, false);
            assert!(l > 0.01 && l < 0.5, "{l}");
        }
        assert!(loudness(off, true) > 0.01);
    }
}
