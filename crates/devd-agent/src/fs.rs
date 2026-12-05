//! File tools for agents: list, read, search, write, edit, move, delete.
//!
//! These are what makes the built-in agent (and any MCP agent) able to change a
//! project, so the guard rails matter more than the features:
//!
//! * Every path must be absolute and pass the same directory authorisation as
//!   project creation (agents stay inside the projects root and imported
//!   projects; nobody touches system directories).
//! * devd's own home (database, keys) and `.git` internals are off limits; Git has
//!   its own capabilities with their own safety checks.
//! * Files that conventionally hold secrets are neither read nor written, so a
//!   secret cannot enter a model's context or be overwritten by one.
//! * Edits are exact-match and must be unambiguous, so a stale view of a file
//!   cannot silently corrupt it.

use std::path::{Component, Path, PathBuf};

use regex::Regex;
use serde_json::{json, Value};
use walkdir::WalkDir;

use devd_core::capability::Ctx;
use devd_core::{DevdError, Result};
use devd_stacks::authz;

const MAX_READ_BYTES: u64 = 2_000_000;
/// The largest file an editor opens whole.
const MAX_EDIT_BYTES: u64 = 1_000_000;
const MAX_WRITE_BYTES: usize = 2_000_000;
pub(crate) const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "vendor",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".nuxt",
    "dist",
    "build",
    ".gradle",
    ".idea",
];

/// Whether a file name conventionally holds secrets.
pub fn is_secret_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if name == ".env"
        || (name.starts_with(".env.")
            && !matches!(
                name.as_str(),
                ".env.example" | ".env.sample" | ".env.dist" | ".env.template"
            ))
    {
        return true;
    }
    let exact = [
        ".npmrc",
        ".pypirc",
        ".netrc",
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        "credentials",
        "credentials.json",
        "secrets.json",
        "secrets.yml",
        "secrets.yaml",
        "master.key",
    ];
    if exact.contains(&name.as_str()) {
        return true;
    }
    [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore"]
        .iter()
        .any(|e| name.ends_with(e))
}

/// Authorise a path for a tool and return it normalised.
pub fn authorize(ctx: &Ctx, path: &str, write: bool) -> Result<PathBuf> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(DevdError::invalid(format!("`{path}` is not an absolute path; tools take absolute paths (use project.detect to find the project directory)")));
    }
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(DevdError::invalid("paths must not contain `..`"));
    }
    let norm = authz::authorize_dir(ctx, p)?;
    let home = authz::normalise(ctx.paths.root());
    // A portable install can put the projects root (and therefore every site)
    // inside the devd home. That folder is the person's work, not devd's data,
    // so it is carved out of the home fence. Uploads are the one other folder
    // inside the home that an agent must be able to read: an attached file is
    // useless if the tool cannot open it.
    //
    // The fence is devd's own data - the state database, the secrets, the logs -
    // and it lives directly in the home. A folder nested below a workspace root
    // is inside the person's projects even when the root has not been imported
    // yet, so the test is "is this one of devd's own folders", not "does this
    // path start with the home". A prefix test refused every file under
    // `D:\devd\www\...` because the home happened to be `D:\devd`.
    let roots = authz::roots(ctx);
    let in_projects = roots.iter().any(|r| norm.starts_with(r))
        || ctx
            .store
            .list_stack_projects()
            .map(|ps| {
                ps.iter()
                    .any(|p| norm.starts_with(authz::normalise(Path::new(&p.path))))
            })
            .unwrap_or(false);
    let uploads = authz::normalise(&ctx.paths.root().join("uploads"));
    if devd_data_path(ctx, &home, &norm) && !in_projects && !norm.starts_with(&uploads) {
        return Err(DevdError::denied(
            "devd's own data directory (database, keys, logs) is not accessible to file tools",
        ));
    }
    if norm.components().any(|c| c.as_os_str() == ".git") {
        return Err(DevdError::denied(
            "`.git` is managed through the git capabilities, not file tools",
        ));
    }
    if is_secret_file(&norm) {
        return Err(DevdError::denied(format!(
            "{} is a secrets file. {} Refer to its variables by name; a person edits secrets themselves.",
            norm.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            if write { "File tools never write secrets files." } else { "File tools never read secrets files." }
        )));
    }
    Ok(norm)
}

/// Whether `path` is one of devd's own folders inside its home.
///
/// `state.db`, `secrets/`, `logs/`, `services/`, `runtimes/` and the rest of
/// the home belong to devd and stay closed to file tools. Everything else
/// below the home is the person's: a portable install keeps its projects in
/// `<home>/www`, and any other folder a person made there is theirs too.
fn devd_data_path(ctx: &Ctx, home: &Path, path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(home) else {
        return false;
    };
    let mut parts = rest.components();
    let Some(first) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        // Two or more levels below the home: a project, not devd's own file.
        return false;
    }
    let name = first.as_os_str().to_string_lossy().to_ascii_lowercase();
    let known = [
        "state.db",
        "state.db-wal",
        "state.db-shm",
        "state.db-journal",
        "settings.toml",
        "agent-host.pid",
        "ops-host.pid",
        "desktop.log",
        "secrets",
        "logs",
        "backups",
        "snapshots",
        "certs",
        "mcp",
        "config",
        "templates",
        "workflows",
        "cache",
        "tmp",
        "uploads",
        "runtimes",
        "services",
        "tools",
        "etc",
        "bin",
        "roles",
        "skills",
    ];
    known.contains(&name.as_str())
        || (ctx.paths.root().join(name.as_str()).is_file()
            && !is_secret_file(path)
            && name.ends_with(".db"))
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|b| *b == 0)
}

/// List a directory (optionally a few levels deep).
pub fn list(ctx: &Ctx, path: &str, depth: usize, limit: usize) -> Result<Value> {
    let root = authorize(ctx, path, false)?;
    if !root.is_dir() {
        return Err(DevdError::not_found(format!(
            "{} is not a directory",
            root.display()
        )));
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    for e in WalkDir::new(&root)
        .min_depth(1)
        .max_depth(depth.clamp(1, 4))
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            !(e.file_type().is_dir()
                && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
        })
        .filter_map(|e| e.ok())
    {
        if entries.len() >= limit {
            truncated = true;
            break;
        }
        let rel = e
            .path()
            .strip_prefix(&root)
            .unwrap_or(e.path())
            .to_string_lossy()
            .replace('\\', "/");
        let secret = is_secret_file(e.path());
        entries.push(json!({
            "path": rel,
            "type": if e.file_type().is_dir() { "dir" } else { "file" },
            "bytes": if e.file_type().is_file() { e.metadata().ok().map(|m| m.len()) } else { None },
            "secret": secret,
        }));
    }
    Ok(
        json!({ "root": root.display().to_string(), "entries": entries, "truncated": truncated, "skipped_directories": SKIP_DIRS }),
    )
}

/// One directory's entries, shaped for a tree.
///
/// `fs.list` walks several levels and reports paths relative to the walk. A tree
/// asks one folder at a time and wants the names, the kinds and the sizes, so it
/// gets its own function rather than a second reading of `list`'s output.
///
/// The fence is `list`'s fence: `authorize` decides whether the folder may be
/// opened at all, and each entry is marked `secret` rather than hidden, so a
/// person sees that `.env` is there and refused instead of wondering why a
/// project has no `.env`.
pub fn tree(ctx: &Ctx, path: &str, limit: usize) -> Result<Value> {
    let root = authorize(ctx, path, false)?;
    if !root.is_dir() {
        return Err(DevdError::invalid(format!("{} is not a directory", root.display())));
    }
    let limit = limit.clamp(1, 2000);
    let mut entries: Vec<Value> = Vec::new();
    let mut truncated = false;
    let read = std::fs::read_dir(&root).map_err(|e| DevdError::internal(format!("could not read {}: {e}", root.display())))?;
    for e in read.flatten() {
        if entries.len() >= limit {
            truncated = true;
            break;
        }
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let meta = e.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        // A directory the walk tools skip is reported as skipped rather than
        // silently absent: `node_modules` is in the project, and a tree that
        // pretends it is not there is lying about the folder.
        let skipped = is_dir && SKIP_DIRS.contains(&name.as_str());
        let secret = !is_dir && is_secret_file(&p);
        let modified = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        entries.push(json!({
            "name": name,
            "kind": if is_dir { "dir" } else { "file" },
            "bytes": if is_dir { Value::Null } else { meta.as_ref().map(|m| m.len()).into() },
            "modified": modified,
            "secret": secret,
            "skipped": skipped,
        }));
    }
    // Directories first, then files, each by name without regard to case: the
    // order a person expects in a file browser, and stable between calls.
    entries.sort_by(|a, b| {
        let ad = a["kind"] == "dir";
        let bd = b["kind"] == "dir";
        bd.cmp(&ad).then_with(|| {
            let an = a["name"].as_str().unwrap_or("").to_lowercase();
            let bn = b["name"].as_str().unwrap_or("").to_lowercase();
            an.cmp(&bn)
        })
    });
    Ok(json!({
        "path": root.display().to_string(),
        "entries": entries,
        "truncated": truncated,
        "skipped_directories": SKIP_DIRS,
    }))
}

/// Read a text file with line numbers.
pub fn read(ctx: &Ctx, path: &str, offset: usize, limit: usize) -> Result<Value> {
    let p = authorize(ctx, path, false)?;
    let meta = std::fs::metadata(&p)
        .map_err(|_| DevdError::not_found(format!("{} does not exist", p.display())))?;
    if !meta.is_file() {
        return Err(DevdError::invalid(format!(
            "{} is not a file; use fs.list",
            p.display()
        )));
    }
    if meta.len() > MAX_READ_BYTES {
        return Err(DevdError::invalid(format!("{} is {} bytes; read a part of it with offset and limit after searching with fs.search", p.display(), meta.len())));
    }
    let bytes = std::fs::read(&p)?;
    if looks_binary(&bytes) {
        return Err(DevdError::invalid(format!(
            "{} looks like a binary file",
            p.display()
        )));
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let start = offset.saturating_sub(1).min(lines.len());
    let end = (start + limit.clamp(1, 2000)).min(lines.len());
    let body: Vec<String> = lines[start..end]
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{:>6}\t{}", start + i + 1, l))
        .collect();
    Ok(json!({
        "path": p.display().to_string(),
        "total_lines": lines.len(),
        "from_line": start + 1,
        "to_line": end,
        "truncated": end < lines.len(),
        "content": body.join("\n"),
    }))
}

/// A file's text exactly as it is on disk, for an editor: no line numbers, no cut, and the facts a faithful save
/// needs, the style of its line endings and whether it ends with one.
///
/// Anything an editor could not give back unchanged is refused rather than approximated: a file that is not valid
/// UTF-8 (reading it as text would replace bytes), a binary file, and one over the size a person edits by hand.
/// A secrets file is refused as it is by [`read`].
pub fn read_exact(ctx: &Ctx, path: &str) -> Result<Value> {
    let p = authorize(ctx, path, false)?;
    let meta = std::fs::metadata(&p).map_err(|_| DevdError::not_found(format!("{} does not exist", p.display())))?;
    if !meta.is_file() {
        return Err(DevdError::invalid(format!("{} is not a file; use fs.list", p.display())));
    }
    if meta.len() > MAX_EDIT_BYTES {
        return Err(DevdError::invalid(format!("{} is {} bytes, more than the {} an editor opens. Read a part of it with offset and limit.", p.display(), meta.len(), MAX_EDIT_BYTES)));
    }
    let bytes = std::fs::read(&p)?;
    if looks_binary(&bytes) {
        return Err(DevdError::invalid(format!("{} looks like a binary file", p.display())));
    }
    let text = String::from_utf8(bytes).map_err(|_| DevdError::invalid(format!("{} is not valid UTF-8 text, so it cannot be edited here without changing it", p.display())))?;
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    let eol = match (crlf, lf) {
        (0, 0) => "none",
        (_, 0) => "crlf",
        (0, _) => "lf",
        _ => "mixed",
    };
    Ok(json!({
        "path": p.display().to_string(),
        "text": text,
        "bytes": text.len(),
        "lines": text.lines().count(),
        "eol": eol,
        "final_newline": text.ends_with('\n'),
    }))
}

/// Search file contents with a regular expression.
pub fn search(
    ctx: &Ctx,
    path: &str,
    pattern: &str,
    glob: Option<&str>,
    limit: usize,
    context: usize,
) -> Result<Value> {
    let root = authorize(ctx, path, false)?;
    let re = Regex::new(pattern)
        .map_err(|e| DevdError::invalid(format!("invalid regular expression: {e}")))?;
    let glob_re = glob.map(|g| {
        let esc = regex::escape(g)
            .replace("\\*\\*", ".*")
            .replace("\\*", "[^/]*")
            .replace("\\?", ".");
        Regex::new(&format!("(^|/){esc}$"))
            .map_err(|e| DevdError::invalid(format!("invalid glob: {e}")))
    });
    let glob_re = match glob_re {
        Some(r) => Some(r?),
        None => None,
    };
    let files: Vec<PathBuf> = if root.is_file() {
        vec![root.clone()]
    } else {
        WalkDir::new(&root)
            .into_iter()
            .filter_entry(|e| {
                !(e.file_type().is_dir()
                    && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
            })
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.into_path())
            .collect()
    };
    let mut hits = Vec::new();
    let mut scanned = 0;
    'outer: for f in files {
        if is_secret_file(&f) {
            continue;
        }
        let rel = f
            .strip_prefix(&root)
            .unwrap_or(&f)
            .to_string_lossy()
            .replace('\\', "/");
        if let Some(g) = &glob_re {
            if !g.is_match(&rel) {
                continue;
            }
        }
        let Ok(meta) = std::fs::metadata(&f) else {
            continue;
        };
        if meta.len() > 1_000_000 {
            continue;
        }
        let Ok(bytes) = std::fs::read(&f) else {
            continue;
        };
        if looks_binary(&bytes) {
            continue;
        }
        scanned += 1;
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            if re.is_match(l) {
                let from = i.saturating_sub(context);
                let to = (i + context + 1).min(lines.len());
                hits.push(json!({
                    "file": rel,
                    "line": i + 1,
                    "text": devd_core::util::truncate(l, 300),
                    "context": if context > 0 { Some(lines[from..to].iter().map(|c| devd_core::util::truncate(c, 200)).collect::<Vec<_>>()) } else { None },
                }));
                if hits.len() >= limit {
                    break 'outer;
                }
            }
        }
    }
    Ok(json!({ "matches": hits, "files_scanned": scanned, "truncated": hits.len() >= limit }))
}

/// Save what is about to be overwritten or removed, unless it is a secrets file:
/// copying a `.env` into the snapshot area would put its contents somewhere that
/// was never meant to hold them.
fn save_before(ctx: &Ctx, path: &Path, capability: &str) -> devd_core::snapshot::Undo {
    if is_secret_file(path) {
        return devd_core::snapshot::Undo {
            snapshot: None,
            note: Some("no undo is kept for a file that holds secrets".to_string()),
        };
    }
    devd_core::snapshot::before_change(ctx, path, capability)
}

/// Create or replace a file.
pub fn write(ctx: &Ctx, path: &str, content: &str, create_dirs: bool) -> Result<Value> {
    let p = authorize(ctx, path, true)?;
    if content.len() > MAX_WRITE_BYTES {
        return Err(DevdError::invalid("content is larger than 2 MB"));
    }
    if p.is_dir() {
        return Err(DevdError::invalid(format!(
            "{} is a directory",
            p.display()
        )));
    }
    if let Some(parent) = p.parent() {
        if !parent.exists() {
            if !create_dirs {
                return Err(DevdError::not_found(format!(
                    "{} does not exist; pass create_dirs to create it",
                    parent.display()
                )));
            }
            std::fs::create_dir_all(parent)?;
        }
    }
    let existed = p.exists();
    let undo = save_before(ctx, &p, "fs.write");
    devd_core::util::atomic_write(&p, content)?;
    Ok(undo.attach(
        json!({ "path": p.display().to_string(), "created": !existed, "bytes": content.len(), "lines": content.lines().count() }),
    ))
}

/// One replacement: the exact text to find, what to put there, and whether
/// every occurrence is meant.
pub type Replacement<'a> = (&'a str, &'a str, bool);

/// Replace text in a file. The old text must match exactly once unless
/// `replace_all` is set.
pub fn edit(ctx: &Ctx, path: &str, old: &str, new: &str, replace_all: bool) -> Result<Value> {
    edit_many(ctx, path, &[(old, new, replace_all)])
}

/// Make several replacements in one file, in order, as one change.
///
/// Each is applied to the text the one before it left, exactly as separate
/// edits would be, but the file is written once and only if every one of them
/// applies. A change that needs three edits to a file used to be three calls,
/// and each call sends the whole conversation to the model again; half-applied,
/// it also left the file in a state nobody had asked for.
pub fn edit_many(ctx: &Ctx, path: &str, edits: &[Replacement]) -> Result<Value> {
    let p = authorize(ctx, path, true)?;
    if edits.is_empty() {
        return Err(DevdError::invalid("give `old` and `new`, or a list of `edits`"));
    }
    let mut text = std::fs::read_to_string(&p).map_err(|_| {
        DevdError::not_found(format!("{} does not exist or is not text", p.display()))
    })?;
    // With one edit the message is the one agents already know; with several,
    // it says which, so the model fixes that one and resends the rest unchanged.
    let which = |n: usize| if edits.len() == 1 { String::new() } else { format!("Edit {} of {}: ", n + 1, edits.len()) };
    let mut replacements = 0usize;
    for (n, (old, new, replace_all)) in edits.iter().enumerate() {
        if old.is_empty() {
            return Err(DevdError::invalid(format!(
                "{}`old` must not be empty; use fs.write to create or replace a whole file",
                which(n)
            )));
        }
        if old == new {
            return Err(DevdError::invalid(format!("{}`old` and `new` are identical", which(n))));
        }
        let count = text.matches(old).count();
        if count == 0 {
            return Err(DevdError::conflict(format!("{}`old` was not found. The file may have changed; read it again with fs.read and copy the text exactly, including whitespace.{}", which(n), if edits.len() > 1 { " Nothing was written." } else { "" })));
        }
        if count > 1 && !replace_all {
            return Err(DevdError::conflict(format!("{}`old` matches {count} places. Include more surrounding lines to make it unique, or pass replace_all.{}", which(n), if edits.len() > 1 { " Nothing was written." } else { "" })));
        }
        text = if *replace_all { text.replace(old, new) } else { text.replacen(old, new, 1) };
        replacements += if *replace_all { count } else { 1 };
    }
    if text.len() > MAX_WRITE_BYTES {
        return Err(DevdError::invalid("the result would be larger than 2 MB"));
    }
    let undo = save_before(ctx, &p, "fs.edit");
    devd_core::util::atomic_write(&p, &text)?;
    Ok(undo.attach(json!({ "path": p.display().to_string(), "replacements": replacements, "edits": edits.len() })))
}

/// Move or rename a file or directory. Never overwrites.
pub fn mv(ctx: &Ctx, from: &str, to: &str) -> Result<Value> {
    let a = authorize(ctx, from, true)?;
    let b = authorize(ctx, to, true)?;
    if !a.exists() {
        return Err(DevdError::not_found(format!(
            "{} does not exist",
            a.display()
        )));
    }
    if b.exists() {
        return Err(DevdError::conflict(format!(
            "{} already exists; move never overwrites",
            b.display()
        )));
    }
    if let Some(parent) = b.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(&a, &b)?;
    Ok(json!({ "from": a.display().to_string(), "to": b.display().to_string() }))
}

/// Delete a file or an empty directory.
pub fn delete(ctx: &Ctx, path: &str, recursive: bool) -> Result<Value> {
    let p = authorize(ctx, path, true)?;
    if !p.exists() {
        return Err(DevdError::not_found(format!(
            "{} does not exist",
            p.display()
        )));
    }
    let roots = authz::roots(ctx);
    if roots.contains(&p) {
        return Err(DevdError::denied("refusing to delete a projects root"));
    }
    if p.is_dir() {
        if recursive {
            let n = WalkDir::new(&p).into_iter().filter_map(|e| e.ok()).count();
            let undo = save_before(ctx, &p, "fs.delete");
            std::fs::remove_dir_all(&p)?;
            return Ok(undo.attach(json!({ "deleted": p.display().to_string(), "entries": n })));
        }
        std::fs::remove_dir(&p).map_err(|_| {
            DevdError::conflict(format!(
                "{} is not empty; pass recursive to delete it with its contents",
                p.display()
            ))
        })?;
    } else {
        let undo = save_before(ctx, &p, "fs.delete");
        std::fs::remove_file(&p)?;
        return Ok(undo.attach(json!({ "deleted": p.display().to_string() })));
    }
    Ok(json!({ "deleted": p.display().to_string() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use devd_core::capability::{Actor, Surface};
    use devd_core::config::Settings;
    use devd_core::events::EventBus;
    use devd_core::paths::Paths;
    use devd_core::state::Store;
    use std::sync::Arc;

    fn ctx(root: &Path, actor: Actor) -> Ctx {
        let paths = Paths::rooted(root.join("home"));
        paths.ensure().unwrap();
        let mut s = Settings::default();
        s.www_root = Some(root.join("www"));
        let store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        Ctx {
            store: Arc::new(store),
            paths: Arc::new(paths),
            settings: Arc::new(s),
            events: EventBus::new(),
            actor,
            run: None,
            dry_run: false,
        }
    }

    #[test]
    fn a_tree_lists_one_folder_and_marks_what_it_will_not_open() {
        let d = tempfile::tempdir().unwrap();
        let proj = d.path().join("www/proj");
        std::fs::create_dir_all(proj.join("src")).unwrap();
        std::fs::write(proj.join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(proj.join("README.md"), "# hi").unwrap();
        std::fs::write(proj.join(".env"), "SECRET=1").unwrap();
        std::fs::create_dir_all(proj.join("node_modules")).unwrap();
        let c = ctx(d.path(), Actor::human(Surface::Cli));

        let t = tree(&c, proj.to_str().unwrap(), 500).unwrap();
        let entries = t["entries"].as_array().unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e["name"].as_str().unwrap()).collect();

        // Directories first, then files, each by name.
        assert_eq!(names, vec!["node_modules", "src", ".env", "README.md"]);

        let by = |n: &str| entries.iter().find(|e| e["name"] == n).unwrap().clone();
        // A secrets file is listed and marked, not hidden: a person should see
        // that it exists and is refused rather than wonder why it is missing.
        assert_eq!(by(".env")["secret"], true);
        assert_eq!(by(".env")["kind"], "file");
        // A dependency folder is listed and marked as skipped.
        assert_eq!(by("node_modules")["skipped"], true);
        assert_eq!(by("src")["kind"], "dir");
        assert_eq!(by("README.md")["bytes"], 4);
        assert_eq!(by("README.md")["secret"], false);
    }

    #[test]
    fn a_tree_refuses_what_the_fence_refuses() {
        let d = tempfile::tempdir().unwrap();
        let proj = d.path().join("www/proj");
        std::fs::create_dir_all(proj.join(".git")).unwrap();
        let c = ctx(d.path(), Actor::human(Surface::Cli));

        // `.git` is managed through the git capabilities, not browsed.
        assert!(tree(&c, proj.join(".git").to_str().unwrap(), 100).is_err());
        // A relative path is not a path a tool takes.
        assert!(tree(&c, "www/proj", 100).is_err());
        // `..` never escapes.
        assert!(tree(&c, proj.join("../..").to_str().unwrap(), 100).is_err());
        // A file is not a directory.
        std::fs::write(proj.join("f.txt"), "x").unwrap();
        assert!(tree(&c, proj.join("f.txt").to_str().unwrap(), 100).is_err());
    }

    #[test]
    fn a_tree_stops_at_its_limit_and_says_so() {
        let d = tempfile::tempdir().unwrap();
        let proj = d.path().join("www/proj");
        std::fs::create_dir_all(&proj).unwrap();
        for i in 0..20 {
            std::fs::write(proj.join(format!("f{i:02}.txt")), "x").unwrap();
        }
        let c = ctx(d.path(), Actor::human(Surface::Cli));
        let t = tree(&c, proj.to_str().unwrap(), 5).unwrap();
        assert_eq!(t["entries"].as_array().unwrap().len(), 5);
        assert_eq!(t["truncated"], true);
    }

    #[test]
    fn secrets_and_internals_are_off_limits() {
        for f in [
            ".env",
            ".env.local",
            "a/.env.production",
            "id_rsa",
            "server.pem",
            ".npmrc",
            "config/master.key",
        ] {
            assert!(is_secret_file(Path::new(f)), "{f}");
        }
        for f in [".env.example", "README.md", "src/keys.rs", "environment.ts"] {
            assert!(!is_secret_file(Path::new(f)), "{f}");
        }
    }

    #[test]
    fn a_site_inside_the_devd_home_is_project_work_not_internal_data() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let www = home.join("www");
        let project = www.join("luna");
        std::fs::create_dir_all(&project).unwrap();
        let file = project.join("report.json");
        std::fs::write(&file, "{}").unwrap();
        let uploads = home.join("uploads");
        std::fs::create_dir_all(&uploads).unwrap();
        let upload = uploads.join("screenshot.png");
        std::fs::write(&upload, "png").unwrap();

        let paths = Paths::rooted(&home);
        paths.ensure().unwrap();
        let mut s = Settings::default();
        s.www_root = Some(www.clone());
        let store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let c = Ctx {
            store: Arc::new(store),
            paths: Arc::new(paths),
            settings: Arc::new(s),
            events: EventBus::new(),
            actor: Actor::agent("t"),
            run: None,
            dry_run: false,
        };

        assert!(
            authorize(&c, &file.display().to_string(), false).is_ok(),
            "a site under www is readable"
        );
        assert!(
            authorize(&c, &upload.display().to_string(), false).is_ok(),
            "an upload is readable"
        );
        assert_eq!(
            authorize(&c, &home.join("state.db").display().to_string(), false)
                .unwrap_err()
                .code(),
            "permission_denied",
            "devd's own state stays fenced"
        );
        for own in ["secrets", "logs", "services", "runtimes"] {
            let dir = home.join(own);
            std::fs::create_dir_all(&dir).unwrap();
            let inner = dir.join("x.txt");
            std::fs::write(&inner, "x").unwrap();
            assert_eq!(
                authorize(&c, &inner.display().to_string(), false)
                    .unwrap_err()
                    .code(),
                "permission_denied",
                "devd's own {own} stays fenced"
            );
        }
    }

    #[test]
    fn a_project_folder_inside_the_home_is_not_fenced_as_internal_data() {
        // The home can be the same folder an install keeps its projects in
        // (`D:\devd\www\...` under `D:\devd`). A folder nested below a workspace
        // root is the person's work even when it has not been imported yet, so a
        // prefix test against the home refused every file in every project.
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let www = home.join("www");
        let project = www.join("luna");
        std::fs::create_dir_all(project.join("app")).unwrap();
        let file = project.join("app/package.json");
        std::fs::write(&file, "{}").unwrap();

        let paths = Paths::rooted(&home);
        paths.ensure().unwrap();
        let mut s = Settings::default();
        s.www_root = Some(www.clone());
        let store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let c = Ctx {
            store: Arc::new(store),
            paths: Arc::new(paths),
            settings: Arc::new(s),
            events: EventBus::new(),
            actor: Actor::agent("t"),
            run: None,
            dry_run: false,
        };
        assert!(
            authorize(&c, &file.display().to_string(), false).is_ok(),
            "a project folder under the home is readable even before it is imported"
        );
        assert_eq!(
            authorize(&c, &home.join("settings.toml").display().to_string(), false)
                .unwrap_err()
                .code(),
            "permission_denied",
            "the home's own files stay fenced"
        );
    }

    #[test]
    fn several_edits_to_one_file_are_one_change_or_no_change() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("www/proj/app.rs");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let before = "fn a() { one(); }
fn b() { two(); }
fn c() { three(); }
";
        std::fs::write(&file, before).unwrap();
        let c = ctx(d.path(), Actor::human(Surface::Cli));
        let path = file.to_str().unwrap();

        // The second edit does not apply, so the first is not written either.
        let error = edit_many(&c, path, &[("one()", "uno()", false), ("four()", "cuatro()", false)]).unwrap_err().to_string();
        assert!(error.contains("Edit 2 of 2") && error.contains("Nothing was written"), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);

        // Each edit sees what the one before it left.
        let done = edit_many(&c, path, &[("one()", "two()", false), ("two()", "2()", true), ("three()", "3()", false)]).unwrap();
        assert_eq!(done["edits"], 3);
        assert_eq!(done["replacements"], 4);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn a() { 2(); }
fn b() { 2(); }
fn c() { 3(); }
");

        // One edit reads exactly as it always did.
        let single = edit(&c, path, "missing", "x", false).unwrap_err().to_string();
        assert!(single.starts_with("conflict") || single.contains("`old` was not found"), "{single}");
        assert!(!single.contains("Edit 1 of"), "{single}");
    }

    #[test]
    fn edit_requires_an_unambiguous_exact_match() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path(), Actor::agent("t"));
        let proj = d.path().join("www").join("p");
        std::fs::create_dir_all(&proj).unwrap();
        let f = proj.join("a.txt");
        std::fs::write(&f, "one\ntwo\ntwo\n").unwrap();
        let fs = f.display().to_string();
        assert_eq!(
            edit(&c, &fs, "two", "2", false).unwrap_err().code(),
            "conflict"
        );
        assert_eq!(
            edit(&c, &fs, "nine", "9", false).unwrap_err().code(),
            "conflict"
        );
        edit(&c, &fs, "one", "1", false).unwrap();
        edit(&c, &fs, "two", "2", true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "1\n2\n2\n");
    }

    #[test]
    fn agents_cannot_escape_read_secrets_or_touch_devd_data() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path(), Actor::agent("t"));
        let proj = d.path().join("www").join("p");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join(".env"), "SECRET=1").unwrap();
        std::fs::write(proj.join("ok.txt"), "hello\nworld\n").unwrap();
        assert_eq!(
            read(&c, &proj.join(".env").display().to_string(), 1, 10)
                .unwrap_err()
                .code(),
            "permission_denied"
        );
        assert_eq!(
            write(&c, &proj.join(".env").display().to_string(), "x", false)
                .unwrap_err()
                .code(),
            "permission_denied"
        );
        assert!(read(&c, "/etc/passwd", 1, 10).is_err());
        assert!(read(
            &c,
            &d.path().join("home").join("state.db").display().to_string(),
            1,
            10
        )
        .is_err());
        assert!(read(&c, &format!("{}/../../etc/passwd", proj.display()), 1, 10).is_err());
        assert!(read(&c, "relative.txt", 1, 10).is_err());
        let r = read(&c, &proj.join("ok.txt").display().to_string(), 2, 10).unwrap();
        assert_eq!(r["content"], "     2\tworld");
        // Search skips the secrets file even when it matches.
        let s = search(&c, &proj.display().to_string(), "SECRET|hello", None, 10, 0).unwrap();
        assert_eq!(s["matches"].as_array().unwrap().len(), 1);
        let l = list(&c, &proj.display().to_string(), 1, 50).unwrap();
        assert!(l["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == ".env" && e["secret"] == true));
    }

    #[test]
    fn move_never_overwrites_and_delete_protects_roots() {
        let d = tempfile::tempdir().unwrap();
        let c = ctx(d.path(), Actor::human(Surface::Cli));
        let proj = d.path().join("www").join("p");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("a"), "a").unwrap();
        std::fs::write(proj.join("b"), "b").unwrap();
        let p = |n: &str| proj.join(n).display().to_string();
        assert_eq!(mv(&c, &p("a"), &p("b")).unwrap_err().code(), "conflict");
        mv(&c, &p("a"), &p("c")).unwrap();
        delete(&c, &p("c"), false).unwrap();
        assert_eq!(
            delete(&c, &d.path().join("www").display().to_string(), true)
                .unwrap_err()
                .code(),
            "permission_denied"
        );
    }

    #[test]
    fn an_overwrite_a_delete_and_a_secret_each_say_what_can_be_undone() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let c = ctx(&root, Actor::human(Surface::Cli));
        let proj = root.join("www").join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let file = proj.join("a.txt").display().to_string();

        // Creating a file has nothing to save.
        let created = write(&c, &file, "one", false).unwrap();
        assert!(created.get("undo").is_none(), "{created}");

        // Overwriting it saves the old text, and the id restores it.
        let overwritten = write(&c, &file, "two", false).unwrap();
        let id = overwritten["undo"].as_str().expect("an undo id").to_string();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        devd_core::snapshot::restore_path(&c, &id).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one");

        // Deleting a directory with its contents saves the tree.
        std::fs::create_dir_all(proj.join("sub")).unwrap();
        std::fs::write(proj.join("sub/b.txt"), "kept").unwrap();
        let removed = delete(&c, &proj.join("sub").display().to_string(), true).unwrap();
        let tree = removed["undo"].as_str().expect("the tree was saved").to_string();
        assert!(!proj.join("sub").exists());
        devd_core::snapshot::restore_path(&c, &tree).unwrap();
        assert_eq!(std::fs::read_to_string(proj.join("sub/b.txt")).unwrap(), "kept");

        // A secrets file cannot be written through the file tools at all, so
        // there is nothing of it to save; the guard in `save_before` is a second
        // line behind that refusal.
        let secret = proj.join(".env").display().to_string();
        assert_eq!(write(&c, &secret, "API_KEY=2", false).unwrap_err().code(), "permission_denied");
    }

    #[test]
    fn an_exact_read_gives_back_what_is_on_disk_so_a_save_changes_nothing_else() {
        let d = tempfile::tempdir().unwrap();
        let proj = d.path().join("www/proj");
        std::fs::create_dir_all(&proj).unwrap();
        let c = ctx(d.path(), Actor::human(Surface::Cli));
        for (name, text, eol, final_newline) in [("lf.txt", "one\ntwo\n", "lf", true), ("crlf.txt", "one\r\ntwo\r\n", "crlf", true), ("nonl.txt", "one\ntwo", "lf", false), ("mixed.txt", "a\r\nb\nc", "mixed", false), ("one.txt", "single", "none", false), ("empty.txt", "", "none", false), ("utf8.txt", "caf\u{e9} \u{1f600}\n", "lf", true)] {
            let file = proj.join(name);
            std::fs::write(&file, text).unwrap();
            let got = read_exact(&c, file.to_str().unwrap()).unwrap();
            assert_eq!(got["text"], text, "{name}");
            assert_eq!(got["eol"], eol, "{name}");
            assert_eq!(got["final_newline"], final_newline, "{name}");
            // Writing the text back is a no-op on disk.
            write(&c, file.to_str().unwrap(), got["text"].as_str().unwrap(), false).unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), text.as_bytes(), "{name} changed when it was saved unedited");
        }
    }

    #[test]
    fn an_exact_read_refuses_what_an_editor_could_not_give_back_unchanged() {
        let d = tempfile::tempdir().unwrap();
        let proj = d.path().join("www/proj");
        std::fs::create_dir_all(&proj).unwrap();
        let c = ctx(d.path(), Actor::human(Surface::Cli));
        std::fs::write(proj.join("latin1.txt"), [b'c', b'a', b'f', 0xe9]).unwrap();
        std::fs::write(proj.join("bin.dat"), [1u8, 0, 2, 3]).unwrap();
        std::fs::write(proj.join(".env"), "KEY=1").unwrap();
        std::fs::write(proj.join("big.txt"), vec![b'x'; (MAX_EDIT_BYTES + 1) as usize]).unwrap();
        for name in ["latin1.txt", "bin.dat", ".env", "big.txt", "missing.txt"] {
            assert!(read_exact(&c, proj.join(name).to_str().unwrap()).is_err(), "{name} was read");
        }
        assert!(read_exact(&c, proj.to_str().unwrap()).is_err(), "a folder is not a file");
        assert!(format!("{}", read_exact(&c, proj.join("latin1.txt").to_str().unwrap()).unwrap_err()).contains("not valid UTF-8"));
    }

    #[test]
    fn no_generated_path_escapes_the_configured_roots() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("www/proj")).unwrap();
        // A person may work in any directory that is not a system one; the
        // root fence is what confines an agent, so the property is about agents.
        let c = ctx(d.path(), Actor::agent("t"));
        // `authorize` returns a normalised path, and on Windows that resolves an
        // 8.3 name such as `RUNNER~1` to its long form. Compare like with like.
        let root = authz::normalise(d.path());
        const PARTS: &[&str] = &[
            "src", "main.rs", "..", ".", "www", "proj", "home", "uploads", ".git", "state.db",
            "a b", "%2e%2e", "C:", "...", "con",
        ];
        let mut x: u64 = 0x1234_5678_9abc_def1;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..2_000 {
            let count = 1 + (next() % 4) as usize;
            let sep = if next() % 2 == 0 { "\\" } else { "/" };
            let body = (0..count)
                .map(|_| PARTS[(next() % PARTS.len() as u64) as usize])
                .collect::<Vec<_>>()
                .join(sep);
            let path = match next() % 3 {
                0 => body.clone(),
                1 => format!("{}\\{}", d.path().display(), body),
                _ => format!("/{body}"),
            };
            let raw = Path::new(&path);
            let has_parent = raw
                .components()
                .any(|part| matches!(part, Component::ParentDir));
            let result = authorize(&c, &path, false);
            if let Ok(allowed) = &result {
                assert!(allowed.is_absolute(), "{path} became relative");
                assert!(
                    !allowed
                        .components()
                        .any(|part| matches!(part, Component::ParentDir)),
                    "{path} kept a parent directory"
                );
                assert!(
                    allowed.starts_with(&root),
                    "{path} was allowed outside the roots as {}",
                    allowed.display()
                );
            }
            if has_parent {
                assert!(
                    result.is_err(),
                    "{path} contains .. but was allowed as {}",
                    result.unwrap().display()
                );
            }
            if !raw.is_absolute() {
                assert!(result.is_err(), "relative {path} was allowed");
            }
        }
    }
}
