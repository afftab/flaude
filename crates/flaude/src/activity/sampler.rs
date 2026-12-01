//! Runs one whole sample off the main thread (SPEC §3.15.3): the caller hands over the
//! app pid and each tab's foreground pid, this gathers every process read (walking each
//! tab's tree up to the shell that is Flaude's child), reduces it to a [`Snapshot`], and
//! keeps the baselines the next delta needs. All OS access lives in [`super::sys`].

use super::snapshot::{self, RawRead, RawTable, Snapshot, TabUsage};
use super::sys;
use crate::tabs::TabId;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Baselines of the previous sample, updated by every [`Sampler::sample`] call.
#[derive(Default)]
struct SampleState {
    previous: RawTable,
    wall: Option<Instant>,
}

/// The sampler owned by the panel; cheap to keep, safe to share with the background queue.
pub struct Sampler {
    state: Arc<Mutex<SampleState>>,
}

impl Sampler {
    /// A fresh sampler with empty baselines (the first sample has no CPU delta).
    pub fn new() -> Arc<Sampler> {
        Arc::new(Sampler {
            state: Arc::new(Mutex::new(SampleState::default())),
        })
    }

    /// Forget the baselines, so the next sample starts over (the panel reopened: without
    /// this the first CPU value would be an average over the whole time in between).
    pub fn reset(&self) {
        *self.state.lock().expect("activity sampler mutex") = SampleState::default();
    }

    /// One whole sample of `app_pid` and `tabs` (foreground pid per tab, sidebar order).
    /// Callable from any thread; the panel calls it on a background queue.
    pub fn sample(&self, app_pid: i32, tabs: &[(TabId, i32)]) -> Snapshot {
        super::count_sample();
        let mut state = self.state.lock().expect("activity sampler mutex");
        let wall = state.wall.map(|then| then.elapsed().as_secs_f64());
        let trees = tab_trees(app_pid, tabs);
        let now = read_table(app_pid, &trees);
        let tabs_usage: Vec<TabUsage> = trees
            .iter()
            .map(|tree| TabUsage {
                id: tree.id,
                readable: tree.readable,
                usage: snapshot::usage_for(&tree.pids, &now, &state.previous, wall_or_zero(wall)),
            })
            .collect();
        let app = snapshot::usage_for(&[app_pid], &now, &state.previous, wall_or_zero(wall));
        let total = snapshot::total_of(&app, &tabs_usage);
        state.previous = now;
        state.wall = Some(Instant::now());
        Snapshot {
            app,
            tabs: tabs_usage,
            total,
        }
    }
}

/// One tab's resolved tree: the pids its row sums.
struct TabTree {
    id: TabId,
    readable: bool,
    pids: Vec<i32>,
}

/// Resolve each tab's root (walk up to the child of the app, else the foreground pid
/// itself) and collect its descendants (SPEC §3.15.2).
fn tab_trees(app_pid: i32, tabs: &[(TabId, i32)]) -> Vec<TabTree> {
    let mut trees = Vec::with_capacity(tabs.len());
    for (id, foreground) in tabs {
        if *foreground <= 0 {
            trees.push(TabTree {
                id: *id,
                readable: false,
                pids: Vec::new(),
            });
            continue;
        }
        let root = snapshot::tab_root(app_pid, *foreground, &|pid| sys::parent_pid(pid))
            .unwrap_or(*foreground);
        let pids = snapshot::tree_pids(root, &|pid| sys::child_pids(pid));
        trees.push(TabTree {
            id: *id,
            readable: true,
            pids,
        });
    }
    trees
}

/// Read the app pid and every pid of every tab tree once, into one table.
fn read_table(app_pid: i32, trees: &[TabTree]) -> RawTable {
    let mut now = RawTable::new();
    let add = |pid: i32, now: &mut RawTable| {
        if let Some(read) = sys::read_process(pid) {
            let raw = RawRead {
                cpu: read.cpu_sample(),
                memory_bytes: read.memory_bytes,
                threads: read.threads,
            };
            now.insert(pid, raw);
        }
    };
    add(app_pid, &mut now);
    for tree in trees {
        for pid in &tree.pids {
            add(*pid, &mut now);
        }
    }
    now
}

fn wall_or_zero(wall: Option<f64>) -> f64 {
    wall.unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_own_process_twice_produces_a_delta() {
        let sampler = Sampler::new();
        let pid = std::process::id() as i32;
        let first = sampler.sample(pid, &[]);
        assert!(first.app.memory_bytes.is_some(), "own memory is readable");
        assert_eq!(
            first.app.cpu_percent, None,
            "no baseline on the first sample"
        );
        // Burn a little CPU so the second sample has a measurable delta.
        let spin = std::time::Instant::now();
        while spin.elapsed().as_millis() < 30 {
            std::hint::black_box(0u64.count_ones());
        }
        let second = sampler.sample(pid, &[]);
        let cpu = second.app.cpu_percent.expect("a delta after a baseline");
        assert!(
            (0.0..400.0).contains(&cpu),
            "plausible percent of one core: {cpu}"
        );
        assert!(second.total.memory_bytes >= first.total.memory_bytes);
    }

    #[test]
    fn a_reset_sampler_has_no_baseline_again() {
        let sampler = Sampler::new();
        let pid = std::process::id() as i32;
        let _ = sampler.sample(pid, &[]);
        sampler.reset();
        let after = sampler.sample(pid, &[]);
        assert_eq!(
            after.app.cpu_percent, None,
            "a reopened panel must not show a long-term average as current CPU"
        );
        assert!(after.app.memory_bytes.is_some(), "memory needs no baseline");
    }

    #[test]
    fn a_tab_without_a_foreground_pid_is_an_unreadable_row() {
        let sampler = Sampler::new();
        let id = TabId::new();
        let snapshot = sampler.sample(std::process::id() as i32, &[(id, 0)]);
        let row = snapshot.tabs.first().expect("one tab row");
        assert_eq!(row.id, id);
        assert!(!row.readable);
        assert_eq!(row.usage, Default::default());
    }

    #[test]
    fn tab_rows_keep_the_given_order() {
        let sampler = Sampler::new();
        let ids = [TabId::new(), TabId::new(), TabId::new()];
        let targets: Vec<(TabId, i32)> = ids.iter().map(|id| (*id, 0)).collect();
        let snapshot = sampler.sample(std::process::id() as i32, &targets);
        let order: Vec<TabId> = snapshot.tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(order, ids);
    }
}
