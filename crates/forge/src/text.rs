//! Turns the output of a job into plain text.

/// Enough to find a failure without weighing on the interface.
const MAX_LOG: usize = 1024 * 1024;

/// The end of the log, without terminal colours nor what a carriage return overwrote, and whether the
/// beginning was left out.
pub fn job_log(raw: &str) -> (String, bool) {
    let mut start = raw.len().saturating_sub(MAX_LOG);
    let truncated = start > 0;
    if truncated {
        // From the next whole line.
        while !raw.is_char_boundary(start) {
            start += 1;
        }
        start += raw[start..].find('\n').map_or(0, |at| at + 1);
    }
    let mut out = String::with_capacity(raw.len() - start);
    for line in raw[start..].split_inclusive('\n') {
        let (content, end) = match line.strip_suffix('\n') {
            Some(content) => (content.trim_end_matches('\r'), "\n"),
            None => (line, ""),
        };
        let clean = without_escapes(content);
        let shown = clean.rsplit('\r').find(|part| !part.is_empty());
        let shown = shown.unwrap_or_default();
        // GitLab marks the sections it can fold with lines of their own.
        if shown.starts_with("section_start:") || shown.starts_with("section_end:") {
            continue;
        }
        out.push_str(shown);
        out.push_str(end);
    }
    (out, truncated)
}

fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if c == '\t' || c == '\r' || !c.is_control() {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
            // Title or link: ends with BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Lines added and removed in a patch without the names of the files.
pub fn changed_lines(patch: &str) -> (u32, u32) {
    patch.lines().fold((0, 0), |(added, removed), line| {
        (
            added + u32::from(line.starts_with('+')),
            removed + u32::from(line.starts_with('-')),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_sections_and_progress_are_removed() {
        let raw = "section_start:1700000000:build\r\u{1b}[0K\u{1b}[36;1mBuilding\u{1b}[0;m\r\n\
                   section_end:1700000001:build\r\u{1b}[0K\n10%\r50%\r100%\n\u{1b}[31mfailed\u{1b}[0m";
        assert_eq!(job_log(raw), ("Building\n100%\nfailed".to_owned(), false));
    }

    #[test]
    fn links_lose_only_the_address() {
        let raw = "\u{1b}]8;;https://example.com\u{7}report\u{1b}]8;;\u{1b}\\ ready";
        assert_eq!(job_log(raw).0, "report ready");
    }

    #[test]
    fn a_long_log_keeps_whole_lines_of_the_end() {
        let raw = "ação número um\n".repeat(120_000);
        let (text, truncated) = job_log(&raw);
        assert!(truncated && text.len() <= MAX_LOG);
        assert!(text.lines().all(|l| l == "ação número um"));
    }

    #[test]
    fn broken_escapes_do_not_panic() {
        for raw in ["\u{1b}", "\u{1b}[", "\u{1b}]8;;x", "\r", "\r\n", ""] {
            job_log(raw);
        }
    }
}
