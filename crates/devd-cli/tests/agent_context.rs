//! The agent's context is a product surface, and it is bounded by tests rather
//! than by good intentions.
//!
//! The root `AGENTS.md` is injected into every coding session. Product
//! documentation must not be: a 63 KB `docs/AGENTS.md` was being read as
//! instructions on case-insensitive filesystems. These checks keep the root
//! short and keep a documentation page from becoming a second instruction set.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every capability this build has, asked of the binary once. A reference in
/// prose is only true if the registry still answers to it.
fn capabilities() -> &'static BTreeMap<String, serde_json::Value> {
    static ALL: OnceLock<BTreeMap<String, serde_json::Value>> = OnceLock::new();
    ALL.get_or_init(|| {
        let home = std::env::temp_dir().join(format!("devd-agent-context-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&home);
        let out = Command::new(env!("CARGO_BIN_EXE_devd"))
            .args(["--json", "capabilities"])
            .env("DEVD_HOME", &home)
            .output()
            .expect("devd runs");
        let _ = std::fs::remove_dir_all(&home);
        assert!(
            out.status.success(),
            "devd capabilities failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let list: Vec<serde_json::Value> =
            serde_json::from_slice(&out.stdout).expect("a JSON list of capabilities");
        list.into_iter()
            .map(|c| (c["id"].as_str().unwrap().to_string(), c))
            .collect()
    })
}

/// The capability ids and every dotted prefix a group can be named by.
fn names() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for id in capabilities().keys() {
        let parts: Vec<&str> = id.split('.').collect();
        for end in 1..=parts.len() {
            out.insert(parts[..end].join("."));
        }
    }
    out
}

/// A backticked dotted name, when it looks like a capability rather than a file
/// or a configuration key.
fn dotted(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('`') else {
            break;
        };
        let word = after[..close].trim();
        let file = [".md", ".json", ".yml", ".yaml", ".toml", ".rs", ".sh", ".bat", ".ps1", ".ini", ".conf", ".db", ".lock", ".txt", ".html", ".css", ".js", ".ts", ".tsx", ".jsx", ".svg", ".png"]
            .iter()
            .any(|ext| word.ends_with(ext));
        if !file
            && !word.starts_with('.')
            && word.contains('.')
            && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_')
        {
            out.push(word.to_string());
        }
        rest = &after[close + 1..];
    }
    out
}

#[test]
fn the_root_instructions_stay_small() {
    let path = repo().join("AGENTS.md");
    let text = std::fs::read_to_string(&path).expect("the root AGENTS.md is readable");
    let bytes = text.len();
    assert!(
        bytes <= 4_096,
        "AGENTS.md is {bytes} bytes; it is a context budget, not a manual. Move detail into docs or a test."
    );
    assert!(
        text.contains("Never hard-code a provider"),
        "the model-agnostic rule has to survive pruning"
    );
    assert!(
        text.contains("A claim of success needs a command you ran"),
        "the evidence rule has to survive pruning"
    );
}

#[test]
fn product_docs_are_not_named_like_agent_instructions() {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("AGENTS.md"))
            {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    walk(&repo().join("docs"), &mut found);
    assert!(
        found.is_empty(),
        "a product page is being auto-loaded as instructions: {found:?}. Rename it."
    );
    assert!(
        repo().join("docs/agent-runtime.md").is_file(),
        "the agent documentation lives at docs/agent-runtime.md"
    );
    assert!(
        !repo().join("docs/agents.md").exists(),
        "docs/agents.md is the old, auto-injected name"
    );
}

#[test]
fn the_assistant_prompt_points_at_the_renamed_page() {
    let prompt = std::fs::read_to_string(repo().join("crates/devd-agent/prompts/assistant.md"))
        .expect("the assistant prompt is readable");
    assert!(
        prompt.contains("docs/agent-runtime.md"),
        "the prompt must name the page after the rename"
    );
    assert!(
        !prompt.contains("docs/agents.md"),
        "the prompt still names the auto-injected path"
    );
}

#[test]
fn every_skill_file_is_embedded_or_is_the_authoring_guide() {
    let dir = repo().join("crates/devd-agent/skills");
    let data = std::fs::read_to_string(repo().join("crates/devd-agent/src/skills_data.rs"))
        .expect("skills_data.rs is readable");
    let embedded: BTreeSet<String> = data
        .match_indices("include_str!(\"../skills/")
        .filter_map(|(at, needle)| {
            let start = at + needle.len();
            let end = data[start..].find(".md\")")? + start;
            Some(data[start..end].to_string())
        })
        .collect();
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("the skills folder is readable") {
        let path = entry.expect("a readable entry").path();
        let Some(name) = path.file_stem().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.extension().map_or(true, |ext| ext != "md") || name == "AUTHORING" {
            continue;
        }
        if !embedded.contains(name) {
            problems.push(format!("skills/{name}.md is not in skills_data.rs, so no agent can load it"));
        }
    }
    for name in &embedded {
        if !dir.join(format!("{name}.md")).is_file() {
            problems.push(format!("skills_data.rs embeds skills/{name}.md, which does not exist"));
        }
    }
    assert!(problems.is_empty(), "a skill is dead text:\n  {}", problems.join("\n  "));
}

#[test]
fn every_documented_page_exists_and_the_readme_lists_it() {
    let mut named = BTreeSet::new();
    for file in ["AGENTS.md", "crates/devd-agent/prompts/assistant.md"] {
        let text = std::fs::read_to_string(repo().join(file)).expect("the file is readable");
        for (at, _) in text.match_indices("docs/") {
            let rest = &text[at..];
            let end = rest.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '/' || c == '-' || c == '.')).unwrap_or(rest.len());
            let path = &rest[..end];
            if path.ends_with(".md") {
                assert!(repo().join(path).is_file(), "{file} names `{path}`, which does not exist");
                named.insert(path.to_string());
            }
        }
    }
    let readme = std::fs::read_to_string(repo().join("README.md")).expect("README.md is readable");
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(repo().join("docs")).expect("docs is readable") {
        let path = entry.expect("a readable entry").path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.extension().map_or(true, |ext| ext != "md") {
            continue;
        }
        let link = format!("docs/{name}");
        if !readme.contains(&link) {
            problems.push(format!("{link} is not in the README's documentation table"));
        }
    }
    assert!(problems.is_empty(), "the documentation index has drifted:\n  {}", problems.join("\n  "));
    assert!(!named.is_empty(), "the instructions point at no documentation");
}

#[test]
fn every_code_name_and_test_the_invariants_page_cites_is_in_the_source() {
    let page = std::fs::read_to_string(repo().join("docs/invariants.md")).expect("invariants.md is readable");
    let mut haystack = String::new();
    fn walk(dir: &Path, out: &mut String) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push_str(&text);
                }
            }
        }
    }
    walk(&repo().join("crates"), &mut haystack);
    let mut problems = Vec::new();
    let mut rest = page.as_str();
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('`') else { break };
        let word = after[..close].trim();
        let is_code = word.len() >= 10
            && word.contains('_')
            && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if is_code && !haystack.contains(word) {
            problems.push(format!("invariants.md cites `{word}`, which no Rust source contains"));
        }
        rest = &after[close + 1..];
    }
    assert!(problems.is_empty(), "the invariants page cites code that moved:\n  {}", problems.join("\n  "));
}

#[test]
fn every_capability_an_agent_is_told_about_exists() {
    let known = names();
    // Configuration keys that are not capabilities and are named the same way.
    let config: BTreeSet<&str> = ["android.package"].into_iter().collect();
    let mut files = vec![repo().join("crates/devd-agent/prompts/assistant.md")];
    for folder in ["skills", "roles"] {
        for entry in std::fs::read_dir(repo().join("crates/devd-agent").join(folder)).expect("the folder is readable") {
            let path = entry.expect("a readable entry").path();
            if path.extension().is_some_and(|ext| ext == "md") {
                files.push(path);
            }
        }
    }
    let mut problems = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("the file is readable");
        for name in dotted(&text) {
            if !known.contains(&name) && !config.contains(name.as_str()) {
                problems.push(format!("{} tells an agent to call `{name}`, which is not a capability", file.display()));
            }
        }
    }
    assert!(problems.is_empty(), "an instruction names a capability that does not exist:\n  {}", problems.join("\n  "));
}

#[test]
fn the_shared_capability_list_in_roles_names_real_capabilities() {
    let known = names();
    let text = std::fs::read_to_string(repo().join("crates/devd-agent/src/roles.rs")).expect("roles.rs is readable");
    let Some(start) = text.find("pub const COMMON: &[&str] =") else {
        panic!("roles.rs no longer defines COMMON");
    };
    let body = &text[start..];
    let Some(end) = body.find(';') else { panic!("COMMON has no end") };
    let mut problems = Vec::new();
    for name in body[..end].split('"').skip(1).step_by(2) {
        if !name.is_empty() && !known.contains(name) {
            problems.push(format!("roles.rs offers `{name}`, which is not a capability"));
        }
    }
    assert!(problems.is_empty(), "a role is offered a capability that does not exist:\n  {}", problems.join("\n  "));
}

#[test]
fn the_reference_product_is_never_named() {
    // The name is assembled here so this test does not put it in the tree.
    let word = String::from_utf8(vec![b'c', b'o', b'd', b'e']).expect("ASCII");
    let needles = [
        format!("t3{word}"),
        format!("t3 {word}"),
        format!("t3-{word}"),
        format!("t3_{word}"),
    ];
    let mut problems = Vec::new();
    fn walk(dir: &Path, needles: &[String], problems: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                if matches!(name, ".git" | "target" | "node_modules" | "dist" | "build" | ".tools") {
                    continue;
                }
                walk(&path, needles, problems);
            } else if matches!(path.extension().and_then(|e| e.to_str()), Some("md" | "rs" | "toml" | "json" | "yml" | "yaml" | "txt" | "html" | "css" | "js" | "ts" | "tsx" | "jsx" | "sh" | "ps1" | "bat")) {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    let lower = text.to_lowercase();
                    for needle in needles {
                        if lower.contains(needle) {
                            problems.push(path.display().to_string());
                        }
                    }
                }
            }
        }
    }
    walk(&repo(), &needles, &mut problems);
    problems.sort();
    problems.dedup();
    assert!(problems.is_empty(), "the reference product is named in:\n  {}", problems.join("\n  "));
}

#[test]
fn the_changelog_and_the_workspace_agree_on_the_version() {
    let cargo = std::fs::read_to_string(repo().join("Cargo.toml")).expect("Cargo.toml is readable");
    let version = cargo
        .lines()
        .find_map(|line| line.strip_prefix("version = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("the workspace version is in Cargo.toml");
    let changelog = std::fs::read_to_string(repo().join("CHANGELOG.md")).expect("CHANGELOG.md is readable");
    let mut seen = Vec::new();
    let mut previous: Option<Vec<u64>> = None;
    for line in changelog.lines() {
        let Some(rest) = line.strip_prefix("## [") else { continue };
        let Some(version) = rest.split(']').next() else { continue };
        // An empty `Unreleased` section is allowed above the newest release.
        if version == "Unreleased" {
            continue;
        }
        let parts: Vec<u64> = version.split('.').filter_map(|p| p.parse().ok()).collect();
        assert_eq!(parts.len(), 3, "`{version}` is not a semantic version");
        if let Some(before) = &previous {
            assert!(&parts < before, "CHANGELOG.md goes from {before:?} up to {version}; releases are newest first");
        }
        previous = Some(parts);
        seen.push(version.to_string());
    }
    assert_eq!(
        seen.first().map(String::as_str),
        Some(version),
        "CHANGELOG.md's newest release is not the workspace version {version}"
    );
    assert!(seen.len() > 10, "the changelog looks truncated: {} releases", seen.len());
}

#[test]
fn the_always_on_text_stays_within_its_budget() {
    // The prompt and the skill index are read on every turn. The bodies are
    // read only when a skill is called, so they have a separate, larger budget.
    let prompt = std::fs::read_to_string(repo().join("crates/devd-agent/prompts/assistant.md"))
        .expect("the assistant prompt is readable");
    assert!(
        prompt.len() <= 32_000,
        "assistant.md is {} bytes; it is read on every turn. Move detail into a skill or a doc.",
        prompt.len()
    );
    let mut descriptions = 0;
    for entry in std::fs::read_dir(repo().join("crates/devd-agent/skills")).expect("the skills folder is readable") {
        let path = entry.expect("a readable entry").path();
        if path.extension().map_or(true, |ext| ext != "md") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a skill is readable");
        if let Some(line) = text.lines().find(|line| line.starts_with("description:")) {
            descriptions += line.trim_start_matches("description:").trim().len() + 1;
        }
    }
    assert!(
        descriptions <= 8_000,
        "the skill index is {descriptions} bytes; it is in every prompt. Cut or merge descriptions."
    );
}
