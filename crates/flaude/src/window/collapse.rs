//! Animated sidebar collapse/expand (SPEC §3.7.6, 200 ms).
//!
//! The sidebar slides out while the terminal column grows; when the animation finishes the
//! split view is put back in its canonical state (hidden sidebar / divider at the saved width).

use super::MainWindow;
use crate::theme;
use crate::widgets::reduce_motion;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::ptr::NonNull;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn duration() -> f64 {
    if reduce_motion() {
        0.0
    } else {
        theme::COLLAPSE_SECS
    }
}

/// Frames for the sidebar and terminal column at a given sidebar offset.
struct Targets {
    sidebar: NSRect,
    terminals: NSRect,
}

/// `viewer_width` is the sub-agent panel's width while it is open (SPEC §3.18), else 0: the
/// terminal column gives up that much on the right, and the panel itself stays put.
fn targets(
    total_width: f64,
    height: f64,
    sidebar_width: f64,
    viewer_width: f64,
    visible: bool,
) -> Targets {
    if visible {
        Targets {
            sidebar: rect(0.0, 0.0, sidebar_width, height),
            terminals: rect(
                sidebar_width,
                0.0,
                total_width - sidebar_width - viewer_width,
                height,
            ),
        }
    } else {
        Targets {
            sidebar: rect(-sidebar_width, 0.0, sidebar_width, height),
            terminals: rect(0.0, 0.0, total_width - viewer_width, height),
        }
    }
}

fn animate_to(
    sidebar: &Retained<NSView>,
    terminals: &Retained<NSView>,
    end: Targets,
    done: impl Fn() + 'static,
) {
    let sidebar = sidebar.clone();
    let terminals = terminals.clone();
    let seconds = duration();
    let changes = RcBlock::new(move |context: NonNull<NSAnimationContext>| {
        // SAFETY: AppKit passes a valid context for the duration of the block.
        unsafe { context.as_ref() }.setDuration(seconds);
        sidebar.animator().setFrame(end.sidebar);
        terminals.animator().setFrame(end.terminals);
    });
    let completion = RcBlock::new(done);
    NSAnimationContext::runAnimationGroup_completionHandler(&changes, Some(&completion));
}

/// The sidebar animation under way: a second ⌘B during one reverses it, and the first
/// animation's completion must then leave the split view alone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollapsePhase {
    Stable,
    Collapsing,
    Expanding,
}

/// Whether a finished animation may still apply its end state: only the newest one may.
fn completion_applies(when_started: u64, now: u64) -> bool {
    when_started == now
}

impl MainWindow {
    pub fn sidebar_collapsed(&self) -> bool {
        self.sidebar.view.isHidden()
    }

    /// ⌘B. Mid-animation the phase, not the hidden flag, says which way the sidebar is
    /// going: a second ⌘B reverses the animation under way instead of restarting it.
    pub fn toggle_sidebar(self: &std::rc::Rc<Self>) {
        let hide = match self.collapse_phase.get() {
            CollapsePhase::Stable => !self.sidebar_collapsed(),
            CollapsePhase::Collapsing => false,
            CollapsePhase::Expanding => true,
        };
        if hide {
            self.collapse_sidebar();
        } else {
            self.expand_sidebar();
        }
    }

    /// Start an animation and return the number it must still hold when it completes.
    fn begin_animation(&self, phase: CollapsePhase) -> u64 {
        self.collapse_phase.set(phase);
        let next = self.collapse_generation.get() + 1;
        self.collapse_generation.set(next);
        next
    }

    fn collapse_sidebar(self: &std::rc::Rc<Self>) {
        let bounds = self.split.bounds();
        // Mid-animation the sidebar's frame is still sliding: the width to restore later
        // is the saved one, not whatever the frame shows right now.
        if self.collapse_phase.get() == CollapsePhase::Stable {
            self.saved_sidebar_width
                .set(self.sidebar.view.frame().size.width);
        }
        let generation = self.begin_animation(CollapsePhase::Collapsing);
        let width = self.saved_sidebar_width.get();
        let viewer = self.viewer_width_now();
        let end = targets(bounds.size.width, bounds.size.height, width, viewer, false);
        let window = self.clone();
        animate_to(&self.sidebar.view, &self.terminals, end, move || {
            if !completion_applies(generation, window.collapse_generation.get()) {
                return;
            }
            window.collapse_phase.set(CollapsePhase::Stable);
            window.sidebar.view.setHidden(true);
            window.split.adjustSubviews();
            window.relayout_header_title();
        });
    }

    fn expand_sidebar(self: &std::rc::Rc<Self>) {
        let bounds = self.split.bounds();
        let generation = self.begin_animation(CollapsePhase::Expanding);
        let width = self.saved_sidebar_width.get();
        // Start fully collapsed, then slide in.
        self.sidebar.view.setHidden(false);
        let viewer = self.viewer_width_now();
        let start = targets(bounds.size.width, bounds.size.height, width, viewer, false);
        self.sidebar.view.setFrame(start.sidebar);
        self.terminals.setFrame(start.terminals);
        let end = targets(bounds.size.width, bounds.size.height, width, viewer, true);
        let window = self.clone();
        animate_to(&self.sidebar.view, &self.terminals, end, move || {
            if !completion_applies(generation, window.collapse_generation.get()) {
                return;
            }
            window.collapse_phase.set(CollapsePhase::Stable);
            window.split.adjustSubviews();
            window
                .split
                .setPosition_ofDividerAtIndex(window.saved_sidebar_width.get(), 0);
            window.relayout_header_title();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::completion_applies;

    #[test]
    fn only_the_newest_animation_applies_its_end_state() {
        assert!(completion_applies(3, 3));
        assert!(
            !completion_applies(3, 4),
            "a superseded animation is ignored"
        );
    }
}
