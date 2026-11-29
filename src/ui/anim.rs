//! Springs, the way Apple's UI animates: described by a response (seconds) and a damping ratio
//! (1 = no overshoot, < 1 = a little bounce). Integrated with small fixed sub-steps so they behave
//! the same at 30, 60 or 144 Hz.

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub v: f32,
    pub vel: f32,
    pub target: f32,
    k: f32,
    c: f32,
}

impl Spring {
    pub fn new(v: f32, response: f32, damping: f32) -> Spring {
        let w = std::f32::consts::TAU / response.max(0.01);
        Spring { v, vel: 0.0, target: v, k: w * w, c: 2.0 * damping * w }
    }

    /// Change how fast it reacts, keeping its position and speed.
    pub fn retune(&mut self, response: f32, damping: f32) {
        let w = std::f32::consts::TAU / response.max(0.01);
        self.k = w * w;
        self.c = 2.0 * damping * w;
    }

    /// Jump without animating.
    pub fn set(&mut self, v: f32) {
        self.v = v;
        self.target = v;
        self.vel = 0.0;
    }

    pub fn to(&mut self, target: f32) {
        self.target = target;
    }

    /// Returns true while still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.settled() {
            self.v = self.target;
            self.vel = 0.0;
            return false;
        }
        let mut left = dt.min(0.1);
        while left > 0.0 {
            let h = left.min(1.0 / 240.0);
            let a = -self.k * (self.v - self.target) - self.c * self.vel;
            self.vel += a * h;
            self.v += self.vel * h;
            left -= h;
        }
        true
    }

    pub fn settled(&self) -> bool {
        let scale = self.target.abs().max(1.0);
        (self.v - self.target).abs() < 0.002 * scale && self.vel.abs() < 0.02 * scale
    }
}

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Windows' "Animation effects" switch (Settings › Accessibility › Visual effects).
#[cfg(windows)]
pub fn system_animations_on() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    on.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spring_settles_on_target() {
        let mut s = Spring::new(0.0, 0.35, 0.8);
        s.to(100.0);
        let mut t = 0.0;
        while s.step(1.0 / 60.0) {
            t += 1.0 / 60.0;
            assert!(t < 2.0, "spring never settled");
        }
        assert_eq!(s.v, 100.0);
        assert!(t > 0.2, "too fast: {t}");
    }
}
