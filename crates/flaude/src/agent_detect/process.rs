//! What the OS reports about one process (SPEC §3.10.2): its executable path
//! (`proc_pidpath`) and its argv (`sysctl` `KERN_PROCARGS2`). This is the only `unsafe` code
//! in agent detection; every failure (process gone, no permission, unreadable) is `None`,
//! which the caller treats as "no agent".

use std::path::PathBuf;

/// `proc_pidpath` accepts at most this many bytes (`PROC_PIDPATHINFO_MAXSIZE`).
const PATH_BUFFER_SIZE: u32 = 4 * 1024;

/// More arguments than this means the blob is not what we expect.
const MAX_ARGS: usize = 4096;

/// A process as the OS describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    /// The resolved executable file, e.g. `.../share/claude/versions/2.1.330`.
    pub exe: String,
    /// The executable path as it was invoked, symlinks kept (`~/.local/bin/claude`).
    pub invoked: String,
    /// argv as the process received it; `argv[0]` is usually the word the user typed.
    pub argv: Vec<String>,
}

/// Describe `pid`, or `None` when it does not exist or cannot be read.
pub fn describe(pid: i32) -> Option<ProcessInfo> {
    if pid <= 0 {
        return None;
    }
    let exe = executable_path(pid)?;
    let (invoked, argv) = parse_arguments(&arguments(pid)?)?;
    Some(ProcessInfo { exe, invoked, argv })
}

/// The current working directory of `pid`, or `None` when the process is gone or the
/// kernel will not report it (`proc_pidinfo` with `PROC_PIDVNODEPATHINFO`). This is how a
/// tab's directory follows its shell: libghostty's embedded runtime never emits the `PWD`
/// action, so the directory is read from the foreground process instead (SPEC §3.4.2).
pub fn cwd(pid: i32) -> Option<PathBuf> {
    if pid <= 0 {
        return None;
    }
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = i32::try_from(std::mem::size_of::<libc::proc_vnodepathinfo>()).ok()?;
    // SAFETY: `info` is valid for one `proc_vnodepathinfo` and the kernel writes at most
    // `size` bytes into it; `pid` is a plain process id.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written <= 0 {
        return None;
    }
    // SAFETY: a positive `written` means the kernel filled the struct.
    let info = unsafe { info.assume_init() };
    // SAFETY: `vip_path` is a 1024-byte array inside the struct we just read; the slice
    // never outlives it.
    let bytes =
        unsafe { std::slice::from_raw_parts(info.pvi_cdir.vip_path.as_ptr() as *const u8, 1024) };
    Some(PathBuf::from(
        String::from_utf8_lossy(up_to_nul(bytes)).into_owned(),
    ))
}

/// The resolved executable path of `pid`.
fn executable_path(pid: i32) -> Option<String> {
    let mut buffer = vec![0u8; PATH_BUFFER_SIZE as usize];
    // SAFETY: `buffer` is valid for `PATH_BUFFER_SIZE` bytes during the call; `pid` is a
    // plain process id. The function only writes into the buffer.
    let written = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), PATH_BUFFER_SIZE) };
    // `written` counts the path's bytes; the NUL after them is not counted.
    let length = usize::try_from(written).ok().filter(|length| *length > 0)?;
    if length >= buffer.len() {
        return None;
    }
    Some(String::from_utf8_lossy(up_to_nul(&buffer[..length])).into_owned())
}

/// `bytes` up to their first NUL, or all of them when there is none.
fn up_to_nul(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    &bytes[..end]
}

/// The raw `KERN_PROCARGS2` blob of `pid`: argc, the invoked path, then the arguments and
/// the environment as NUL-terminated strings.
fn arguments(pid: i32) -> Option<Vec<u8>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size = 0usize;
    // SAFETY: `mib` has the three entries the MIB needs; a null old value only asks for the
    // size, and `size` is a valid out-pointer.
    let sized = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0
        && size > 0;
    if !sized {
        size = argument_area_max()?;
    }
    let mut blob = vec![0u8; size];
    // SAFETY: `blob` is valid for `size` bytes; the kernel writes at most that and sets
    // `size` to what it wrote.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            blob.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    if !read {
        return None;
    }
    blob.truncate(size);
    Some(blob)
}

/// `KERN_ARGMAX`, the largest argument area the kernel will hand out.
fn argument_area_max() -> Option<usize> {
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    let mut value: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    // SAFETY: the MIB has two entries and `value`/`size` describe an int out-parameter.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut value as *mut libc::c_int).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    (read && value > 0).then_some(value as usize)
}

/// The first NUL-terminated string of `bytes` and what follows it.
fn c_string(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = bytes.iter().position(|byte| *byte == 0)?;
    Some((&bytes[..end], &bytes[end + 1..]))
}

/// Split a `KERN_PROCARGS2` blob into the invoked path and argv.
fn parse_arguments(blob: &[u8]) -> Option<(String, Vec<String>)> {
    let (count, rest) = blob.split_first_chunk::<4>()?;
    let argc = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    if argc > MAX_ARGS {
        return None;
    }
    let (invoked, rest) = c_string(rest)?;
    // The arguments start after the invoked path, padded with NULs to word alignment.
    let start = rest
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(rest.len());
    let mut cursor = &rest[start..];
    let mut argv = Vec::with_capacity(argc);
    for _ in 0..argc {
        let (arg, tail) = c_string(cursor)?;
        argv.push(String::from_utf8_lossy(arg).into_owned());
        cursor = tail;
    }
    Some((String::from_utf8_lossy(invoked).into_owned(), argv))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_name(path: &str) -> Option<String> {
        std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }

    #[test]
    fn own_process_is_described() {
        let info = describe(std::process::id() as i32).expect("own process is readable");
        let exe_file = file_name(&info.exe).expect("exe has a file name");
        assert!(exe_file.starts_with("flaude-"), "exe: {}", info.exe);
        assert_eq!(file_name(&info.invoked).as_deref(), Some(exe_file.as_str()));
        assert_eq!(info.argv, std::env::args().collect::<Vec<String>>());
    }

    #[test]
    fn missing_processes_are_none() {
        assert!(describe(0).is_none());
        assert!(describe(-1).is_none());
        // No process can have this id: macOS caps pids far below `i32::MAX`.
        assert!(describe(i32::MAX).is_none());
    }

    #[test]
    fn blob_layout_is_parsed() {
        let mut blob = 3i32.to_ne_bytes().to_vec();
        blob.extend_from_slice(b"/bin/ls\0\0\0\0");
        blob.extend_from_slice(b"ls\0-la\0\0/tmp\0HOME=/tmp\0");
        let (invoked, argv) = parse_arguments(&blob).unwrap();
        assert_eq!(invoked, "/bin/ls");
        assert_eq!(argv, ["ls", "-la", ""]);
        // Padding NULs after the invoked path are skipped wherever they fall.
        let mut blob = 1i32.to_ne_bytes().to_vec();
        blob.extend_from_slice(b"/bin/sh\0\0\0\0-claude\0");
        let (invoked, argv) = parse_arguments(&blob).unwrap();
        assert_eq!(invoked, "/bin/sh");
        assert_eq!(argv, ["-claude"]);
        // argc = 0: the invoked path only.
        let mut blob = 0i32.to_ne_bytes().to_vec();
        blob.extend_from_slice(b"/bin/zsh\0");
        assert_eq!(parse_arguments(&blob), Some(("/bin/zsh".into(), vec![])));
    }

    #[test]
    fn malformed_blobs_are_none() {
        assert!(parse_arguments(&[]).is_none());
        assert!(
            parse_arguments(&1i32.to_ne_bytes()).is_none(),
            "no invoked path"
        );
        assert!(
            parse_arguments(&(-1i32).to_ne_bytes()).is_none(),
            "negative argc"
        );
        // fewer strings than argc promises
        let mut blob = 5i32.to_ne_bytes().to_vec();
        blob.extend_from_slice(b"/bin/ls\0\0ls\0");
        assert!(parse_arguments(&blob).is_none());
        // an absurd argc is refused before any loop
        let mut blob = (MAX_ARGS as i32 + 1).to_ne_bytes().to_vec();
        blob.extend_from_slice(b"/bin/ls\0");
        assert!(parse_arguments(&blob).is_none());
    }
}
