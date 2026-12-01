//! Watching a detected agent for exit with a GCD process source (SPEC §3.10.2): the kernel
//! delivers one `DISPATCH_PROC_EXIT` event, so nothing polls. The handler runs on a global
//! queue; the caller hops to the main queue (the controller lives there). Dropping the
//! watcher cancels the source, which also releases the process id libdispatch reserved for it.

use block2::RcBlock;
use dispatch2::DispatchObject;
use dispatch2::DispatchQueue;
use dispatch2::DispatchQueueGlobalPriority;
use dispatch2::DispatchRetained;
use dispatch2::DispatchSource;
use dispatch2::GlobalQueueIdentifier;
use std::cell::Cell;

/// Ownership of a GCD process source. Dropping it cancels the source.
pub struct ExitWatcher {
    source: DispatchRetained<DispatchSource>,
}

impl ExitWatcher {
    /// Run `on_exit` once `pid` exits, on a global queue (not the main thread). `None` when
    /// the source cannot be created.
    pub fn new(pid: i32, on_exit: impl FnOnce() + Send + 'static) -> Option<ExitWatcher> {
        if pid <= 0 {
            return None;
        }
        let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::Priority(
            DispatchQueueGlobalPriority::Default,
        ));
        // SAFETY: a PROC source takes a process id as its handle and
        // `dispatch_source_proc_flags_t` values as its mask; the queue is a live global queue.
        let source = unsafe {
            DispatchSource::new(
                std::ptr::from_ref(&dispatch2::_dispatch_source_type_proc).cast_mut(),
                pid as usize,
                dispatch2::dispatch_source_proc_flags_t::DISPATCH_PROC_EXIT.0 as usize,
                Some(&queue),
            )
        };
        // The event fires once; `take` lets an `Fn` block hand the closure over exactly once.
        let on_exit = Cell::new(Some(on_exit));
        let handler = RcBlock::new(move || {
            if let Some(on_exit) = on_exit.take() {
                on_exit();
            }
        });
        // SAFETY: the block pointer is a live block for this call; like every block handed to
        // libdispatch, it is copied, so it outlives `handler`.
        unsafe { source.set_event_handler_with_block(RcBlock::as_ptr(&handler)) };
        source.activate();
        Some(ExitWatcher { source })
    }
}

impl Drop for ExitWatcher {
    fn drop(&mut self) {
        self.source.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn sleeper(seconds: &str) -> std::process::Child {
        Command::new("/bin/sleep")
            .arg(seconds)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn sleep")
    }

    /// Wait up to ten seconds for the watcher's message.
    fn receive<T>(receiver: mpsc::Receiver<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(value) => return value,
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                Err(error) => panic!("no exit event: {error}"),
            }
        }
    }

    #[test]
    fn fires_off_the_main_thread_when_the_process_exits() {
        let mut child = sleeper("1");
        let (sender, receiver) = mpsc::channel();
        let _watcher = ExitWatcher::new(child.id() as i32, move || {
            let _ = sender.send(objc2::MainThreadMarker::new().is_some());
        })
        .expect("watcher");
        assert!(
            !receive(receiver),
            "the exit handler runs on a global queue"
        );
        child.wait().expect("reap");
    }

    #[test]
    fn dropping_cancels_the_source() {
        let mut child = sleeper("30");
        let (sender, receiver) = mpsc::channel();
        let watcher = ExitWatcher::new(child.id() as i32, move || {
            let _ = sender.send(());
        })
        .expect("watcher");
        drop(watcher);
        // The process is still alive, so no event can be pending; cancelling must not fire one.
        std::thread::sleep(Duration::from_millis(100));
        assert!(receiver.try_recv().is_err());
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn invalid_pids_have_no_watcher() {
        assert!(ExitWatcher::new(0, || {}).is_none());
        assert!(ExitWatcher::new(-1, || {}).is_none());
    }
}
