//! Tab status (SPEC §7.3–7.4): the displayed [`TabStatus`] and the pure function that derives it
//! from every signal a tab can emit.
//!
//! Signals come from agent hooks (via `flaude_proto::status`, which also owns the 1.5 s
//! Working→Done debounce) and from the terminal itself (bell, OSC 9;4 progress, OSC 9/777
//! notifications, finished commands). [`merge`] combines them with one documented precedence so
//! the sidebar never has to guess.

use flaude_proto::AgentPhase;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TabStatus {
    #[default]
    Idle,
    Working,
    NeedsInput,
    Done,
    Bell,
}

impl TabStatus {
    /// Status after the tab becomes active (SPEC §7.2.2): bell/done clear, others stay.
    pub fn on_activate(self) -> TabStatus {
        match self {
            TabStatus::Done | TabStatus::Bell => TabStatus::Idle,
            other => other,
        }
    }

    /// Stable lowercase name used by `flaude-ctl tab list`.
    pub fn name(self) -> &'static str {
        match self {
            TabStatus::Idle => "idle",
            TabStatus::Working => "working",
            TabStatus::NeedsInput => "needs_input",
            TabStatus::Done => "done",
            TabStatus::Bell => "bell",
        }
    }
}

/// Everything that can influence one tab's status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signals {
    /// Phase reported by agent hooks (after debounce).
    pub agent: AgentPhase,
    /// A BEL arrived while the tab was inactive.
    pub bell: bool,
    /// An OSC 9;4 progress report is active.
    pub progress: bool,
    /// An OSC 9/777 desktop notification arrived while the tab was inactive.
    pub notified: bool,
    /// A shell command finished (or progress ended) while the tab was inactive.
    pub finished: bool,
}

impl Default for Signals {
    fn default() -> Self {
        Signals {
            agent: AgentPhase::Idle,
            bell: false,
            progress: false,
            notified: false,
            finished: false,
        }
    }
}

impl Signals {
    /// The tab became active: `Done`, bell and notification marks are seen and cleared;
    /// an agent that still needs input keeps asking (SPEC §7.4).
    pub fn on_activate(mut self) -> Signals {
        self.bell = false;
        self.notified = false;
        self.finished = false;
        if self.agent == AgentPhase::Done {
            self.agent = AgentPhase::Idle;
        }
        self
    }
}

/// The displayed status. Precedence, highest first:
///
/// 1. `NeedsInput`: the agent (or a notification) wants the user.
/// 2. `Working`: the agent or a progress report is busy.
/// 3. `Done`: something finished; never shown on the active tab.
/// 4. `Bell`: a bell rang; never shown on the active tab.
/// 5. `Idle`.
pub fn merge(signals: &Signals, tab_is_active: bool) -> TabStatus {
    if signals.agent == AgentPhase::NeedsInput || signals.notified {
        return TabStatus::NeedsInput;
    }
    if signals.agent == AgentPhase::Working || signals.progress {
        return TabStatus::Working;
    }
    let finished = signals.agent == AgentPhase::Done || signals.finished;
    if finished && !tab_is_active {
        return TabStatus::Done;
    }
    if signals.bell && !tab_is_active {
        return TabStatus::Bell;
    }
    TabStatus::Idle
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHASES: [AgentPhase; 4] = [
        AgentPhase::Idle,
        AgentPhase::Working,
        AgentPhase::NeedsInput,
        AgentPhase::Done,
    ];

    /// Every combination of signals and activity, as `(signals, active)`.
    fn all_cases() -> Vec<(Signals, bool)> {
        let combinations = PHASES.len() * 16 * 2;
        (0..combinations).map(case_number).collect()
    }

    /// Decode `n` into one distinct combination: phase, four flags, activity.
    fn case_number(n: usize) -> (Signals, bool) {
        let signals = Signals {
            agent: PHASES[n / 32],
            bell: n & 1 != 0,
            progress: n & 2 != 0,
            notified: n & 4 != 0,
            finished: n & 8 != 0,
        };
        (signals, n & 16 != 0)
    }

    #[test]
    fn merge_matches_the_documented_precedence_for_every_combination() {
        for (signals, active) in all_cases() {
            let wants_input = signals.agent == AgentPhase::NeedsInput || signals.notified;
            let busy = signals.agent == AgentPhase::Working || signals.progress;
            let finished = signals.agent == AgentPhase::Done || signals.finished;
            let expected = if wants_input {
                TabStatus::NeedsInput
            } else if busy {
                TabStatus::Working
            } else if finished && !active {
                TabStatus::Done
            } else if signals.bell && !active {
                TabStatus::Bell
            } else {
                TabStatus::Idle
            };
            assert_eq!(
                merge(&signals, active),
                expected,
                "{signals:?} active={active}"
            );
        }
    }

    #[test]
    fn done_and_bell_never_show_on_the_active_tab() {
        for (signals, _) in all_cases() {
            let shown = merge(&signals, true);
            assert!(
                shown != TabStatus::Done && shown != TabStatus::Bell,
                "{signals:?}"
            );
        }
    }

    #[test]
    fn activation_clears_marks_but_agent_needing_input_stays() {
        for (signals, _) in all_cases() {
            let after = signals.on_activate();
            assert!(!after.bell && !after.notified && !after.finished);
            assert_ne!(after.agent, AgentPhase::Done);
            if signals.agent == AgentPhase::NeedsInput {
                assert_eq!(merge(&after, true), TabStatus::NeedsInput);
            }
        }
    }

    #[test]
    fn needs_input_beats_working_beats_done_beats_bell() {
        let mut signals = Signals {
            agent: AgentPhase::Done,
            bell: true,
            ..Signals::default()
        };
        assert_eq!(merge(&signals, false), TabStatus::Done);
        signals.progress = true;
        assert_eq!(merge(&signals, false), TabStatus::Working);
        signals.notified = true;
        assert_eq!(merge(&signals, false), TabStatus::NeedsInput);
        signals = Signals {
            bell: true,
            ..Signals::default()
        };
        assert_eq!(merge(&signals, false), TabStatus::Bell);
    }

    #[test]
    fn status_names_are_stable() {
        assert_eq!(TabStatus::NeedsInput.name(), "needs_input");
        assert_eq!(TabStatus::Idle.name(), "idle");
    }

    #[test]
    fn activation_clears_done_and_bell_only() {
        assert_eq!(TabStatus::Done.on_activate(), TabStatus::Idle);
        assert_eq!(TabStatus::Bell.on_activate(), TabStatus::Idle);
        assert_eq!(TabStatus::Working.on_activate(), TabStatus::Working);
        assert_eq!(TabStatus::NeedsInput.on_activate(), TabStatus::NeedsInput);
    }
}
