//! A review comment as a message: a selected line range, its excerpt and a note.
//!
//! A person selects lines in a file, writes a sentence, and devd puts the quote
//! and the sentence into the message box. The formatting lives here so it can be
//! checked without a window, and so the same quote can later be produced by an
//! agent or a script.

/// The most lines one quote carries.
pub const MAX_LINES: usize = 40;
/// The most characters one quoted line keeps.
pub const MAX_LINE_CHARS: usize = 400;
/// The most characters the whole message keeps.
pub const MAX_CHARS: usize = 4_000;

/// A line range, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub start: u32,
    pub end: u32,
}

/// A selection made by two line numbers in any order, clamped to the file.
pub fn normalize(start: u32, end: u32, total_lines: u32) -> Option<Selection> {
    if total_lines == 0 {
        return None;
    }
    let (low, high) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    Some(Selection {
        start: low.clamp(1, total_lines),
        end: high.clamp(1, total_lines),
    })
}

/// The selected lines, without their line-number prefix. Long lines and long
/// selections are cut, and the answer says whether it was.
pub fn excerpt(lines: &[&str], selection: Selection) -> (String, bool) {
    let first = selection.start.saturating_sub(1) as usize;
    let last = (selection.end as usize).min(lines.len());
    if first >= last {
        return (String::new(), false);
    }
    let selected = &lines[first..last];
    let mut out = String::new();
    for line in selected.iter().take(MAX_LINES) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&clip(line, MAX_LINE_CHARS));
    }
    let cut = selected.len() > MAX_LINES;
    (out, cut)
}

/// The message: an inline path with the range, a fenced quote, and the note.
pub fn format(path: &str, selection: Selection, lines: &[&str], note: &str) -> String {
    let (body, cut) = excerpt(lines, selection);
    let place = if selection.start == selection.end {
        format!("{}:{}", path.replace('`', "'"), selection.start)
    } else {
        format!(
            "{}:{}-{}",
            path.replace('`', "'"),
            selection.start,
            selection.end
        )
    };
    let mut out = format!("`{place}`\n\n```text\n{body}\n```\n");
    if cut {
        out.push_str("\nThe selection is longer than 40 lines; the rest is in the file.\n");
    }
    let note = note.trim();
    if !note.is_empty() {
        out.push('\n');
        out.push_str(note);
        out.push('\n');
    }
    clip(&out, MAX_CHARS)
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed | 1)
        }

        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    #[test]
    fn a_selection_is_clamped_swapped_and_never_empty_in_a_file_with_lines() {
        assert_eq!(normalize(5, 2, 10), Some(Selection { start: 2, end: 5 }));
        assert_eq!(normalize(0, 99, 10), Some(Selection { start: 1, end: 10 }));
        assert_eq!(normalize(3, 3, 10), Some(Selection { start: 3, end: 3 }));
        assert_eq!(normalize(1, 10, 0), None);

        let mut rng = Rng::new(0x5e1e_c7ed);
        for _ in 0..2_000 {
            let total = 1 + rng.next() % 5_000;
            let start = (rng.next() % (total + 100)) as u32;
            let end = (rng.next() % (total + 100)) as u32;
            let picked = normalize(start, end, total as u32).unwrap();
            assert!(picked.start <= picked.end, "{picked:?}");
            assert!(picked.start >= 1 && picked.end <= total as u32, "{picked:?}");
        }
    }

    #[test]
    fn a_quote_keeps_only_the_selected_lines_and_its_caps() {
        let lines: Vec<String> = (0..200).map(|n| format!("line {n}")).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let (body, cut) = excerpt(&refs, Selection { start: 10, end: 12 });
        assert_eq!(body, "line 9\nline 10\nline 11");
        assert!(!cut);
        let (long, cut) = excerpt(&refs, Selection { start: 1, end: 200 });
        assert!(cut);
        assert!(long.lines().count() <= MAX_LINES);
        let wide = "x".repeat(MAX_LINE_CHARS * 2);
        let (clipped, _) = excerpt(&[wide.as_str()], Selection { start: 1, end: 1 });
        assert_eq!(clipped.chars().count(), MAX_LINE_CHARS);

        let mut rng = Rng::new(0x11ee_5e1e);
        for _ in 0..1_000 {
            let total = 1 + rng.below(200);
            let lines: Vec<String> = (0..total)
                .map(|n| "word ".repeat(rng.below(60)) + &format!("{n}"))
                .collect();
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            let selection = normalize(
                (rng.next() % 300) as u32,
                (rng.next() % 300) as u32,
                total as u32,
            )
            .unwrap();
            let (body, _) = excerpt(&refs, selection);
            assert!(
                body.lines().count() <= MAX_LINES,
                "{} lines",
                body.lines().count()
            );
            for line in body.lines() {
                assert!(line.chars().count() <= MAX_LINE_CHARS);
            }
        }
    }

    #[test]
    fn the_message_names_the_file_and_range_and_keeps_its_budget() {
        let lines = ["alpha", "beta", "gamma"];
        let text = format("src/main.rs", Selection { start: 2, end: 3 }, &lines, "Why this?");
        assert!(text.contains("`src/main.rs:2-3`"), "{text}");
        assert!(text.contains("```text\nbeta\ngamma\n```"), "{text}");
        assert!(text.contains("Why this?"), "{text}");

        let one = format("a.rs", Selection { start: 1, end: 1 }, &lines, "");
        assert!(one.contains("`a.rs:1`"), "{one}");
        assert!(!one.contains("1-1"), "{one}");

        let hostile = format("a`b.rs", Selection { start: 1, end: 1 }, &lines, "");
        assert!(!hostile.contains("`a`b.rs:1`"), "{hostile}");

        let enormous = "z".repeat(MAX_CHARS * 2);
        let capped = format("a.rs", Selection { start: 1, end: 1 }, &[enormous.as_str()], &enormous);
        assert!(capped.chars().count() <= MAX_CHARS, "{}", capped.chars().count());

        let mut rng = Rng::new(0x007e_71e2);
        for _ in 0..1_000 {
            let total = 1 + rng.below(100);
            let lines: Vec<String> = (0..total)
                .map(|n| format!("line {n} {}", "x".repeat(rng.below(50))))
                .collect();
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            let selection = normalize(
                (rng.next() % 120) as u32,
                (rng.next() % 120) as u32,
                total as u32,
            )
            .unwrap();
            let note = "n".repeat(rng.below(500));
            let text = format("src/a.rs", selection, &refs, &note);
            assert!(text.chars().count() <= MAX_CHARS);
            assert!(text.starts_with("`src/a.rs:"));
        }
    }
}
