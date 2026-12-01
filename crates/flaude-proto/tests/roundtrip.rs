//! Server/client integration tests over a temp-dir unix socket.

use flaude_proto::protocol::*;
use flaude_proto::*;
use serde_json::json;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn short_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("fl")
        .tempdir_in("/tmp")
        .unwrap()
}

/// Spawn an app thread answering requests.
fn serve(path: &std::path::Path) -> Server {
    serve_with(path, Limits::default())
}

/// [`serve`] with explicit server limits.
fn serve_with(path: &std::path::Path, limits: Limits) -> Server {
    let (tx, rx) = mpsc::channel::<(Request, Responder)>();
    let server = Server::bind_with(path, tx, limits).unwrap();
    std::thread::spawn(move || {
        for (req, resp) in rx {
            match req {
                Request::Ping => resp.ok(Some(json!({"pong": true}))),
                Request::TabList => resp.ok_value(&TabListResult {
                    tabs: vec![TabInfo {
                        id: "a".into(),
                        title: "t".into(),
                        cwd: "/".into(),
                        status: "idle".into(),
                        active: true,
                        agent_kind: None,
                        parent_id: Some("p".into()),
                        pinned: true,
                        color: Some(2),
                    }],
                }),
                Request::TabFocus(_) => drop(resp), // dropped without responding
                Request::TabNew(_) => std::thread::sleep(Duration::from_millis(600)), // responder dropped late
                Request::AgentEvent(_) => resp.ok_empty(),
                _ => resp.error("nope", "unsupported"),
            }
        }
    });
    server
}

#[test]
fn round_trip_and_errors() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let server = serve(&p);
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode_bits(),
        0o600
    );
    let mut c = Client::connect(&p, Duration::from_secs(2)).unwrap();
    let r = c.call(Request::Ping).unwrap();
    assert!(r.ok);
    assert_eq!(r.result, Some(json!({"pong": true})));
    // multiple calls on one connection
    let tabs: TabListResult = c.call(Request::TabList).unwrap().result_as().unwrap();
    assert_eq!(tabs.tabs[0].id, "a");
    // dropped responder -> internal error
    let r = c
        .call(Request::TabFocus(TabFocusParams { tab_id: "x".into() }))
        .unwrap();
    assert!(!r.ok);
    assert_eq!(r.error.unwrap().code, "internal");
    // app error
    let r = c
        .call(Request::TabRename(TabRenameParams {
            tab_id: "x".into(),
            title: "y".into(),
        }))
        .unwrap();
    assert_eq!(r.error.unwrap().code, "nope");
    drop(c);
    drop(server);
    assert!(!p.exists(), "socket removed on drop");
}

trait Mode {
    fn mode_bits(&self) -> u32;
}
impl Mode for std::fs::Permissions {
    fn mode_bits(&self) -> u32 {
        std::os::unix::fs::PermissionsExt::mode(self) & 0o777
    }
}

#[test]
fn client_deadline() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let _server = serve(&p);
    let mut c = Client::connect(&p, Duration::from_millis(200)).unwrap();
    let t = Instant::now();
    let r = c.call(Request::TabNew(TabNewParams {
        cwd: None,
        title: None,
        parent_tab_id: None,
        run: None,
    }));
    assert!(matches!(r, Err(ProtoError::Timeout)), "{r:?}");
    assert!(t.elapsed() < Duration::from_millis(500));
}

#[test]
fn raw_protocol_errors() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let _server = serve(&p);
    let mut s = UnixStream::connect(&p).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut r = std::io::BufReader::new(s.try_clone().unwrap());
    s.write_all(b"{\"v\":1,\"id\":\"u\",\"method\":\"bogus\"}\n")
        .unwrap();
    let resp = parse_response(&read_line_limited(&mut r).unwrap().unwrap()).unwrap();
    assert_eq!((resp.id.as_str(), resp.ok), ("u", false));
    assert_eq!(resp.error.unwrap().code, "unknown_method");
    // connection still usable
    s.write_all(b"garbage\n").unwrap();
    let resp = parse_response(&read_line_limited(&mut r).unwrap().unwrap()).unwrap();
    assert_eq!(resp.error.unwrap().code, "invalid_json");
    // oversize line
    let big = vec![b'x'; MAX_LINE_BYTES + 100];
    let _ = s.write_all(&big);
    let resp = parse_response(&read_line_limited(&mut r).unwrap().unwrap()).unwrap();
    assert_eq!(resp.error.unwrap().code, "too_large");
    let mut rest = Vec::new();
    let _ = r.read_to_end(&mut rest); // server closed
}

#[test]
fn idle_connection_closed_after_timeout() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let _server = serve(&p);
    let s = UnixStream::connect(&p).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    let mut r = std::io::BufReader::new(s);
    let t = Instant::now();
    assert!(read_line_limited(&mut r).unwrap().is_none());
    assert!(t.elapsed() >= Duration::from_millis(1800) && t.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_dripping_connection_is_closed_at_the_request_deadline() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let limits = Limits {
        read_timeout: Duration::from_millis(400),
        request_deadline: Duration::from_millis(300),
        max_connections: 8,
    };
    let _server = serve_with(&p, limits);
    let mut s = UnixStream::connect(&p).unwrap();
    s.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    // One byte every ~20 ms: always inside the 400 ms idle timeout, never a whole line.
    let start = Instant::now();
    let mut closed = false;
    while start.elapsed() < Duration::from_secs(3) {
        if s.write_all(b"{").is_err() {
            closed = true;
            break;
        }
        let mut byte = [0u8; 1];
        match s.read(&mut byte) {
            Ok(0) => {
                closed = true;
                break;
            }
            Ok(_) => panic!("the server sent data to a dripping client"),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => {
                closed = true;
                break;
            }
        }
    }
    assert!(
        closed,
        "the server never closed a connection that drips bytes"
    );
    assert!(
        start.elapsed() < Duration::from_millis(900),
        "closed after {:?}, want about 300 ms",
        start.elapsed()
    );
}

#[test]
fn the_deadline_restarts_after_each_served_request() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let limits = Limits {
        read_timeout: Duration::from_secs(2),
        request_deadline: Duration::from_millis(300),
        max_connections: 8,
    };
    let _server = serve_with(&p, limits);
    let mut c = Client::connect(&p, Duration::from_secs(2)).unwrap();
    // Well past the deadline in total, as a real `flaude-ctl` connection may be.
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(200));
        assert!(c.call(Request::Ping).unwrap().ok);
    }
}

#[test]
fn a_slow_app_answer_is_cut_off_at_the_request_deadline() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let limits = Limits {
        read_timeout: Duration::from_secs(2),
        request_deadline: Duration::from_millis(200),
        max_connections: 8,
    };
    let _server = serve_with(&p, limits);
    let mut c = Client::connect(&p, Duration::from_secs(2)).unwrap();
    let start = Instant::now();
    let r = c
        .call(Request::TabNew(TabNewParams {
            cwd: None,
            title: None,
            parent_tab_id: None,
            run: None,
        }))
        .unwrap();
    assert_eq!(r.error.unwrap().code, "timeout");
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn connections_beyond_the_cap_are_refused_busy() {
    let d = short_dir();
    let p = d.path().join("s.sock");
    let limits = Limits {
        read_timeout: Duration::from_secs(20),
        request_deadline: Duration::from_secs(20),
        max_connections: 2,
    };
    let _server = serve_with(&p, limits);
    // Two idle connections, each known to be admitted because its Ping was answered.
    let mut held = Vec::new();
    for _ in 0..2 {
        let mut c = Client::connect(&p, Duration::from_secs(2)).unwrap();
        assert!(c.call(Request::Ping).unwrap().ok);
        held.push(c);
    }
    let mut extra = Client::connect(&p, Duration::from_secs(2)).unwrap();
    let r = extra.call(Request::Ping).unwrap();
    assert!(!r.ok);
    assert_eq!(r.error.unwrap().code, "busy");
    // Closing one holder frees its slot for the next client.
    drop(extra);
    drop(held.pop());
    let mut served = false;
    for _ in 0..200 {
        let mut c = Client::connect(&p, Duration::from_secs(2)).unwrap();
        if c.call(Request::Ping).is_ok_and(|r| r.ok) {
            served = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(served, "a closed connection never released its slot");
}
