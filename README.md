<h1 align="center">Flaude</h1>

<p align="center">
  <b>A native macOS terminal for running CLI agents.</b><br>
  Vertical tabs, a real <a href="https://ghostty.org">Ghostty</a> terminal in each one, and a sidebar that shows what every agent is doing.
</p>

<p align="center">macOS 13+ · Apple Silicon · Rust + AppKit · MIT</p>

---

## What it is

Open a tab, run `claude`, `codex`, `gemini`, `opencode`, `aider`, `amp`, `prime-agent`, `vim` or a plain shell.
Every tab is its own terminal with your login shell. Flaude notices which agent is running and
marks the tab. If you turn on the optional hooks, the sidebar also shows whether each agent is
**working**, **needs input** or **done**, so you can run several agents at once and still know
which one is waiting for you.

- **Native.** AppKit window and sidebar written in Rust; the terminal is libghostty on Metal.
  Your existing Ghostty config (fonts, themes, cursor) applies as is.
- **Agent-aware.** Status dots, notifications and a Dock badge when a background tab needs you.
- **Sub-agents.** Claude Code and Codex sub-agents show as nested rows; click one to read its
  transcript live.
- **Delegation.** One agent can hand tasks to other agent CLIs with `flaude-ctl spawn`
  (see [docs/ORCHESTRATION.md](docs/ORCHESTRATION.md)).
- **Calm.** Pinned tabs, tab colours, session restore. No telemetry, no git features.

## Install

Flaude is built from source. You need an Apple Silicon Mac running macOS 13 or later, and:

| Tool | Version | How to get it |
|---|---|---|
| Xcode | recent (the command line tools alone are not enough) | App Store |
| Metal toolchain | any | `xcodebuild -downloadComponent MetalToolchain` |
| Zig | **0.16.x exactly** | `brew install zig@0.16` (the plain `zig` formula is 0.17 and will not work) |
| Rust | 1.95 or newer | [rustup.rs](https://rustup.rs) |

Then:

```sh
git clone <this repository>
cd flaude
make app          # builds libghostty (the first time takes a while) and target/Flaude.app
open target/Flaude.app
```

To keep it, drag `target/Flaude.app` into `/Applications`, or run `make dmg` for a `target/Flaude.dmg` disk image (drag the app onto the Applications shortcut). The app is ad-hoc signed, not
notarized: a copy you built yourself opens normally; a copy sent to someone else needs
**System Settings ▸ Privacy & Security ▸ Open Anyway** on first launch.

## First five minutes

1. Press **⌘T** for a new tab and start your agent (`claude`, for instance).
2. Press **⌘,** for Settings. Switch on **Install agent hooks** to get status dots and
   notifications for Claude Code. Flaude backs up your `~/.claude/settings.json` first.
3. Not sure it is wired up? Run `flaude-ctl doctor` in a tab. It checks every link and changes nothing.
4. **⌘J** jumps to the next tab that needs input. **⌘⌥P** pins a tab. **⌘B** hides the sidebar.

`flaude-ctl` is on your `PATH` inside Flaude's tabs. More shortcuts are in
[docs/REFERENCE.md](docs/REFERENCE.md#keyboard-shortcuts).

## Configuration

Settings (**⌘,**) covers the everyday options and writes to `~/.config/flaude/config.toml`,
keeping your comments. A wrong value only affects that one setting, and a banner names it.
Fonts, themes and cursor come from your Ghostty config, not from Flaude. The full list of
options, key remapping and environment variables is in the
[reference](docs/REFERENCE.md#configuration).

## Troubleshooting

- **The Ghostty build fails about Metal.** Run `xcodebuild -downloadComponent MetalToolchain`, then `make app` again.
- **`need zig 0.16.0, found …`.** Install `zig@0.16` with Homebrew; the build looks for it automatically.
- **The app will not open (Gatekeeper).** See Install above, or run `xattr -dr com.apple.quarantine /path/to/Flaude.app`.
- **Status dots stopped after moving the app.** Run `flaude-ctl install-hooks claude` again.

More in [docs/REFERENCE.md](docs/REFERENCE.md#troubleshooting).

## Uninstall

Turn off **Settings ▸ Install agent hooks**, run `flaude-ctl uninstall-hooks claude` and
`flaude-ctl uninstall-statusline` (each restores your settings exactly), then delete `Flaude.app`.
Optional leftovers: `~/.config/flaude/` and `~/Library/Application Support/Flaude/`.

## For developers

Branches: `main` is always releasable; day-to-day work happens on `dev` and is merged into `main` when `make check` and `make ui-test` pass. Use the installed copy (`make install` puts a release build in `/Applications`) as your daily terminal, so rebuilding in `target/` never disturbs it. The test scripts clear the `FLAUDE_*` variables a Flaude tab exports, so you can run them from inside Flaude.

```sh
make check       # format, lints (debug and release), tests, quality gates (~20 s)
make ui-test     # drive the real UI with synthetic events (~100 s)
make run         # build the bundle and open it
```

Layout: `crates/flaude` (the app), `crates/flaude-proto` (protocol and status logic),
`crates/flaude-ctl` (the CLI), `crates/ghostty-sys` (libghostty bindings).
AI agents: read [AGENTS.md](AGENTS.md) first. Read [SPEC.md](SPEC.md) (source of truth) and [CLAUDE.md](CLAUDE.md) (working rules) before
changing anything. Open work is in [docs/BACKLOG.md](docs/BACKLOG.md).

## Licence

MIT, see [LICENSE](LICENSE). Flaude embeds [Ghostty](https://ghostty.org)'s libghostty (MIT).
Third-party notices: [third_party/NOTICES](third_party/NOTICES).
