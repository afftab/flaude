//! Saving the session when a termination signal arrives (SIGTERM, SIGHUP): a GCD signal
//! source runs the same save as a normal quit, on the main thread (the store and the
//! controller live there), then exits. A guest never writes `state.json` (SPEC §3.17.4):
//! `SessionState::save` checks the role, so only the owner's file is touched.

use block2::RcBlock;
use dispatch2::{
    DispatchObject, DispatchQueue, DispatchQueueGlobalPriority, DispatchRetained, DispatchSource,
    GlobalQueueIdentifier,
};

/// The signals that save the session before the app exits.
const SIGNALS: [i32; 2] = [libc::SIGTERM, libc::SIGHUP];

/// One watched signal: the source and its handler block live and die together.
struct SignalWatch {
    _source: DispatchRetained<DispatchSource>,
    _handler: RcBlock<dyn Fn()>,
}

thread_local! {
    /// The signal sources, kept REACHABLE for the process lifetime (the main thread owns
    /// them): dropping them would cancel the handlers, and `mem::forget` made them an
    /// unreachable allocation that `leaks` reports as a leak.
    static WATCHES: std::cell::RefCell<Vec<SignalWatch>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Install one signal source per signal in [`SIGNALS`] and keep them for the process
/// lifetime. Main thread only; a second call adds a second set, so call it once.
pub fn install() {
    let watches: Vec<SignalWatch> = SIGNALS
        .iter()
        .map(|&signal| signal_source(signal))
        .collect();
    WATCHES.with(|slot| slot.borrow_mut().extend(watches));
}

/// A GCD signal source for `signal`: the handler hops to the main queue, saves, and exits.
/// The source watches the kernel's signal note and installs no handler of its own, so with
/// the default disposition the signal would kill the process before the source could run;
/// the signal is therefore ignored at the process level once the source is active (the
/// documented dispatch idiom). A signal that arrives before the note is registered is
/// dropped, never acted on twice.
fn signal_source(signal: i32) -> SignalWatch {
    let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::Priority(
        DispatchQueueGlobalPriority::Default,
    ));
    // SAFETY: a SIGNAL source takes the signal number as its handle and ignores its mask
    // (zero); the queue is a live global queue.
    let source = unsafe {
        DispatchSource::new(
            std::ptr::from_ref(&dispatch2::_dispatch_source_type_signal).cast_mut(),
            signal as usize,
            0,
            Some(&queue),
        )
    };
    // Every delivery saves and exits; an `Fn` block is enough.
    let handler = RcBlock::new(save_and_exit);
    // SAFETY: the block pointer is a live block; the caller keeps it alive as long as
    // the source lives.
    unsafe { source.set_event_handler_with_block(RcBlock::as_ptr(&handler)) };
    source.activate();
    // SAFETY: `signal` only changes this process's disposition, for one of SIGNALS.
    unsafe {
        libc::signal(signal, libc::SIG_IGN);
    }
    SignalWatch {
        _source: source,
        _handler: handler,
    }
}

/// The save of a normal quit (`Controller::shutdown` saves the same way), then exit: the
/// source replaced the default disposition, so nothing else would terminate the app.
fn save_and_exit() {
    DispatchQueue::main().exec_async(move || {
        super::with_controller(|controller| {
            controller.save_state_now();
            controller.prepare_signal_exit();
        });
        std::process::exit(0);
    });
}
