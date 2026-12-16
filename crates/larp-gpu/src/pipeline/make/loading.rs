//! Borrow workers only while loading. The 32 GiB preset otherwise admits just
//! eight jobs even when the game is waiting for the render-phase fence.
//! Ramp in small steps: driver allocations lag task admission. Keep both
//! physical memory and commit in reserve (GlobalMemoryStatusEx), in addition
//! to the queue's normal low/critical limits. No driver or thread priority
//! changes. https://developer.nvidia.com/blog/advanced-api-performance-pipeline-state-objects/

use super::{Duration, Instant, PHYS_PER_WORKER, WorkerPlan};

const FLOOR: u64 = 4 << 30;
const STEP: usize = 2;
const INTERVAL: Duration = Duration::from_millis(250);

pub(super) struct Burst {
    base: usize,
    pub(super) ceiling: usize,
    pub(super) slots: usize,
    peak: usize,
    jobs: u64,
    healthy: Option<Instant>,
}

impl Burst {
    pub(super) fn automatic(
        plan: &WorkerPlan, logical: usize, ram_gib: Option<u64>,
        native_nvidia: bool, offline: bool, configured: bool,
    ) -> Option<Self> {
        let base = plan.spawn;
        let ceiling = logical.min(24);
        // Respect the explicit pool, AMD's compiler limit, small machines,
        // the offline pool and the separate startup-recovery experiment.
        if !native_nvidia || offline || configured || ram_gib.unwrap_or(0) < 30
            || base < 8 || base != plan.initial || ceiling <= base
        {
            return None;
        }
        Some(Self { base, ceiling, slots: base, peak: base, jobs: 0, healthy: None })
    }

    pub(super) fn reset(&mut self) {
        self.slots = self.base;
        self.healthy = None;
    }

    pub(super) fn observe(&mut self, headroom: Option<u64>, outstanding: u64, now: Instant) {
        let bytes = headroom.unwrap_or(0);
        if bytes < FLOOR {
            self.reset();
            return;
        }
        if self.slots >= self.ceiling || outstanding <= self.slots as u64
            || bytes < FLOOR + STEP as u64 * PHYS_PER_WORKER
        {
            self.healthy = None;
            return;
        }
        let since = self.healthy.get_or_insert(now);
        if now.duration_since(*since) >= INTERVAL {
            self.slots = (self.slots + STEP).min(self.ceiling);
            self.peak = self.peak.max(self.slots);
            *since = now;
        }
    }

    pub(super) fn claimed(&mut self, worker: usize) {
        self.jobs += u64::from(worker >= self.base);
    }

    pub(super) fn report(self) {
        tracing::info!(
            base = self.base, ceiling = self.ceiling, peak_slots = self.peak, extra_jobs = self.jobs,
            "host pipeline workers: loading burst ended"
        );
    }
}
