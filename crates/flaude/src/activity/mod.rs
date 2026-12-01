//! The Activity panel (SPEC §3.15): app and per-tab CPU, memory and thread use, sampled
//! only while somebody is looking.
//!
//! - [`snapshot`]: the pure, unit-tested arithmetic (CPU percent from cumulative-time
//!   deltas, process trees from a parent map, sums, pid-reuse protection).
//! - [`sys`]: the only `unsafe` code, libproc reads that fail as `None`.
//! - [`sampler`]: one whole sample on a background queue, posting a typed [`Snapshot`] to
//!   the main queue (CPU cost target: under 0.5% with 20 tabs).
//! - [`panel`]: the reused 360 pt floating panel, its one-second timer and its lifecycle
//!   (create on open, cancel on close; nothing samples while closed or the app is in the
//!   background).
//!
//! Debug builds also expose a sampler-invocation counter and the last snapshot to the
//! input driver, so "nothing samples while closed" is asserted, not assumed.

mod panel;
mod sampler;
mod snapshot;
mod sys;

pub use panel::{close, open};
pub use snapshot::Snapshot;

/// The shell at the root of `foreground`'s process tree (the app's child the foreground
/// process descends from), or the highest readable ancestor; `None` when the walk cannot
/// finish. The controller reads a tab's directory from it (SPEC §3.4.2).
pub fn shell_of(app_pid: i32, foreground: i32) -> Option<i32> {
    snapshot::tab_root(app_pid, foreground, &sys::parent_pid).filter(|root| *root != app_pid)
}

#[cfg(debug_assertions)]
mod debug {
    use super::Snapshot;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// How many times the sampler has actually run (any thread).
    static SAMPLES: AtomicU64 = AtomicU64::new(0);

    thread_local! {
        static LAST: RefCell<Option<Snapshot>> = const { RefCell::new(None) };
    }

    pub fn count_sample() {
        SAMPLES.fetch_add(1, Ordering::Relaxed);
    }

    pub fn sample_count() -> u64 {
        SAMPLES.load(Ordering::Relaxed)
    }

    pub fn remember(snapshot: &Snapshot) {
        LAST.with(|slot| *slot.borrow_mut() = Some(snapshot.clone()));
    }

    pub fn last() -> Option<Snapshot> {
        LAST.with(|slot| slot.borrow().clone())
    }
}

/// Count one sampler invocation (debug only; the input driver asserts on it).
#[cfg(debug_assertions)]
pub(crate) fn count_sample() {
    debug::count_sample();
}

#[cfg(not(debug_assertions))]
pub(crate) fn count_sample() {}

/// Remember the last applied snapshot for the input driver (debug only).
#[cfg(debug_assertions)]
pub(crate) fn remember_snapshot(snapshot: &Snapshot) {
    debug::remember(snapshot);
}

#[cfg(not(debug_assertions))]
pub(crate) fn remember_snapshot(_snapshot: &Snapshot) {}

/// The sampler invocation count (debug only; `expect-samples` in a `.ui` script).
#[cfg(debug_assertions)]
pub fn debug_sample_count() -> u64 {
    debug::sample_count()
}

/// The last applied snapshot (debug only; `expect-activity` in a `.ui` script).
#[cfg(debug_assertions)]
pub fn debug_last_snapshot() -> Option<Snapshot> {
    debug::last()
}
