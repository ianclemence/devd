//! Capabilities of the stack engine.
//!
//! Every surface reaches the engine through these declarations: the CLI, the
//! terminal dashboard, the window, the HTTP API and the MCP server. Tiers follow
//! what an operation can do:
//!
//! * Reading registry data, plans and project context is `Read`.
//! * Creating a project, running a project's own tasks and registering a
//!   project are `Write`/`Exec`, confined to authorised directories.
//! * Anything that can destroy data - a destructive task or command - is
//!   `Destructive` and human-only.
//! * Anything that changes the machine - installing or removing software,
//!   starting or stopping a system service - is `Admin`.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use devd_core::capability::{Ctx, Effect, Outcome, Plan, Tier};
use devd_core::{DevdError, Registry, Result};

use crate::authz;
use crate::detect::{self, ProjectContext};
use crate::exec::{self, runs};
use crate::init::{self, InitRequest};
use crate::model::Risk;
use crate::reconcile;
use crate::registry::StackRegistry;
use crate::tasks::{self, RunTask, TaskInfo};
use crate::toolchain;
use crate::tools::Host;

fn stacks(ctx: &Ctx) -> StackRegistry {
    StackRegistry::with_extensions(&ctx.paths.root().join("stacks"))
}

/// A text field's text as one argument the device shell receives literally.
/// Spaces are `%s` because that is what `input text` understands, and a quote
/// inside is closed, escaped and reopened so it cannot end the argument.
fn device_text_arg(text: &str) -> Result<String> {
    if text.is_empty() {
        return Err(DevdError::invalid("there is no text to type"));
    }
    if text.chars().any(|c| c.is_control()) {
        return Err(DevdError::invalid(
            "device.text takes words, not newlines or control characters",
        ));
    }
    Ok(format!("'{}'", text.replace(' ', "%s").replace('\'', "'\\''")))
}

/// The Android key event for a name a person would use.
fn device_key_code(key: &str) -> Option<u32> {
    match key.to_ascii_lowercase().as_str() {
        "back" => Some(4),
        "home" => Some(3),
        "enter" => Some(66),
        "tab" => Some(61),
        "delete" | "backspace" => Some(67),
        "escape" => Some(111),
        "up" => Some(19),
        "down" => Some(20),
        "left" => Some(21),
        "right" => Some(22),
        "space" => Some(62),
        _ => None,
    }
}

/// A screenshot's file name: only characters a file may hold, and the serial
/// kept short enough that two devices still make two files.
fn device_shot_name(serial: &str) -> String {
    let safe: String = serial
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let safe = if safe.is_empty() {
        "device".to_string()
    } else {
        safe
    };
    format!("device-{safe}-{at}.png")
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct DecideService {
    /// Tool id of a service, e.g. `postgresql`.
    tool: String,
    /// `adopt`, `observe`, `external` or `ignore`.
    #[serde(default)]
    mode: Option<String>,
    /// Port of your own instance (required for `external`).
    #[serde(default)]
    port: Option<u16>,
    /// Why.
    #[serde(default)]
    note: Option<String>,
    /// Forget the decision.
    #[serde(default)]
    clear: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ListArgs {
    /// Only this category: web, frontend, backend, mobile, language.
    #[serde(default)]
    category: Option<String>,
    /// Only this language.
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct DescribeArgs {
    /// Stack id.
    stack: String,
}

/// Where to start a shell.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct TerminalOpen {
    /// Absolute folder to start in.
    path: String,
    /// Shell to start (default: the person's own shell).
    #[serde(default)]
    shell: Option<String>,
    /// Columns (default 100).
    #[serde(default)]
    cols: Option<u16>,
    /// Rows (default 30).
    #[serde(default)]
    rows: Option<u16>,
}

/// A terminal session to read.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct TerminalId {
    /// The session id from terminal.open.
    id: String,
    /// Lines of screen to return (default 200, at most 5000).
    #[serde(default)]
    lines: Option<usize>,
    /// Return the raw byte stream with escapes intact, for a terminal emulator.
    #[serde(default)]
    raw: Option<bool>,
}

/// Input for a terminal.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct TerminalWrite {
    /// The session id from terminal.open.
    id: String,
    /// Exactly the characters to send. A command runs only when it ends with a newline.
    data: String,
}

/// A new size for a terminal.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct TerminalResize {
    /// The session id from terminal.open.
    id: String,
    /// Columns (20-400).
    cols: u16,
    /// Rows (5-200).
    rows: u16,
}
#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct PathArgs {
    /// Absolute project directory.
    path: String,
    /// Treat the project as this stack instead of detecting it.
    #[serde(default)]
    stack: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct BlankArgs {
    /// Project name, which is also the folder name.
    name: String,
    /// Directory that will contain the project; defaults to the projects root.
    #[serde(default)]
    destination: Option<String>,
    /// Initialise a git repository (default true).
    #[serde(default)]
    git: Option<bool>,
}

/// A name a folder can safely take: letters, digits, dots, dashes and underscores,
/// starting with a letter or digit, and never `.` or `..`.
fn valid_project_name(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.len() > 100 {
        return false;
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ImportArgs {
    /// Absolute project directory (an existing checkout).
    path: String,
    /// Treat the project as this stack instead of detecting it.
    #[serde(default)]
    stack: Option<String>,
    /// Display name; defaults to the directory name.
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ForgetArgs {
    /// Project directory to unregister. Files are not touched.
    path: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ExecArgs {
    /// Project directory.
    path: String,
    /// Program followed by arguments. No shell is involved.
    argv: Vec<String>,
    /// Seconds before the command is stopped (default 180; raise it for a long build).
    #[serde(default)]
    timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct DeviceShot {
    /// Serial from `toolchain.devices`.
    serial: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct DeviceTap {
    /// Serial from `toolchain.devices`.
    serial: String,
    /// X in the device's own pixels.
    x: u32,
    /// Y in the device's own pixels.
    y: u32,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct DeviceText {
    /// Serial from `toolchain.devices`.
    serial: String,
    /// What to type. Newlines and control characters are refused.
    text: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct DeviceKey {
    /// Serial from `toolchain.devices`.
    serial: String,
    /// One of `back`, `home`, `enter`, `tab`, `delete`, `escape`, `up`, `down`, `left`, `right`, `space`.
    key: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct DeviceSwipe {
    /// Serial from `toolchain.devices`.
    serial: String,
    /// Start X in the device's own pixels.
    x1: u32,
    /// Start Y.
    y1: u32,
    /// End X.
    x2: u32,
    /// End Y.
    y2: u32,
    /// How long the gesture takes, in milliseconds. Defaults to 120 and is clamped to 30..2000.
    #[serde(default)]
    duration_ms: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ToolArgs {
    /// Tool id from toolchain.list.
    tool: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ToolPlanArgs {
    /// Tool id.
    tool: String,
    /// `install` (default) or `remove`.
    #[serde(default)]
    action: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ToolListArgs {
    /// Only this category: runtime, package-manager, database, vcs, mobile, container, build, utility.
    #[serde(default)]
    category: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ServiceArgs {
    /// Service tool id, e.g. postgresql, mariadb, redis.
    tool: String,
    /// `start`, `stop` or `restart`.
    action: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct CheckArgs {
    /// Stack id.
    stack: String,
    /// Framework version id.
    #[serde(default)]
    version: Option<String>,
    /// Package manager id.
    #[serde(default)]
    package_manager: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct RunIdArgs {
    /// The run id given to project.init or project.run.
    run_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct ProcArgs {
    /// Background process name from task.list.
    name: String,
    /// How many log lines (default 200).
    #[serde(default)]
    lines: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct RunsArgs {
    /// Only runs for this project path or tool id.
    #[serde(default)]
    subject: Option<String>,
    /// How many (default 30).
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
struct LogArgs {
    /// Run id.
    run_id: String,
    /// Last N lines (default 200).
    #[serde(default)]
    lines: Option<usize>,
}

fn read_plan(id: &str, summary: impl Into<String>) -> Result<Plan> {
    Ok(Plan::new(id, summary))
}

fn dir_arg(ctx: &Ctx, path: &str) -> Result<PathBuf> {
    let p = authz::authorize_dir(ctx, Path::new(path))?;
    if !p.is_dir() {
        return Err(DevdError::not_found(format!(
            "{} is not a directory",
            p.display()
        )));
    }
    Ok(p)
}

fn stack_summary(s: &crate::model::StackDef) -> Value {
    json!({
        "id": s.id, "name": s.name, "language": s.language, "category": s.category,
        "summary": s.summary, "creatable": !s.init.steps.is_empty(),
        "versions": s.versions.iter().map(|v| json!({"id": v.id, "label": v.label, "default": v.default, "note": v.note})).collect::<Vec<_>>(),
        "package_managers": s.package_managers,
        "docs": s.docs, "verified": s.verified,
    })
}

/// A JSON Schema describing a stack's `options` object, derived from its definition.
pub fn options_schema(s: &crate::model::StackDef) -> Value {
    use crate::model::OptionKind::*;
    let mut props = serde_json::Map::new();
    for o in &s.options {
        let mut p = match o.kind {
            Bool => json!({"type": "boolean"}),
            Text => {
                let mut t = json!({"type": "string"});
                if let Some(pat) = &o.pattern {
                    t["pattern"] = json!(pat);
                }
                t
            }
            Select => {
                json!({"type": "string", "enum": o.choices.iter().map(|c| c.value.clone()).collect::<Vec<_>>()})
            }
            Multi => {
                json!({"type": "array", "items": {"type": "string", "enum": o.choices.iter().map(|c| c.value.clone()).collect::<Vec<_>>()}, "uniqueItems": true})
            }
        };
        p["title"] = json!(o.label);
        p["description"] = json!(o.help);
        if !o.default.is_null() {
            p["default"] = o.default.clone();
        }
        if o.advanced {
            p["x-advanced"] = json!(true);
        }
        if let Some(f) = &o.flag {
            p["x-flag"] = json!(f);
        }
        if !o.versions.is_empty() {
            p["x-versions"] = json!(o.versions);
        }
        props.insert(o.id.clone(), p);
    }
    json!({"type": "object", "additionalProperties": false, "properties": props})
}

fn describe(reg: &StackRegistry, id: &str) -> Result<Value> {
    let s = reg
        .stack(id)
        .ok_or_else(|| DevdError::not_found(format!("no stack `{id}`; see stacks.list")))?;
    Ok(json!({
        "stack": s,
        "options_schema": options_schema(s),
        "request_example": {
            "stack": s.id, "name": "my-app",
            "version": s.default_version().id,
            "package_manager": s.package_managers.first(),
            "options": s.options.iter().filter(|o| !o.default.is_null()).map(|o| (o.id.clone(), o.default.clone())).collect::<serde_json::Map<_, _>>(),
        },
        "prerequisite_tools": s.versions.iter().flat_map(|v| v.requires.iter().map(|r| r.tool.clone())).collect::<std::collections::BTreeSet<_>>(),
    }))
}

fn detect_ctx(
    ctx: &Ctx,
    reg: &StackRegistry,
    path: &str,
    stack: Option<&str>,
) -> Result<(PathBuf, ProjectContext)> {
    let dir = dir_arg(ctx, path)?;
    let c = detect::detect(ctx, reg, &dir, stack)?;
    Ok((dir, c))
}

fn pick_task<'a>(c: &'a ProjectContext, id: &str) -> Result<&'a TaskInfo> {
    c.tasks.iter().find(|t| t.id == id).ok_or_else(|| {
        DevdError::not_found(format!(
            "this project has no task `{id}`. Available: {}",
            c.tasks
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })
}

fn install_hint(dir: &Path) -> Option<&'static str> {
    if dir.join("package.json").exists() && !dir.join("node_modules").exists() {
        return Some("node_modules is missing - dependencies are probably not installed; run the `install` task first");
    }
    if dir.join("composer.json").exists() && !dir.join("vendor").exists() {
        return Some("vendor/ is missing - dependencies are probably not installed; run the `install` task first");
    }
    None
}

/// Register every stack-engine capability.
pub fn register(reg: &mut Registry) -> Result<()> {
    // -------------------------------------------------------------- registry
    reg.define::<ListArgs>("stacks.list", "List supported stacks")
    .description("Every stack devd can create, detect and run, with its versions, package managers and official documentation. Start here to discover what is supported.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("stacks.list", "list stacks"),
        |ctx, a| {
            let r = stacks(ctx);
            let list: Vec<Value> = r.stacks.iter()
                .filter(|s| a.category.as_ref().map(|c| &s.category == c).unwrap_or(true) && a.language.as_ref().map(|l| &s.language == l).unwrap_or(true))
                .map(stack_summary).collect();
            let mut o = Outcome::with_data(format!("{} stack(s)", list.len()), json!(list));
            for rej in &r.rejected { o = o.warn(format!("extension rejected: {rej}")); }
            Ok(o)
        },
    )?;

    reg.define::<DescribeArgs>("stacks.describe", "Describe one stack")
    .description("The complete definition: versions and their tool requirements, every option with its type, choices, default and the CLI flag it maps to, tasks, services, environment variables, conventions and official documentation. Includes a JSON Schema for the options object.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("stacks.describe", format!("describe {}", a.stack)),
        |ctx, a| Ok(Outcome::with_data(format!("{} definition", a.stack), describe(&stacks(ctx), &a.stack)?)),
    )?;

    reg.define::<NoArgs>("stacks.schema", "Machine-readable schemas")
    .description("JSON Schemas for stack definitions, initialisation requests, plans (with validation issues), reports, project context, tasks and tool plans, so clients can discover the API instead of hardcoding it.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("stacks.schema", "return the schemas"),
        |_, _| {
            let s = |v: schemars::schema::RootSchema| serde_json::to_value(v).unwrap_or(Value::Null);
            Ok(Outcome::with_data("schemas", json!({
                "stack_definition": s(schemars::schema_for!(crate::model::StackDef)),
                "tool_catalogue": s(schemars::schema_for!(crate::tools::Catalogue)),
                "init_request": s(schemars::schema_for!(InitRequest)),
                "init_plan": s(schemars::schema_for!(init::InitPlan)),
                "validation_issue": s(schemars::schema_for!(init::Issue)),
                "init_report": s(schemars::schema_for!(init::InitReport)),
                "project_context": s(schemars::schema_for!(ProjectContext)),
                "task": s(schemars::schema_for!(TaskInfo)),
                "run_task_request": s(schemars::schema_for!(RunTask)),
                "task_result": s(schemars::schema_for!(tasks::TaskResult)),
                "tool_plan": s(schemars::schema_for!(crate::tools::ToolPlan)),
                "service_state": s(schemars::schema_for!(crate::tools::ServiceState)),
            })))
        },
    )?;

    reg.define::<InitRequest>("stacks.validate", "Validate an initialisation request")
    .description("Resolves a project.init request without running it: validation issues (field, code, message), the exact commands that would run, prerequisite checks against the installed tools and the services the project will need. Never changes anything.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("stacks.validate", format!("validate {} {}", a.stack, a.name)),
        |ctx, a| {
            let r = stacks(ctx);
            let p = init::plan(ctx, &r, a)?;
            let msg = if !p.valid { format!("{} problem(s) with the request", p.issues.len()) } else if !p.ready { "valid, but prerequisites are missing".into() } else { "valid and ready".to_string() };
            Ok(Outcome::with_data(msg, serde_json::to_value(&p)?))
        },
    )?;

    reg.define::<NoArgs>("stacks.matrix", "Compatibility matrix")
    .description("Which framework versions need which tool versions, and which package managers each tool can be installed with. Generated from the registry, so it cannot drift from what devd enforces.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("stacks.matrix", "return the compatibility matrix"),
        |ctx, _| {
            let r = stacks(ctx);
            Ok(Outcome::with_data("compatibility matrix", crate::matrix::json(&r)))
        },
    )?;

    // -------------------------------------------------------------- init
    reg.define::<InitRequest>("project.init", "Create a project from a stack")
    .description("Creates a new project with the stack's official scaffolder. The request is validated, prerequisites are checked, and the exact commands are shown in the plan before anything runs. Afterwards devd verifies the expected files, git state and a build/check command, registers the project and reports honestly: ok, partial (created but a check failed), failed or cancelled. Progress arrives as stack.progress events; stacks.cancel stops it.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .agent_safe()
    .dry_run()
    .handlers(
        |ctx, a| {
            let r = stacks(ctx);
            let p = init::plan(ctx, &r, a)?;
            let mut plan = Plan::new("project.init", if p.valid {
                format!("create {} project `{}` in {}", p.stack_name, p.name, p.parent_dir)
            } else {
                format!("the request has {} problem(s)", p.issues.len())
            });
            for s in &p.steps { plan = plan.step(format!("{}: {}", s.title, s.display)); }
            plan = plan.effect(format!("creates {}", p.project_dir));
            if p.steps.iter().any(|s| s.network) { plan = plan.effect("downloads packages from the network"); }
            for i in &p.issues { plan = plan.effect(format!("PROBLEM {}: {}", i.field, i.message)); }
            for q in p.prerequisites.iter().filter(|q| q.status != "ok") { plan = plan.effect(format!("PREREQUISITE {} is {}", q.name, q.status)); }
            Ok(plan.data(serde_json::to_value(&p)?))
        },
        |ctx, a| {
            let r = stacks(ctx);
            let report = init::run(ctx, &r, a)?;
            let msg = match report.status.as_str() {
                "ok" => format!("created {}", report.project_dir),
                "partial" => format!("created {} but verification failed", report.project_dir),
                "cancelled" => "cancelled".to_string(),
                _ => format!("failed: {}", report.error.clone().unwrap_or_default()),
            };
            let ok = report.status == "ok";
            let mut o = Outcome::with_data(msg, serde_json::to_value(&report)?);
            o.ok = ok;
            for w in &report.warnings { o = o.warn(w.clone()); }
            Ok(o)
        },
    )?;

    // -------------------------------------------------------------- detect / import
    reg.define::<PathArgs>("project.manifest", "What this project declares it needs")
    .description("Reads the project's devd.toml: the services it needs and their versions, the port and start command, the health check, the environment variable names (never their values), the runtimes it pins, and what an agent may do inside this project. The file declares what no ecosystem file can - .nvmrc says which Node, but nothing says which database. A project without one is normal and is not an error. A manifest that is invalid is an error with the file and line, not a silent fallback.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| Ok(Plan::new("project.manifest", format!("read the manifest in {}", a.path))),
        |_, a| {
            let p = std::path::Path::new(&a.path);
            let v = crate::manifest::describe(p)?;
            let msg = if v["declared"] == true {
                format!("{} declares {} service(s)", p.display(), v["services"].as_array().map(|s| s.len()).unwrap_or(0))
            } else {
                format!("{} has no devd.toml; nothing is declared", p.display())
            };
            Ok(Outcome::with_data(msg, v))
        },
    )?;
    reg.define::<PathArgs>("project.detect", "Understand an existing project")
    .description("Inspects a directory and returns what it is: matching stacks with evidence and confidence, package manager, runtime versions the project asks for and whether the installed ones satisfy them, entry points, scripts, tests/lint/typecheck tooling, services it needs, environment-variable names (never values), documentation files, git state, official docs and conventions, and any missing tools with the capability that fixes each. Works on projects devd did not create. When detection is uncertain it says so (ambiguous: true).")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("project.detect", format!("inspect {}", a.path)),
        |ctx, a| {
            let r = stacks(ctx);
            let (_, c) = detect_ctx(ctx, &r, &a.path, a.stack.as_deref())?;
            let mut o = Outcome::with_data(
                match &c.primary { Some(p) => format!("{} ({} confidence)", p, c.stacks.first().map(|s| s.confidence.clone()).unwrap_or_default()), None => "no known stack detected".into() },
                serde_json::to_value(&c)?,
            );
            if let Some(a) = &c.ambiguity { o = o.warn(a.clone()); }
            for w in &c.warnings { o = o.warn(w.clone()); }
            Ok(o)
        },
    )?;

    reg.define::<ImportArgs>("project.import", "Import an existing project")
    .description("Registers a directory (a Git checkout or any project) with devd without changing its files: detects the stack, package manager, tasks and services, stores the result and makes the project available to agents. Agents can only import under the projects root.")
    .tier(Tier::Write)
    .effect(Effect::Write)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |ctx, a| {
            let d = dir_arg(ctx, &a.path)?;
            Ok(Plan::new("project.import", format!("register {} (no files are changed)", d.display())))
        },
        |ctx, a| {
            let r = stacks(ctx);
            let (dir, c) = detect_ctx(ctx, &r, &a.path, a.stack.as_deref())?;
            let now = devd_core::util::now();
            ctx.store.upsert_stack_project(&devd_core::StackProject {
                path: dir.display().to_string(),
                name: a.name.clone().unwrap_or_else(|| c.name.clone()),
                stack_id: c.primary.clone(),
                package_manager: c.package_manager.clone(),
                source: "import".into(),
                context: serde_json::to_string(&c)?,
                created_at: now.clone(),
                updated_at: now,
            })?;
            let mut o = Outcome::with_data(format!("Imported {} as a project", dir.display()), serde_json::to_value(&c)?);
            if c.ambiguous { o = o.warn(c.ambiguity.clone().unwrap_or_default()); }
            for m in &c.missing { o = o.warn(format!("{}: {} - {}", m.tool, m.why, m.fix)); }
            Ok(o)
        },
    )?;

    reg.define::<BlankArgs>("project.create", "Create an empty project")
    .description("Creates a folder with a README and, by default, a git repository, then registers it with devd. No framework or package manager is involved. Use it when the work does not start from a stack. The folder must not already contain files.")
    .tier(Tier::Write)
    .effect(Effect::Write)
    .agent_safe()
    .dry_run()
    .handlers(
        |ctx, a| {
            if !valid_project_name(&a.name) {
                return Err(DevdError::invalid("a project name uses letters, digits, dots, dashes and underscores, and starts with a letter or digit"));
            }
            let parent = match &a.destination {
                Some(d) if !d.trim().is_empty() => PathBuf::from(d),
                _ => ctx.settings.effective_www_root(&ctx.paths.www()),
            };
            let parent = authz::authorize_dir(ctx, &parent)?;
            let dir = parent.join(a.name.trim());
            if dir.exists() && dir.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) {
                return Err(DevdError::conflict(format!("A project folder already exists at {}. Choose another name or folder.", dir.display())));
            }
            Ok(Plan::new("project.create", format!("create an empty project {} in {}", a.name.trim(), parent.display()))
                .step("make the folder and a README")
                .step(if a.git.unwrap_or(true) { "initialise a git repository" } else { "leave git alone" })
                .effect("writes files on this machine"))
        },
        |ctx, a| {
            let parent = match &a.destination {
                Some(d) if !d.trim().is_empty() => PathBuf::from(d),
                _ => ctx.settings.effective_www_root(&ctx.paths.www()),
            };
            let parent = authz::authorize_dir(ctx, &parent)?;
            let dir = parent.join(a.name.trim());
            if dir.exists() && dir.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) {
                return Err(DevdError::conflict(format!("A project folder already exists at {}. Choose another name or folder.", dir.display())));
            }
            std::fs::create_dir_all(&dir)?;
            let readme = dir.join("README.md");
            if !readme.exists() {
                std::fs::write(&readme, format!("# {}\n", a.name.trim()))?;
            }
            let mut warnings = Vec::new();
            let mut git_initialised = dir.join(".git").exists();
            if a.git.unwrap_or(true) && !git_initialised {
                let run_id = format!("blank-{}", devd_core::util::new_id());
                let cancel = exec::runs::register(&run_id);
                let result = exec::run_streaming(
                    &exec::RunSpec { argv: vec!["git".into(), "init".into(), "-q".into()], cwd: dir.clone(), env: vec![], extra_path: vec![], timeout: Some(std::time::Duration::from_secs(60)) },
                    &cancel,
                    None,
                    &mut |_| {},
                );
                exec::runs::finish(&run_id);
                match result {
                    Ok(r) if r.ok => git_initialised = true,
                    Ok(_) => warnings.push("git could not initialise a repository here".to_string()),
                    Err(e) => warnings.push(format!("git could not initialise a repository here: {e}")),
                }
            }
            let r = stacks(ctx);
            let context = crate::detect::detect(ctx, &r, &dir, None).ok();
            let now = devd_core::util::now();
            ctx.store.upsert_stack_project(&devd_core::StackProject {
                path: authz::normalise(&dir).display().to_string(),
                name: a.name.trim().to_string(),
                stack_id: context.as_ref().and_then(|c| c.primary.clone()),
                package_manager: context.as_ref().and_then(|c| c.package_manager.clone()),
                source: "init".into(),
                context: context.map(|c| serde_json::to_string(&c).unwrap_or_default()).unwrap_or_default(),
                created_at: now.clone(),
                updated_at: now,
            })?;
            let mut o = Outcome::with_data(format!("created {}", dir.display()), json!({ "status": "ok", "project_dir": dir.display().to_string(), "name": a.name.trim(), "git_initialised": git_initialised, "ok": true }));
            for w in warnings { o = o.warn(w); }
            Ok(o)
        },
    )?;

    reg.define::<NoArgs>("project.list", "List known projects")
    .description("Every project devd knows about: the ones it created or imported, the repositories that were indexed, and the folders a site serves even if nobody imported them. One list, so the application, the terminal and an agent all see the same projects. Each row says where the project is, what stack was detected, how it was added, whether the folder is still there, and which sites serve it.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("project.list", "list projects"),
        |ctx, _| {
            let rows = ctx.store.list_stack_projects()?;
            let mut v: Vec<Value> = Vec::new();
            let mut seen: Vec<String> = Vec::new();
            // The sites that serve each project, by the one definition of which project a site is of.
            let sites = ctx.store.list_sites()?;
            let sites_of = |path: &str| -> Vec<String> {
                let want = authz::normalise(Path::new(path));
                sites.iter().filter(|s| devd_core::util::same_folder(&authz::normalise(&s.project_dir()), &want)).map(|s| s.name.clone()).collect()
            };
            for p in &rows {
                let path = authz::normalise(Path::new(&p.path)).display().to_string();
                seen.push(path.clone());
                v.push(json!({
                    "sites": sites_of(&p.path),
                    "path": path,
                    "name": p.name,
                    "stack": p.stack_id,
                    "package_manager": p.package_manager,
                    "source": p.source,
                    "registered": true,
                    "is_repository": Path::new(&p.path).join(".git").exists(),
                    "exists": Path::new(&p.path).is_dir(),
                    "updated_at": p.updated_at,
                }));
            }
            // A repository that was indexed but never imported is still a
            // project the person works on, so it belongs in the same list.
            for r in ctx.store.list_repos()? {
                let path = authz::normalise(Path::new(&r.path)).display().to_string();
                if seen.iter().any(|s| s == &path) {
                    continue;
                }
                v.push(json!({
                    "path": path,
                    "name": r.name,
                    "stack": Value::Null,
                    "package_manager": Value::Null,
                    "source": "repository",
                    "registered": false,
                    "is_repository": true,
                    "exists": Path::new(&r.path).is_dir(),
                    "sites": sites_of(&r.path),
                    "updated_at": r.last_seen_at,
                }));
            }
            // A folder a site serves is a project the person is working on even when it was
            // never imported or indexed - which is the common case for a folder they added
            // through the Sites screen. Without this, the Sites screen would be the only place
            // those projects appeared, and Projects would look like it had lost them.
            let mut by_folder: Vec<(String, Vec<String>)> = Vec::new();
            for s in &sites {
                let folder = authz::normalise(&s.project_dir()).display().to_string();
                match by_folder.iter_mut().find(|(p, _)| *p == folder) {
                    Some((_, names)) => names.push(s.name.clone()),
                    None => by_folder.push((folder, vec![s.name.clone()])),
                }
            }
            for (path, names) in by_folder {
                if seen.iter().any(|s| s == &path) {
                    continue;
                }
                seen.push(path.clone());
                v.push(json!({
                    "path": path,
                    "name": Path::new(&path).file_name().and_then(|n| n.to_str()).unwrap_or(&path),
                    "stack": Value::Null,
                    "package_manager": Value::Null,
                    "source": "site",
                    "registered": false,
                    "is_repository": Path::new(&path).join(".git").exists(),
                    "exists": Path::new(&path).is_dir(),
                    "sites": names,
                    "updated_at": Value::Null,
                }));
            }
            v.sort_by(|a, b| {
                let an = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let bn = b.get("name").and_then(|n| n.as_str()).unwrap_or("");
                an.to_lowercase().cmp(&bn.to_lowercase())
            });
            Ok(Outcome::with_data(format!("{} project(s)", v.len()), json!(v)))
        },
    )?;

    reg.define::<ForgetArgs>("project.forget", "Remove a project from devd")
    .description("Removes a project from devd's list, whether it was imported or indexed as a repository. The folder and everything in it are never touched: this only means devd forgets about it.")
    .tier(Tier::Write)
    .effect(Effect::Write)
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| Ok(Plan::new("project.forget", format!("forget {} (the folder is kept)", a.path))),
        |ctx, a| {
            // Match by folder, not by spelling: a stored path may be `D:\x`, `D:/x` or a different
            // case, and a removal that silently misses the row is reported as "not registered".
            let want = authz::normalise(Path::new(&a.path));
            let mut removed = false;
            for row in ctx.store.list_stack_projects()? {
                if devd_core::util::same_folder(&authz::normalise(Path::new(&row.path)), &want) && ctx.store.delete_stack_project(&row.path)? {
                    removed = true;
                }
            }
            for row in ctx.store.list_repos()? {
                if devd_core::util::same_folder(&authz::normalise(Path::new(&row.path)), &want) && ctx.store.delete_repo(&row.path)? {
                    removed = true;
                }
            }
            let p = want.display().to_string();
            if ctx.store.delete_stack_project(&p)? {
                removed = true;
            }
            if ctx.store.delete_repo(&p)? {
                removed = true;
            }
            if !removed {
                // Nothing was registered, but the folder is still in the project list when a
                // site serves it: that row is the site's, not a project's. Saying "not
                // registered" and leaving the row there is true and no help, so the answer
                // names what keeps it listed and what removes it.
                let serving: Vec<String> = ctx
                    .store
                    .list_sites()?
                    .iter()
                    .filter(|s| devd_core::util::same_folder(&authz::normalise(&s.project_dir()), &want))
                    .map(|s| s.name.clone())
                    .collect();
                if !serving.is_empty() {
                    return Err(devd_core::DevdError::conflict(format!(
                        "{p} is listed because {} serve{} it, not because it was imported. Remove the site with site.remove ({}); the folder is not touched",
                        if serving.len() == 1 { format!("the site {}", serving[0]) } else { format!("the sites {}", serving.join(", ")) },
                        if serving.len() == 1 { "s" } else { "" },
                        serving.join(", "),
                    )));
                }
            }
            Ok(Outcome::ok(if removed {
                format!("forgot {p}; the folder is untouched")
            } else {
                format!("{p} was not registered")
            }))
        },
    )?;

    // -------------------------------------------------------------- tasks
    reg.define::<PathArgs>("project.tasks", "List a project's tasks")
    .description("The workflow commands available in this project - dev, build, test, lint, format, typecheck, install, migrate - from the stack definition and from the project's own package.json/composer.json scripts and Makefile, each with its exact command, risk class (safe, mutating, destructive) and whether it can run now.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("project.tasks", format!("list tasks in {}", a.path)),
        |ctx, a| {
            let r = stacks(ctx);
            let (_, c) = detect_ctx(ctx, &r, &a.path, a.stack.as_deref())?;
            Ok(Outcome::with_data(format!("{} task(s)", c.tasks.len()), serde_json::to_value(&c.tasks)?))
        },
    )?;

    reg.define::<RunTask>("project.run", "Run a project task")
    .description("Runs a task from project.tasks in the project directory with the right executable and package manager. Output is streamed (stack.output events), secrets are removed, and the result carries exit code, duration, output tail and whether the task is safe to retry. Long-running tasks (dev servers) start in the background with a log. Destructive tasks are refused here - use project.run_destructive, which needs a human's approval.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .agent_safe()
    .dry_run()
    .handlers(
        |ctx, a| {
            let r = stacks(ctx);
            let (_, c) = detect_ctx(ctx, &r, &a.path, None)?;
            let t = pick_task(&c, &a.task)?;
            let mut p = Plan::new("project.run", format!("run `{}`", t.command)).step(format!("in {}", a.path));
            if t.risk == Risk::Destructive { p = p.effect("DESTRUCTIVE: refused here; use project.run_destructive"); }
            if t.risk == Risk::Mutating { p = p.effect("changes files or data; not necessarily safe to repeat"); }
            if t.long_running { p = p.effect("starts a background process"); }
            if !t.available { p = p.effect(format!("CANNOT RUN: {}", t.unavailable_reason.clone().unwrap_or_default())); }
            Ok(p.data(serde_json::to_value(t)?))
        },
        |ctx, a| run_task(ctx, a, false),
    )?;

    reg.define::<VerifyArgs>("project.verify", "Run every check the project has")
    .description("Runs the project's own checks in one call: formatting, lint, type check, build and tests, whichever it has, each as its own task from project.tasks, none of them destructive. Returns whether everything passed and, for each check, its command, exit code and the end of its output. Use it before reporting a task done: one call is the proof, and what it returns is recorded as the evidence. A project with no checks says so rather than passing.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .agent_safe()
    .dry_run()
    .handlers(
        |ctx, a| {
            let r = stacks(ctx);
            let (_, c) = detect_ctx(ctx, &r, &a.path, None)?;
            let chosen = checks_of(&c.tasks, a.only.as_deref());
            let mut p = Plan::new("project.verify", format!("run {} check(s) in {}", chosen.len(), a.path));
            for t in &chosen {
                p = p.step(format!("`{}`", t.command));
            }
            if chosen.is_empty() {
                p = p.effect("this project has no checks devd can run");
            }
            Ok(p)
        },
        verify,
    )?;

    reg.define::<RunTask>("project.run_destructive", "Run a destructive project task")
    .description("Runs a task classified as destructive (drops or resets data, deploys, force-pushes, migrate:fresh, db:reset...). An agent may run it when a person approves that exact task in the conversation; the approval covers one run and cannot be reused.")
    .tier(Tier::Destructive)
    .effect(Effect::Data)
    .agent_safe()
    .dry_run()
    .handlers(
        |ctx, a| {
            let r = stacks(ctx);
            let (_, c) = detect_ctx(ctx, &r, &a.path, None)?;
            let t = pick_task(&c, &a.task)?;
            Ok(Plan::new("project.run_destructive", format!("run `{}`", t.command)).step(format!("in {}", a.path)).effect("can destroy data; it cannot be undone by devd").destructive(true).data(serde_json::to_value(t)?))
        },
        |ctx, a| run_task(ctx, a, true),
    )?;

    reg.define::<ExecArgs>("project.exec", "Run a framework command")
    .description("Runs a program from the stack's allow-list (for Laravel: php, composer, vendor/bin/pint...; for Django: python, django-admin...) in the project, with argv - never a shell. Use it for framework commands that are not tasks, such as `php artisan make:model Post` or `python manage.py startapp blog`. Commands containing destructive arguments (migrate:fresh, db:drop, --force...) and interpreter one-liners (php -r, tinker) are refused here: use project.exec_destructive, which a person approves.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .agent_safe()
    .dry_run()
    .handlers(
        |ctx, a| {
            let r = stacks(ctx);
            let (_, c) = detect_ctx(ctx, &r, &a.path, None)?;
            let stack = c.primary.as_deref().and_then(|s| r.stack(s));
            let mut p = Plan::new("project.exec", format!("run `{}`", crate::template::display(&exec::redact_argv(&a.argv)))).step(format!("in {}", a.path));
            if let Some(m) = tasks::is_destructive(stack, &a.argv) { p = p.effect(format!("DESTRUCTIVE ({m}): refused here; use project.exec_destructive, which a person approves")); }
            if let Some(flag) = tasks::inline_code(&a.argv) { p = p.effect(format!("`{flag}` gives an interpreter code to run: refused here; use project.exec_destructive, which a person approves")); }
            Ok(p)
        },
        |ctx, a| exec_cmd(ctx, a, false),
    )?;

    reg.define::<TerminalOpen>("terminal.open", "Open a shell in a folder")
    .description("Starts a shell in a real terminal, kept in devd so its screen can be read by the window and by an agent. Returns the session id that terminal.read, terminal.write, terminal.resize and terminal.close take. Human only: it hands a person an interactive shell.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .handlers(
        |_, a| Ok(Plan::new("terminal.open", format!("open a shell in {}", a.path)).step("a real terminal, owned by this process")),
        |ctx, a| {
            // The folder passes the same fence the file tools use, so a shell
            // cannot be opened somewhere an agent could not read.
            let dir = authz::authorize_dir(ctx, std::path::Path::new(&a.path))?;
            if !dir.is_dir() {
                return Err(DevdError::invalid(format!("{} is not a folder", dir.display())));
            }
            let s = devd_core::terminal_session::registry().open(
                &ctx.actor.label(),
                &dir.display().to_string(),
                a.shell.as_deref(),
                a.cols.unwrap_or(100),
                a.rows.unwrap_or(30),
            )?;
            Ok(Outcome::with_data(format!("Opened terminal {}", s.id), s.describe()))
        },
    )?;

    reg.define::<TerminalId>("terminal.read", "Read what a terminal is showing")
    .description("Returns the visible screen of a terminal as text, with the escape sequences already removed: the last N lines, whether the shell is still running, and its exit code once it has ended. Reading does not consume the output, so two readers see the same thing. An agent may read a terminal it did not open; it may not open one.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| Ok(Plan::new("terminal.read", format!("read {}", a.id))),
        |_, a| {
            let v = devd_core::terminal_session::read_screen(&a.id, a.lines.unwrap_or(200), a.raw.unwrap_or(false))?;
            let n = v["screen"].as_str().map(|s| s.lines().count()).unwrap_or(0);
            Ok(Outcome::with_data(format!("{n} lines"), v))
        },
    )?;

    reg.define::<TerminalWrite>("terminal.write", "Send input to a terminal")
    .description("Types into a terminal, exactly the bytes given: a command is not run until it ends with a newline. Human only, because a shell is where anything can happen and an agent typing into one would be project.exec with no argument to review.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .handlers(
        |_, a| Ok(Plan::new("terminal.write", "type into the terminal").step(format!("{} characters", a.data.chars().count()))),
        |_, a| {
            let s = devd_core::terminal_session::registry().get(&a.id)?;
            s.write(&a.data)?;
            Ok(Outcome::with_data(format!("sent {} characters", a.data.chars().count()), json!({ "id": a.id })))
        },
    )?;

    reg.define::<TerminalResize>("terminal.resize", "Tell a terminal its size")
    .description("Sets the terminal's columns and rows, so a program that draws a screen - a full-screen editor, a progress bar - draws it at the right size. Human only.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .idempotent()
    .handlers(
        |_, a| Ok(Plan::new("terminal.resize", format!("resize to {}x{}", a.cols, a.rows))),
        |_, a| {
            let s = devd_core::terminal_session::registry().get(&a.id)?;
            s.resize(a.cols, a.rows)?;
            Ok(Outcome::with_data(format!("Resized to {} columns by {} rows", a.cols, a.rows), json!({ "id": a.id, "cols": a.cols, "rows": a.rows })))
        },
    )?;

    reg.define::<NoArgs>("terminal.list", "List the terminals this process has open")
    .description("Every terminal this process opened, with its owner, folder, shell, size, whether it is still running and its exit code. Reading this does not open anything.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| Ok(Plan::new("terminal.list", "list terminals")),
        |_, _| {
            let all = devd_core::terminal_session::registry().list();
            Ok(Outcome::with_data(format!("{} terminal(s) open", all.len()), json!({ "terminals": all })))
        },
    )?;

    reg.define::<TerminalId>("terminal.close", "Close a terminal")
    .description("Ends a terminal's shell and the processes it started, and forgets the session. Human only: closing someone else's shell is not an agent's decision.")
    .tier(Tier::Destructive)
    .effect(Effect::Process)
    .human_only()
    .handlers(
        |_, a| Ok(Plan::new("terminal.close", format!("close {}", a.id)).effect("ends the shell and everything it started").destructive(true)),
        |_, a| {
            devd_core::terminal_session::registry().close(&a.id)?;
            Ok(Outcome::with_data(format!("closed {}", a.id), json!({ "id": a.id })))
        },
    )?;

    // A terminal *inside devd*. This used to hand the folder to the operating
    // system's own terminal and report that it had opened one, which was true on
    // a desktop and silently false from a service, where there is no desktop to
    // open it on. It is also the wrong act now that devd has a terminal of its
    // own: the shell should be the one a person can see, and the one an agent can
    // read, rather than a window devd cannot see into.
    reg.define::<TerminalOpen>("project.terminal", "Open a terminal in a project")
    .description("Starts a shell in a real terminal inside devd, in the project folder, with the runtimes the project is pinned to (and the devd command) first on PATH. Returns the terminal session id, which terminal.read, terminal.write, terminal.resize and terminal.close take. Human only: it hands a person an interactive shell.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .handlers(
        |_, a| Ok(Plan::new("project.terminal", format!("open a terminal in {}", a.path)).step("a shell inside devd, on the project's pinned runtimes")),
        |ctx, a| {
            let dir = crate::authz::authorize_dir(ctx, std::path::Path::new(&a.path))?;
            if !dir.is_dir() {
                return Err(DevdError::invalid(format!("{} is not a folder", dir.display())));
            }
            let s = devd_core::terminal_session::registry().open(
                &ctx.actor.label(),
                &dir.display().to_string(),
                a.shell.as_deref(),
                a.cols.unwrap_or(100),
                a.rows.unwrap_or(30),
            )?;
            Ok(Outcome::with_data(format!("Opened terminal {}", s.id), s.describe()))
        },
    )?;

    // The operating system's own window stays available, under a name that says
    // so. It is the escape hatch for a person who wants their shell of choice, not
    // the way devd opens a terminal.
    reg.define::<PathArgs>("project.terminal_external", "Open the system's own terminal")
    .description("Opens the operating system's own terminal window in the project folder, with the project's pinned runtimes (and the devd command) first on PATH. This leaves devd: the shell is not visible in the window and an agent cannot read it. Use project.terminal for a shell devd can see. Human only.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .handlers(
        |_, a| Ok(Plan::new("project.terminal_external", format!("open the system terminal in {}", a.path)).step("pinned runtimes and devd first on PATH")),
        |ctx, a| {
            let msg = crate::terminal::open(ctx, std::path::Path::new(&a.path))?;
            Ok(Outcome::with_data(msg, json!({ "path": a.path })))
        },
    )?;

    reg.define::<ExecArgs>("project.exec_destructive", "Run a destructive framework command")
    .description("Like project.exec for commands that can destroy data, and for interpreter one-liners such as `php -r` or `php artisan tinker` that the safe path refuses. An agent may run it when a person approves that exact command in the conversation; the approval covers one run and cannot be reused.")
    .tier(Tier::Destructive)
    .effect(Effect::Data)
    .agent_safe()
    .dry_run()
    .handlers(
        |_, a| {
            let mut p = Plan::new("project.exec_destructive", format!("run `{}`", crate::template::display(&exec::redact_argv(&a.argv)))).step(format!("in {}", a.path)).effect("can destroy data, or run code devd cannot inspect").destructive(true);
            if let Some(flag) = tasks::inline_code(&a.argv) { p = p.effect(format!("gives `{flag}` an interpreter code to run")); }
            Ok(p)
        },
        |ctx, a| exec_cmd(ctx, a, true),
    )?;

    reg.define::<NoArgs>("task.list", "List background tasks")
        .description(
            "Dev servers and other long-running tasks devd started, with pid, state and log path.",
        )
        .tier(Tier::Read)
        .effect(Effect::Read)
        .agent_safe()
        .dry_run()
        .idempotent()
        .handlers(
            |_, _| read_plan("task.list", "list background tasks"),
            |_, _| {
                let v = tasks::background();
                Ok(Outcome::with_data(
                    format!("{} background task(s)", v.len()),
                    json!(v),
                ))
            },
        )?;

    reg.define::<ProcArgs>("task.stop", "Stop a background task")
        .description("Stops a background task and everything it started.")
        .tier(Tier::Exec)
        .effect(Effect::Process)
        .agent_safe()
        .dry_run()
        .idempotent()
        .handlers(
            |_, a| Ok(Plan::new("task.stop", format!("stop {}", a.name))),
            |_, a| {
                let r = tasks::stop(&a.name)?;
                Ok(Outcome::ok(match r {
                    Some(_) => format!("stopped {}", a.name),
                    None => format!("{} was not running", a.name),
                }))
            },
        )?;

    reg.define::<ProcArgs>("task.logs", "Read a background task's log")
        .description("The last lines of a background task's output, with secrets removed.")
        .tier(Tier::Read)
        .effect(Effect::Read)
        .agent_safe()
        .dry_run()
        .idempotent()
        .handlers(
            |_, a| read_plan("task.logs", format!("read the log of {}", a.name)),
            |_, a| {
                let procs = devd_core::process::shared().list();
                let p = procs.iter().find(|p| p.name == a.name).ok_or_else(|| {
                    DevdError::not_found(format!("no background task `{}`", a.name))
                })?;
                let lines = devd_core::process::shared()
                    .tail_log(Path::new(&p.log_path), a.lines.unwrap_or(200).min(2000))?;
                let lines: Vec<String> = lines.iter().map(|l| exec::redact_line(l)).collect();
                Ok(Outcome::with_data(
                    format!("{} line(s)", lines.len()),
                    json!({"running": p.running, "exit_code": p.exit_code, "lines": lines}),
                ))
            },
        )?;

    reg.define::<RunIdArgs>("stacks.cancel", "Cancel a running operation")
    .description("Stops a project.init, project.run or toolchain operation that is in progress, killing the whole process tree.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| Ok(Plan::new("stacks.cancel", format!("cancel run {}", a.run_id))),
        |_, a| {
            let did = runs::cancel(&a.run_id);
            Ok(Outcome::ok(if did { "cancellation requested".to_string() } else { "that run is not in progress".to_string() }))
        },
    )?;

    reg.define::<RunsArgs>("stacks.runs", "Execution history")
    .description("Recent initialisations, tasks and toolchain changes with their redacted commands, outcome and duration.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("stacks.runs", "list history"),
        |ctx, a| {
            let rows = ctx.store.list_stack_runs(a.subject.as_deref(), a.limit.unwrap_or(30).clamp(1, 200))?;
            Ok(Outcome::with_data(format!("{} run(s)", rows.len()), serde_json::to_value(rows)?))
        },
    )?;

    reg.define::<LogArgs>("stacks.log", "Read a run's output")
    .description("The last lines of the output log of a run, with secrets removed. Works while the run is in progress.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("stacks.log", format!("read the log of {}", a.run_id)),
        |ctx, a| {
            if !a.run_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(DevdError::invalid("invalid run id"));
            }
            let dir = ctx.paths.logs().join("stacks");
            let mut text = None;
            for prefix in ["init", "task", "toolchain"] {
                if let Ok(t) = std::fs::read_to_string(dir.join(format!("{prefix}-{}.log", a.run_id))) { text = Some(t); break; }
            }
            let text = text.ok_or_else(|| DevdError::not_found(format!("no log for run {}", a.run_id)))?;
            let mut lines: Vec<String> = text.lines().map(exec::redact_line).collect();
            let n = a.lines.unwrap_or(200).min(5000);
            if lines.len() > n { lines.drain(0..lines.len() - n); }
            Ok(Outcome::with_data(format!("{} line(s)", lines.len()), json!({"running": runs::active().contains(&a.run_id), "lines": lines})))
        },
    )?;

    // -------------------------------------------------------------- toolchain
    reg.define::<ToolListArgs>("toolchain.list", "List tools and services")
    .description("Every tool in the catalogue (Git, Node.js and its package managers, PHP, Composer, Python, Ruby, Go, Java, .NET, Rust, MySQL, MariaDB, PostgreSQL, Redis, SQLite, Docker, GitHub CLI, adb, the Android SDK, Expo/EAS and utilities) with a live probe: installed, version, path, whether it is below the supported minimum, and for services whether the port answers and the health check passes. Also returns the host: OS, package managers found, whether devd has root or passwordless sudo.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("toolchain.list", "probe the toolchain"),
        |ctx, a| {
            // Probing every tool runs every tool; concurrent callers share one probe and
            // the answer is kept until something is installed or removed.
            let all = devd_core::memo::cached("toolchain.list", std::time::Duration::from_secs(30), || {
                let r = stacks(ctx);
                let (host, views) = toolchain::overview(ctx, &r);
                Ok(json!({"host": host, "tools": views}))
            })?;
            let tools: Vec<Value> = all["tools"].as_array().cloned().unwrap_or_default().into_iter()
                .filter(|v| a.category.as_ref().map(|c| v["tool"]["category"].as_str() == Some(c.as_str())).unwrap_or(true))
                .collect();
            let installed = tools.iter().filter(|v| v["status"]["installed"].as_bool().unwrap_or(false)).count();
            Ok(Outcome::with_data(format!("{installed} of {} installed", tools.len()), json!({"host": all["host"], "tools": tools})))
        },
    )?;

    reg.define::<CheckArgs>("toolchain.check", "Check a stack's prerequisites")
    .description("Whether the installed tools satisfy a stack and framework version: each requirement is ok, missing, too_old or too_new, with the fix.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("toolchain.check", format!("check prerequisites of {}", a.stack)),
        |ctx, a| {
            let r = stacks(ctx);
            let req = InitRequest { stack: a.stack.clone(), name: "sample-app".into(), version: a.version.clone(), package_manager: a.package_manager.clone(), ..Default::default() };
            let p = init::plan(ctx, &r, &req)?;
            let bad = p.prerequisites.iter().filter(|q| q.status != "ok").count();
            Ok(Outcome::with_data(if bad == 0 { "all prerequisites satisfied".to_string() } else { format!("{bad} prerequisite(s) not satisfied") }, serde_json::to_value(&p.prerequisites)?))
        },
    )?;

    reg.define::<ToolPlanArgs>("toolchain.plan", "Plan a tool install or removal")
    .description("Exactly what installing or removing a tool would do on this machine: the package manager chosen, the commands, whether administrator rights are needed, the trust model of the source, upgrade notes, and blockers that stop it being automated here.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("toolchain.plan", format!("plan {}", a.tool)),
        |ctx, a| {
            let r = stacks(ctx);
            let p = toolchain::plan(ctx, &r, &a.tool, a.action.as_deref().unwrap_or("install"))?;
            Ok(Outcome::with_data(if p.blockers.is_empty() { "can be automated".to_string() } else { p.blockers[0].clone() }, serde_json::to_value(&p)?))
        },
    )?;

    for (id, action, summary) in [
        ("toolchain.install", "install", "Install a tool"),
        ("toolchain.remove", "remove", "Remove a tool"),
    ] {
        let desc = if action == "install" {
            "Installs a tool through the host's package manager or a digest-verified devd runtime download. Already-installed tools are not reinstalled. The result is verified by running the tool, not by trusting an exit code. Needs approval; privileged installs run through `sudo -n` or root only, and are refused with the exact command when neither is available."
        } else {
            "Removes a tool through the package manager that installs it. Data directories (databases!) are never deleted. Needs approval."
        };
        reg.define::<ToolArgs>(id, summary)
            .description(desc)
            .tier(Tier::Admin)
            .effect(Effect::System)
            .agent_safe()
            .dry_run()
            .handlers(
                move |ctx, a| {
                    let r = stacks(ctx);
                    let p = toolchain::plan(ctx, &r, &a.tool, action)?;
                    let mut plan = Plan::new(
                        if action == "install" {
                            "toolchain.install"
                        } else {
                            "toolchain.remove"
                        },
                        format!("{action} {}", a.tool),
                    );
                    for d in &p.display {
                        plan = plan.step(d.clone());
                    }
                    if p.privileged {
                        plan = plan.effect("needs administrator rights");
                    }
                    if cfg!(windows) && p.manager.as_deref() == Some("winget") {
                        plan = plan.effect("Windows may ask for administrator approval (UAC)");
                    }
                    if let Some(v) = &p.already_installed {
                        plan = plan.effect(format!("already installed ({v}); nothing will change"));
                    }
                    for b in &p.blockers {
                        plan = plan.effect(format!("BLOCKED: {b}"));
                    }
                    plan = plan.effect(format!("source: {}", p.trust)).approval(true);
                    Ok(plan.data(serde_json::to_value(&p)?))
                },
                move |ctx, a| {
                    let r = stacks(ctx);
                    let p = toolchain::plan(ctx, &r, &a.tool, action)?;
                    if action == "install" {
                        if let Some(v) = &p.already_installed {
                            return Ok(Outcome::with_data(
                                format!("Already installed: {} ({v})", a.tool),
                                serde_json::to_value(&p)?,
                            ));
                        }
                    }
                    let run_id = devd_core::util::new_id();
                    let cancel = runs::register(&run_id);
                    let res = toolchain::apply(ctx, &r, &p, &cancel);
                    runs::finish(&run_id);
                    let change = res?;
                    let mut o = Outcome::with_data(
                        if change.verified {
                            format!(
                                "{action}ed {} (verified: {})",
                                a.tool,
                                change
                                    .after
                                    .version
                                    .clone()
                                    .unwrap_or_else(|| "present".into())
                            )
                            .replace("removeed", "removed")
                        } else {
                            format!(
                                "{action} finished but {} is not in the expected state",
                                a.tool
                            )
                        },
                        serde_json::to_value(&change)?,
                    );
                    o.ok = change.verified;
                    for n in &change.notes {
                        o = o.warn(n.clone());
                    }
                    Ok(o)
                },
            )?;
    }

    reg.define::<NoArgs>("services.inventory", "Services found on this machine")
    .description("Every database and service devd knows (MySQL, MariaDB, PostgreSQL, Redis, Docker): whether it is installed, whether it is actually answering (a detected service is never called healthy), who holds its port, which of your projects need it, what you decided about it, the one recommended next step and every option with its risk. Changes nothing.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("services.inventory", "inspect the services on this machine"),
        |ctx, _| {
            let r = stacks(ctx);
            // Probing every service opens ports and asks the process table; the
            // answer is shared for a few seconds and discarded by any change.
            let v = devd_core::memo::cached(
                "services.inventory",
                std::time::Duration::from_secs(30),
                || reconcile::inventory(ctx, &r),
            )?;
            let n = v["services"].as_array().map(|a| a.len()).unwrap_or(0);
            let ready = v["services"].as_array().map(|a| a.iter().filter(|s| s["status"] == "ready").count()).unwrap_or(0);
            Ok(Outcome::with_data(format!("{ready} of {n} services ready"), v))
        },
    )?;

    reg.define::<DecideService>("services.decide", "Decide how devd treats a service")
    .description("Records whether devd should adopt an existing service (use and control it as it is), only observe it, treat an instance you run yourself as the project's service, or ignore it. Records a decision only: nothing is installed, stopped, replaced or reconfigured, and data is never touched. Use clear=true to forget the decision.")
    .tier(Tier::Write)
    .effect(Effect::Write)
    .agent_safe()
    .agent_needs_approval()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| {
            if !a.clear.unwrap_or(false) && !reconcile::MODES.contains(&a.mode.as_deref().unwrap_or("")) { return Err(DevdError::invalid("mode must be adopt, observe, external or ignore")); }
            Ok(Plan::new("services.decide", format!("{} {}", if a.clear.unwrap_or(false) { "forget the decision about".to_string() } else { format!("record `{}` for", a.mode.clone().unwrap_or_default()) }, a.tool)).effect("no installation, process or data is changed"))
        },
        |ctx, a| {
            let r = stacks(ctx);
            let t = r.tool(&a.tool).ok_or_else(|| DevdError::not_found(format!("no tool `{}`", a.tool)))?;
            if t.service.is_none() { return Err(DevdError::unsupported(format!("{} is not a service", t.name))); }
            if a.clear.unwrap_or(false) {
                ctx.store.clear_service_decision(&a.tool)?;
                return Ok(Outcome::ok(format!("Forgot the decision about {}", t.name)));
            }
            let mode = a.mode.clone().unwrap_or_default();
            if !reconcile::MODES.contains(&mode.as_str()) { return Err(DevdError::invalid("mode must be adopt, observe, external or ignore")); }
            if mode == "external" && a.port.is_none() { return Err(DevdError::invalid("external needs the port your instance listens on")); }
            ctx.store.set_service_decision(&a.tool, &mode, a.port.map(|p| p as i64), a.note.as_deref(), &ctx.actor.label())?;
            Ok(Outcome::ok(format!("Decision for {}: {mode}", t.name)))
        },
    )?;

    reg.define::<ToolArgs>("toolchain.status", "Service status")
    .description("State of a service tool: installed, listening, healthy, which unit controls it, port conflicts, data and log locations and its security defaults.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("toolchain.status", format!("check {}", a.tool)),
        |ctx, a| {
            let r = stacks(ctx);
            let t = r.tool(&a.tool).ok_or_else(|| DevdError::not_found(format!("no tool `{}`", a.tool)))?;
            let host = Host::detect();
            let st = t.probe(&toolchain::managed_dirs(ctx));
            let s = t.service_state(&host, &st).ok_or_else(|| DevdError::unsupported(format!("{} is not a service", t.name)))?;
            Ok(Outcome::with_data(s.detail.clone(), serde_json::to_value(&s)?))
        },
    )?;

    reg.define::<ServiceArgs>("toolchain.service", "Start, stop or restart a service")
    .description("Controls a database or other service through systemd/service (privileged) or, where the host has no service manager, the tool's own daemon mode. Waits until the port answers and the health check passes, or until it has really stopped - a zero exit code from the service manager is not accepted as proof. Refuses to start when another program holds the port.")
    .tier(Tier::Admin)
    .effect(Effect::Process)
    .agent_safe()
    .dry_run()
    .handlers(
        |ctx, a| {
            if !["start", "stop", "restart"].contains(&a.action.as_str()) { return Err(DevdError::invalid("action must be start, stop or restart")); }
            let r = stacks(ctx);
            let t = r.tool(&a.tool).ok_or_else(|| DevdError::not_found(format!("no tool `{}`", a.tool)))?;
            let host = Host::detect();
            let st = t.probe(&toolchain::managed_dirs(ctx));
            let s = t.service_state(&host, &st).ok_or_else(|| DevdError::unsupported(format!("{} is not a service", t.name)))?;
            let mut p = Plan::new("toolchain.service", format!("{} {}", a.action, t.name)).approval(true);
            match t.service_command(&a.action, &host, &s) {
                Ok((argv, priv_)) => { p = p.step(crate::template::display(&argv)); if priv_ { p = p.effect("needs administrator rights"); } }
                Err(e) => p = p.effect(format!("BLOCKED: {e}")),
            }
            if let Some(who) = &s.port_conflict { p = p.effect(format!("port {} is held by `{who}`", s.port)); }
            Ok(p.data(serde_json::to_value(&s)?))
        },
        |ctx, a| {
            if !["start", "stop", "restart"].contains(&a.action.as_str()) { return Err(DevdError::invalid("action must be start, stop or restart")); }
            let r = stacks(ctx);
            {
                if let Err(why) = reconcile::control_allowed(ctx, &a.tool) { return Err(DevdError::conflict(why)); }
            }
            let s = toolchain::control(ctx, &r, &a.tool, &a.action)?;
            Ok(Outcome::with_data(s.detail.clone(), serde_json::to_value(&s)?))
        },
    )?;

    reg.define::<ToolArgs>("toolchain.logs", "Service logs")
        .description("Recent log lines for a service, where the host's journal can provide them.")
        .tier(Tier::Read)
        .effect(Effect::Read)
        .agent_safe()
        .dry_run()
        .idempotent()
        .handlers(
            |_, a| read_plan("toolchain.logs", format!("read logs of {}", a.tool)),
            |ctx, a| {
                let r = stacks(ctx);
                let lines: Vec<String> = toolchain::service_logs(ctx, &r, &a.tool)?;
                Ok(Outcome::with_data(
                    format!("{} line(s)", lines.len()),
                    json!({"lines": lines}),
                ))
            },
        )?;

    reg.define::<NoArgs>("toolchain.devices", "Connected Android devices")
    .description("Devices and emulators visible to adb, with their state. Starts the adb server if needed.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("toolchain.devices", "list adb devices"),
        |ctx, _| {
            let r = stacks(ctx);
            let adb = r.tool("adb").map(|t| t.probe(&toolchain::managed_dirs(ctx)));
            if !adb.as_ref().map(|a| a.installed).unwrap_or(false) {
                return Err(DevdError::conflict("adb is not installed; install it with toolchain.install { tool: \"adb\" }"));
            }
            let res = exec::run_streaming(
                &exec::RunSpec { argv: vec!["adb".into(), "devices".into(), "-l".into()], cwd: std::env::temp_dir(), env: vec![], extra_path: toolchain::managed_dirs(ctx), timeout: Some(std::time::Duration::from_secs(30)) },
                &AtomicBool::new(false), None, &mut |_| {})?;
            let devices: Vec<Value> = res.tail.iter()
                .filter(|l| !l.starts_with("List of devices") && !l.starts_with('*') && !l.trim().is_empty())
                .map(|l| {
                    let mut it = l.split_whitespace();
                    let serial = it.next().unwrap_or_default();
                    let state = it.next().unwrap_or_default();
                    let extra: Vec<String> = it.map(|s| s.to_string()).collect();
                    json!({"serial": serial, "state": state, "details": extra, "usable": state == "device", "note": match state { "unauthorized" => "accept the debugging prompt on the device", "offline" => "reconnect the device", _ => "" }})
                }).collect();
            Ok(Outcome::with_data(format!("{} device(s)", devices.len()), json!(devices)))
        },
    )?;

    reg.define::<DeviceShot>("device.screenshot", "Screenshot an Android device")
    .description("Captures the screen of an Android device or emulator as a PNG, stores it in devd's uploads, and returns its path. The device is named by the serial from toolchain.devices. This is a person's view of their device, so only a person can call it.")
    .tier(Tier::Exec)
    .effect(Effect::Write)
    .human_only()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("device.screenshot", format!("capture the screen of {}", a.serial)),
        |ctx, a| {
            let r = stacks(ctx);
            let adb = r.tool("adb").map(|t| t.probe(&toolchain::managed_dirs(ctx)));
            if !adb.as_ref().map(|a| a.installed).unwrap_or(false) {
                return Err(DevdError::conflict("adb is not installed; install it with toolchain.install { tool: \"adb\" }"));
            }
            let dirs = toolchain::managed_dirs(ctx);
            let remote = "/sdcard/devd-screen.png";
            let uploads = ctx.paths.root().join("uploads");
            std::fs::create_dir_all(&uploads)?;
            let local = uploads.join(device_shot_name(&a.serial));
            let run = |args: &[&str]| -> Result<exec::RunResult> {
                let argv = args.iter().map(|s| s.to_string()).collect();
                exec::run_streaming(
                    &exec::RunSpec {
                        argv,
                        cwd: std::env::temp_dir(),
                        env: vec![],
                        extra_path: dirs.clone(),
                        timeout: Some(std::time::Duration::from_secs(30)),
                    },
                    &AtomicBool::new(false),
                    None,
                    &mut |_| {},
                )
            };
            let shot = run(&["adb", "-s", &a.serial, "shell", "screencap", "-p", remote])?;
            if !shot.ok {
                return Err(DevdError::invalid(format!(
                    "adb could not capture the screen of {}: {}",
                    a.serial,
                    shot.tail.last().cloned().unwrap_or_else(|| "no output".into())
                )));
            }
            let path = local.display().to_string();
            let pulled = run(&["adb", "-s", &a.serial, "pull", remote, &path])?;
            if !pulled.ok {
                return Err(DevdError::invalid(format!(
                    "adb could not fetch the screenshot from {}: {}",
                    a.serial,
                    pulled.tail.last().cloned().unwrap_or_else(|| "no output".into())
                )));
            }
            let _ = run(&["adb", "-s", &a.serial, "shell", "rm", "-f", remote]);
            let bytes = std::fs::read(&local)?;
            if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                let _ = std::fs::remove_file(&local);
                return Err(DevdError::invalid("the device did not return a PNG"));
            }
            if bytes.len() > 32 * 1024 * 1024 {
                let _ = std::fs::remove_file(&local);
                return Err(DevdError::invalid("the screenshot is larger than 32 MB"));
            }
            Ok(Outcome::with_data(
                format!("captured {} bytes", bytes.len()),
                json!({"path": path, "bytes": bytes.len(), "serial": a.serial}),
            ))
        },
    )?;

    reg.define::<DeviceTap>("device.tap", "Tap an Android device")
    .description("Sends one tap at a point in the device's own pixels, through adb. This is a person's input to their own phone or emulator, so only a person can call it; an agent cannot drive a device screen. No text or key events are sent.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("device.tap", format!("tap {} at {},{}", a.serial, a.x, a.y)),
        |ctx, a| {
            let r = stacks(ctx);
            let adb = r.tool("adb").map(|t| t.probe(&toolchain::managed_dirs(ctx)));
            if !adb.as_ref().map(|a| a.installed).unwrap_or(false) {
                return Err(DevdError::conflict("adb is not installed; install it with toolchain.install { tool: \"adb\" }"));
            }
            let res = exec::run_streaming(
                &exec::RunSpec {
                    argv: vec![
                        "adb".into(),
                        "-s".into(),
                        a.serial.clone(),
                        "shell".into(),
                        "input".into(),
                        "tap".into(),
                        a.x.to_string(),
                        a.y.to_string(),
                    ],
                    cwd: std::env::temp_dir(),
                    env: vec![],
                    extra_path: toolchain::managed_dirs(ctx),
                    timeout: Some(std::time::Duration::from_secs(20)),
                },
                &AtomicBool::new(false),
                None,
                &mut |_| {},
            )?;
            if !res.ok {
                return Err(DevdError::invalid(format!(
                    "adb could not tap {}: {}",
                    a.serial,
                    res.tail.last().cloned().unwrap_or_else(|| "no output".into())
                )));
            }
            Ok(Outcome::with_data(
                format!("tapped {},{}", a.x, a.y),
                json!({"serial": a.serial, "x": a.x, "y": a.y}),
            ))
        },
    )?;

    reg.define::<DeviceText>("device.text", "Type on an Android device")
    .description("Types a word or sentence on the focused field of an Android device through adb. Spaces become %s, and newlines or control characters are refused. This is a person's input to their own device, so only a person can call it; an agent cannot type on a device screen.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("device.text", format!("type {} character(s) on {}", a.text.chars().count(), a.serial)),
        |ctx, a| {
            let r = stacks(ctx);
            let adb = r.tool("adb").map(|t| t.probe(&toolchain::managed_dirs(ctx)));
            if !adb.as_ref().map(|a| a.installed).unwrap_or(false) {
                return Err(DevdError::conflict("adb is not installed; install it with toolchain.install { tool: \"adb\" }"));
            }
            let arg = device_text_arg(&a.text)?;
            let res = exec::run_streaming(
                &exec::RunSpec {
                    argv: vec![
                        "adb".into(),
                        "-s".into(),
                        a.serial.clone(),
                        "shell".into(),
                        "input".into(),
                        "text".into(),
                        arg,
                    ],
                    cwd: std::env::temp_dir(),
                    env: vec![],
                    extra_path: toolchain::managed_dirs(ctx),
                    timeout: Some(std::time::Duration::from_secs(20)),
                },
                &AtomicBool::new(false),
                None,
                &mut |_| {},
            )?;
            if !res.ok {
                return Err(DevdError::invalid(format!(
                    "adb could not type on {}: {}",
                    a.serial,
                    res.tail.last().cloned().unwrap_or_else(|| "no output".into())
                )));
            }
            Ok(Outcome::with_data(
                format!("typed {} character(s)", a.text.chars().count()),
                json!({"serial": a.serial, "characters": a.text.chars().count()}),
            ))
        },
    )?;

    reg.define::<DeviceKey>("device.key", "Press a key on an Android device")
    .description("Presses one named key (back, home, enter, tab, delete, escape, up, down, left, right, space) on an Android device through adb. This is a person's input to their own device, so only a person can call it; an agent cannot press keys on a device screen.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("device.key", format!("press {} on {}", a.key, a.serial)),
        |ctx, a| {
            let r = stacks(ctx);
            let adb = r.tool("adb").map(|t| t.probe(&toolchain::managed_dirs(ctx)));
            if !adb.as_ref().map(|a| a.installed).unwrap_or(false) {
                return Err(DevdError::conflict("adb is not installed; install it with toolchain.install { tool: \"adb\" }"));
            }
            let code = device_key_code(&a.key).ok_or_else(|| {
                DevdError::invalid(format!(
                    "`{}` is not a key device.key sends; use back, home, enter, tab, delete, escape, up, down, left, right or space",
                    a.key
                ))
            })?;
            let res = exec::run_streaming(
                &exec::RunSpec {
                    argv: vec![
                        "adb".into(),
                        "-s".into(),
                        a.serial.clone(),
                        "shell".into(),
                        "input".into(),
                        "keyevent".into(),
                        code.to_string(),
                    ],
                    cwd: std::env::temp_dir(),
                    env: vec![],
                    extra_path: toolchain::managed_dirs(ctx),
                    timeout: Some(std::time::Duration::from_secs(20)),
                },
                &AtomicBool::new(false),
                None,
                &mut |_| {},
            )?;
            if !res.ok {
                return Err(DevdError::invalid(format!(
                    "adb could not press {} on {}: {}",
                    a.key,
                    a.serial,
                    res.tail.last().cloned().unwrap_or_else(|| "no output".into())
                )));
            }
            Ok(Outcome::with_data(
                format!("pressed {}", a.key),
                json!({"serial": a.serial, "key": a.key, "code": code}),
            ))
        },
    )?;

    reg.define::<DeviceSwipe>("device.swipe", "Swipe on an Android device")
    .description("Sends one swipe between two points in the device's own pixels, through adb. The pane uses it for a scroll wheel; a person's input to their own device, so only a person can call it. The duration is bounded so a stuck gesture cannot pin the device.")
    .tier(Tier::Exec)
    .effect(Effect::Process)
    .human_only()
    .dry_run()
    .idempotent()
    .handlers(
        |_, a| read_plan("device.swipe", format!("swipe {} from {},{} to {},{}", a.serial, a.x1, a.y1, a.x2, a.y2)),
        |ctx, a| {
            let r = stacks(ctx);
            let adb = r.tool("adb").map(|t| t.probe(&toolchain::managed_dirs(ctx)));
            if !adb.as_ref().map(|a| a.installed).unwrap_or(false) {
                return Err(DevdError::conflict("adb is not installed; install it with toolchain.install { tool: \"adb\" }"));
            }
            let duration = a.duration_ms.unwrap_or(120).clamp(30, 2_000);
            let res = exec::run_streaming(
                &exec::RunSpec {
                    argv: vec![
                        "adb".into(),
                        "-s".into(),
                        a.serial.clone(),
                        "shell".into(),
                        "input".into(),
                        "swipe".into(),
                        a.x1.to_string(),
                        a.y1.to_string(),
                        a.x2.to_string(),
                        a.y2.to_string(),
                        duration.to_string(),
                    ],
                    cwd: std::env::temp_dir(),
                    env: vec![],
                    extra_path: toolchain::managed_dirs(ctx),
                    timeout: Some(std::time::Duration::from_secs(20)),
                },
                &AtomicBool::new(false),
                None,
                &mut |_| {},
            )?;
            if !res.ok {
                return Err(DevdError::invalid(format!(
                    "adb could not swipe on {}: {}",
                    a.serial,
                    res.tail.last().cloned().unwrap_or_else(|| "no output".into())
                )));
            }
            Ok(Outcome::with_data(
                format!("swiped {},{} → {},{}", a.x1, a.y1, a.x2, a.y2),
                json!({"serial": a.serial, "x1": a.x1, "y1": a.y1, "x2": a.x2, "y2": a.y2, "duration_ms": duration}),
            ))
        },
    )?;

    reg.define::<NoArgs>("toolchain.eas_projects", "Expo projects linked to this machine")
    .description("The Expo projects this machine is signed in to, with the slug and the account that owns them. Needs the EAS CLI and an Expo account; if EAS is not signed in it says so rather than guessing.")
    .tier(Tier::Read)
    .effect(Effect::Read)
    .agent_safe()
    .dry_run()
    .idempotent()
    .handlers(
        |_, _| read_plan("toolchain.eas_projects", "list Expo projects"),
        |ctx, _| {
            let r = stacks(ctx);
            let eas = r.tool("eas-cli").map(|t| t.probe(&toolchain::managed_dirs(ctx)));
            if !eas.as_ref().map(|e| e.installed).unwrap_or(false) {
                return Err(DevdError::conflict("the EAS CLI is not installed; install it with toolchain.install { tool: \"eas-cli\" }"));
            }
            let res = exec::run_streaming(
                &exec::RunSpec { argv: vec!["eas".into(), "project:list".into(), "--json".into(), "--non-interactive".into()], cwd: std::env::temp_dir(), env: vec![], extra_path: toolchain::managed_dirs(ctx), timeout: Some(std::time::Duration::from_secs(60)) },
                &AtomicBool::new(false), None, &mut |_| {})?;
            let text = res.tail.join("\n");
            // EAS answers with JSON when it can and with a sentence when it
            // cannot. Both are reported; neither is invented.
            let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
            let projects: Vec<Value> = match &parsed {
                serde_json::Value::Array(items) => items
                    .iter()
                    .map(|p| json!({
                        "slug": p.get("slug").and_then(|v| v.as_str()).unwrap_or_default(),
                        "name": p.get("name").and_then(|v| v.as_str()).unwrap_or_default(),
                        "owner": p.get("ownerAccount").and_then(|v| v.as_str()).unwrap_or_default(),
                    }))
                    .collect(),
                _ => Vec::new(),
            };
            if projects.is_empty() {
                return Ok(Outcome::with_data(
                    String::from("no Expo projects"),
                    json!({ "projects": [], "message": devd_core::util::truncate(text.trim(), 400), "signed_in": false }),
                ));
            }
            Ok(Outcome::with_data(
                format!("{} Expo project(s)", projects.len()),
                json!({ "projects": projects, "signed_in": true }),
            ))
        },
    )?;

    Ok(())
}

fn run_task(ctx: &Ctx, a: &RunTask, destructive: bool) -> Result<Outcome> {
    let r = stacks(ctx);
    let (dir, c) = detect_ctx(ctx, &r, &a.path, None)?;
    let t = pick_task(&c, &a.task)?;
    if t.risk == Risk::Destructive && !destructive {
        return Err(DevdError::denied(format!(
            "`{}` can destroy data. Use project.run_destructive, which needs a human's approval.",
            t.command
        )));
    }
    if t.risk != Risk::Destructive && destructive {
        return Err(DevdError::invalid(
            "that task is not destructive; use project.run",
        ));
    }
    let v = tasks::run(ctx, &dir, t, &a.args, a)?;
    let mut o;
    if v.get("mode").and_then(|m| m.as_str()) == Some("background") {
        o = Outcome::with_data(format!("started `{}` in the background", t.command), v);
    } else {
        let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
        let code = v.get("exit_code").cloned().unwrap_or(Value::Null);
        o = Outcome::with_data(
            if ok {
                format!("`{}` succeeded", t.command)
            } else if v["timed_out"].as_bool() == Some(true) {
                format!("`{}` timed out", t.command)
            } else if v["cancelled"].as_bool() == Some(true) {
                format!("`{}` was cancelled", t.command)
            } else {
                format!("`{}` failed with exit code {}", t.command, code)
            },
            v,
        );
        o.ok = ok;
        if !ok {
            if let Some(h) = install_hint(&dir) {
                o = o.warn(h);
            }
        }
    }
    Ok(o)
}

/// Arguments to `project.verify`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct VerifyArgs {
    /// Project directory.
    pub path: String,
    /// Only these checks, by task id (`test`, `lint`). Omit to run every check the project has.
    #[serde(default)]
    pub only: Option<Vec<String>>,
    /// Seconds each check may take (default 600).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// The order checks run in: cheap and fast first, so a typo does not wait for the whole test suite.
const CHECK_ORDER: &[&str] = &[
    "format-check",
    "fmt-check",
    "lint",
    "typecheck",
    "check",
    "compile",
    "build",
    "test",
    "tests",
    "verify",
    "ci",
];

/// The checks among a project's tasks: safe, finite and runnable now, in the order they should run, one per kind.
fn checks_of(tasks: &[tasks::TaskInfo], only: Option<&[String]>) -> Vec<tasks::TaskInfo> {
    let wanted = |id: &str| {
        only.map(|o| o.iter().any(|w| w.eq_ignore_ascii_case(id)))
            .unwrap_or(true)
    };
    let mut out: Vec<tasks::TaskInfo> = Vec::new();
    for id in CHECK_ORDER {
        let Some(t) = tasks.iter().find(|t| t.id.eq_ignore_ascii_case(id)) else {
            continue;
        };
        if t.risk != Risk::Safe || t.long_running || !t.available || !wanted(&t.id) {
            continue;
        }
        // `test` and `tests`, `fmt-check` and `format-check` are one check under two names.
        if out.iter().any(|x| x.command == t.command) {
            continue;
        }
        out.push(t.clone());
    }
    out
}

fn verify(ctx: &Ctx, a: &VerifyArgs) -> Result<Outcome> {
    let r = stacks(ctx);
    let (dir, c) = detect_ctx(ctx, &r, &a.path, None)?;
    let chosen = checks_of(&c.tasks, a.only.as_deref());
    if chosen.is_empty() {
        let mut o = Outcome::with_data(
            "this project has no checks devd can run".to_string(),
            json!({ "ok": false, "passed": 0, "total": 0, "results": [], "why": "no format, lint, type, build or test task was found. Add one (a `test` task in the stack, or a script the project defines), or ask for one to be written." }),
        );
        o.ok = false;
        return Ok(o);
    }
    let mut results = Vec::new();
    for t in &chosen {
        let req = RunTask {
            path: a.path.clone(),
            task: t.id.clone(),
            args: Vec::new(),
            background: None,
            timeout_secs: a.timeout_secs,
            run_id: None,
        };
        let v = tasks::run(ctx, &dir, t, &[], &req)?;
        let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
        results.push(json!({
            "task": t.id,
            "command": t.command,
            "ok": ok,
            "exit_code": v.get("exit_code").cloned().unwrap_or(Value::Null),
            "timed_out": v.get("timed_out").cloned().unwrap_or(json!(false)),
            "output_tail": v.get("output_tail").cloned().unwrap_or(Value::Null),
        }));
    }
    let passed = results.iter().filter(|r| r["ok"] == json!(true)).count();
    let all = passed == results.len();
    let words: Vec<String> = results
        .iter()
        .map(|r| {
            format!(
                "{} {}",
                r["task"].as_str().unwrap_or(""),
                if r["ok"] == json!(true) {
                    "passed"
                } else {
                    "FAILED"
                }
            )
        })
        .collect();
    let mut o = Outcome::with_data(
        if all {
            format!("all {} checks passed ({})", results.len(), words.join(", "))
        } else {
            format!(
                "{passed} of {} checks passed: {}",
                results.len(),
                words.join(", ")
            )
        },
        json!({ "ok": all, "passed": passed, "total": results.len(), "results": results }),
    );
    o.ok = all;
    Ok(o)
}

/// A command that is a dedicated capability, not a program the allow-list
/// should run. Teaching the correct path at the moment it is needed is more
/// useful than a bare "not allowed".
fn wrong_capability(argv: &[String]) -> Option<String> {
    let raw = argv.first()?.trim();
    if raw.is_empty() {
        return None;
    }
    let name = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim_end_matches(".exe")
        .to_ascii_lowercase();
    match name.as_str() {
        "curl" | "wget" => Some("Fetching a URL is a capability. Use web.open for a page (title, headings, links, forms) or docs.fetch for documentation; both refuse private addresses.".into()),
        "bash" | "sh" | "zsh" | "fish" | "powershell" | "pwsh" | "cmd" => Some("devd never runs a shell. Use project.exec with a program on the stack's allow-list, or a task from project.tasks.".into()),
        _ => None,
    }
}

fn exec_cmd(ctx: &Ctx, a: &ExecArgs, destructive: bool) -> Result<Outcome> {
    if let Some(hint) = wrong_capability(&a.argv) {
        return Err(DevdError::denied(hint));
    }
    let r = stacks(ctx);
    let (dir, c) = detect_ctx(ctx, &r, &a.path, None)?;
    let stack = c.primary.as_deref().and_then(|s| r.stack(s));
    // Destructive flags and interpreter one-liners both hand the program code
    // devd cannot inspect, so both take the approval path. The safe capability
    // points at the approvable one; the approvable one runs it once a person
    // has read the exact argv.
    let mark = tasks::is_destructive(stack, &a.argv);
    let inline = tasks::inline_code(&a.argv);
    let risky = mark.is_some() || inline.is_some();
    if risky && !destructive {
        let why = match (&mark, &inline) {
            (Some(m), _) => format!("contains `{m}` and can destroy data"),
            (_, Some(flag)) => format!("uses `{flag}`, which gives an interpreter code to run"),
            _ => "can change things devd cannot inspect".to_string(),
        };
        return Err(DevdError::denied(format!(
            "`{}` {why}. Use project.exec_destructive, which a person approves.",
            a.argv.join(" ")
        )));
    }
    if !risky && destructive {
        return Err(DevdError::invalid(
            "that command is neither destructive nor inline; use project.exec",
        ));
    }
    let res = tasks::exec_allowed(
        ctx,
        &r,
        stack,
        c.package_manager.as_deref().unwrap_or(""),
        &dir,
        &a.argv,
        a.timeout_secs.unwrap_or(180),
    )?;
    let display = exec::redact_argv(&a.argv).join(" ");
    let _ = ctx
        .store
        .begin_stack_run(
            "exec",
            &dir.display().to_string(),
            "project.exec",
            &display,
            &ctx.actor.label(),
            None,
        )
        .and_then(|id| {
            ctx.store
                .finish_stack_run(&id, res.code, res.ok, res.duration_ms as i64)
        });
    let ok = res.ok;
    let mut o = Outcome::with_data(
        if ok {
            format!("`{display}` succeeded")
        } else {
            format!(
                "`{display}` failed with exit code {}",
                res.code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "none".into())
            )
        },
        json!({"command": display, "exit_code": res.code, "ok": res.ok, "timed_out": res.timed_out, "duration_ms": res.duration_ms, "output_tail": res.tail, "safe_to_retry": false}),
    );
    o.ok = ok;
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::valid_project_name;

    #[test]
    fn an_empty_project_name_is_a_folder_name_and_nothing_else() {
        for good in ["shop", "my-shop", "shop_2", "v1.2"] {
            assert!(valid_project_name(good), "{good}");
        }
        for bad in [
            "", " ", ".", "..", "../up", "a/b", "a\\b", "-shop", "_shop", "shop!",
        ] {
            assert!(!valid_project_name(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod verify_tests {
    use super::*;

    fn task(id: &str, command: &str, risk: Risk, long: bool, available: bool) -> TaskInfo {
        TaskInfo {
            id: id.into(),
            title: id.into(),
            kind: id.into(),
            risk,
            long_running: long,
            command: command.into(),
            argv: command.split(' ').map(str::to_string).collect(),
            port: None,
            available,
            unavailable_reason: None,
            origin: "stack".into(),
            help: String::new(),
        }
    }

    #[test]
    fn the_checks_are_the_safe_finite_runnable_ones_cheapest_first_and_each_command_once() {
        let tasks = vec![
            task("test", "go test ./...", Risk::Safe, false, true),
            task("dev", "go run .", Risk::Safe, true, true),
            task("build", "go build ./...", Risk::Safe, false, true),
            task("lint", "go vet ./...", Risk::Safe, false, true),
            task("tests", "go test ./...", Risk::Safe, false, true),
            task(
                "migrate",
                "go run ./migrate",
                Risk::Destructive,
                false,
                true,
            ),
            task("check", "go list ./...", Risk::Safe, false, false),
        ];
        let ids: Vec<String> = checks_of(&tasks, None).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, vec!["lint", "build", "test"], "a server, a destructive task and one that cannot run are not checks; test and tests are one");
    }

    #[test]
    fn device_text_is_one_quoted_argument_and_keys_are_named_codes() {
        assert_eq!(device_text_arg("hello world").unwrap(), "'hello%sworld'");
        // A quote cannot close the argument.
        assert_eq!(device_text_arg("it's").unwrap(), "'it'\\''s'");
        assert!(device_text_arg("").is_err());
        assert!(device_text_arg("two\nlines").is_err());
        assert_eq!(device_key_code("back"), Some(4));
        assert_eq!(device_key_code("ENTER"), Some(66));
        assert_eq!(device_key_code("backspace"), Some(67));
        assert_eq!(device_key_code("volume"), None);
    }

    #[test]
    fn a_device_name_cannot_leave_its_folder_or_lose_its_identity() {
        let name = device_shot_name("emulator-5554");
        assert!(name.starts_with("device-emulator-5554-"), "{name}");
        assert!(name.ends_with(".png"));
        assert!(!device_shot_name("../../evil").contains(".."));
        assert!(!device_shot_name("a/b\\c").contains('/'));
        assert!(!device_shot_name("a/b\\c").contains('\\'));
        assert!(device_shot_name("").starts_with("device-device-"));
    }

    #[test]
    fn a_caller_may_ask_for_some_of_them_only() {
        let tasks = vec![
            task("lint", "go vet ./...", Risk::Safe, false, true),
            task("test", "go test ./...", Risk::Safe, false, true),
        ];
        let only = vec!["TEST".to_string()];
        assert_eq!(checks_of(&tasks, Some(&only)).len(), 1);
        assert!(
            checks_of(&[], None).is_empty(),
            "a project with no checks has none to run, and says so rather than passing"
        );
    }
}
