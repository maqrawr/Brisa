//! El temporizador: cuánto falta, sin nada de Windows. Cuenta con el reloj, no con los avisos que lleguen.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct Timer {
    pub total: Duration,
    /// Lo que faltaba en `since`, o ahora si está en pausa.
    left: Duration,
    since: Option<Instant>,
    /// Ya se avisó de que terminó.
    pub rang: bool,
}

/// Lo más largo que se puede poner.
const LONGEST: Duration = Duration::from_secs(12 * 3600);

impl Timer {
    pub fn start(total: Duration, now: Instant) -> Self {
        let total = total.min(LONGEST);
        Self { total, left: total, since: Some(now), rang: false }
    }

    pub fn left(&self, now: Instant) -> Duration {
        self.left.saturating_sub(self.since.map_or(Duration::ZERO, |s| now.saturating_duration_since(s)))
    }

    pub fn paused(&self) -> bool {
        self.since.is_none()
    }

    pub fn done(&self, now: Instant) -> bool {
        self.left(now).is_zero()
    }

    pub fn toggle(&mut self, now: Instant) {
        self.left = self.left(now);
        self.since = if self.since.is_some() { None } else { Some(now) };
    }

    pub fn add(&mut self, more: Duration) {
        self.left = (self.left + more).min(LONGEST);
        self.total = self.total.max(self.left);
    }

    /// De 1 a 0.
    pub fn fraction(&self, now: Instant) -> f32 {
        self.left(now).as_secs_f32() / self.total.as_secs_f32().max(1.0)
    }

    /// Cuánto falta para que cambie el número que se ve.
    pub fn next(&self, now: Instant) -> Duration {
        let part = self.left(now).subsec_millis() as u64;
        Duration::from_millis(if part == 0 { 1000 } else { part } + 5)
    }
}

/// "9:05" o "1:02:03". Redondea hacia arriba: el cero solo aparece al terminar.
pub fn text(left: Duration) -> String {
    let s = left.as_secs() + (left.subsec_nanos() > 0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn it_counts_pauses_and_ends() {
        let t0 = Instant::now();
        let mut t = Timer::start(secs(60), t0);
        assert_eq!(t.left(t0 + secs(20)), secs(40));
        t.toggle(t0 + secs(20));
        assert!(t.paused());
        assert_eq!(t.left(t0 + secs(500)), secs(40));
        t.toggle(t0 + secs(500));
        assert_eq!(t.fraction(t0 + secs(510)), 0.5);
        t.add(secs(60));
        assert_eq!((t.left(t0 + secs(510)), t.total), (secs(90), secs(100)));
        assert!(!t.done(t0 + secs(599)) && t.done(t0 + secs(600)));
        // Una PC que durmió despierta con el tiempo ya cumplido, no con números negativos.
        assert_eq!(t.left(t0 + secs(9999)), Duration::ZERO);
    }

    #[test]
    fn the_time_reads_well() {
        assert_eq!(text(secs(545)), "9:05");
        assert_eq!(text(secs(3723)), "1:02:03");
        assert_eq!(text(Duration::from_millis(400)), "0:01");
        assert_eq!(text(Duration::ZERO), "0:00");
    }
}
