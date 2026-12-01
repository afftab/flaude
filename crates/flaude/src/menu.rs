//! Main menu and app shortcuts (SPEC §6.5, §9.2).
//!
//! Items for the §6.5 actions take their shortcut from [`Keybinds`] (defaults plus the user's
//! `[keybinds]`), so the menu is simply rebuilt when the config changes. Standard system
//! items (Hide, Quit, Copy, …) keep fixed shortcuts.

use std::sync::LazyLock;

use crate::keybinds::{Keybinds, Mods, Shortcut};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::*;
use objc2_foundation::*;

const CMD: NSEventModifierFlags = NSEventModifierFlags::Command;
const OPT: NSEventModifierFlags = NSEventModifierFlags::Option;
const NO_MODS: NSEventModifierFlags = NSEventModifierFlags(0);

// ---------------------------------------------------------------------------
// Menu validation (SPEC §6.5): one pure decision per item, so nothing stays
// enabled that can no longer do anything.
// ---------------------------------------------------------------------------

/// The snapshot the menu validation decides from, derived by the controller from the
/// store and the runtimes.
#[derive(Debug, Default, Clone, Copy)]
pub struct MenuState {
    /// Tabs the app holds (each with a live surface).
    pub tab_count: usize,
    /// The active tab shows its exit banner (Restart Tab is the ⏎ path).
    pub active_exited: bool,
    /// The active tab has a running Ghostty search (Find Next/Previous apply).
    pub search_active: bool,
    /// Moving the active tab up / down among its siblings changes the order.
    pub can_move_up: bool,
    pub can_move_down: bool,
}

/// A delegate-handled menu command whose availability depends on the tab state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    CloseTab,
    RestartTab,
    RenameTab,
    PinTab,
    NextTab,
    PreviousTab,
    MoveTabUp,
    MoveTabDown,
    GotoTab(usize),
    Find,
    FindNext,
    ClearScreen,
    FontSize,
}

/// Whether `command` can do anything right now. Items that always work (New Tab, Quit,
/// Settings, Toggle Sidebar, Jump to Next Needing Input — it beeps) are not validated.
pub fn menu_enabled(state: MenuState, command: MenuCommand) -> bool {
    match command {
        // a tab must exist to close, rename or pin it, and to host Find or a binding
        MenuCommand::CloseTab
        | MenuCommand::RenameTab
        | MenuCommand::PinTab
        | MenuCommand::Find
        | MenuCommand::ClearScreen
        | MenuCommand::FontSize => state.tab_count > 0,
        // Restart Tab is the exit banner's ⏎ path: the active tab must have exited
        MenuCommand::RestartTab => state.active_exited,
        // stepping needs somewhere to step to
        MenuCommand::NextTab | MenuCommand::PreviousTab => state.tab_count > 1,
        MenuCommand::MoveTabUp => state.can_move_up,
        MenuCommand::MoveTabDown => state.can_move_down,
        // ⌘1…⌘8 go to that tab, ⌘9 to the last one (SPEC §6.5)
        MenuCommand::GotoTab(number) => {
            if number >= 9 {
                state.tab_count > 0
            } else {
                state.tab_count >= number
            }
        }
        // navigating needs a running search
        MenuCommand::FindNext => state.search_active,
    }
}

/// The snapshot the tab context menu decides from (SPEC §3.4.7), derived by the sidebar
/// from the store when the menu opens.
#[derive(Debug, Default, Clone, Copy)]
pub struct ContextMenuState {
    /// The menu opened on a live tab row; every entry is a no-op otherwise.
    pub on_tab: bool,
    /// The tab was spawned by another tab (Detach from Parent applies, §3.9.5).
    pub has_parent: bool,
    /// How many tabs Close Others would close (the pinned bookmarks are spared, §3.17.3).
    pub others_closeable: usize,
}

/// A context-menu command whose availability depends on the tab state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextCommand {
    Rename,
    Duplicate,
    Pin,
    Detach,
    Close,
    CloseOthers,
    CopyCwd,
    Reveal,
}

/// Whether `command` can do anything right now. Pin is a toggle (the title follows the
/// tab's state, §3.17.3), so on a tab it always has an effect.
pub fn context_enabled(state: ContextMenuState, command: ContextCommand) -> bool {
    if !state.on_tab {
        return false;
    }
    match command {
        // only a spawned tab can leave its parent
        ContextCommand::Detach => state.has_parent,
        // the bookmarks are spared: nothing left to close when they are all that remains
        ContextCommand::CloseOthers => state.others_closeable > 0,
        _ => true,
    }
}

/// The context-menu actions that map to a command (the Color submenu's holder has no
/// action of its own and follows the tab like the rest).
static CONTEXT_COMMANDS: LazyLock<[(Sel, ContextCommand); 8]> = LazyLock::new(|| {
    [
        (sel!(ctxRename:), ContextCommand::Rename),
        (sel!(ctxDuplicate:), ContextCommand::Duplicate),
        (sel!(ctxPin:), ContextCommand::Pin),
        (sel!(ctxDetach:), ContextCommand::Detach),
        (sel!(ctxClose:), ContextCommand::Close),
        (sel!(ctxCloseOthers:), ContextCommand::CloseOthers),
        (sel!(ctxCopyCwd:), ContextCommand::CopyCwd),
        (sel!(ctxReveal:), ContextCommand::Reveal),
    ]
});

/// The command a context-menu item runs, from its action.
pub fn context_command_for(action: Option<Sel>) -> Option<ContextCommand> {
    let action = action?;
    let found = CONTEXT_COMMANDS
        .iter()
        .find(|(candidate, _)| *candidate == action);
    found.map(|(_, command)| *command)
}

/// The delegate actions that map to a command, and what they run (⌘1…⌘9 is handled
/// separately: its number is the item's tag).
static VALIDATED_COMMANDS: LazyLock<[(Sel, MenuCommand); 15]> = LazyLock::new(|| {
    [
        (sel!(closeTab:), MenuCommand::CloseTab),
        (sel!(restartTab:), MenuCommand::RestartTab),
        (sel!(renameTab:), MenuCommand::RenameTab),
        (sel!(pinTab:), MenuCommand::PinTab),
        (sel!(nextTab:), MenuCommand::NextTab),
        (sel!(previousTab:), MenuCommand::PreviousTab),
        (sel!(moveTabUp:), MenuCommand::MoveTabUp),
        (sel!(moveTabDown:), MenuCommand::MoveTabDown),
        (sel!(find:), MenuCommand::Find),
        (sel!(findNext:), MenuCommand::FindNext),
        (sel!(findPrevious:), MenuCommand::FindNext),
        (sel!(clearScreen:), MenuCommand::ClearScreen),
        (sel!(increaseFontSize:), MenuCommand::FontSize),
        (sel!(decreaseFontSize:), MenuCommand::FontSize),
        (sel!(resetFontSize:), MenuCommand::FontSize),
    ]
});

/// The command a delegate-handled item runs: its action, with ⌘1…⌘9 resolved from the
/// item's tag. `None` for items that always work and are never validated.
pub fn menu_command_for(item: &NSMenuItem) -> Option<MenuCommand> {
    let action = item.action()?;
    if action == sel!(gotoTab:) {
        return Some(MenuCommand::GotoTab(item.tag().max(0) as usize));
    }
    let found = VALIDATED_COMMANDS
        .iter()
        .find(|(candidate, _)| *candidate == action);
    found.map(|(_, command)| *command)
}

fn to_flags(mods: Mods) -> NSEventModifierFlags {
    let mut flags = NO_MODS;
    if mods.command {
        flags |= NSEventModifierFlags::Command;
    }
    if mods.shift {
        flags |= NSEventModifierFlags::Shift;
    }
    if mods.option {
        flags |= NSEventModifierFlags::Option;
    }
    if mods.control {
        flags |= NSEventModifierFlags::Control;
    }
    flags
}

/// Builds menu items against one target and one set of keybinds.
struct Builder<'a> {
    mtm: MainThreadMarker,
    target: &'a AnyObject,
    keybinds: &'a Keybinds,
}

impl Builder<'_> {
    fn make_item(
        &self,
        title: &str,
        action: Option<Sel>,
        key: &str,
        mods: NSEventModifierFlags,
        target: Option<&AnyObject>,
    ) -> Retained<NSMenuItem> {
        // SAFETY: action selectors are implemented by the target (the app delegate) or by
        // responders in the chain (copy:, paste:, ...).
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm),
                &NSString::from_str(title),
                action,
                &NSString::from_str(key),
            )
        };
        item.setKeyEquivalentModifierMask(mods);
        // SAFETY: the delegate outlives the menu (process lifetime).
        unsafe { item.setTarget(target) };
        item
    }

    /// A system item with a fixed shortcut, handled by the responder chain.
    fn system(
        &self,
        title: &str,
        action: Sel,
        key: &str,
        mods: NSEventModifierFlags,
    ) -> Retained<NSMenuItem> {
        self.make_item(title, Some(action), key, mods, None)
    }

    /// An app action with a fixed shortcut, handled by the app delegate.
    fn fixed(
        &self,
        title: &str,
        action: Sel,
        key: &str,
        mods: NSEventModifierFlags,
    ) -> Retained<NSMenuItem> {
        self.make_item(title, Some(action), key, mods, Some(self.target))
    }

    /// An app action whose shortcut comes from the keybinds table.
    fn bound(&self, title: &str, action: Sel, id: &str) -> Retained<NSMenuItem> {
        let Shortcut { key, mods } = self.keybinds.get(id).clone();
        self.make_item(title, Some(action), &key, to_flags(mods), Some(self.target))
    }

    fn separator(&self, menu: &NSMenu) {
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
    }

    fn submenu(&self, bar: &NSMenu, title: &str) -> Retained<NSMenu> {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(self.mtm), &NSString::from_str(title));
        let holder = NSMenuItem::new(self.mtm);
        // AppKit shows the submenu's own title, but the holder's title stays empty unless
        // it is set here; title lookups (menu-item addressing, menu validation) need it.
        holder.setTitle(&NSString::from_str(title));
        holder.setSubmenu(Some(&menu));
        bar.addItem(&holder);
        menu
    }
}

/// Install the main menu (SPEC §9.2). `target` implements the app-level actions.
pub fn install(mtm: MainThreadMarker, target: &AnyObject, keybinds: &Keybinds) {
    let builder = Builder {
        mtm,
        target,
        keybinds,
    };
    let bar = NSMenu::new(mtm);
    app_menu(&builder, &bar);
    shell_menu(&builder, &bar);
    edit_menu(&builder, &bar);
    view_menu(&builder, &bar);
    let window = window_menu(&builder, &bar);
    let app = NSApplication::sharedApplication(mtm);
    app.setWindowsMenu(Some(&window));
    app.setMainMenu(Some(&bar));
}

fn app_menu(b: &Builder, bar: &NSMenu) {
    let m = b.submenu(bar, "Flaude");
    m.addItem(&b.system(
        "About Flaude",
        sel!(orderFrontStandardAboutPanel:),
        "",
        NO_MODS,
    ));
    b.separator(&m);
    m.addItem(&b.bound("Settings…", sel!(openSettings:), "open_config"));
    m.addItem(&b.fixed("Set Up Agent Status…", sel!(setUpAgentStatus:), "", NO_MODS));
    b.separator(&m);
    m.addItem(&b.system("Hide Flaude", sel!(hide:), "h", CMD));
    m.addItem(&b.system("Hide Others", sel!(hideOtherApplications:), "h", CMD | OPT));
    m.addItem(&b.system("Show All", sel!(unhideAllApplications:), "", NO_MODS));
    b.separator(&m);
    m.addItem(&b.system("Quit Flaude", sel!(terminate:), "q", CMD));
}

fn shell_menu(b: &Builder, bar: &NSMenu) {
    let m = b.submenu(bar, "Shell");
    m.addItem(&b.bound("New Tab", sel!(newTab:), "new_tab"));
    m.addItem(&b.bound(
        "New Tab in Directory…",
        sel!(newTabInDirectory:),
        "new_tab_in_directory",
    ));
    b.separator(&m);
    m.addItem(&b.bound("Close Tab", sel!(closeTab:), "close_tab"));
    m.addItem(&b.bound("Close Window", sel!(closeWindow:), "close_window"));
    b.separator(&m);
    m.addItem(&b.bound("Rename Tab", sel!(renameTab:), "rename_tab"));
    m.addItem(&b.bound("Pin Tab", sel!(pinTab:), "pin_tab"));
}

/// The pin item reads **Pin Tab** or **Unpin Tab** for the active tab (SPEC §3.17.3). It is
/// a menu item, so the driver addresses it by title: the title follows the store.
pub fn sync_pin_title(mtm: MainThreadMarker, pinned: bool) {
    let app = NSApplication::sharedApplication(mtm);
    let Some(bar) = app.mainMenu() else {
        return;
    };
    let title = if pinned { "Unpin Tab" } else { "Pin Tab" };
    for holder in bar.itemArray().iter() {
        let Some(submenu) = holder.submenu() else {
            continue;
        };
        for item in submenu.itemArray().iter() {
            if item.action() == Some(sel!(pinTab:)) {
                item.setTitle(&NSString::from_str(title));
            }
        }
    }
}

fn edit_menu(b: &Builder, bar: &NSMenu) {
    let m = b.submenu(bar, "Edit");
    m.addItem(&b.system("Copy", sel!(copy:), "c", CMD));
    m.addItem(&b.system("Paste", sel!(paste:), "v", CMD));
    m.addItem(&b.system("Select All", sel!(selectAll:), "a", CMD));
    b.separator(&m);
    m.addItem(&b.bound("Clear Screen", sel!(clearScreen:), "clear_screen"));
    b.separator(&m);
    m.addItem(&b.bound("Find…", sel!(find:), "find"));
    m.addItem(&b.bound("Find Next", sel!(findNext:), "find_next"));
    m.addItem(&b.bound("Find Previous", sel!(findPrevious:), "find_previous"));
}

fn view_menu(b: &Builder, bar: &NSMenu) {
    let m = b.submenu(bar, "View");
    m.addItem(&b.bound("Toggle Sidebar", sel!(toggleSidebar:), "toggle_sidebar"));
    b.separator(&m);
    m.addItem(&b.bound(
        "Increase Font Size",
        sel!(increaseFontSize:),
        "increase_font",
    ));
    m.addItem(&b.bound(
        "Decrease Font Size",
        sel!(decreaseFontSize:),
        "decrease_font",
    ));
    m.addItem(&b.bound("Reset Font Size", sel!(resetFontSize:), "reset_font"));
    b.separator(&m);
    m.addItem(&b.bound("Activity", sel!(openActivity:), "activity"));
}

fn window_menu(b: &Builder, bar: &NSMenu) -> Retained<NSMenu> {
    let m = b.submenu(bar, "Window");
    m.addItem(&b.system("Minimize", sel!(performMiniaturize:), "m", CMD));
    m.addItem(&b.system("Zoom", sel!(performZoom:), "", NO_MODS));
    b.separator(&m);
    add_tab_navigation(b, &m);
    b.separator(&m);
    add_tab_shortcuts(b, &m);
    m
}

/// Next/previous (two key equivalents each) and move up/down.
fn add_tab_navigation(b: &Builder, menu: &NSMenu) {
    let entries = [
        ("Next Tab", sel!(nextTab:), "next_tab"),
        ("Show Next Tab", sel!(nextTab:), "next_tab_alt"),
        ("Previous Tab", sel!(previousTab:), "previous_tab"),
        ("Show Previous Tab", sel!(previousTab:), "previous_tab_alt"),
        (
            "Jump to Next Needing Input",
            sel!(jumpToNeedsInput:),
            "jump_needs_input",
        ),
        ("Move Tab Up", sel!(moveTabUp:), "move_tab_up"),
        ("Move Tab Down", sel!(moveTabDown:), "move_tab_down"),
    ];
    for (title, action, id) in entries {
        menu.addItem(&b.bound(title, action, id));
    }
}

/// ⌘1…⌘8 select that tab, ⌘9 the last one (fixed).
fn add_tab_shortcuts(b: &Builder, menu: &NSMenu) {
    for number in 1..=9 {
        let title = if number == 9 {
            "Last Tab".to_string()
        } else {
            format!("Tab {number}")
        };
        let item = b.fixed(&title, sel!(gotoTab:), &number.to_string(), CMD);
        item.setTag(number);
        menu.addItem(&item);
    }
}

#[cfg(test)]
mod tests {
    use super::menu_enabled;
    use super::{ContextCommand, ContextMenuState, MenuCommand, MenuState};
    use super::{context_command_for, context_enabled};

    fn state(tab_count: usize) -> MenuState {
        MenuState {
            tab_count,
            ..MenuState::default()
        }
    }

    #[test]
    fn items_without_a_tab_to_act_on_are_disabled() {
        // closing, renaming, pinning and Find need a tab
        for command in [
            MenuCommand::CloseTab,
            MenuCommand::RenameTab,
            MenuCommand::PinTab,
            MenuCommand::Find,
            MenuCommand::ClearScreen,
            MenuCommand::FontSize,
        ] {
            assert!(!menu_enabled(state(0), command), "{command:?} with no tabs");
            assert!(menu_enabled(state(1), command), "{command:?} with a tab");
        }
        // stepping needs somewhere to step to
        assert!(!menu_enabled(state(1), MenuCommand::NextTab));
        assert!(!menu_enabled(state(1), MenuCommand::PreviousTab));
        assert!(menu_enabled(state(2), MenuCommand::NextTab));
        assert!(menu_enabled(state(2), MenuCommand::PreviousTab));
    }

    #[test]
    fn restart_find_next_and_moving_track_the_active_tab() {
        // Restart Tab is the banner's ⏎ path
        assert!(!menu_enabled(state(1), MenuCommand::RestartTab));
        let mut exited = state(1);
        exited.active_exited = true;
        assert!(menu_enabled(exited, MenuCommand::RestartTab));
        // navigating needs a running search
        assert!(!menu_enabled(state(1), MenuCommand::FindNext));
        let mut searching = state(1);
        searching.search_active = true;
        assert!(menu_enabled(searching, MenuCommand::FindNext));
        // moving needs a sibling to cross
        assert!(!menu_enabled(state(1), MenuCommand::MoveTabUp));
        let mut movable = state(2);
        movable.can_move_up = true;
        movable.can_move_down = true;
        assert!(menu_enabled(movable, MenuCommand::MoveTabUp));
        assert!(menu_enabled(movable, MenuCommand::MoveTabDown));
    }

    /// Context-menu entries (SPEC §3.4.7): nothing works off a tab row; Detach needs a
    /// parent; Close Others needs an unpinned tab besides the kept one (the pinned
    /// bookmarks are spared, §3.17.3).
    #[test]
    fn context_items_without_an_effect_are_disabled() {
        let on_tab = ContextMenuState {
            on_tab: true,
            has_parent: true,
            others_closeable: 1,
        };
        // off a row (or on a row whose tab closed meanwhile) nothing can do anything
        for command in [
            ContextCommand::Rename,
            ContextCommand::Duplicate,
            ContextCommand::Pin,
            ContextCommand::Detach,
            ContextCommand::Close,
            ContextCommand::CloseOthers,
            ContextCommand::CopyCwd,
            ContextCommand::Reveal,
        ] {
            assert!(
                !context_enabled(ContextMenuState::default(), command),
                "{command:?} with no tab"
            );
            assert!(context_enabled(on_tab, command), "{command:?} on a tab");
        }
        // Detach from Parent is for spawned tabs only
        let mut root = on_tab;
        root.has_parent = false;
        assert!(!context_enabled(root, ContextCommand::Detach));
        assert!(context_enabled(root, ContextCommand::Pin));
        // Close Others with only the kept tab (one tab, or pinned bookmarks besides it)
        let mut alone = on_tab;
        alone.others_closeable = 0;
        assert!(!context_enabled(alone, ContextCommand::CloseOthers));
        assert!(context_enabled(alone, ContextCommand::Close));
    }

    /// Every context action has a decision, so a new entry cannot dodge validation.
    #[test]
    fn every_context_action_has_a_decision() {
        for (action, command) in super::CONTEXT_COMMANDS.iter() {
            assert_eq!(context_command_for(Some(*action)), Some(*command));
        }
        assert_eq!(context_command_for(None), None);
    }

    /// ⌘N's availability: 1..8 need that many tabs, ⌘9 needs any tab at all.
    #[test]
    fn goto_tab_matches_the_chord_to_the_tab_count() {
        assert!(!menu_enabled(state(0), MenuCommand::GotoTab(9)));
        assert!(menu_enabled(state(1), MenuCommand::GotoTab(9)));
        assert!(menu_enabled(state(1), MenuCommand::GotoTab(1)));
        assert!(!menu_enabled(state(1), MenuCommand::GotoTab(2)));
        assert!(!menu_enabled(state(3), MenuCommand::GotoTab(4)));
        assert!(menu_enabled(state(4), MenuCommand::GotoTab(4)));
        assert!(menu_enabled(state(12), MenuCommand::GotoTab(9)));
    }
}
