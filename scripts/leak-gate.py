#!/usr/bin/env python3
"""Pure gate logic for scripts/leak-check.sh (stdlib only, run as `python3 -I`).

The shell driver collects, at every phase boundary, a settle period followed by
three readings (rss kB / open fds / threads) spaced 1 s apart, one JSON object per
line, and hands the file to this script together with the raw `leaks` output.
The gate then:

  1. reduces every boundary to the MEDIAN of its three readings (one-off spikes
     between two adjacent samples are what made the old adjacent-sample gate flaky),
  2. fails when the final idle sample drifts more than +12 fds / +6 threads above
     the post-first-round baseline,
  3. fails when fds or threads rise at EVERY consecutive boundary (a monotone
     climb across the whole run is a leak; noise goes up and comes back down),
  4. fails when final idle rss exceeds 1.5x the post-round-1 rss (generous bound;
     rss is otherwise informational),
  5. fails on REAL `leaks` entries that mention flaude: blocks that start at a raw
     `Leak: 0x...` / `ROOT LEAK: 0x...` line, an Objective-C object leak
     `ROOT LEAK: <Class 0x...> [n]` or a reference cycle `ROOT CYCLE: <Class 0x...>`
     (the main leak class of an objc2 app). Header lines ("Process: flaude [pid]",
     "Path: .../flaude", "Process N is not debuggable...") never count.
  6. fails when `leaks` produced no usable summary (it crashed, was denied, timed
     out): an empty result is not a clean result.

Usage (from the driver):
    python3 -I scripts/leak-gate.py --samples samples.jsonl --leaks leaks.txt

Self-test (documented in CLAUDE.md and the leak-check.sh header; run manually):
    python3 -I scripts/leak-gate.py --self-test
"""

import argparse
import json
import re
import sys
from statistics import median

FD_DRIFT_LIMIT = 12
THREAD_DRIFT_LIMIT = 6
RSS_RATIO_LIMIT = 1.5
BASELINE_LABEL = "tab round 1"
FINAL_LABEL = "idle"

# Entry lines in modern macOS output are indented, e.g.
#   "      1 (1.00K) ROOT LEAK: 0x100599b60 [1024]"                  raw malloc block
#   "      1 (16 bytes) ROOT LEAK: <NSObject 0x600003bd0050> [16]"   Objective-C object
#   "      3 (144 bytes) ROOT CYCLE: <NSMutableArray 0x6000037d8ff0> [48]"   cycle
# and in older output start at column 0 ("Leak: 0x600000abc000  size=48 ...").
# Match the marker wherever it sits on the line; header lines (Process/Path/Identifier,
# "not debuggable", the summary line) never match.
LEAK_ENTRY_RE = re.compile(
    r"(?:^|\s)(?:ROOT LEAK|ROOT CYCLE|Leak): (?:0x[0-9a-fA-F]+|<[^>\n]*0x[0-9a-fA-F]+[^>\n]*>)"
)
SUMMARY_RE = re.compile(r"^Process \d+: (\d+) leaks? for (\d+) total leaked bytes", re.M)


def medians(sample):
    """One boundary's JSON line -> (label, median rss/fds/threads as ints)."""
    label = sample["label"]
    rss = int(median(sample["rss"]))
    fds = int(median(sample["fds"]))
    threads = int(median(sample["threads"]))
    return label, rss, fds, threads


# Report version 4 ("multi-line stacks") prints the call stack of each leak in a section
# of its own, BEFORE the entry lines:
#   STACK OF 2 INSTANCES OF 'ROOT LEAK: <NSObject>':
#   19  dyld   0x18ced4d7c start + 6652
#   ...
#   ====
#       2 (64 bytes) ROOT LEAK: <NSObject 0x146e1f8d0> [32]
STACK_SECTION_RE = re.compile(
    r"^STACK OF \d+ INSTANCES? OF '(?P<what>[^']*)':\n(?P<frames>.*?)^====", re.M | re.S
)


def mentions_flaude(text):
    return "flaude" in text.lower()


def flaude_leak_blocks(text):
    """The leak entries that belong to flaude, one string per entry or stack section.

    Two layouts exist. Report version 4 (current macOS) puts each leak's call stack in a
    `STACK OF n INSTANCES OF 'ROOT LEAK: <Class>':` section before the entries: a section
    counts when its frames or its class name mention flaude. The older layout starts a
    block at a `Leak: 0x...` / `ROOT LEAK:` / `ROOT CYCLE:` entry line (raw address or
    `<Class 0x...>`) and runs to the next such line: a block counts when any of its lines
    mentions flaude. Header text (which contains "flaude" in Path/Process lines) sits
    before the first entry or section and is never counted.
    """
    sections = list(STACK_SECTION_RE.finditer(text))
    if sections:
        return [
            m.group(0)
            for m in sections
            if mentions_flaude(m.group("what")) or mentions_flaude(m.group("frames"))
        ]
    blocks = []
    current = None
    for line in text.splitlines():
        if LEAK_ENTRY_RE.search(line):
            if current is not None:
                blocks.append(current)
            current = [line]
        elif current is not None:
            current.append(line)
    if current is not None:
        blocks.append(current)
    return [b for b in blocks if any(mentions_flaude(line) for line in b)]


def leaks_summary(text):
    """The `N leaks for M total leaked bytes` line, as (n, m) or None."""
    match = SUMMARY_RE.search(text)
    if match is None:
        return None
    return int(match.group(1)), int(match.group(2))


def run_gate(samples, leaks_text):
    """Apply rules 1-5 to the sample series and leaks text.

    Returns (ok, table_lines, verdict_lines).
    """
    rows = [medians(sample) for sample in samples]
    table = []
    table.append("phase            rss(kB)   fds  threads")
    for label, rss, fds, threads in rows:
        mark = ""
        if label == BASELINE_LABEL:
            mark = "  <- baseline"
        elif label == FINAL_LABEL:
            mark = "  <- final"
        table.append(f"{label:<16} {rss:>7} {fds:>5} {threads:>7}{mark}")

    verdicts = []
    ok = True
    by_label = {label: (rss, fds, threads) for label, rss, fds, threads in rows}
    base = by_label.get(BASELINE_LABEL)
    final = by_label.get(FINAL_LABEL)
    if base is None or final is None:
        ok = False
        verdicts.append(f"FAIL: missing '{BASELINE_LABEL}' or '{FINAL_LABEL}' sample")
        base = base or (0, 0, 0)
        final = final or (0, 0, 0)

    # Rule 2: whole-run drift against the post-round-1 baseline.
    d_fds = final[1] - base[1]
    d_threads = final[2] - base[2]
    verdicts.append(
        f"drift baseline->idle: fds {base[1]}->{final[1]} (limit +{FD_DRIFT_LIMIT}), "
        f"threads {base[2]}->{final[2]} (limit +{THREAD_DRIFT_LIMIT})"
    )
    if d_fds > FD_DRIFT_LIMIT:
        ok = False
        verdicts.append(f"FAIL: fd drift +{d_fds} exceeds +{FD_DRIFT_LIMIT}")
    if d_threads > THREAD_DRIFT_LIMIT:
        ok = False
        verdicts.append(f"FAIL: thread drift +{d_threads} exceeds +{THREAD_DRIFT_LIMIT}")

    # Rule 3: monotone rise at every consecutive boundary.
    for label in ("fds", "threads"):
        idx = 1 if label == "fds" else 2
        values = [row[idx] for row in rows]
        rises = all(b > a for a, b in zip(values, values[1:]))
        if len(values) >= 3 and rises:
            ok = False
            verdicts.append(
                f"FAIL: {label} rose at every boundary: {values}"
            )

    # Rule 4: rss bound (ratio printed for information in every case).
    if base[0] > 0:
        ratio = final[0] / base[0]
        verdicts.append(f"rss idle/baseline ratio: {ratio:.2f} (limit {RSS_RATIO_LIMIT})")
        if ratio > RSS_RATIO_LIMIT:
            ok = False
            verdicts.append(f"FAIL: rss grew {ratio:.2f}x over the run")

    # Rule 5: flaude-attributed `leaks` entries.
    ours = flaude_leak_blocks(leaks_text)
    summary = leaks_summary(leaks_text)
    if summary is None:
        # Rule 6: `leaks` printed no `N leaks for M total leaked bytes` line, so nothing
        # was checked (task_for_pid denied, a crash, a timeout, an error message).
        ok = False
        verdicts.append("FAIL: `leaks` produced no summary line, so nothing was checked")
    verdicts.append(
        "leaks: {} flaude-attributed entr{}; total {}".format(
            len(ours),
            "y" if len(ours) == 1 else "ies",
            f"{summary[0]} leaks / {summary[1]} bytes" if summary else "unknown",
        )
    )
    if ours:
        ok = False
        verdicts.append(f"FAIL: {len(ours)} leak entr{'y' if len(ours) == 1 else 'ies'} with flaude stack frames")
    return ok, table, verdicts


def load_samples(path):
    samples = []
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                samples.append(json.loads(line))
    return samples


def self_test():
    """Feed fabricated series and leaks output through run_gate; verify verdicts."""
    failures = []

    def check(name, expected_ok, samples, leaks_text):
        ok, _table, verdicts = run_gate(samples, leaks_text)
        if ok != expected_ok:
            failures.append(f"{name}: expected ok={expected_ok}, got ok={ok}: {verdicts}")
        else:
            print(f"self-test: {name}: {'PASS' if ok else 'FAIL (as expected)'}")

    def series(fds_seq, threads_seq, rss_base=100000, rss_final=None):
        labels = ["boot", "tab round 1", "tab round 2", "settings", "rename",
                  "hooks", "idle"]
        rss_final = rss_final if rss_final is not None else rss_base
        rss_seq = [rss_base] * 6 + [rss_final]
        rows = []
        for i, label in enumerate(labels):
            fds = fds_seq[i % len(fds_seq)]
            threads = threads_seq[i % len(threads_seq)]
            rows.append({"label": label, "rss": [rss_seq[i]] * 3,
                         "fds": [fds] * 3, "threads": [threads] * 3})
        return rows

    noise_leaks = (
        "Process 5680 is not debuggable. Numbers may be inaccurate.\n"
        "Path: /Users/aftab/Documents/bob-the/flaude/target/debug/flaude\n"
        "Process: flaude [5680]\n"
        "----\n"
        "Process 5680: 9000 nodes malloced for 1200 KB\n"
        "Process 5680: 0 leaks for 0 total leaked bytes.\n"
    )

    # 1. The orchestrator's observed noise series (the old false positive).
    check("noise series passes (old adjacent gate tripped here)",
          True,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          noise_leaks)

    # 2. Steady fd leak: monotone and +36 over baseline.
    check("steady fd leak fails", False,
          series([40, 46, 52, 58, 64, 70, 76], [13, 13, 13, 13, 13, 13, 13]),
          noise_leaks)

    # 3. Slow fd leak inside the drift limit but monotone (+1 per boundary).
    check("slow monotone fd leak fails on the trend rule", False,
          series([49, 50, 51, 52, 53, 54, 55], [13, 13, 13, 13, 13, 13, 13]),
          noise_leaks)

    # 4. Thread leak over the drift limit.
    check("thread leak fails", False,
          series([49, 49, 49, 49, 49, 49, 49], [13, 15, 17, 19, 21, 23, 25]),
          noise_leaks)

    # 5. RSS blow-up with flat fds/threads.
    check("rss blow-up fails", False,
          series([49, 49, 49, 49, 49, 49, 49], [13, 13, 13, 13, 13, 13, 13],
                 rss_base=100000, rss_final=200000),
          noise_leaks)

    # 6. Header-only leaks text mentioning flaude: not a leak.
    check("leaks header mentioning flaude does not count", True,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          noise_leaks)

    # 7. A real modern-format entry (indented marker) whose stack mentions flaude.
    real_leak = noise_leaks + (
        "    1 (1.00K) << TOTAL >>\n"
        "      1 (1.00K) Leak: 0x600000abc000 [64]\n"
        "         Call stack: [thread 0x1ee2b]:\n"
        "            0   libsystem_malloc.dylib  0x... malloc_zone_malloc + 176\n"
        "            1   flaude  0x... _$s6flaude9controller18ipc_handlerC1aac + 100\n"
        "Process 5680: 1 leak for 64 total leaked bytes.\n"
    )
    check("real Leak entry with flaude frame fails", False,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          real_leak)

    # 7b. Old-format entry (marker at column 0) with a flaude frame.
    old_leak = noise_leaks + (
        "Leak: 0x600000abc000  size=64  zone: DefaultMallocZone_0x104a84000\n"
        "\tCall stack: [thread 0x1ee2b]:\n"
        "\t  1   flaude  0x... _$s6flaude9controller18ipc_handlerC1aac + 100\n"
    )
    check("old-format Leak entry with flaude frame fails", False,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          old_leak)

    # 8. A ROOT LEAK entry (indented, as macOS 27 prints them) with a flaude frame.
    root_leak = noise_leaks + (
        "    1 (1.00K) << TOTAL >>\n"
        "      1 (1.00K) ROOT LEAK: 0x100599b60 [1024]\n"
        "         Call stack: [thread 0x1ee2b]:\n"
        "            1   flaude  0x... _$s6flaude4tabs0A5StoreCfm + 60\n"
    )
    ok, _t, v = run_gate(
        series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
        root_leak)
    if ok:
        failures.append(f"ROOT LEAK with flaude frame did not fail the gate: {v}")
    else:
        print("self-test: ROOT LEAK entry with flaude frame fails")

    # 9. A framework Leak entry (no flaude frame): reported, not failed.
    framework_leak = noise_leaks + (
        "    1 (1.00K) << TOTAL >>\n"
        "      1 (1.00K) Leak: 0x600000def000 [32]\n"
        "         Call stack: [thread 0x1ee2b]:\n"
        "            0   libdispatch.dylib  0x... _dispatch_lane_create + 300\n"
    )
    ok, _t, v = run_gate(
        series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
        framework_leak)
    if ok:
        print("self-test: framework-only leak entry does not fail the gate")
    else:
        failures.append(f"framework-only leak entry failed the gate: {v}")

    # 8b. Objective-C object leak (the format `leaks` prints for objc2 objects).
    objc_leak = noise_leaks + (
        "    1 (48 bytes) << TOTAL >>\n"
        "      1 (48 bytes) ROOT LEAK: <FlaudeSidebarController 0x600003bd0050> [48]\n"
        "         Call stack: [thread 0x1ee2b]:\n"
        "            1   flaude  0x... objc2::runtime::AnyClass::alloc + 60\n"
    )
    check("ObjC object leak with a flaude frame fails", False,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          objc_leak)

    # 8c. A reference cycle through a Flaude class.
    cycle = noise_leaks + (
        "    3 (144 bytes) << TOTAL >>\n"
        "      3 (144 bytes) ROOT CYCLE: <NSMutableArray 0x6000037d8ff0> [48]\n"
        "         1 (48 bytes) CYCLE BACK TO <NSMutableArray 0x6000037d8ff0> [48]\n"
        "         Call stack: [thread 0x1ee2b]:\n"
        "            1   flaude  0x... flaude::sidebar::controller::new + 80\n"
    )
    check("reference cycle with a flaude frame fails", False,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          cycle)

    # 8d. ObjC leak and cycle with only framework frames are reported, not failed.
    framework_objc = noise_leaks + (
        "      1 (16 bytes) ROOT LEAK: <NSObject 0x600003bd0050> [16]\n"
        "         Call stack: [thread 0x1ee2b]:\n"
        "            0   libobjc.A.dylib  0x... objc_alloc + 80\n"
        "      3 (144 bytes) ROOT CYCLE: <NSMutableArray 0x6000037d8ff0> [48]\n"
        "         Call stack: [thread 0x1ee2b]:\n"
        "            0   Foundation  0x... -[NSArray init] + 20\n"
    )
    check("framework-only ObjC leak and cycle do not fail", True,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          framework_objc)

    # 8f. The REAL report-version-4 layout (captured from `leaks` on this macOS): stack
    # section first, entries after "====". Framework frames only: not a Flaude leak.
    real_framework = noise_leaks + (
        "leaks Report Version: 4.0, multi-line stacks\n"
        "Process 5680: 1 leak for 32 total leaked bytes.\n\n"
        "STACK OF 1 INSTANCE OF 'ROOT LEAK: <NSObject>':\n"
        "19  dyld                                  0x18ced4d7c start + 6652\n"
        "2   libobjc.A.dylib                       0x18ce2c81c _objc_rootAllocWithZone + 52\n"
        "1   libsystem_malloc.dylib                0x18e8b3f5c _calloc + 88\n"
        "====\n"
        "    1 (32 bytes) ROOT LEAK: <NSObject 0x146e1f8d0> [32]\n"
    )
    check("real-layout framework-only leak does not fail", True,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          real_framework)
    # Same layout, but the allocation came from flaude: the stack is ABOVE the entry.
    real_ours = real_framework.replace(
        "2   libobjc.A.dylib                       0x18ce2c81c _objc_rootAllocWithZone + 52\n",
        "3   flaude                                0x100123456 flaude::sidebar::controller::new + 80\n"
        "2   libobjc.A.dylib                       0x18ce2c81c _objc_rootAllocWithZone + 52\n")
    check("real-layout leak with a flaude frame fails", False,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          real_ours)
    real_cycle = real_framework.replace("'ROOT LEAK: <NSObject>'", "'ROOT CYCLE: <FlaudeRowCell>'")
    check("real-layout cycle through a Flaude class fails", False,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          real_cycle)

    # 8e. An unusable `leaks` result is a failure, not a clean pass.
    check("empty leaks output fails", False,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          "")
    check("leaks error message without a summary fails", False,
          series([57, 49, 58, 50, 55, 55, 55], [19, 13, 18, 14, 13, 12, 13]),
          "leaks[123]: task_for_pid denied\n")

    # 10. Median smoothing actually smooths: one wild middle reading is ignored.
    spiked = [
        {"label": "boot", "rss": [100000, 100000, 100000], "fds": [57, 57, 57], "threads": [19, 19, 19]},
        {"label": BASELINE_LABEL, "rss": [100000, 100000, 100000], "fds": [49, 49, 49], "threads": [13, 13, 13]},
        {"label": "tab round 2", "rss": [100000, 100000, 100000], "fds": [49, 95, 49], "threads": [13, 13, 13]},
        {"label": "settings", "rss": [100000, 100000, 100000], "fds": [50, 50, 50], "threads": [14, 14, 14]},
        {"label": "rename", "rss": [100000, 100000, 100000], "fds": [55, 55, 55], "threads": [13, 13, 13]},
        {"label": "hooks", "rss": [100000, 100000, 100000], "fds": [55, 55, 55], "threads": [12, 12, 12]},
        {"label": FINAL_LABEL, "rss": [100000, 100000, 100000], "fds": [55, 55, 55], "threads": [13, 13, 13]},
    ]
    check("single wild reading is smoothed by the median", True, spiked, noise_leaks)

    if failures:
        print("self-test: FAILURES:")
        for line in failures:
            print("  " + line)
        return 1
    print("self-test: all cases behaved as expected")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--samples", help="samples.jsonl written by leak-check.sh")
    parser.add_argument("--leaks", help="raw `leaks` output file")
    parser.add_argument("--self-test", action="store_true",
                        help="run fabricated series through the gate and verify")
    args = parser.parse_args()
    if args.self_test:
        sys.exit(self_test())
    if not args.samples or not args.leaks:
        parser.error("either --self-test or both --samples and --leaks are required")
    ok, table, verdicts = run_gate(load_samples(args.samples),
                                   open(args.leaks, encoding="utf-8", errors="replace").read())
    print("leak-check series (medians of 3):")
    for line in table:
        print(line)
    for line in verdicts:
        print("leak-gate: " + line)
    print("leak-check: PASS" if ok else "leak-check: FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
