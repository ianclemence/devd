//! Every relative link in the documentation points at a file, and every anchor
//! at a heading.
//!
//! A cross-reference is the one part of a document the compiler cannot see: the
//! file can be renamed between two pages and both still read as if they agreed.
//! These tests walk the pages the way a reader does, from `README.md` and
//! `docs/`, and fail with the page and the target that no longer exists.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn pages() -> Vec<PathBuf> {
    let mut out = vec![repo().join("README.md")];
    collect(&repo().join("docs"), &mut out);
    out
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

/// The page without fenced code, so an example link is not mistaken for a real
/// one. Line structure is kept because headings are read from it.
fn prose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            out.push('\n');
            continue;
        }
        if !fenced {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// The link targets in a page, in order.
fn links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(close) = text[at..].find("](") {
        let start = at + close + 2;
        let Some(end) = text[start..].find(')') else {
            break;
        };
        let target = text[start..start + end].trim();
        if !target.is_empty() {
            out.push(target.split_whitespace().next().unwrap_or(target).to_string());
        }
        at = start + end + 1;
    }
    out
}

fn is_external(target: &str) -> bool {
    target.starts_with('#')
        || target.contains("://")
        || target.starts_with("mailto:")
        || target.starts_with("tel:")
}

/// GitHub's heading anchor: lowercase, words separated by hyphens, punctuation
/// dropped. Unicode letters stay, as they do on GitHub.
fn slug(heading: &str) -> String {
    let mut out = String::new();
    let mut hyphen = false;
    for c in heading.trim().to_lowercase().chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
            hyphen = false;
        } else if c == '-' {
            if !out.is_empty() && !hyphen {
                out.push('-');
                hyphen = true;
            }
        } else if c.is_whitespace() && !out.is_empty() && !hyphen {
            out.push('-');
            hyphen = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

/// A heading's rendered text: a link keeps its words and loses its address.
fn plain(heading: &str) -> String {
    let mut out = String::new();
    let mut rest = heading;
    while let Some(open) = rest.find("](") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        match after.find(')') {
            Some(close) => rest = &after[close + 1..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn headings(text: &str) -> Vec<String> {
    prose(text)
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let hashes = line.chars().take_while(|c| *c == '#').count();
            (1..=6)
                .contains(&hashes)
                .then(|| line[hashes..].trim().to_string())
                .filter(|heading| !heading.is_empty())
        })
        .map(|heading| slug(&plain(&heading)))
        .collect()
}

fn resolve(page: &Path, target: &str) -> PathBuf {
    let file = target.split('#').next().unwrap_or("");
    page.parent().unwrap_or(Path::new(".")).join(file)
}

#[test]
fn every_relative_link_points_at_a_file() {
    let mut problems = Vec::new();
    for page in pages() {
        let Ok(text) = std::fs::read_to_string(&page) else {
            continue;
        };
        for target in links(&prose(&text)) {
            if is_external(&target) {
                continue;
            }
            let path = resolve(&page, &target);
            if !path.exists() {
                problems.push(format!(
                    "{} links to `{target}`, which does not exist",
                    page.display()
                ));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "a link leads nowhere:\n{}",
        problems.join("\n")
    );
}

#[test]
fn every_anchor_points_at_a_heading() {
    let mut problems = Vec::new();
    for page in pages() {
        let Ok(text) = std::fs::read_to_string(&page) else {
            continue;
        };
        for target in links(&prose(&text)) {
            let Some((file, anchor)) = target.split_once('#') else {
                continue;
            };
            if anchor.is_empty() || target.contains("://") || target.starts_with("mailto:") {
                continue;
            }
            let path = if file.is_empty() {
                page.clone()
            } else {
                resolve(&page, &target)
            };
            let Ok(target_text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if !headings(&target_text).iter().any(|heading| heading == anchor) {
                problems.push(format!(
                    "{} links to `{target}`, but no heading in {} has that anchor",
                    page.display(),
                    path.display()
                ));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "an anchor leads nowhere:\n{}",
        problems.join("\n")
    );
}
