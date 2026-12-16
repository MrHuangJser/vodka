use super::*;

const GIB: u64 = 1 << 30;
const NORMAL: WorkerPlan = WorkerPlan { steady: 8, initial: 8, spawn: 8 };

fn burst() -> loading::Burst {
    loading::Burst::automatic(&NORMAL, 24, Some(31), true, false, false).unwrap()
}

#[test]
fn only_automatic_live_loading_borrows_slots() {
    let build = loading::Burst::automatic;
    assert!(build(&NORMAL, 24, Some(31), true, true, false).is_none());
    assert!(build(&NORMAL, 24, Some(31), true, false, true).is_none());
    assert!(build(&NORMAL, 24, Some(31), false, false, false).is_none());
    assert!(build(&NORMAL, 24, None, true, false, false).is_none());
    assert!(build(&NORMAL, 24, Some(23), true, false, false).is_none());
    assert!(build(&NORMAL, 8, Some(31), true, false, false).is_none());
    let fitted = WorkerPlan { steady: 5, initial: 5, spawn: 5 };
    assert!(build(&fitted, 24, Some(31), true, false, false).is_none());
    let reserve = WorkerPlan { steady: 4, initial: 5, spawn: 8 };
    assert!(build(&reserve, 24, Some(31), true, false, false).is_none());
    assert_eq!(build(&NORMAL, 64, Some(31), true, false, false).unwrap().ceiling, 24);
}

#[test]
fn healthy_backlog_can_reach_all_24_processors_not_in_one_step() {
    let mut burst = burst();
    let start = Instant::now();
    for i in 0..=12 {
        let now = start + Duration::from_millis(i * 250);
        for _ in 0..64 {
            burst.observe(Some(9 * GIB), 2758, now);
        }
        assert_eq!(burst.slots, (8 + 2 * i as usize).min(24));
    }
    burst.observe(Some(4 * GIB - 1), 2758, start + Duration::from_secs(4));
    assert_eq!(burst.slots, 8);
}

#[test]
fn short_tail_and_memory_shortfall_cannot_grant_extra_workers() {
    let mut burst = burst();
    let now = Instant::now();
    for i in 0..5 {
        let now = now + Duration::from_secs(i);
        burst.observe(Some(16 * GIB), 8, now);
        burst.observe(Some(7 * GIB - 1), 99, now);
        assert_eq!(burst.slots, 8);
    }
    for i in [5, 6] {
        burst.observe(Some(7 * GIB), 99, now + Duration::from_secs(i));
    }
    assert_eq!(burst.slots, 10);
    burst.observe(None, 99, now + Duration::from_secs(7));
    assert_eq!(burst.slots, 8);
}

#[test]
fn low_physical_or_commit_memory_parks_extras_but_worker_zero_drains() {
    for available in [(9 * GIB, 3 * GIB), (3 * GIB, 9 * GIB)] {
        let mut q = Queue::new();
        let mut b = burst();
        b.slots = 24;
        q.loading = Some(b);
        let p = Arc::new(Pending::new(Vec::new(), None));
        assert_eq!(q.push(&p, REQUESTED), Some(true));
        assert!(q.pause_for_memory(8, || Some(available)));
        assert_eq!(q.loading.as_ref().unwrap().slots, 8);
        assert!(q.pause_for_memory(1, || Some((GIB - 1, 9 * GIB))));
        assert_eq!(q.pressure(24).unwrap().slots, 1);
        assert!(!q.pause_for_memory(0, || panic!("zero must be eligible")));
        assert!(Arc::ptr_eq(&q.pop(0).unwrap(), &p));
    }
}

#[test]
fn menu_drain_parks_extra_workers_until_the_render_fence_releases_them() {
    let mut q = Queue::new();
    q.loading = Some(burst());
    q.loading.as_mut().unwrap().slots = 24;
    q.end_phase(false);
    assert_eq!(q.loading.as_ref().unwrap().slots, 8);
    for w in 8..24 {
        assert!(!q.retire_worker(w, &NORMAL, false));
        assert!(matches!(Work::for_worker(w, 3, 3, false), Work::Parked));
        assert!(matches!(Work::for_worker(w, 3, 3, true), Work::Any));
    }
    q.end_phase(true);
    q.loading.take();
    for w in 0..24 {
        assert_eq!(q.retire_worker(w, &NORMAL, true), w >= 8);
        assert_eq!(q.retire_worker(w, &NORMAL, false), w >= 8);
        assert_eq!(matches!(Work::for_worker(w, 3, 3, false), Work::Any), w < 3);
    }
}
