//! The wall clock, so that a test can set it.

pub trait Clock: Send + Sync {
    /// `Date.now()`.
    fn now_ms(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        marvin_base::js::now_ms()
    }
}

/// Follows tokio's clock from `epoch_ms` on: under `start_paused` it moves
/// only as the timers do.
pub struct TokioClock {
    epoch_ms: i64,
    start: tokio::time::Instant,
}

impl TokioClock {
    pub fn from(epoch_ms: i64) -> Self {
        Self {
            epoch_ms,
            start: tokio::time::Instant::now(),
        }
    }
}

impl Clock for TokioClock {
    fn now_ms(&self) -> i64 {
        self.epoch_ms + i64::try_from(self.start.elapsed().as_millis()).unwrap_or(0)
    }
}
