#!/usr/bin/env python3
"""Task 20 check: no cited SPEC section number vanished in the cleanup. stdlib only.

Usage: python3 -I verify-spec-numbers.py <repo> <old SPEC.md> <new SPEC.md>
Collects every `§x.y[.z][letter]` citation in code, scripts, docs, README and CLAUDE.md (ranges
like §3.9.1–3.9.4 count at both ends), every numbered paragraph/heading of a SPEC file, and
compares. Exit 0 when every cited number still exists in the new SPEC."""
import os
import re
import sys

CITE = re.compile(r"§ ?(\d{1,2}(?:\.\d{1,2}){0,2}[a-z]?)(?:\s*[–-]\s*(\d{1,2}(?:\.\d{1,2}){0,2}[a-z]?))?")
NUM = re.compile(r"^(\d{1,2}(?:\.\d{1,2}){1,2}[a-z]?)(?![\w.])")
HEAD = re.compile(r"^#{1,3} (\d{1,2}(?:\.\d{1,2})?[a-z]?)\.?\s")
MILESTONE = re.compile(r"^#{1,3} M(\d{1,2})\b")
LETTER = re.compile(r"^- ([a-z])\. ")
INLINE = re.compile(r"\(([a-z])\)")
LIST = re.compile(r"^(?:- |\* |\+ )")
SCAN_DIRS = ("crates", "scripts", "docs", "prototypes")
SCAN_FILES = ("CLAUDE.md", "README.md", "Makefile")


def cited_numbers(root):
    found = {}
    paths = [os.path.join(root, f) for f in SCAN_FILES]
    for d in SCAN_DIRS:
        for base, dirs, files in os.walk(os.path.join(root, d)):
            dirs[:] = [x for x in dirs if x not in ("target", ".git", "__pycache__")]
            for f in files:
                if f.endswith((".rs", ".md", ".ui", ".sh", ".py", ".toml", ".swift", ".zig", ".h", ".c", ".txt")):
                    paths.append(os.path.join(base, f))
    for p in paths:
        if not os.path.isfile(p) or os.path.basename(p) == "SPEC-AUDIT.md":
            continue
        try:
            text = open(p, encoding="utf-8", errors="replace").read()
        except OSError:
            continue
        for m in CITE.finditer(text):
            for n in (m.group(1), m.group(2)):
                if n:
                    found.setdefault(n, set()).add(os.path.relpath(p, root))
    return found


def spec_numbers(path):
    nums = set()
    current = None
    in_fence = False
    for line in open(path, encoding="utf-8"):
        s = line.strip()
        if s.startswith("```"):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        if s.startswith("#"):
            m = HEAD.match(s)
            if m:
                nums.add(m.group(1))
                current = m.group(1)
            m = MILESTONE.match(s)
            if m:
                nums.add("12." + m.group(1))
                current = "12." + m.group(1)
            continue
        if LETTER.match(s) and current:
            nums.add(current + LETTER.match(s).group(1))
            continue
        m = NUM.match(LIST.sub("", s))
        if m:
            nums.add(m.group(1))
            current = m.group(1)
        # inline acceptance letters "(a) … (i)" of the current paragraph count as x.y.z<letter>
        if current and not LETTER.match(s):
            for letter in INLINE.findall(s):
                nums.add(current + letter)
    return nums


def main():
    root, old, new = sys.argv[1:4]
    cited = cited_numbers(root)
    old_nums = spec_numbers(old)
    new_nums = spec_numbers(new)
    missing_cited = sorted(n for n in cited if n not in new_nums)
    # The claim under test: nothing that existed before and is cited may vanish. A citation that
    # pointed at no paragraph before the cleanup is reported separately (dangling in the source).
    vanished = sorted(n for n in cited if n in old_nums and n not in new_nums)
    dangling = sorted(n for n in cited if n not in old_nums and n not in new_nums)
    defined_now = sorted(n for n in cited if n not in old_nums and n in new_nums)
    missing_old = sorted(n for n in old_nums if n not in new_nums)
    print(f"cited numbers (code, scripts, docs, README, CLAUDE.md): {len(cited)}")
    print(f"numbered paragraphs/headings: before {len(old_nums)}, after {len(new_nums)}")
    print(f"CITED NUMBERS THAT VANISHED: {len(vanished)} {vanished}")
    print(f"cited numbers not in the new SPEC: {len(missing_cited)} {missing_cited}")
    print(f"of those, dangling already before the cleanup (source typo, not a loss): {dangling}")
    print(f"cited numbers that were dangling before and are defined now: {defined_now}")
    print(f"paragraph numbers removed or merged: {len(missing_old)} {missing_old}")
    print(f"new numbers added: {sorted(new_nums - old_nums)}")
    sys.exit(1 if vanished else 0)


if __name__ == "__main__":
    main()
