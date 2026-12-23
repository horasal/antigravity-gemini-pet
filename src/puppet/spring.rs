/// Frame-rate independent second-order spring-damper system (t2-continuous analytical style).
/// Models natural secondary motion (cat ears, ahoge, tail, hair clip, landing squash).
#[derive(Debug, Clone)]
pub struct SecondOrderSpring {
    xp: f32,
    y: f32,
    yd: f32,
    k1: f32,
    k2: f32,
    k3: f32,
}

impl SecondOrderSpring {
    pub fn new(freq_hz: f32, damping: f32, response: f32, x0: f32) -> Self {
        let mut s = Self {
            xp: x0,
            y: x0,
            yd: 0.0,
            k1: 0.0,
            k2: 0.0,
            k3: 0.0,
        };
        s.tune(freq_hz, damping, response);
        s
    }

    pub fn tune(&mut self, freq_hz: f32, damping: f32, response: f32) {
        let f = freq_hz.max(0.1);
        let z = damping.max(0.05);
        let pi_f = std::f32::consts::PI * f;
        self.k1 = z / pi_f;
        self.k2 = 1.0 / (2.0 * pi_f * 2.0 * pi_f);
        self.k3 = response * z / (2.0 * pi_f);
    }

    pub fn impulse(&mut self, vel_delta: f32) {
        self.yd += vel_delta;
    }

    pub fn value(&self) -> f32 {
        self.y
    }

    pub fn velocity(&self) -> f32 {
        self.yd
    }

    pub fn update(&mut self, dt: f32, target: f32) -> f32 {
        let total_dt = dt.clamp(0.0005, 1.0);
        let xd = (target - self.xp) / total_dt;
        self.xp = target;

        let steps = if total_dt <= 0.04 {
            1usize
        } else {
            (total_dt / 0.033).ceil().min(30.0) as usize
        };
        let sub_dt = total_dt / steps as f32;
        let k2_stable = self
            .k2
            .max(sub_dt * sub_dt / 2.0 + sub_dt * self.k1 / 2.0)
            .max(sub_dt * self.k1);

        for i in 0..steps {
            let step_xd = if i == 0 { xd } else { 0.0 };
            self.y += sub_dt * self.yd;
            self.yd +=
                sub_dt * (target + self.k3 * step_xd - self.y - self.k1 * self.yd) / k2_stable;
        }
        self.y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_to_target_without_exploding() {
        let mut s = SecondOrderSpring::new(2.5, 0.45, 1.0, 0.0);
        s.impulse(40.0);
        for _ in 0..240 {
            let v = s.update(1.0 / 60.0, 10.0);
            assert!(v.is_finite());
            assert!(v.abs() < 100.0);
        }
        assert!((s.value() - 10.0).abs() < 0.05);
    }

    #[test]
    fn spring_remains_stable_at_slow_sleep_frame_rate() {
        for &dt in &[0.045f32, 0.10f32] {
            let mut s = SecondOrderSpring::new(3.4, 0.42, 1.1, 1.0);
            s.impulse(-2.6);
            let total_steps = (4.0 / dt).ceil() as usize;
            for _ in 0..total_steps {
                let v = s.update(dt, 1.0);
                assert!(v.is_finite());
                assert!(v.abs() < 20.0);
            }
            assert!((s.value() - 1.0).abs() < 0.05);
        }
    }
}
