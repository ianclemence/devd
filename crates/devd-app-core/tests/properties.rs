//! Property tests for the parsing that sits under the window's marks, paths and routes.
//!
//! These are the inputs to pixels: `ui/markdown.rs` turns the ranges from `links::find`
//! into byte ranges in the drawn string, and `TextLayout::position_for_index` panics
//! (and abort) if a range is outside the string or splits a character. A reply is
//! arbitrary text from a model and a filename is arbitrary text from a project, so the
//! properties are checked over generated input rather than only over the examples a
//! person thought of.
//!
//! The generator is a small deterministic xorshift rather than a dependency: the same
//! seed fails the same way on every machine, and the suite needs no extra crate.

use devd_app_core::diff;
use devd_app_core::links::{find, path_ref};
use devd_app_core::markdown::{Block, Inline, parse};
use devd_app_core::nav::Route;
use devd_app_core::toolname::{self, Phase};

/// A fast deterministic generator. Not for cryptographic use; only for test input.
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

    fn pick<'a, T>(&mut self, values: &'a [T]) -> &'a T {
        &values[self.below(values.len())]
    }
}

/// Words that have been a bug or an edge in a link or a path: separators, drive
/// letters, punctuation, percent escapes and characters outside ASCII.
const WORDS: &[&str] = &[
    "src/main.rs",
    "C:\\work\\app\\README.md",
    "D:\\devd\\www\\kindlebox",
    "./run/x.toml",
    "/etc/hosts",
    "/recall",
    "and/or",
    "v1.2",
    "e.g.",
    "main.rs:42",
    "main.rs#L7-L9",
    "https://example.com/a_(b)",
    "http://127.0.0.1:8787/x?y=1",
    "devd://inbox",
    "devd://runs/abc123",
    "devd://projects/D%3A%5Cmy%20work",
    "devd://nowhere",
    "café",
    "src/é.rs",
    "日本語",
    "—",
    "→",
    "`",
    "*",
    "_",
    "[x](https://x.test)",
    "**bold**",
    "| a | b |",
    "```",
    "\t",
    "  ",
    "\n",
];

const NAMES: &[&str] = &[
    "read_file",
    "write_file",
    "list_files",
    "read_multiple_files",
    "git_status",
    "git_commit",
    "project_exec",
    "web_search",
    "mcp__server__tool",
    "devd_invoke",
    "unknown_tool",
    "running",
    "writing",
    "typing",
    "stopping",
];

fn random_text(rng: &mut Rng, pieces: usize) -> String {
    let mut out = String::new();
    for _ in 0..pieces {
        if rng.below(4) == 0 {
            out.push(char::from_u32(rng.next() as u32 % 0x10FFFF).unwrap_or('?'));
        } else {
            out.push_str(rng.pick(WORDS));
            if rng.below(2) == 0 {
                out.push(' ');
            }
        }
    }
    out
}

fn random_value(rng: &mut Rng, depth: usize) -> serde_json::Value {
    if depth == 0 {
        match rng.below(5) {
            0 => serde_json::Value::Null,
            1 => serde_json::Value::Bool(rng.below(2) == 0),
            2 => serde_json::Value::from(rng.next() as i64 % 10_000),
            3 => serde_json::Value::from(random_text(rng, 3)),
            _ => serde_json::Value::from(*rng.pick(NAMES)),
        }
    } else {
        match rng.below(3) {
            0 => serde_json::Value::Array(
                (0..rng.below(4))
                    .map(|_| random_value(rng, depth - 1))
                    .collect(),
            ),
            _ => {
                let mut map = serde_json::Map::new();
                for key in ["path", "id", "args", "command", "name", "repo", "project"] {
                    if rng.below(2) == 0 {
                        map.insert(key.to_string(), random_value(rng, depth - 1));
                    }
                }
                serde_json::Value::Object(map)
            }
        }
    }
}

#[test]
fn every_link_range_is_a_character_boundary_inside_the_text() {
    let mut rng = Rng::new(0x0d0d_2026);
    for _ in 0..20_000 {
        let pieces = 1 + rng.below(8);
        let text = random_text(&mut rng, pieces);
        let mut last_end = 0;
        for found in find(&text) {
            assert!(found.range.start < found.range.end, "{found:?} in {text:?}");
            assert!(found.range.end <= text.len(), "{found:?} in {text:?}");
            assert!(
                text.is_char_boundary(found.range.start),
                "start splits a character: {found:?} in {text:?}"
            );
            assert!(
                text.is_char_boundary(found.range.end),
                "end splits a character: {found:?} in {text:?}"
            );
            assert!(
                found.range.start >= last_end,
                "ranges overlap or are out of order: {found:?} in {text:?}"
            );
            last_end = found.range.end;
            // The exact slice the UI takes. A range that is not a boundary panics here.
            let _ = &text[found.range.clone()];
        }
    }
}

#[test]
fn the_conversation_that_closed_the_window_is_a_path_and_a_mark() {
    // The first message of the conversation that crashed 0.45.4: its attached
    // folder becomes a file mark, and the reply's inline code becomes more marks.
    let message = "what is this project about?\n\nAttached files:\n- D:\\devd\\www\\kindlebox";
    let found = find(message);
    let paths: Vec<&str> = found
        .iter()
        .map(|f| &message[f.range.clone()])
        .collect();
    assert_eq!(paths, ["D:\\devd\\www\\kindlebox"]);

    let reply = "**How it works**:\n- **Frontend**: Alpine.js + Vite in a single `welcome` view.\n- See `docs/PRODUCT.md` and `main`.";
    let doc = parse(reply);
    let mut code = 0;
    for block in &doc {
        if let Block::List { items, .. } = block {
            for item in items {
                for block in &item.blocks {
                    if let Block::Paragraph(inlines) = block {
                        code += inlines
                            .iter()
                            .filter(|inline| matches!(inline, Inline::Code(_)))
                            .count();
                    }
                }
            }
        }
    }
    assert_eq!(code, 3, "three inline-code marks in the reply");
}

#[test]
fn markdown_parsing_is_total_and_keeps_its_shape() {
    let mut rng = Rng::new(0x0bad_5eed);
    for _ in 0..6_000 {
        let pieces = 1 + rng.below(12);
        let doc = random_text(&mut rng, pieces);
        let blocks = parse(&doc);
        check_blocks(&blocks);
    }
}

fn check_blocks(blocks: &[Block]) {
    for block in blocks {
        match block {
            Block::Heading { level, text } => {
                assert!((1..=6).contains(level), "heading level {level}");
                check_inlines(text);
            }
            Block::Paragraph(inlines) => check_inlines(inlines),
            Block::Quote(inner) => check_blocks(inner),
            Block::List { items, .. } => {
                for item in items {
                    check_blocks(&item.blocks);
                }
            }
            Block::Table { head, align, rows } => {
                assert_eq!(head.len(), align.len(), "head and alignment disagree");
                for row in rows {
                    assert_eq!(row.len(), align.len(), "a row and alignment disagree");
                    for cell in row {
                        check_inlines(cell);
                    }
                }
            }
            // A fence's body is text, not HTML: it has to be lossless enough to
            // copy. `text` is a String, so that is a type fact, not a runtime one.
            Block::Code { .. } | Block::Rule | Block::Widget { .. } | Block::Ui { .. } => {}
        }
    }
}

fn check_inlines(inlines: &[Inline]) {
    for inline in inlines {
        match inline {
            Inline::Text(_) | Inline::Code(_) => {}
            Inline::Strong(inner) | Inline::Emphasis(inner) | Inline::Strike(inner) => {
                check_inlines(inner)
            }
            Inline::Link { text, .. } => check_inlines(text),
            Inline::Break => {}
        }
    }
}

#[test]
fn diffs_are_total_over_generated_text() {
    let mut rng = Rng::new(0x0d1f_2026);
    for _ in 0..2_000 {
        let old_pieces = 1 + rng.below(10);
        let old = random_text(&mut rng, old_pieces);
        let new_pieces = 1 + rng.below(10);
        let new = random_text(&mut rng, new_pieces);
        let between = diff::between("src/a.rs", &old, &new, 3);
        assert_eq!(between.old_path, "src/a.rs");
        assert_eq!(between.new_path, "src/a.rs");
        for hunk in &between.hunks {
            assert!(!hunk.lines.is_empty(), "a hunk with no lines");
        }
        // The parser reads arbitrary text: it must never take the process down,
        // even when the text is not a diff at all.
        let _ = diff::parse(&old);
        let _ = diff::parse(&new);
    }
}

#[test]
fn tool_descriptions_are_total_over_generated_arguments() {
    let mut rng = Rng::new(0x7001_2026);
    for _ in 0..4_000 {
        let name = rng.pick(NAMES).to_string();
        let input = random_value(&mut rng, 2);
        for phase in [Phase::Running, Phase::Done, Phase::Failed] {
            let said = toolname::describe(&name, &input, phase);
            let _ = (said.action, said.object);
        }
        let flag = rng.below(2) == 0;
        let steps = [(name.as_str(), &input, flag)];
        let _ = toolname::summary(&steps);
    }
}

#[test]
fn written_addresses_round_trip_through_the_router() {
    let routes = [
        Route::Home,
        Route::Inbox,
        Route::Assistant(None),
        Route::Assistant(Some("6151b37f-f5f2-415a-bce3-009fe43ef9cc".into())),
        Route::Runs(None),
        Route::Runs(Some("9f3a21c4d5e6".into())),
        Route::Projects(None),
        Route::Projects(Some("D:\\devd\\www\\kindlebox".into())),
        Route::Assistant(Some("café".into())),
    ];
    for route in routes {
        let path = route.path();
        let back = Route::parse(&path).unwrap_or_else(|| panic!("{path} did not parse"));
        assert_eq!(back.path(), path, "a route's address changed on the way back");
    }
    let mut rng = Rng::new(0x0add_2026);
    for _ in 0..4_000 {
        let pieces = 1 + rng.below(4);
        let text = random_text(&mut rng, pieces);
        let _ = Route::parse(&text);
    }
}

#[test]
fn path_refs_never_split_a_character() {
    let mut rng = Rng::new(0x9876_4321);
    for _ in 0..10_000 {
        let pieces = 1 + rng.below(4);
        let token = random_text(&mut rng, pieces);
        if let Some(found) = path_ref(&token) {
            assert!(!found.path.is_empty());
            assert!(
                token.contains(&found.path),
                "{:?} is not a slice of {token:?}",
                found.path
            );
        }
    }
}
