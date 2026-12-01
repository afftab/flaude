//! Unix-socket server. Requests are delivered to the app as `(Request, Responder)`.
//!
//! ```ignore
//! let (tx, rx) = std::sync::mpsc::channel();
//! let server = Server::bind(&socket_path, tx)?;
//! // on the main thread: drain rx, handle, then
//! //   responder.ok(Some(json!({...}))) / responder.ok_empty() / responder.error("code", "msg")
//! ```

use crate::protocol::{self, ProtoError, Request, Response};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Per-connection idle read timeout (SPEC §7.5.4).
pub const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a connection thread waits for the app to answer.
pub const RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
/// Budget for one whole request (read, app, answer). It restarts after every answered
/// request, so a peer that keeps a request pending (a byte or a blank line now and then)
/// holds a thread at most this long.
pub const REQUEST_DEADLINE: Duration = Duration::from_secs(5);
/// Connections served at once; any further one is answered `busy` and closed.
pub const MAX_CONNECTIONS: usize = 32;

/// What a server enforces (SPEC §7.5.4). The default is the product configuration; tests
/// pass shorter values so nothing has to sleep.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Idle wait for the next byte of a request.
    pub read_timeout: Duration,
    /// Whole-request budget, [`REQUEST_DEADLINE`].
    pub request_deadline: Duration,
    /// Simultaneously served connections, [`MAX_CONNECTIONS`].
    pub max_connections: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            read_timeout: READ_TIMEOUT,
            request_deadline: REQUEST_DEADLINE,
            max_connections: MAX_CONNECTIONS,
        }
    }
}

type Outcome = Result<Option<serde_json::Value>, (String, String)>;

/// Single-use handle for answering one request. Dropping it unanswered yields an `internal` error.
pub struct Responder {
    tx: Option<mpsc::Sender<Outcome>>,
}

impl Responder {
    pub fn ok(mut self, result: Option<serde_json::Value>) {
        self.send(Ok(result));
    }
    pub fn ok_empty(self) {
        self.ok(None);
    }
    /// Respond with a serializable result.
    pub fn ok_value<T: serde::Serialize>(self, v: &T) {
        match serde_json::to_value(v) {
            Ok(v) => self.ok(Some(v)),
            Err(e) => self.error("internal", e.to_string()),
        }
    }
    pub fn error(mut self, code: impl Into<String>, message: impl Into<String>) {
        self.send(Err((code.into(), message.into())));
    }
    fn send(&mut self, o: Outcome) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(o);
        }
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        self.send(Err((
            "internal".into(),
            "request dropped without a response".into(),
        )));
    }
}

pub struct Server {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    /// The write half of a self-pipe: `shutdown` writes one byte (then drops it) so the
    /// accept thread's `poll` returns without touching the socket path.
    wake_write: Option<UnixStream>,
    /// Signalled by the accept thread once it has exited; `shutdown` waits on it, bounded.
    accept_done: Option<mpsc::Receiver<()>>,
}

impl Server {
    /// Bind `path` (mode 0600; a pre-existing file at `path` is removed) and spawn the accept
    /// thread, with the default [`Limits`].
    pub fn bind(path: &Path, tx: Sender<(Request, Responder)>) -> io::Result<Server> {
        Server::bind_with(path, tx, Limits::default())
    }

    /// [`Server::bind`] with explicit limits.
    pub fn bind_with(
        path: &Path,
        tx: Sender<(Request, Responder)>,
        limits: Limits,
    ) -> io::Result<Server> {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        let (wake_read, wake_write) = UnixStream::pair()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_for_thread = Arc::clone(&stop);
        let active = Arc::new(AtomicUsize::new(0));
        let (done_tx, done_rx) = mpsc::channel();
        let accept = std::thread::Builder::new()
            .name("flaude-accept".into())
            .spawn(move || {
                accept_loop(&listener, &stop_for_thread, &tx, limits, active, &wake_read);
                let _ = done_tx.send(());
            })?;
        Ok(Server {
            path: path.to_path_buf(),
            stop,
            accept: Some(accept),
            wake_write: Some(wake_write),
            accept_done: Some(done_rx),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stop accepting and remove the socket file. Idempotent, and prompt even when the
    /// socket file was deleted or replaced while running: the accept thread is woken
    /// through a self-pipe, never by connecting to the path.
    pub fn shutdown(&mut self) {
        let Some(handle) = self.accept.take() else {
            return;
        };
        self.stop.store(true, Ordering::Relaxed);
        // One byte (or, failing that, dropping the write half) makes the accept thread's
        // `poll` return. A wake-up *connection* would hang on a deleted socket file.
        if let Some(mut wake) = self.wake_write.take() {
            let _ = wake.write(&[0]);
            drop(wake);
        }
        let done = self
            .accept_done
            .as_ref()
            .and_then(|done| done.recv_timeout(SHUTDOWN_JOIN).ok());
        match done {
            Some(()) => {
                let _ = handle.join();
            }
            None => {
                // The wake-up is a formality; this branch only means something extraordinary
                // went wrong, and a quit must never hang on it. Detach the thread.
                eprintln!("flaude: accept thread did not stop in time; detached");
            }
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// How long [`Server::shutdown`] waits for the accept thread after the wake-up byte. The
/// wait is a formality in practice; the bound only exists so a quit can never hang here.
const SHUTDOWN_JOIN: Duration = Duration::from_secs(1);

/// Block in `poll` on the listening socket and the wake pipe (no busy loop) and hand each
/// connection to its own thread, up to `limits.max_connections` at a time.
fn accept_loop(
    listener: &UnixListener,
    stop: &AtomicBool,
    tx: &Sender<(Request, Responder)>,
    limits: Limits,
    active: Arc<AtomicUsize>,
    wake: &UnixStream,
) {
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if poll_index(listener, wake) != Some(0) {
            // The wake pipe fired (or a spurious poll return); the stop check above ends it.
            continue;
        }
        // The listener is non-blocking, so this cannot block even when the readiness
        // notification was stale. macOS hands the non-blocking flag to the accepted
        // socket; the connection handlers need blocking reads, so clear it.
        if let Ok((stream, _)) = listener.accept() {
            let _ = stream.set_nonblocking(false);
            admit(stream, tx, limits, &active);
        }
    }
}

/// Wait until the listener or the wake pipe is readable; `Some(0)` says the listener is.
/// `None` covers a poll error (the loop re-checks the stop flag either way).
fn poll_index(listener: &UnixListener, wake: &UnixStream) -> Option<usize> {
    use std::os::fd::AsRawFd;
    let mut fds = [
        libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    // SAFETY: `fds` is a live array of two entries and the timeout never blocks forever
    // because `shutdown` writes to (then closes) the wake pipe.
    let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
    if ready <= 0 {
        return None;
    }
    // A hang-up on either descriptor counts as its readiness too.
    (0..2).find(|&i| fds[i].revents & (libc::POLLIN | libc::POLLHUP) != 0)
}

/// Counts one served connection; dropped (releasing the slot) when its thread ends.
struct Permit(Arc<AtomicUsize>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Serve the connection on its own thread, or answer `busy` and close it when the cap is
/// reached.
fn admit(
    stream: UnixStream,
    tx: &Sender<(Request, Responder)>,
    limits: Limits,
    active: &Arc<AtomicUsize>,
) {
    let slot = |n: usize| (n < limits.max_connections).then_some(n + 1);
    if active
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, slot)
        .is_err()
    {
        refuse(stream);
        return;
    }
    let counter = Arc::clone(active);
    let tx = tx.clone();
    let spawned = std::thread::Builder::new()
        .name("flaude-conn".into())
        .spawn(move || {
            let _permit = Permit(counter);
            handle_conn(stream, &tx, limits);
        });
    if let Err(error) = spawned {
        eprintln!("flaude: cannot spawn connection thread: {error}");
        // The thread never ran, so no permit was created to release the slot.
        active.fetch_sub(1, Ordering::Relaxed);
    }
}

/// How long a refused connection's in-flight request is given to arrive and be drained.
const REFUSE_DRAIN: Duration = Duration::from_millis(250);

/// Answer a connection beyond the cap with a `busy` error, then close it. The client's
/// request, which may still be in flight, is drained first: a close with unread data makes
/// the kernel reset the connection, and a reset discards the answer the client has not read
/// yet (seen on macOS as a lost `busy` answer).
fn refuse(mut stream: UnixStream) {
    let busy = Response::err("", "busy", "too many connections");
    let mut line = protocol::encode_response(&busy);
    line.push('\n');
    let deadline = Instant::now() + REFUSE_DRAIN;
    let _ = write_until(&mut stream, line.as_bytes(), deadline);
    let _ = stream.shutdown(std::net::Shutdown::Write);
    drain(&mut stream, Instant::now() + REFUSE_DRAIN);
}

/// Read and discard until the peer closes or `deadline` passes.
fn drain(stream: &mut UnixStream, deadline: Instant) {
    let mut sink = [0u8; 4096];
    while let Ok(left) = time_left(deadline) {
        if stream.set_read_timeout(Some(left)).is_err() {
            return;
        }
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

/// Encode `resp` as one line and write it before `deadline`.
fn write_resp(stream: &mut UnixStream, resp: &Response, deadline: Instant) -> io::Result<()> {
    let mut s = protocol::encode_response(resp);
    s.push('\n');
    write_until(stream, s.as_bytes(), deadline)
}

/// `write_all` that gives up when `deadline` passes instead of retrying forever against a
/// peer that never reads.
fn write_until(stream: &mut UnixStream, bytes: &[u8], deadline: Instant) -> io::Result<()> {
    let mut written = 0;
    while written < bytes.len() {
        stream.set_write_timeout(Some(time_left(deadline)?))?;
        written += stream.write(&bytes[written..])?;
    }
    Ok(())
}

/// Time left until `deadline`; an error once it has passed.
fn time_left(deadline: Instant) -> io::Result<Duration> {
    match deadline.checked_duration_since(Instant::now()) {
        Some(left) if !left.is_zero() => Ok(left),
        _ => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "request deadline passed",
        )),
    }
}

/// Result of trying to read and parse one request from a connection.
enum Incoming {
    Request(String, Request),
    /// Malformed request; the error response was already written, keep serving.
    Rejected,
    /// EOF, idle timeout, request deadline, I/O failure or an unrecoverable framing error.
    Close,
}

fn handle_conn(stream: UnixStream, tx: &Sender<(Request, Responder)>, limits: Limits) {
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let mut stream = stream;
    let mut deadline = Instant::now() + limits.request_deadline;
    loop {
        match read_request(&mut reader, &mut stream, deadline, limits.read_timeout) {
            Incoming::Request(id, request) => {
                if !dispatch(&mut stream, tx, id, request, deadline) {
                    return;
                }
                // Only an answered request starts a fresh budget: blank or malformed lines
                // do not, so they cannot stretch the connection's life.
                deadline = Instant::now() + limits.request_deadline;
            }
            Incoming::Rejected => {}
            Incoming::Close => return,
        }
    }
}

/// [`BufReader`] whose every `fill_buf` waits at most `idle` and never past `deadline`. The
/// framing stays in [`protocol::read_line_limited`]; this only bounds how long a peer that
/// drips bytes can keep one read pending.
struct BoundedReader<'a> {
    reader: &'a mut BufReader<UnixStream>,
    idle: Duration,
    deadline: Instant,
}

impl Read for BoundedReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

impl BufRead for BoundedReader<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        let now = Instant::now();
        if now >= self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "request deadline passed",
            ));
        }
        let wait = self.idle.min(self.deadline - now);
        self.reader.get_ref().set_read_timeout(Some(wait))?;
        self.reader.fill_buf()
    }

    fn consume(&mut self, n: usize) {
        self.reader.consume(n);
    }
}

fn read_request(
    reader: &mut BufReader<UnixStream>,
    stream: &mut UnixStream,
    deadline: Instant,
    idle: Duration,
) -> Incoming {
    let read = {
        let mut bounded = BoundedReader {
            reader,
            idle,
            deadline,
        };
        protocol::read_line_limited(&mut bounded)
    };
    let line = match read {
        Ok(Some(line)) => line,
        Ok(None) | Err(ProtoError::Timeout) | Err(ProtoError::Io(_)) => return Incoming::Close,
        Err(error) => {
            // Oversize or bad utf-8: answer, then close because the stream is out of sync.
            let _ = write_resp(
                stream,
                &Response::from_proto_error("", &error),
                write_by(deadline),
            );
            return Incoming::Close;
        }
    };
    if line.trim().is_empty() {
        return Incoming::Rejected;
    }
    match protocol::parse_request(&line) {
        Ok((id, request)) => Incoming::Request(id, request),
        Err((id, error)) => {
            let response = Response::from_proto_error(id, &error);
            if write_resp(stream, &response, write_by(deadline)).is_ok() {
                Incoming::Rejected
            } else {
                Incoming::Close
            }
        }
    }
}

/// Hand a request to the app and write its answer, all of it within `deadline`. Returns
/// false if the connection should close.
fn dispatch(
    stream: &mut UnixStream,
    tx: &Sender<(Request, Responder)>,
    id: String,
    request: Request,
    deadline: Instant,
) -> bool {
    let (reply_tx, reply_rx) = mpsc::channel();
    let responder = Responder { tx: Some(reply_tx) };
    if tx.send((request, responder)).is_err() {
        let _ = write_resp(
            stream,
            &Response::err(id, "internal", "app is shutting down"),
            deadline,
        );
        return false;
    }
    let left = deadline.saturating_duration_since(Instant::now());
    let response = match reply_rx.recv_timeout(RESPONSE_TIMEOUT.min(left)) {
        Ok(Ok(result)) => Response::ok(id, result),
        Ok(Err((code, message))) => Response::err(id, code, message),
        Err(_) => Response::err(id, "timeout", "app did not respond in time"),
    };
    write_resp(stream, &response, write_by(deadline)).is_ok()
}

/// When an answer may be written: by its request's deadline, but with at least
/// [`READ_TIMEOUT`] left, so a `timeout` answer still reaches the client after a request
/// used up its whole budget.
fn write_by(deadline: Instant) -> Instant {
    deadline.max(Instant::now() + READ_TIMEOUT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quit must work even when the socket file was deleted while running: shutdown wakes
    /// the accept thread through the self-pipe, never by connecting to the path.
    #[test]
    fn shutdown_returns_when_the_socket_file_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gone.sock");
        let (tx, _rx) = mpsc::channel();
        let mut server = Server::bind(&path, tx).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        std::thread::spawn(move || {
            server.shutdown();
            let _ = done_tx.send(());
        });
        assert!(
            done_rx.recv_timeout(Duration::from_secs(10)).is_ok(),
            "shutdown hung after the socket file was deleted"
        );
        assert!(!path.exists());
    }

    /// A served request still arrives until shutdown, and a normal shutdown removes the
    /// socket file and finishes promptly.
    #[test]
    fn shutdown_after_a_request_is_prompt_and_removes_the_socket() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let (tx, rx) = mpsc::channel();
        let mut server = Server::bind(&path, tx).unwrap();
        std::thread::spawn(move || {
            if let Ok((Request::Ping, responder)) = rx.recv_timeout(Duration::from_secs(5)) {
                responder.ok_empty();
            }
        });
        let mut client = crate::Client::connect(&path, Duration::from_secs(2)).unwrap();
        client.call(Request::Ping).unwrap();
        let started = Instant::now();
        server.shutdown();
        assert!(started.elapsed() < SHUTDOWN_JOIN + Duration::from_secs(5));
        assert!(!path.exists());
        // Idempotent: a second shutdown is a no-op that neither hangs nor panics.
        server.shutdown();
    }
}
