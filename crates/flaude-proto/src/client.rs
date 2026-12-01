//! Blocking client with an overall deadline.

use crate::protocol::{self, ProtoError, Request, Response};
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

pub struct Client {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
    timeout: Duration,
}

impl Client {
    /// Connect to the socket. `timeout` is the per-`call` overall deadline.
    pub fn connect(path: &Path, timeout: Duration) -> Result<Client, ProtoError> {
        let stream = UnixStream::connect(path)?;
        let reader = BufReader::new(stream.try_clone()?);
        Ok(Client {
            stream,
            reader,
            timeout,
        })
    }

    /// Send a request and wait for its response. The whole exchange (write + read) must finish
    /// within the client's timeout, else `ProtoError::Timeout`.
    pub fn call(&mut self, req: Request) -> Result<Response, ProtoError> {
        let deadline = Instant::now() + self.timeout;
        let id = uuid::Uuid::new_v4().to_string();
        let mut line = protocol::encode_request(&id, &req)?;
        line.push('\n');
        self.stream.set_write_timeout(Some(remaining(deadline)?))?;
        let write = self.stream.write_all(line.as_bytes()).map_err(map_timeout);
        if let Err(error) = write {
            // A server that refuses a connection (`busy`) closes it right after answering, so
            // the write may fail; its answer is still readable, and only without one does the
            // write error stand.
            return match self.read_response(deadline) {
                Ok(resp) if resp.id.is_empty() => Ok(resp),
                _ => Err(error),
            };
        }
        loop {
            let resp = self.read_response(deadline)?;
            if resp.id == id || resp.id.is_empty() {
                return Ok(resp);
            }
            // stale response from an earlier timed-out call: skip
        }
    }

    /// Read and parse one response line, within `deadline`.
    fn read_response(&mut self, deadline: Instant) -> Result<Response, ProtoError> {
        self.stream.set_read_timeout(Some(remaining(deadline)?))?;
        let line = protocol::read_line_limited(&mut self.reader)?.ok_or(ProtoError::Closed)?;
        protocol::parse_response(&line)
    }
}

fn remaining(deadline: Instant) -> Result<Duration, ProtoError> {
    let d = deadline.saturating_duration_since(Instant::now());
    if d.is_zero() {
        Err(ProtoError::Timeout)
    } else {
        Ok(d)
    }
}

fn map_timeout(e: std::io::Error) -> ProtoError {
    if matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    ) {
        ProtoError::Timeout
    } else {
        e.into()
    }
}
