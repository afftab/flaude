//! Shared IPC types and plumbing for Flaude (SPEC §7.4, §7.5).
//!
//! * [`protocol`]: newline-delimited JSON request/response types and codec.
//! * [`paths`]: run directory / socket path helpers and stale-socket cleanup.
//! * [`client`]: blocking client with an overall deadline.
//! * [`server`]: threaded unix-socket server delivering `(Request, Responder)` over an mpsc channel.
//! * [`status`]: pure agent-status reducer.

pub mod client;
pub mod paths;
pub mod protocol;
pub mod run;
pub mod server;
pub mod status;

pub use client::Client;
pub use protocol::{
    AgentEvent, BackgroundTask, ErrorBody, MAX_LINE_BYTES, PROTOCOL_VERSION, ProtoError, Request,
    Response, SessionInfoParams, TabInfo, TabListResult,
};
pub use run::{MAX_RUN_BYTES, MAX_TITLE_CHARS, RunError, clean_title, initial_input, validate_run};
pub use server::{Limits, Responder, Server};
pub use status::{AgentKind, AgentPhase, AgentState, Awaiting, background_label, kind_from_name};
