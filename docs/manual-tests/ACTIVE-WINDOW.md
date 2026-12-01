# Active-window UI scripts: how to run them by hand

Ten scripts under `scripts/ui-tests/` drive the real mouse (NSTableView click tracking, hover,
the activation click) and need a real **key window**. `make ui-test` runs them only when the
Mac has been idle for 120 s and the screen is not locked; otherwise they SKIP (exit 77) and
`make ui-test` lists them by name. An agent session on a locked screen never runs them, so
run them yourself before a release:

1. Unlock the Mac, leave the keyboard and mouse alone, and wait two minutes (the runner checks
   `HIDIdleTime`). The test app opens a window but never takes focus from you.
2. `make ui-test` (or one script: `scripts/ui-test.sh scripts/ui-tests/<name>.ui`).
3. Every script must print `PASS`; a SKIP in step 2 means the idle or key-window condition
   was not met, so repeat step 1.

Scripts: `color-menu`, `notify-active-app`, `notify-return-clears-active`,
`rename-click-away-commits`, `rename-context-menu`, `rename-double-click`,
`rename-while-renaming`, `smoke-click-selects-tab`, `smoke-hover-close-button`,
`smoke-plus-button-new-tab` (`grep -l "needs: active-window" scripts/ui-tests/*.ui`).

Every script is also parsed by `cargo test` (`every_repository_script_parses_and_quits`), so a
typo or removed command is caught even when the script is skipped at run time. Three of them
(`color-menu`, `rename-while-renaming`, `smoke-hover-close-button`) were found broken on paper
and corrected without being run; if one fails on its first real run, suspect the script's
coordinates or menu navigation before the app.
