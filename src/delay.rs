//! Decides how long to wait for the server before loading at the same time.
use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};

/// The share of replies that arrive before the learned delay.
const QUANTILE: f64 = 0.95;
/// How far one reply moves the estimate.
const STEP: f64 = 0.1;
/// Before any reply has been seen.
const INITIAL: Duration = Duration::from_millis(10);
/// The most early loads that can be saved up for a bad moment.
const BURST: f64 = 10.0;

#[derive(Debug)]
pub struct Hedge {
    least: Duration,
    ratio: f64,
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    /// The 95th percentile of the time the server takes, in seconds.
    usual: f64,
    /// How many early loads are allowed now.
    credit: f64,
}

impl Hedge {
    pub fn new(least: Duration, ratio: f64) -> Self {
        let state = State {
            usual: INITIAL.as_secs_f64(),
            credit: if ratio > 0.0 { BURST } else { 0.0 },
        };
        Self {
            least,
            ratio,
            state: Mutex::new(state),
        }
    }

    /// Learns from a reply of the server.
    pub fn record(&self, elapsed: Duration) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let step = state.usual * STEP;
        if elapsed.as_secs_f64() > state.usual {
            state.usual += step * QUANTILE;
        } else {
            state.usual -= step * (1.0 - QUANTILE);
        }
    }

    /// Called for every read that reaches the server.
    pub fn delay(&self) -> Duration {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.credit = (state.credit + self.ratio).min(BURST);
        Duration::from_secs_f64(state.usual).max(self.least)
    }

    /// Whether one more early load is within the budget, which it then uses.
    pub fn spend(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let allowed = self.ratio > 0.0 && state.credit >= 1.0;
        if allowed {
            state.credit -= 1.0;
        }
        allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_the_95th_percentile() {
        let hedge = Hedge::new(Duration::ZERO, 0.05);
        // 0 to 1 ms, in an order that jumps around.
        for i in 0_u64..20_000 {
            hedge.record(Duration::from_nanos(i * 617 % 1_000 * 1_000));
        }
        let delay = hedge.delay().as_secs_f64() * 1e3;
        assert!((0.85..1.1).contains(&delay), "{delay} ms");
    }

    #[test]
    fn the_budget_limits_the_extra_load() {
        let hedge = Hedge::new(Duration::ZERO, 0.05);
        let mut spent = 0;
        for _ in 0..10_000 {
            hedge.delay();
            spent += u32::from(hedge.spend());
        }
        assert!((500..=511).contains(&spent), "{spent}");

        let never = Hedge::new(Duration::ZERO, 0.0);
        never.delay();
        assert!(!never.spend());
    }
}
