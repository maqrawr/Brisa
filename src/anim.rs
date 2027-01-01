//! Muelles: el movimiento depende del tiempo real, no del número de fotogramas.

/// Muelle amortiguado. `damping` = 1 llega sin rebote; menos de 1 rebota un poco.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    velocity: f32,
    stiffness: f32,
    damping: f32,
}

impl Spring {
    pub fn new(value: f32, stiffness: f32, damping: f32) -> Self {
        Self { value, target: value, velocity: 0.0, stiffness, damping }
    }

    /// Avanza `dt` segundos. Devuelve `true` mientras siga en movimiento.
    pub fn step(&mut self, dt: f32) -> bool {
        // Pasos cortos: estable aunque un fotograma tarde mucho.
        let mut left = dt.clamp(0.0, 0.1);
        while left > 0.0 {
            let h = left.min(1.0 / 240.0);
            let w = self.stiffness.sqrt();
            let accel = (self.target - self.value) * self.stiffness - 2.0 * self.damping * w * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            left -= h;
        }
        if self.settled() {
            self.snap();
        }
        !self.settled()
    }

    pub fn snap(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }

    pub fn settled(&self) -> bool {
        (self.target - self.value).abs() < 0.001 && self.velocity.abs() < 0.01
    }
}

pub const BOUNCE_SECONDS: f32 = 0.9;

/// Altura (0 a 1) del salto de un icono a los `t` segundos de abrir su app.
pub fn bounce(t: f32) -> f32 {
    if !(0.0..BOUNCE_SECONDS).contains(&t) {
        return 0.0;
    }
    let p = t / BOUNCE_SECONDS;
    (p * std::f32::consts::PI * 2.0).sin().abs() * (1.0 - p).powi(2) * 1.6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spring_arrives_and_stops() {
        let mut s = Spring::new(0.0, 400.0, 1.0);
        s.target = 1.0;
        let mut frames = 0;
        while s.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 120, "no se detiene");
        }
        assert_eq!(s.value, 1.0);
        assert!(!s.step(1.0 / 60.0));
    }

    #[test]
    fn the_motion_does_not_depend_on_the_frame_rate() {
        let run = |fps: u32| {
            let mut s = Spring::new(0.0, 300.0, 0.8);
            s.target = 1.0;
            for _ in 0..fps / 10 {
                s.step(1.0 / fps as f32);
            }
            s.value
        };
        assert!((run(60) - run(240)).abs() < 0.03);
    }

    #[test]
    fn a_long_stall_stays_stable() {
        let mut s = Spring::new(0.0, 900.0, 0.6);
        s.target = 1.0;
        for _ in 0..50 {
            s.step(5.0);
            assert!(s.value.is_finite() && s.value.abs() < 3.0);
        }
    }

    #[test]
    fn the_bounce_starts_and_ends_on_the_bar() {
        assert_eq!(bounce(0.0), 0.0);
        assert_eq!(bounce(BOUNCE_SECONDS), 0.0);
        assert!(bounce(0.2) > 0.4);
    }
}
