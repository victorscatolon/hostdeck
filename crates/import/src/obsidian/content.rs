//! Syntax of community plugins, which Portopus keeps but does not run.
use portopus_core::notes::NoteFormat;
use std::collections::BTreeSet;

/// Community plugins whose syntax the note uses. They stay as text.
pub fn plugins(name: &str, format: NoteFormat, body: &str) -> BTreeSet<&'static str> {
    let mut found = BTreeSet::new();
    if format != NoteFormat::Markdown {
        return found;
    }
    let (front, start) = portopus_notes::frontmatter::split(body);
    if name.to_lowercase().ends_with(".excalidraw")
        || front.is_some_and(|f| f.lines().any(|l| l.starts_with("excalidraw-plugin:")))
    {
        found.insert("excalidraw");
    }
    let mut templater = body.split("<%").skip(1);
    if templater.any(|rest| rest.contains("%>")) {
        found.insert("templater");
    }
    // Marker and length of the open block: what is inside it is only an example.
    let mut open: Option<(char, usize)> = None;
    for line in body.get(start..).unwrap_or(body).lines() {
        // Also inside quotes and callouts.
        let line = line.trim_start_matches(['>', ' ', '\t']);
        let Some(mark) = line.chars().next().filter(|c| matches!(c, '`' | '~')) else {
            continue;
        };
        let rest = line.trim_start_matches(mark);
        let length = line.len() - rest.len();
        if length < 3 {
            continue;
        }
        match open {
            Some((m, l)) if m == mark && length >= l && rest.trim().is_empty() => open = None,
            Some(_) => {}
            None if mark == '`' && rest.contains('`') => {}
            None => {
                open = Some((mark, length));
                match rest.split_whitespace().next() {
                    Some("dataview") => found.insert("dataview"),
                    Some("dataviewjs") => found.insert("dataviewjs"),
                    Some("tasks") => found.insert("tasks"),
                    _ => false,
                };
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_syntax() {
        let all = |body: &str| {
            let found = plugins("n", NoteFormat::Markdown, body);
            found.into_iter().collect::<Vec<_>>().join(",")
        };
        assert_eq!(
            all("```dataview\nLIST\n```\n> ~~~tasks\n> x\n> ~~~"),
            "dataview,tasks"
        );
        assert_eq!(all("```dataviewjs\r\nx\r\n```"), "dataviewjs");
        assert_eq!(all("<% tp.date.now() %>"), "templater");
        assert_eq!(all("a <% b"), "");
        assert_eq!(all("````md\n```dataview\n```\n````"), "");
        assert_eq!(all("---\nexcalidraw-plugin: parsed\n---\n"), "excalidraw");
        assert_eq!(all("`dataview` and ```tasks``` inline\ntasks"), "");
    }
}
