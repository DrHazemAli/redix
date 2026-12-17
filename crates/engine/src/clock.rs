//! Bounded-clock snapshot and commit-wait gate shared by engine transactions.
use super::*;
use rr_kernel::{ClockError, ClockState, TimeBounds, TrueTime};

#[derive(Clone, Copy)]
pub(crate) struct ClockView {
    pub bounds: TimeBounds,
    pub state: ClockState,
    pub bounded: bool,
    pub trusted: bool,
    pub loading: bool,
}

impl ClockView {
    pub fn sample(clock: &TrueTime, loading: bool) -> Self {
        let sample = clock.sample();
        let bounds = sample.bounds_ms();
        Self {
            bounds,
            state: sample.state,
            bounded: clock.enabled(),
            trusted: sample.trusted(),
            loading,
        }
    }
    pub fn now(self) -> i64 {
        self.bounds.earliest_ms
    }
    pub fn latest(self) -> i64 {
        self.bounds.latest_ms
    }
}

impl Engine {
    pub fn clock(&self) -> &Arc<TrueTime> {
        &self.clock
    }
    pub(crate) fn clock_view(&self) -> ClockView {
        ClockView::sample(
            &self.clock,
            self.loading.load(std::sync::atomic::Ordering::Acquire),
        )
    }
    pub(crate) fn commit_gate(&self) -> Result<(), Reply> {
        if !self.clock.commit_wait_enabled()
            || self.loading.load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(());
        }
        let ts = self
            .clock
            .assign_commit_ts()
            .map_err(|e: ClockError| Reply::Error(e.to_string()))?;
        self.clock.mark_pending_start();
        let result = self.clock.commit_wait(ts, None);
        self.clock.mark_pending_end();
        result.map(|_| ()).map_err(|e| Reply::Error(e.to_string()))
    }
    pub(crate) fn snapshot_cutoff(&self) -> i64 {
        let sample = self.clock.sample();
        if self.clock.enabled() && !sample.trusted() {
            i64::MIN
        } else {
            sample.earliest_ms()
        }
    }
}
