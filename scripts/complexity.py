#!/usr/bin/env -S python3 -I
"""Cyclomatic complexity for the Rust sources (SPEC-proposal §11.2; `make complexity`).

A small brace-matching scanner strips comments, string and char literals, then counts
decision points per `fn`: each `if` (so `else if` once), each `for`/`while`/`loop`,
each `match` arm beyond the first, each `&&`, `||` and `?`, plus 1 for the function
itself. `.unwrap_or*` is NOT a decision point and is not counted.

Usage: scripts/complexity.py [--threshold N] [--hard N] [paths...]
  - lists every function above --threshold (default 10) with file:line,
  - prints a top-20 table and the repo-wide distribution,
  - exits non-zero when any function exceeds --hard (default 15).
"""

import argparse
import re
import sys
from pathlib import Path

DEFAULT_THRESHOLD = 10
DEFAULT_HARD = 15

FN_RE = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)")
WORD_RE = re.compile(r"\b(if|for|while|loop)\b")


def strip_noise(code: str) -> str:
    """Blank out comments, string literals, char literals and raw strings."""
    out = []
    i = 0
    n = len(code)
    while i < n:
        ch = code[i]
        nxt = code[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            j = code.find("\n", i)
            i = n if j < 0 else j
        elif ch == "/" and nxt == "*":
            j = code.find("*/", i + 2)
            i = n if j < 0 else j + 2
        elif ch == '"' or (ch == "r" and nxt == "#"):
            i = skip_string(code, i)
        elif ch == "'":
            # A char literal, not a lifetime: 'x', '\n', '\u{1F600}'
            if i + 1 < n and (code[i + 1].isalpha() or code[i + 1] == "_") \
                    and (i + 2 >= n or code[i + 2] != "'"):
                i += 1  # lifetime like 'a
            else:
                i = skip_char(code, i)
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def skip_string(code: str, i: int) -> int:
    """Return the index after the string starting at `i` (`"` or `r#"…"#)."""
    if code[i] == "r" and code[i + 1:i + 2] == "#":
        hashes = len(code[i + 1:]) - len(code[i + 1:].lstrip("#"))
        end_token = '"' + "#" * hashes
        j = code.find(end_token, i + 1 + hashes)
        return len(code) if j < 0 else j + len(end_token)
    i += 1
    while i < len(code):
        if code[i] == "\\":
            i += 2
        elif code[i] == '"':
            return i + 1
        else:
            i += 1
    return len(code)


def skip_char(code: str, i: int) -> int:
    """Return the index after the char literal starting at `i`."""
    i += 1
    if i < len(code) and code[i] == "\\":
        i += 2
    else:
        i += 1
    if i < len(code) and code[i] == "'":
        return i + 1
    return i


def brace_span(code: str, open_index: int) -> int:
    """Index just past the `}` matching the `{` at `open_index`."""
    depth = 0
    for i in range(open_index, len(code)):
        if code[i] == "{":
            depth += 1
        elif code[i] == "}":
            depth -= 1
            if depth == 0:
                return i + 1
    return len(code)


def count_match_arms(body: str) -> int:
    """Arms beyond the first, over every `match` block (nested blocks excluded)."""
    arms = 0
    i = 0
    while True:
        start = word_at(body, "match", i)
        if start < 0:
            return arms
        open_brace = body.find("{", start)
        if open_brace < 0:
            return arms
        close = brace_span(body, open_brace)
        arms += max(0, top_level_arrows(body[open_brace + 1:close - 1]) - 1)
        i = close


def word_at(text: str, word: str, start: int) -> int:
    """Index of the next whole-word `word` at or after `start`, else -1."""
    i = start
    while True:
        i = text.find(word, i)
        if i < 0:
            return -1
        before = text[i - 1] if i > 0 else " "
        after = text[i + len(word)] if i + len(word) < len(text) else " "
        if not (before.isalnum() or before == "_") and not (after.isalnum() or after == "_"):
            return i
        i += len(word)


def top_level_arrows(text: str) -> int:
    """`=>` occurrences at brace depth 0 (a nested match's arms live deeper)."""
    arrows = 0
    depth = 0
    i = 0
    while i < len(text) - 1:
        ch = text[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        elif depth == 0 and ch == "=" and text[i + 1] == ">":
            arrows += 1
            i += 1
        i += 1
    return arrows


def decisions(body: str) -> int:
    """Cyclomatic decision points in stripped function-body text."""
    count = 1
    count += len(WORD_RE.findall(body))
    count += body.count("&&") + body.count("||")
    count += body.count("?")
    count += count_match_arms(body)
    return count


def functions_of(path: Path) -> list:
    """(name, line, score) for every top-level `fn` in one file."""
    code = strip_noise(path.read_text(errors="replace"))
    found = []
    skip_until = 0
    for match in FN_RE.finditer(code):
        if match.start() < skip_until:
            continue  # nested fn (closures defining fns are rare; skip the outer's span)
        open_brace = code.find("{", match.end())
        if open_brace < 0:
            continue
        end = brace_span(code, open_brace)
        line = code.count("\n", 0, match.start()) + 1
        body = code[open_brace:end]
        found.append((match.group(1), line, decisions(body)))
        skip_until = end
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--threshold", type=int, default=DEFAULT_THRESHOLD)
    parser.add_argument("--hard", type=int, default=DEFAULT_HARD)
    parser.add_argument("paths", nargs="*", default=["crates"])
    args = parser.parse_args()

    results = []
    for base in args.paths:
        for path in sorted(Path(base).rglob("*.rs")):
            for name, line, score in functions_of(path):
                results.append((score, f"{path}:{line}", name))
    if not results:
        print("complexity: no .rs sources found")
        return 1

    results.sort(reverse=True)
    over = [r for r in results if r[0] > args.threshold]
    hard = [r for r in results if r[0] > args.hard]

    scores = [r[0] for r in results]
    print(f"complexity: {len(results)} functions, "
          f"mean {sum(scores) / len(scores):.2f}, max {max(scores)}")
    print(f"over {args.threshold}: {len(over)}, over {args.hard} (hard): {len(hard)}")

    print("\ntop 20:")
    for score, where, name in results[:20]:
        print(f"  {score:4d}  {where}  {name}")

    if over:
        print(f"\nabove {args.threshold}:")
        for score, where, name in over:
            print(f"  {score:4d}  {where}  {name}")

    buckets = {}
    for score in scores:
        key = min(score // 5 * 5, 30)
        buckets[key] = buckets.get(key, 0) + 1
    print("\ndistribution (bucket -> count):")
    for key in sorted(buckets):
        label = f"{key}+" if key == 30 else f"{key}-{key + 4}"
        print(f"  {label:8s} {buckets[key]}")

    if hard:
        print(f"\ncomplexity: FAIL — {len(hard)} function(s) over the hard limit {args.hard}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
