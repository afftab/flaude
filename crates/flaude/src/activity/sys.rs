//! The only `unsafe` code of the Activity feature (SPEC §3.15.3, §11.1.1): reading
//! processes with libproc. Every failure (process gone, no permission, kernel process) is
//! `None` or an empty list, never a panic, matching `agent_detect::process`.

use std::sync::OnceLock;

/// `proc_listpids` kind "children of one parent" (`PROC_PPID_ONLY`, libproc.h).
const PROC_PPID_ONLY: u32 = 6;

/// One process as the Activity sampler needs it, in display units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessRead {
    /// Cumulative user + system CPU, seconds (mach ticks converted through the timebase).
    pub cpu_seconds: f64,
    /// Kernel start time; changes when a pid is reused.
    pub start_time: u64,
    /// `ri_phys_footprint`, bytes.
    pub memory_bytes: u64,
    /// `pti_threadnum`.
    pub threads: u32,
}

impl ProcessRead {
    /// The baseline this read establishes for the next delta (pid reuse protection).
    pub fn cpu_sample(&self) -> super::snapshot::CpuSample {
        super::snapshot::CpuSample {
            cpu_seconds: self.cpu_seconds,
            start_time: self.start_time,
        }
    }
}

/// Everything needed of one process, or `None` when any essential read failed.
pub fn read_process(pid: i32) -> Option<ProcessRead> {
    if pid <= 0 {
        return None;
    }
    let (cpu_ticks, memory_bytes) = rusage(pid)?;
    let (_, start_time) = bsd_info(pid)?;
    Some(ProcessRead {
        cpu_seconds: cpu_ticks as f64 * seconds_per_tick(),
        start_time,
        memory_bytes,
        threads: thread_count(pid).unwrap_or(0),
    })
}

/// The parent of `pid`, or `None` when it cannot be read (process gone).
pub fn parent_pid(pid: i32) -> Option<i32> {
    let (parent, _) = bsd_info(pid)?;
    Some(parent)
}

/// The direct children of `ppid`, empty when there are none or the list cannot be read.
pub fn child_pids(ppid: i32) -> Vec<i32> {
    if ppid <= 0 {
        return Vec::new();
    }
    // First call with a null buffer returns the byte count needed (libproc contract).
    // SAFETY: a null buffer with size 0 is the documented sizing call; `ppid` is a plain
    // process id cast to the `typeinfo` argument.
    let needed =
        unsafe { libc::proc_listpids(PROC_PPID_ONLY, ppid as u32, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return Vec::new();
    }
    let mut pids = vec![0i32; needed as usize / std::mem::size_of::<i32>() + 1];
    let capacity = (pids.len() * std::mem::size_of::<i32>()) as libc::c_int;
    // SAFETY: `pids` holds `capacity` bytes of valid, aligned memory for the pid array the
    // call writes; the buffer is larger than the requested size from the sizing call.
    let filled = unsafe {
        libc::proc_listpids(
            PROC_PPID_ONLY,
            ppid as u32,
            pids.as_mut_ptr().cast(),
            capacity,
        )
    };
    if filled <= 0 {
        return Vec::new();
    }
    pids.truncate(filled as usize / std::mem::size_of::<i32>());
    pids.retain(|pid| *pid > 0);
    pids
}

/// CPU ticks (user + system) and physical footprint from `proc_pid_rusage`.
fn rusage(pid: i32) -> Option<(u64, u64)> {
    let mut info: libc::rusage_info_v0 = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is valid for `size_of::<rusage_info_v0>()` bytes, matching the
    // `RUSAGE_INFO_V0` flavor the call fills; the pid is a plain process id.
    let ok = unsafe {
        libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V0,
            (&mut info as *mut libc::rusage_info_v0).cast(),
        )
    } == 0;
    if !ok {
        return None;
    }
    let ticks = info.ri_user_time.checked_add(info.ri_system_time)?;
    Some((ticks, info.ri_phys_footprint))
}

/// Parent pid and kernel start time from `PROC_PIDTBSDINFO`.
fn bsd_info(pid: i32) -> Option<(i32, u64)> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is valid for `size` bytes, which matches the `PROC_PIDTBSDINFO`
    // flavor the call fills; the `arg` parameter is unused by this flavor (0).
    let filled = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    if filled != size {
        return None;
    }
    let start = info
        .pbi_start_tvsec
        .checked_mul(1_000_000)?
        .checked_add(info.pbi_start_tvusec)?;
    Some((info.pbi_ppid as i32, start))
}

/// Thread count from `PROC_PIDTASKINFO` (`pti_threadnum`).
fn thread_count(pid: i32) -> Option<u32> {
    let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    // SAFETY: `info` is valid for `size` bytes, which matches the `PROC_PIDTASKINFO`
    // flavor the call fills; the `arg` parameter is unused by this flavor (0).
    let filled = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKINFO,
            0,
            (&mut info as *mut libc::proc_taskinfo).cast(),
            size,
        )
    };
    if filled != size {
        return None;
    }
    Some(info.pti_threadnum.max(0) as u32)
}

/// `mach_timebase_info`'s numerator/denominator pair. Bound here because `libc`
/// deprecates its own declarations in favour of the `mach2` crate, which this crate
/// does not otherwise need.
#[repr(C)]
struct MachTimebaseInfo {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    /// The documented Darwin `mach_timebase_info`: fills `info` with the scale that
    /// converts mach absolute time ticks into nanoseconds, and returns 0 on success.
    fn mach_timebase_info(info: *mut MachTimebaseInfo) -> libc::c_int;
}

/// Seconds per mach tick: `ri_user_time`/`ri_system_time` are mach absolute time ticks,
/// whose scale differs by platform (1 ns on Intel, 125/3 ns on this Apple Silicon
/// machine — verified against a 0.5 s busy spin and `/usr/bin/yes`).
fn seconds_per_tick() -> f64 {
    static SECONDS: OnceLock<f64> = OnceLock::new();
    *SECONDS.get_or_init(|| {
        let mut info = MachTimebaseInfo { numer: 0, denom: 0 };
        // SAFETY: `info` is the out-parameter the call requires, and the symbol is the
        // documented Darwin one above.
        let ok = unsafe { mach_timebase_info(&mut info) } == 0;
        if ok && info.denom != 0 {
            f64::from(info.numer) / f64::from(info.denom) / 1e9
        } else {
            1e-9
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_process_is_readable() {
        let read = read_process(std::process::id() as i32).expect("own process readable");
        assert!(
            read.memory_bytes > 1_000_000,
            "footprint is bytes: {read:?}"
        );
        assert!(read.threads >= 1);
        assert!(read.start_time > 0);
        // The timebase conversion keeps CPU seconds plausible: this test process has
        // burned at least some milliseconds of CPU but far less than a day.
        assert!(read.cpu_seconds > 0.0);
        assert!(read.cpu_seconds < 86_400.0, "{:?}", read.cpu_seconds);
        // a second read sees the same (or a later) cumulative time
        let again = read_process(std::process::id() as i32).expect("readable again");
        assert!(again.cpu_seconds >= read.cpu_seconds);
        assert_eq!(again.start_time, read.start_time);
    }

    #[test]
    fn dead_and_invalid_pids_are_none() {
        assert!(read_process(0).is_none());
        assert!(read_process(-1).is_none());
        assert!(parent_pid(i32::MAX).is_none());
        assert!(child_pids(0).is_empty());
    }

    #[test]
    fn a_child_is_listed_under_its_parent() {
        use std::process::{Command, Stdio};
        let mut child = Command::new("/bin/sleep")
            .arg("5")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id() as i32;
        let read = read_process(pid);
        let parent = parent_pid(pid);
        let children = child_pids(std::process::id() as i32);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(read.map(|r| r.start_time > 0), Some(true));
        assert_eq!(parent.map(|p| p > 0), Some(true));
        assert!(
            children.contains(&pid),
            "our own child appears in proc_listpids(PROC_PPID_ONLY)"
        );
    }
}
