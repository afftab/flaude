//! What a worker tab shows about its job: a title for the sidebar row, a banner when the
//! wrapper starts and a footer when the harness ends. Pure text, so it is unit tested; the
//! wrapper prints the banner and footer to the terminal only, never into `result.md`.

use std::time::Duration;

/// Longest task summary in a tab title, in characters.
const TITLE_SUMMARY_CHARS: usize = 44;
/// Longest task summary in the banner, in characters.
const BANNER_SUMMARY_CHARS: usize = 110;

/// The first meaningful line of a task, cleaned and cut to `max` characters with an
/// ellipsis: leading markdown marks and blank lines are skipped, runs of space collapse.
pub fn task_summary(task: &str, max: usize) -> String {
    let line = task
        .lines()
        .map(|line| line.trim().trim_start_matches(['#', '-', '*', '>']).trim())
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let words: Vec<&str> = line.split_whitespace().collect();
    let flat = words.join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let kept: String = flat.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// The sidebar title of a worker tab: `<harness>: <what it was asked>`.
pub fn tab_title(harness: &str, task: &str) -> String {
    let summary = task_summary(task, TITLE_SUMMARY_CHARS);
    if summary.is_empty() {
        return harness.to_string();
    }
    format!("{harness}: {summary}")
}

/// The first lines of a worker tab's terminal, printed before the harness output.
pub fn banner(harness: &str, cwd: &str, task: &str) -> String {
    let summary = task_summary(task, BANNER_SUMMARY_CHARS);
    let lines = [
        format!("\u{25b6} {harness}  \u{b7}  {cwd}"),
        format!("  {summary}"),
        "  Output appears below as the worker prints it; some tools print only when they finish."
            .to_string(),
        String::new(),
    ];
    lines.join("\n") + "\n"
}

/// The last line of a worker tab's terminal, printed after the harness ended.
pub fn footer(exit: i32, elapsed: Duration) -> String {
    let verdict = if exit == 0 { "done" } else { "failed" };
    format!(
        "\n\u{25a0} {verdict} (exit {exit}) after {}\n",
        duration_text(elapsed)
    )
}

/// `45s`, `3m 12s`, `1h 05m`.
pub fn duration_text(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        return format!("{hours}h {minutes:02}m");
    }
    if minutes > 0 {
        return format!("{minutes}m {seconds:02}s");
    }
    format!("{seconds}s")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_names_the_harness_and_the_first_real_line() {
        let task = "\n\n## Make the tab bar compact on scroll\nmore detail";
        assert_eq!(
            tab_title("prime-agent", task),
            "prime-agent: Make the tab bar compact on scroll"
        );
    }

    #[test]
    fn a_long_first_line_is_cut_with_an_ellipsis() {
        let task = "word ".repeat(40);
        let title = tab_title("claude", &task);
        assert!(title.ends_with('…'), "{title}");
        assert!(title.chars().count() <= "claude: ".len() + TITLE_SUMMARY_CHARS);
    }

    #[test]
    fn an_empty_task_leaves_just_the_harness_name() {
        assert_eq!(tab_title("codex", "  \n "), "codex");
    }

    #[test]
    fn the_banner_and_footer_say_what_runs_and_how_it_ended() {
        let banner = banner("prime-agent", "/work/app", "Fix the bug");
        assert!(banner.contains("prime-agent") && banner.contains("/work/app"));
        assert!(banner.contains("Fix the bug"));
        let done = footer(0, Duration::from_secs(192));
        assert!(done.contains("done (exit 0) after 3m 12s"), "{done}");
        assert!(footer(2, Duration::from_secs(5)).contains("failed (exit 2) after 5s"));
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_text(Duration::from_secs(45)), "45s");
        assert_eq!(duration_text(Duration::from_secs(3725)), "1h 02m");
    }
}
