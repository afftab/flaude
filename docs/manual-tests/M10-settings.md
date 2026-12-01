# M10 — Settings window (SPEC §3.14)

The automated scripts (`scripts/ui-tests/settings-*.ui`, `make ui-test`) already drive every
control, the config writes, and the theme resolution. This checklist is for a human pass on
things a script cannot feel — plus one assertion that needs a real frontmost app (hover
unrelated, see M10-settings step 5) and an unlocked session.

## 1. Opening and closing

1. **⌘,** opens the window (Flaude ▸ Settings… too); the sidebar gear and its right-click menu
   also open it. A second ⌘, while open just brings it to front — never a second window.
2. **Esc** and **⌘W** close the window; the app keeps running (no window close quits the app).
3. The window is 520 pt wide and its height comes from the content: the four groups and nine
   rows of §3.14.2 fit without scrolling, so there is no scroll view and no "Activity" section
   (the Activity panel is ⌘⌥M or the gear menu, §3.15.1).

## 2. Appearance

1. **Mode System**: the app follows macOS light/dark.
2. **Mode Light / Mode Dark**: the whole app (sidebar, terminal background, Settings window)
   switches at once — the terminal background must follow the `light:`/`dark:` theme of the
   Ghostty `theme = light:X,dark:Y` pair too.
3. The two theme pop-ups (**Light theme**, **Dark theme**) are always shown, filled from the
   bundled Ghostty themes and your own theme catalogue, and show the theme each side currently
   resolves to. Pick a light and a dark theme (e.g. Catppuccin Latte / Catppuccin Mocha): the
   tokens and terminal background follow each mode change live, and your Ghostty config file
   is never edited (only `light_theme` / `dark_theme` in `config.toml`).
4. There is no "Custom themes" switch (removed in M11); the pop-ups are the whole control.
5. With your own `theme = light:…,dark:…` and neither pop-up set, flipping Light/Dark must
   still switch the terminal theme (this was the M10 dark-mode bug).

## 3. Everything writes immediately (no Apply button)

1. Flip any switch or pop-up and check the value landed in `~/.config/flaude/config.toml`
   while the window is still open — with any TOML comments around it intact.
2. The comment-preserving writer keeps unknown keys and comments; a broken `config.toml`
   disables the controls and shows the parse error (fix the file, controls re-enable).
   (Sidebar width is config-only since M11; there is no stepper in the window.)

## 4. Files

1. **Open config file** opens it in your editor.
2. **Set Up Agent Status…** explains the opt-in Claude hook install — it must not install
   anything. There is no Codex installer and no Activity button in this window.

## 5. Feel (real app, frontmost)

1. Switch controls show a clearly tinted ON state (system accent colour). Note: in
   screenshots taken of a BACKGROUND window macOS renders the accent desaturated, so a
   screenshot pair is not evidence — look at the live frontmost window.
2. Every control is keyboard reachable: Tab cycles in label → control order per section.
3. Hover a sidebar row: the row highlights and the close button appears in the trailing
   slot, including when the pointer moves between rows without leaving the sidebar (the
   automated `smoke-hover-close-button.ui` can only run in an unlocked session with the
   app frontmost; it SKIPs otherwise).
