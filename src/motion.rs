use std::time::Duration;

pub const SECONDS: f64 = 0.130;
pub const FRAME: Duration = Duration::from_millis(16);

pub fn enabled() -> bool {
    #[cfg(target_os = "android")]
    return crate::android_host::animations_enabled();
    #[cfg(not(target_os = "android"))]
    true
}

pub fn ease(elapsed: f64) -> f32 {
    let remaining = 1.0 - (elapsed / SECONDS).clamp(0., 1.);
    (1.0 - remaining * remaining) as f32
}

#[derive(Clone)]
pub struct Toggle {
    on: bool,
    travel: Option<(f64, f32)>, // start time and knob position at that instant
}

impl Toggle {
    pub fn new(on: bool) -> Self {
        Self { on, travel: None }
    }

    fn position(&mut self, now: f64) -> f32 {
        let end = if self.on { 1. } else { 0. };
        if let Some((since, from)) = self.travel {
            let t = ease(now - since);
            if t < 1. {
                return from + (end - from) * t;
            }
            self.travel = None;
        }
        end
    }

    /// Returns the position and whether another paint is needed. A reversal
    /// starts at the current position on the old curve, regardless of frame rate.
    pub fn sample(&mut self, now: f64, on: bool, animate: bool) -> (f32, bool) {
        if !animate {
            *self = Self::new(on);
        } else if self.on != on {
            let from = self.position(now);
            self.on = on;
            let goal = if on { 1. } else { 0. };
            self.travel = (from != goal).then_some((now, from));
        }
        (self.position(now), self.travel.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_sleeps_when_settled_and_uses_elapsed_time() {
        let mut a = Toggle::new(true);
        assert_eq!(a.sample(0., true, true), (1., false));
        assert_eq!(a.sample(1., true, true), (1., false));
        assert_eq!(a.sample(1., false, true), (1., true));
        let mut b = a.clone();
        b.sample(1.02, false, true);
        assert_eq!(a.sample(1.065, false, true), b.sample(1.065, false, true));
        assert!((a.sample(1.065, true, true).0 - 0.25).abs() < 0.0001);
        assert_eq!(a.sample(1.25, true, true), (1., false));
        assert_eq!(a.sample(10., true, true), (1., false));
        assert_eq!(b.sample(1.07, false, false), (0., false));
    }
}
