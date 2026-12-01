# Cold launch and tab switch (SPEC §11.3.1, §11.3.2)

Date: 2026-11-26. Binary: `target/Flaude.app` (release profile, ad-hoc signed, `make app`).
Both targets pass; the method is stated so the numbers can be reproduced.

## Cold launch to an interactive shell — 261 ms median (target < 400 ms)

- Harness clock (`time.time()`) immediately before `Popen` of
  `target/Flaude.app/Contents/MacOS/flaude`; the app ran with `FLAUDE_NO_ACTIVATE=1`, throwaway
  `HOME`, `FLAUDE_STATE_DIR`, `FLAUDE_RUN_DIR`, `FLAUDE_CONFIG` (`restore_tabs = false`,
  `default_cwd = /tmp`) and a throwaway `ZDOTDIR` whose `.zshrc` sets a `precmd` hook writing
  `$EPOCHREALTIME` (zsh/datetime) to a marker file. That marker is the first prompt of the first
  tab. The app is killed and the temp dir removed after every run.
- `ZDOTDIR` rather than `HOME`: the app spawns `/usr/bin/login -flp <user> …`, and `login` resets
  `HOME` from the passwd entry, so a temp `HOME` would not have its `.zshrc` read. Nothing from
  the user's real shell config was read.
- Runs (ms): 261.5, 224.2, 261.0, 277.8, 249.2 → **median 261.0 ms**, min 224.2, max 277.8.
- Caveat: the binary was already in the page cache from building the bundle, so these are
  cold-process, warm-cache numbers; a first-ever launch will be slower.

## Tab switch — 5.9 ms median, 9.8 ms max (target < 16 ms)

- A one-off `Instant` around `Controller::activate` — the single switch path (hide/show, focus,
  chrome refresh, store select, signals, cwd refresh, detect trigger) — printed under a temporary
  `FLAUDE_PROBE_SWITCH` env var while 38 switches were driven by `ctrl+tab` through the input
  driver. The probe was removed after the measurement (nothing is left in product code).
- Sorted samples (ms): min 1.1, median 5.9, max 9.8.
- Caveat: the input driver exists only in debug builds, so this is an unoptimized **upper bound**
  of the release number; the release build is faster, and the budget is met either way.

---

# Performance: release-build memory and CPU with 10 idle tabs

Date: 2026-11-23. Binary: `target/Flaude.app` (release profile, thin LTO, ad-hoc signed) built
from this tree at commit state of the task. Raw sample logs live in the task scratchpad
(`item3-perf-samples.txt`, `item3-perf-run2.txt`, `item3-debug-build.txt`, `item3-footprint/`).

## Method

- The bundled release app was launched in the background with `FLAUDE_NO_ACTIVATE=1` and temp
  `FLAUDE_STATE_DIR` / `FLAUDE_RUN_DIR` / `FLAUDE_CONFIG` (short paths, so the socket-path
  fallback never triggers).
- 10 tabs total: 1 boot tab + 9 opened via `flaude-ctl tab new` against the control socket
  (`FLAUDE_DEBUG_TABS` is compiled out of release builds).
- Sampling ran for 3 minutes: `ps -o %cpu,rss` every 10 s (18 samples) and `footprint <pid>`
  (full output saved) at start, middle, and end. The whole procedure was run twice (runs A and B);
  a third, shorter run (C) used the debug build for the build comparison below.

## Results

### Run A (release, 10 tabs, 180 s)

- `ps` RSS: 136,128–136,208 KB (132.9–133.0 MB) at every one of the 18 samples; total drift
  80 KB. Flat.
- `ps` %CPU: 0.0–0.6 %, mean ≈ 0.1 %.

### Run B (release, 10 tabs, 180 s)

- `ps` RSS: 138.9 MB during the first minute, then 134,416 KB (131.3 MB) unchanged from sample 6
  through sample 18 (final 130 s). Flat after the shell start-up settled.
- `ps` %CPU: 0.0 % at every sample except the two first (0.2 %, then 1.5 % while the nine tab
  shells were spawning). Steady state: 0.0 %.
- `footprint`: `phys_footprint` 151 MB at start (peak 160 MB), 59 MB at middle, 59 MB at end.
  The start breakdown: 51 MB graphics-owned + 28 MB IOSurface (18 MB reclaimable) + 7 MB
  IOAccelerator ≈ 86 MB of window/GPU surface memory on top of ~38 MB malloc heap. Once the
  background window stayed occluded, macOS reclaimed those surfaces — the drop to 59 MB is the
  operating system, not the app freeing or leaking.

### Run C (debug build, 10 tabs, 60 s, for comparison)

- `ps` RSS: 131,328 → 130,864 KB, flat.
- `ps` %CPU: 0.0 % at all six samples.
- `footprint` at ~30 s: 76 MB (peak 133 MB).

### Verdict against SPEC §11.3.3

- CPU with 10 idle tabs in the background: 0.0 % steady state (target < 1 %). Pass.
- Memory while idle: flat in every run (RSS drift ≤ 4 MB, all of it during shell start-up;
  0 KB drift once settled). No leak found, so no code change was made.

## What each tool measures (and why earlier readings disagreed)

Earlier debug-build readings of "132 MB" vs "210 MB" were not a leak and not primarily the
build; they were different numbers from different tools at different moments:

- `ps -o rss` — resident set size: pages of the process currently in physical RAM. Includes
  clean, shared pages (framework text, dyld shared cache portions mapped in) and excludes pages
  the kernel compressed out of RAM as well as most IOKit/GPU allocations. In this session it
  read 131–139 MB regardless of build.
- `footprint` / `phys_footprint` (what Activity Monitor's "Memory" column and the Jetsam
  limits use) — dirty + compressed memory plus graphics/IOKit memory the process owns. It
  excludes clean reclaimable pages, so it can be lower *or* higher than RSS: 151 MB here while
  the window surfaces were live (vs 134 MB RSS), 59 MB after they were reclaimed.
- Timing and window visibility move the footprint number by ~90 MB (surface backing for a
  visible window vs reclaimed for an occluded one), and tab count moves both numbers.

So: 132 MB ≈ an RSS reading; 210 MB ≈ a footprint-style reading (Activity Monitor) taken while
the window was visible and surfaces were live, near the start-up peak (we measured 160 MB peak
in the background; a frontmost window and live agents add more). Build type contributes little
(debug 131 MB vs release 134 MB RSS with the same 10 idle tabs).

## Conclusion

The release app holds ~131 MB RSS with 10 idle tabs and does not grow while idle; CPU is 0.0 %.
The earlier 132-vs-210 MB disagreement is explained by tool semantics (RSS vs physical
footprint) plus window-surface lifecycle, not by a memory leak.
