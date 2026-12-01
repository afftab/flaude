//! Auto-detected agents (SPEC §3.10): the pieces that let a tab show its agent with no
//! hooks installed.
//!
//! - [`classify`]: which agent a process is, from its executable path and argv.
//! - [`process`]: reading those from the OS (the only `unsafe` code here).
//! - [`title`]: the title an agent tab shows, the working/idle hint a title carries, and
//!   how hook and detected kinds merge.
//! - [`schedule`]: coalescing triggers into one check per tab per 150 ms.
//! - [`exit_watch`]: a GCD process source reporting the agent's exit.
//! - [`detector`]: what is currently detected per tab.
//!
//! The controller (`controller::detect`) wires these together; nothing here touches AppKit
//! or the store.

mod detector;
mod exit_watch;
mod schedule;

pub mod classify;
pub mod process;
pub mod title;

pub use classify::classify;
pub use detector::{DetectedAgent, Detector};
pub use exit_watch::ExitWatcher;
pub use schedule::{DetectSchedule, INTERVAL, Settlement, Trigger};
pub use title::merge_kind;
