//! Pure sampling arithmetic and process-tree logic for the Activity panel (SPEC §3.15.3).
//!
//! Nothing here touches AppKit or the OS: percentages, tree walks and sums are decided in
//! tested functions, and the system layer only feeds them raw reads. `None` always means
//! "could not be measured" (process gone, pid reused, no baseline yet); the panel renders
//! it as an em dash (SPEC §3.15.2).

use crate::tabs::TabId;
use std::collections::{HashMap, HashSet, VecDeque};

/// The largest parent chain walked to find a tab's root (a daemonised reparent chain can
/// be long; a loop must not hang the sampler).
const MAX_ANCESTRY: usize = 64;

/// The largest process tree collected per tab (a fork bomb must not stall a sample).
const MAX_TREE: usize = 512;

/// Resource use of one row: the app, one tab's whole tree, or the total.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    /// Percent of ONE core (100 = one full core; a multi-threaded tree can exceed 100).
    pub cpu_percent: Option<f64>,
    /// Sum of physical footprints, bytes.
    pub memory_bytes: Option<u64>,
    /// Sum of thread counts (shown on the Flaude row).
    pub threads: Option<u32>,
}

/// One tab's row, in sidebar order.
#[derive(Clone, Debug, PartialEq)]
pub struct TabUsage {
    pub id: TabId,
    /// `false` when no foreground pid is known, so the row shows an em dash.
    pub readable: bool,
    pub usage: Usage,
}

/// One complete sample (SPEC §3.15.2): the app, every tab in sidebar order, and the total.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub app: Usage,
    pub tabs: Vec<TabUsage>,
    pub total: Usage,
}

/// The cumulative CPU seconds and identity of one process at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CpuSample {
    pub cpu_seconds: f64,
    /// Process start time from the kernel; a change between samples means pid reuse.
    pub start_time: u64,
}

/// CPU percent between two samples of one process (SPEC §3.15.3): the delta of cumulative
/// CPU time divided by the wall-clock delta, in percent of one core.
///
/// Returns `None` when the delta cannot be trusted: no wall time between samples, a
/// different start time (the pid was reused by a new process), or a cumulative time that
/// went backwards (a counter reset, for example across an exec).
pub fn cpu_percent(prev: CpuSample, now: CpuSample, wall_seconds: f64) -> Option<f64> {
    if !wall_seconds.is_finite() || wall_seconds <= 0.0 {
        return None;
    }
    if prev.start_time != now.start_time {
        return None;
    }
    if now.cpu_seconds < prev.cpu_seconds {
        return None;
    }
    let percent = (now.cpu_seconds - prev.cpu_seconds) / wall_seconds * 100.0;
    if !percent.is_finite() {
        return None;
    }
    Some(percent.max(0.0))
}

/// The root of a tab's tree (SPEC §3.15.2): walking up from the foreground pid, the first
/// ancestor that is a direct child of `app_pid` (normally the tab's shell). `None` when the
/// walk cannot finish (process gone mid-walk, reparented to launchd, a cycle, or a chain
/// longer than [`MAX_ANCESTRY`]); the caller then falls back to `foreground` itself.
pub fn tab_root(
    app_pid: i32,
    foreground: i32,
    parent_of: &impl Fn(i32) -> Option<i32>,
) -> Option<i32> {
    if foreground <= 0 || app_pid <= 0 {
        return None;
    }
    let mut current = foreground;
    // The latest pid whose own attributes could be read: `parent_of(current)` succeeding
    // proves `current` was readable, and every step leaves the previous pid behind.
    let mut readable = foreground;
    let mut seen = HashSet::from([foreground]);
    for _ in 0..MAX_ANCESTRY {
        if current == app_pid {
            return None;
        }
        match parent_of(current) {
            Some(parent) if parent == app_pid => return Some(current),
            // The chain cannot continue from `current` because its parent cannot be read
            // — macOS wraps every tab in a setuid-root `login`, whose own attributes are
            // hidden — or because the chain leaves to launchd. The highest readable
            // process is then the tab's root: its descendants are the shell's work.
            None => return Some(readable),
            // `current`'s parent could be read and is launchd: `current` itself is the
            // highest readable process, the tab's root (its own work counts).
            Some(parent) if parent <= 1 => return Some(current),
            Some(parent) if !seen.insert(parent) => return None,
            Some(parent) => {
                readable = current;
                current = parent;
            }
        }
    }
    None
}

/// Every pid of a tab's tree: `root` plus all its descendants, breadth-first so the order
/// is deterministic. Cycles and over-large trees are cut at [`MAX_TREE`].
pub fn tree_pids(root: i32, children_of: &impl Fn(i32) -> Vec<i32>) -> Vec<i32> {
    if root <= 0 {
        return Vec::new();
    }
    let mut tree = Vec::new();
    let mut queue = VecDeque::from([root]);
    let mut seen = HashSet::from([root]);
    while let Some(pid) = queue.pop_front() {
        if tree.len() >= MAX_TREE {
            break;
        }
        tree.push(pid);
        for child in children_of(pid) {
            if child > 0 && seen.insert(child) {
                queue.push_back(child);
            }
        }
    }
    tree
}

/// One process as the system layer read it, already in display units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawRead {
    pub cpu: CpuSample,
    pub memory_bytes: u64,
    pub threads: u32,
}

/// All processes of one sample, by pid.
pub type RawTable = HashMap<i32, RawRead>;

/// Sum the usage of `pids` between the previous and current reads.
///
/// A pid missing from `now` exited between samples: it contributes nothing. A pid missing
/// from `previous` has no baseline yet: it contributes memory and threads but no CPU
/// percent this round. When no pid of the tree could be read at all, every field is `None`
/// (the row shows dashes).
pub fn usage_for(pids: &[i32], now: &RawTable, previous: &RawTable, wall_seconds: f64) -> Usage {
    let mut usage = Usage::default();
    let mut cpu_known = false;
    let mut any_read = false;
    for &pid in pids {
        let Some(read) = now.get(&pid) else {
            continue;
        };
        any_read = true;
        add_memory(&mut usage, read.memory_bytes);
        usage.threads = Some(usage.threads.unwrap_or(0) + read.threads);
        let Some(before) = previous.get(&pid) else {
            continue;
        };
        if let Some(percent) = cpu_percent(before.cpu, read.cpu, wall_seconds) {
            usage.cpu_percent = Some(usage.cpu_percent.unwrap_or(0.0) + percent);
            cpu_known = true;
        }
    }
    if !any_read {
        usage.threads = None;
    }
    if !cpu_known {
        usage.cpu_percent = None;
    }
    usage
}

/// The Total row (SPEC §3.15.2): the app plus every readable tab tree. (Trees are disjoint:
/// each roots at its own shell, a child of the app.)
pub fn total_of(app: &Usage, tabs: &[TabUsage]) -> Usage {
    let mut total = Usage::default();
    add_usage(&mut total, app);
    for tab in tabs.iter().filter(|tab| tab.readable) {
        add_usage(&mut total, &tab.usage);
    }
    total
}

fn add_memory(usage: &mut Usage, bytes: u64) {
    usage.memory_bytes = Some(usage.memory_bytes.unwrap_or(0).saturating_add(bytes));
}

fn add_usage(total: &mut Usage, part: &Usage) {
    if let Some(cpu) = part.cpu_percent {
        total.cpu_percent = Some(total.cpu_percent.unwrap_or(0.0) + cpu);
    }
    if let Some(bytes) = part.memory_bytes {
        add_memory(total, bytes);
    }
    if let Some(threads) = part.threads {
        total.threads = Some(total.threads.unwrap_or(0).saturating_add(threads));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(cpu: f64, started: u64) -> CpuSample {
        CpuSample {
            cpu_seconds: cpu,
            start_time: started,
        }
    }

    fn read(cpu: f64, started: u64, memory: u64, threads: u32) -> RawRead {
        RawRead {
            cpu: sample(cpu, started),
            memory_bytes: memory,
            threads,
        }
    }

    fn id(value: u128) -> TabId {
        TabId(uuid::Uuid::from_u128(value))
    }

    #[test]
    fn idle_and_busy_and_multithreaded_percents() {
        // idle: no CPU time between samples
        assert_eq!(cpu_percent(sample(1.5, 9), sample(1.5, 9), 1.0), Some(0.0));
        // busy: one full core
        assert_eq!(
            cpu_percent(sample(1.0, 9), sample(2.0, 9), 1.0),
            Some(100.0)
        );
        // multi-threaded: three cores' worth
        assert_eq!(
            cpu_percent(sample(1.0, 9), sample(4.0, 9), 1.0),
            Some(300.0)
        );
        // the wall delta scales the percentage
        assert_eq!(cpu_percent(sample(0.0, 9), sample(0.5, 9), 2.0), Some(25.0));
        // fractions survive
        let percent = cpu_percent(sample(0.0, 9), sample(0.123, 9), 1.0).unwrap();
        assert!((percent - 12.3).abs() < 0.01, "{percent}");
    }

    #[test]
    fn unusable_deltas_are_none() {
        // no wall time
        assert_eq!(cpu_percent(sample(1.0, 9), sample(2.0, 9), 0.0), None);
        assert_eq!(cpu_percent(sample(1.0, 9), sample(2.0, 9), f64::NAN), None);
        // pid reuse: a new process under the same pid
        assert_eq!(cpu_percent(sample(1.0, 9), sample(2.0, 10), 1.0), None);
        // counter reset: cumulative time went backwards
        assert_eq!(cpu_percent(sample(2.0, 9), sample(1.0, 9), 1.0), None);
    }

    #[test]
    fn root_walk_finds_the_child_of_the_app() {
        // app -> shell -> claude -> node -> vim (the foreground pid)
        let parent_of = |pid: i32| match pid {
            50 => Some(10), // vim's parent is node
            40 => Some(20), // node's parent is claude
            20 => Some(10), // claude's parent is shell
            10 => Some(1),  // shell's parent is the app
            _ => None,
        };
        assert_eq!(tab_root(1, 50, &parent_of), Some(10));
        // the shell itself is the foreground pid
        assert_eq!(tab_root(1, 10, &parent_of), Some(10));
    }

    #[test]
    fn root_walk_stops_at_the_highest_readable_ancestor() {
        // reparented to launchd: the foreground pid itself is the root
        let parent_of = |pid: i32| match pid {
            30 => Some(1),
            _ => None,
        };
        assert_eq!(tab_root(100, 30, &parent_of), Some(30));
        // macOS wraps every tab in a setuid-root `login` whose own attributes cannot be
        // read (30 = shell, 20 = the unreadable wrapper): the root is the shell, so the
        // tree still covers the shell's whole work
        let login_wrapped = |pid: i32| match pid {
            30 => Some(20),
            _ => None,
        };
        assert_eq!(tab_root(100, 30, &login_wrapped), Some(30));
        // a chain that reaches Flaude still roots at Flaude's child
        let wrapped_under_the_app = |pid: i32| match pid {
            30 => Some(20),
            20 => Some(100),
            _ => None,
        };
        assert_eq!(tab_root(100, 30, &wrapped_under_the_app), Some(20));
        // a cycle in the chain stays a fallback to the foreground pid
        let cycle = |pid: i32| match pid {
            30 => Some(40),
            40 => Some(30),
            _ => None,
        };
        assert_eq!(tab_root(100, 30, &cycle), None);
        // reparented to launchd one step up: the process whose parent is launchd is the
        // root, not the foreground child below it (its own CPU and memory must count)
        let orphaned_shell = |pid: i32| match pid {
            30 => Some(20),
            20 => Some(1),
            _ => None,
        };
        assert_eq!(tab_root(100, 30, &orphaned_shell), Some(20));
        // nonsense inputs
        let gone = |_: i32| None;
        assert_eq!(tab_root(100, 0, &gone), None);
        assert_eq!(tab_root(0, 30, &gone), None);
    }

    #[test]
    fn trees_collect_root_and_descendants() {
        // shell -> {claude, vim}; claude -> {node}
        let children_of = |pid: i32| match pid {
            10 => vec![20, 30],
            20 => vec![40],
            _ => Vec::new(),
        };
        assert_eq!(tree_pids(10, &children_of), vec![10, 20, 30, 40]);
        // a cycle cannot loop forever and deduplicates
        let looping = |pid: i32| match pid {
            10 => vec![20],
            20 => vec![10, 30],
            _ => Vec::new(),
        };
        assert_eq!(tree_pids(10, &looping), vec![10, 20, 30]);
        // nonsense root
        assert!(tree_pids(0, &children_of).is_empty());
        assert!(tree_pids(-5, &children_of).is_empty());
    }

    #[test]
    fn deep_trees_are_capped() {
        let chain = |pid: i32| vec![pid + 1];
        let tree = tree_pids(1, &chain);
        assert_eq!(tree.len(), MAX_TREE, "a runaway chain stops at the cap");
        assert_eq!(tree.first(), Some(&1));
    }

    #[test]
    fn usage_sums_a_tree() {
        let mut now = RawTable::new();
        now.insert(10, read(1.0, 7, 40 * MB, 3));
        now.insert(20, read(2.0, 7, 60 * MB, 5));
        let mut previous = RawTable::new();
        previous.insert(10, read(0.5, 7, 30 * MB, 3));
        previous.insert(20, read(0.0, 7, 20 * MB, 5));
        let usage = usage_for(&[10, 20], &now, &previous, 1.0);
        // (1.0-0.5) + (2.0-0.0) seconds over 1 s wall = 250%
        assert_eq!(usage.cpu_percent, Some(250.0));
        assert_eq!(usage.memory_bytes, Some(100 * MB));
        assert_eq!(usage.threads, Some(8));
    }

    #[test]
    fn a_process_that_exits_between_samples_drops_out() {
        let mut now = RawTable::new();
        now.insert(10, read(1.0, 7, 40 * MB, 3));
        let mut previous = RawTable::new();
        previous.insert(10, read(0.5, 7, 30 * MB, 3));
        previous.insert(20, read(0.0, 7, 20 * MB, 5));
        let usage = usage_for(&[10, 20], &now, &previous, 1.0);
        // pid 20 is gone: only pid 10's delta counts
        assert_eq!(usage.cpu_percent, Some(50.0));
        assert_eq!(usage.memory_bytes, Some(40 * MB));
        assert_eq!(usage.threads, Some(3));
    }

    #[test]
    fn pid_reuse_resets_the_delta_but_keeps_memory() {
        let mut now = RawTable::new();
        // the "same" pid, but a new process (start time changed) with more memory
        now.insert(10, read(5.0, 8, 90 * MB, 9));
        let mut previous = RawTable::new();
        previous.insert(10, read(1.0, 7, 30 * MB, 3));
        let usage = usage_for(&[10], &now, &previous, 1.0);
        assert_eq!(usage.cpu_percent, None, "no trustworthy delta after reuse");
        assert_eq!(usage.memory_bytes, Some(90 * MB));
        assert_eq!(usage.threads, Some(9));
    }

    #[test]
    fn an_unreadable_tree_is_all_none() {
        let now = RawTable::new();
        let previous = RawTable::new();
        let usage = usage_for(&[10, 20], &now, &previous, 1.0);
        assert_eq!(usage, Usage::default());
    }

    #[test]
    fn a_new_pid_has_memory_but_no_percent_yet() {
        let mut now = RawTable::new();
        now.insert(10, read(1.0, 7, 40 * MB, 3));
        let usage = usage_for(&[10], &now, &RawTable::new(), 1.0);
        assert_eq!(usage.cpu_percent, None, "no baseline on the first sample");
        assert_eq!(usage.memory_bytes, Some(40 * MB));
        assert_eq!(usage.threads, Some(3));
    }

    #[test]
    fn totals_sum_the_app_and_readable_tabs_in_order() {
        let app = Usage {
            cpu_percent: Some(2.0),
            memory_bytes: Some(50 * MB),
            threads: Some(11),
        };
        let tabs = vec![
            TabUsage {
                id: id(1),
                readable: true,
                usage: Usage {
                    cpu_percent: Some(100.0),
                    memory_bytes: Some(10 * MB),
                    threads: Some(2),
                },
            },
            TabUsage {
                id: id(2),
                readable: false,
                usage: Usage::default(),
            },
            TabUsage {
                id: id(3),
                readable: true,
                usage: Usage {
                    cpu_percent: None,
                    memory_bytes: Some(5 * MB),
                    threads: None,
                },
            },
        ];
        let total = total_of(&app, &tabs);
        // the unreadable tab contributes nothing; tab 3 only memory
        assert_eq!(total.cpu_percent, Some(102.0));
        assert_eq!(total.memory_bytes, Some(65 * MB));
        assert_eq!(total.threads, Some(13));
        // order is preserved for the panel rows
        let order: Vec<TabId> = tabs.iter().map(|tab| tab.id).collect();
        assert_eq!(order, vec![id(1), id(2), id(3)]);
    }

    const MB: u64 = 1024 * 1024;
}
