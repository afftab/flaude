//! Tiny line diff for `--dry-run` output.

/// Lines of unchanged context kept around each change.
const CONTEXT_LINES: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Keep,
    Remove,
    Add,
}

impl Op {
    fn prefix(self) -> char {
        match self {
            Op::Keep => ' ',
            Op::Remove => '-',
            Op::Add => '+',
        }
    }
}

/// Unified-ish diff of two texts with 3 lines of context. Empty string if identical.
pub fn unified(old: &str, new: &str, old_name: &str, new_name: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    if old_lines == new_lines {
        return String::new();
    }
    let ops = edit_script(&old_lines, &new_lines);
    let mut out = format!("--- {old_name}\n+++ {new_name}\n");
    out.push_str(&render_hunks(&ops));
    out
}

/// Edit script from `old` to `new`: trims the common prefix and suffix, then runs an LCS on the middle.
fn edit_script<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<(Op, &'a str)> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_mid = &old[prefix..old.len() - suffix];
    let new_mid = &new[prefix..new.len() - suffix];

    let mut ops: Vec<(Op, &str)> = old[..prefix].iter().map(|line| (Op::Keep, *line)).collect();
    ops.extend(diff_middle(old_mid, new_mid));
    ops.extend(
        old[old.len() - suffix..]
            .iter()
            .map(|line| (Op::Keep, *line)),
    );
    ops
}

fn lcs_table(old: &[&str], new: &[&str]) -> Vec<Vec<u32>> {
    let mut table = vec![vec![0u32; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i][j] = if old[i] == new[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    table
}

fn diff_middle<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<(Op, &'a str)> {
    let table = lcs_table(old, new);
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            ops.push((Op::Keep, old[i]));
            i += 1;
            j += 1;
        } else if j < new.len() && (i == old.len() || table[i][j + 1] >= table[i + 1][j]) {
            ops.push((Op::Add, new[j]));
            j += 1;
        } else {
            ops.push((Op::Remove, old[i]));
            i += 1;
        }
    }
    ops
}

/// Print changed lines with context; skipped stretches become `@@ ... @@`.
fn render_hunks(ops: &[(Op, &str)]) -> String {
    let mut visible = vec![false; ops.len()];
    for (index, (op, _)) in ops.iter().enumerate() {
        if *op == Op::Keep {
            continue;
        }
        let end = (index + CONTEXT_LINES).min(ops.len() - 1);
        visible[index.saturating_sub(CONTEXT_LINES)..=end].fill(true);
    }
    let mut out = String::new();
    let mut skipping = false;
    for (index, (op, line)) in ops.iter().enumerate() {
        if visible[index] {
            skipping = false;
            out.push(op.prefix());
            out.push_str(line);
            out.push('\n');
        } else if !skipping {
            skipping = true;
            out.push_str("@@ ... @@\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_is_empty() {
        assert_eq!(unified("a\nb\n", "a\nb\n", "x", "y"), "");
    }

    #[test]
    fn add_and_remove() {
        let d = unified("a\nb\nc\n", "a\nB\nc\nd\n", "old", "new");
        assert!(
            d.contains("-b\n") && d.contains("+B\n") && d.contains("+d\n"),
            "{d}"
        );
        assert!(d.starts_with("--- old\n+++ new\n"));
    }
}
