//! Drawing a [`State`] into a frame.
//!
//! Rendering is a pure function of the state: it reads and never writes. That is
//! not just tidiness — it is what lets the tests render into a
//! [`ratatui::backend::TestBackend`] and assert on the resulting buffer, so the
//! panels are verified by looking at them rather than by trusting them.
//!
//! # The shape of the screen
//!
//! The dashboard borrows the parts every good terminal program agrees on:
//!
//! * a one-line identity bar, a tab strip, a body, a status line and a key line;
//! * a master/detail split on wide terminals, so the list never has to carry
//!   every field of a row;
//! * a command palette for people who know the name of a screen but not its
//!   digit;
//! * rounded, coloured borders that say which pane has focus, and a scrollbar
//!   when a list is longer than its window.
//!
//! What stays deliberately still: there is no animation and no per-row mouse
//! state. A terminal dashboard's job is to show the truth quickly and to make
//! the safe choice obvious. The cursor row is marked, destructive confirmations
//! are marked in red, and everything else is left alone.

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
    Wrap,
};
use ratatui::Frame;
use serde_json::Value;

use crate::state::{palette_matches, Overlay, PromptKind, State, View};

/// Whether the reader asked for no colour (`NO_COLOR`, the convention most
/// terminals and CLIs honour). Meaning then has to come from words, symbols and
/// weight alone, which is also the accessible default.
fn monochrome() -> bool {
    std::env::var_os("NO_COLOR")
        .map(|v| !v.is_empty())
        .unwrap_or(false)
}

fn tone(colour: Color) -> Color {
    if monochrome() {
        Color::Reset
    } else {
        colour
    }
}

// ---------------------------------------------------------------------------
// The palette of the screen, in one place.
// ---------------------------------------------------------------------------

fn accent() -> Color {
    tone(Color::Rgb(124, 245, 192))
}
fn on_accent() -> Color {
    tone(Color::Rgb(8, 14, 12))
}
fn body_text() -> Style {
    Style::new().fg(tone(Color::Rgb(222, 226, 234)))
}
fn muted() -> Color {
    tone(Color::Rgb(120, 124, 134))
}
fn line_colour() -> Color {
    tone(Color::Rgb(54, 58, 70))
}

/// The cursor row: a filled band, or reverse video where colour is off.
fn cursor() -> Style {
    if monochrome() {
        Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        Style::new()
            .bg(Color::Rgb(38, 84, 70))
            .fg(Color::Rgb(235, 255, 248))
            .add_modifier(Modifier::BOLD)
    }
}
/// A section heading.
fn heading() -> Style {
    Style::new()
        .fg(tone(Color::Rgb(237, 237, 240)))
        .add_modifier(Modifier::BOLD)
}
/// Machine data: paths, hashes, capability ids.
fn data() -> Style {
    Style::new().fg(accent())
}
/// A failure.
fn fail() -> Style {
    Style::new()
        .fg(tone(Color::Rgb(255, 122, 122)))
        .add_modifier(Modifier::BOLD)
}
/// Something that needs the reader's attention but is not a failure.
fn warn() -> Style {
    Style::new().fg(tone(Color::Rgb(242, 201, 76)))
}
/// A success.
fn ok() -> Style {
    Style::new().fg(tone(Color::Rgb(86, 217, 138)))
}
/// Secondary text.
fn quiet() -> Style {
    if monochrome() {
        Style::new().add_modifier(Modifier::DIM)
    } else {
        Style::new().fg(muted())
    }
}
/// A border that is present but not asking for attention.
fn border() -> Style {
    Style::new().fg(line_colour())
}
/// The border of the pane that owns the keyboard.
fn focus() -> Style {
    Style::new().fg(accent())
}
/// The current tab: a filled chip, or reverse video without colour.
fn tab_active() -> Style {
    if monochrome() {
        Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        Style::new()
            .bg(accent())
            .fg(on_accent())
            .add_modifier(Modifier::BOLD)
    }
}
/// A key in the hint line.
fn keycap() -> Style {
    Style::new().fg(accent()).add_modifier(Modifier::BOLD)
}

// ---------------------------------------------------------------------------
// The frame.
// ---------------------------------------------------------------------------

/// Draw one frame.
pub fn render(frame: &mut Frame, state: &State) {
    let area = frame.area();
    let [header, body, status, keys] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);

    render_header(frame, state, header);
    render_body(frame, state, body);
    render_status(frame, state, status);
    render_keys(frame, state, keys);
    render_overlay(frame, state, area);
}

/// The labels of the tab strip for a terminal `width` columns wide.
///
/// Every tab is shown with its name when they all fit. When they do not, names
/// are dropped from the last tab backwards, leaving its key, until the strip
/// fits: it never runs off the edge and hides the views it is there to offer.
fn tab_labels(current: View, width: usize) -> Vec<(String, bool)> {
    let named = |v: &View| format!(" {} {} ", v.shortcut(), v.title());
    let bare = |v: &View| format!(" {} ", v.shortcut());
    let mut labels: Vec<(String, bool)> = View::ALL
        .iter()
        .map(|v| (named(v), *v == current))
        .collect();
    // Shed names from the end, one tab at a time, until the strip fits. The
    // current tab keeps its name whatever happens.
    let mut index = View::ALL.len();
    while labels.iter().map(|(l, _)| l.chars().count()).sum::<usize>() > width && index > 0 {
        index -= 1;
        if View::ALL[index] != current {
            labels[index].0 = bare(&View::ALL[index]);
        }
    }
    labels
}

fn render_header(frame: &mut Frame, state: &State, area: Rect) {
    let [top, tabs_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    let width = area.width as usize;

    let tabs: Vec<Span> = tab_labels(state.view, width)
        .into_iter()
        .map(|(label, active)| Span::styled(label, if active { tab_active() } else { quiet() }))
        .collect();

    // Identity on the left, the state of the selected repository on the right.
    // The right side is what a reader checks first, so it is allowed to win the
    // space: the home path is shortened rather than pushing it off-screen.
    let summary = match (&state.status, &state.repo) {
        (Some(status), Some(repo)) => format!("{}  {}", truncate(repo, 28), status.summary()),
        (Some(status), None) => status.summary(),
        _ => "no repository selected".to_string(),
    };
    let summary_width = summary.chars().count().min(width / 2);
    let left_width = width.saturating_sub(summary_width + 1);
    let [left, right] = Layout::horizontal([
        Constraint::Length(left_width as u16),
        Constraint::Min(1),
    ])
    .areas(top);
    let suffix = format!("  git {}", state.git_version);
    let prefix_len = 6 + 1 + state.version.chars().count() + 2;
    let room = left_width.saturating_sub(prefix_len + suffix.chars().count());
    let mut identity = vec![
        Span::styled(
            " devd ",
            Style::new()
                .bg(accent())
                .fg(on_accent())
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {}  ", state.version), data()),
    ];
    if room >= 8 {
        identity.push(Span::styled(truncate(&state.home, room), quiet()));
        identity.push(Span::styled(suffix, quiet()));
    } else {
        // On a narrow terminal the right-hand summary already names the
        // repository, so the identity bar keeps only what cannot be found
        // elsewhere: the name and the version.
        let shown = left_width.saturating_sub(prefix_len + 1);
        if shown >= 4 {
            identity.push(Span::styled(truncate(&state.home, shown), quiet()));
        }
    }
    let identity = Line::from(identity);
    frame.render_widget(Paragraph::new(identity), left);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("{summary} "),
            quiet(),
        )))
        .alignment(Alignment::Right),
        right,
    );
    frame.render_widget(Paragraph::new(Line::from(tabs)), tabs_area);
}

// ---------------------------------------------------------------------------
// Body: cards, master/detail, and the help sheet.
// ---------------------------------------------------------------------------

fn render_body(frame: &mut Frame, state: &State, area: Rect) {
    match state.view {
        View::Dashboard => dashboard(frame, state, area),
        View::Help => help_panel(frame, area),
        _ => {
            let (title, rows) = body_rows(state);
            if area.width >= 96 {
                let [left, right] =
                    Layout::horizontal([Constraint::Percentage(54), Constraint::Percentage(46)])
                        .areas(area);
                render_list(frame, state, left, &title, rows);
                render_detail(frame, state, right);
            } else {
                render_list(frame, state, area, &title, rows);
            }
        }
    }
}

/// A rounded panel, titled, with a border that says whether it owns the keys.
fn panel(title: impl Into<String>, focused: bool) -> Block<'static> {
    let title = sanitise(&title.into());
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(if focused { focus() } else { border() })
        .title(Line::from(Span::styled(
            format!(" {title} "),
            heading(),
        )))
}

fn body_rows(state: &State) -> (String, Vec<Line<'static>>) {
    match state.view {
        View::Projects => list(
            state,
            "Projects",
            state
                .projects
                .iter()
                .map(|p| {
                    Line::from(vec![
                        Span::styled(format!("{:<20}", truncate(&p.name, 20)), body_text()),
                        Span::styled(truncate(&p.path, 52), data()),
                        Span::styled(
                            format!(
                                "  {}{}",
                                p.default_branch.as_deref().unwrap_or(""),
                                p.remote_url
                                    .as_deref()
                                    .map(|r| format!("  {r}"))
                                    .unwrap_or_default()
                            ),
                            quiet(),
                        ),
                    ])
                })
                .collect(),
        ),
        View::Changes => changes(state),
        View::History => list(
            state,
            "History",
            state
                .commits
                .iter()
                .map(|c| {
                    Line::from(vec![
                        Span::styled(format!("{} ", c.short), data()),
                        Span::styled(truncate(&c.subject, 52), body_text()),
                        Span::styled(format!("  {}", c.author), quiet()),
                    ])
                })
                .collect(),
        ),
        View::Branches => list(
            state,
            "Branches",
            state
                .branches
                .iter()
                .map(|b| {
                    Line::from(vec![
                        Span::styled(
                            if b.current { "* " } else { "  " }.to_string(),
                            if b.current { ok() } else { quiet() },
                        ),
                        Span::styled(
                            format!("{:<24}", truncate(&b.name, 24)),
                            body_text(),
                        ),
                        Span::styled(
                            b.upstream.clone().unwrap_or_else(|| "-".to_string()),
                            quiet(),
                        ),
                        Span::styled(
                            b.subject
                                .as_deref()
                                .map(|s| format!("  {}", truncate(s, 32)))
                                .unwrap_or_default(),
                            quiet(),
                        ),
                    ])
                })
                .collect(),
        ),
        View::Create => list(
            state,
            "Create a project - Enter to start",
            state
                .stacks
                .iter()
                .map(|s| {
                    Line::from(vec![
                        Span::styled(format!("{:<20}", truncate(&s.name, 20)), body_text()),
                        Span::styled(format!("{:<12}", truncate(&s.language, 12)), data()),
                        Span::styled(format!("{:<10}", truncate(&s.category, 10)), quiet()),
                        Span::styled(truncate(&s.summary, 56), quiet()),
                    ])
                })
                .collect(),
        ),
        View::Toolchain => list(
            state,
            "Toolchain",
            state
                .tools
                .iter()
                .map(|t| {
                    let (mark, style) = if !t.installed {
                        ("missing  ", warn())
                    } else if t.outdated {
                        ("outdated ", warn())
                    } else {
                        ("installed", ok())
                    };
                    let service = match (t.service_healthy, t.port) {
                        (Some(true), Some(p)) => format!("running :{p}"),
                        (Some(false), Some(p)) if t.installed => format!("stopped :{p}"),
                        _ => String::new(),
                    };
                    Line::from(vec![
                        Span::styled(format!("{:<24}", truncate(&t.name, 23)), body_text()),
                        Span::styled(format!("{mark:<10}"), style),
                        Span::styled(
                            format!(
                                "{:<12}",
                                truncate(t.version.as_deref().unwrap_or("-"), 12)
                            ),
                            data(),
                        ),
                        Span::styled(
                            format!("{:<14}", truncate(&service, 14)),
                            if service.starts_with("running") {
                                ok()
                            } else {
                                quiet()
                            },
                        ),
                    ])
                })
                .collect(),
        ),
        View::Capabilities => list(
            state,
            &format!("Capabilities matching `{}`", state.capability_query),
            state
                .capabilities
                .iter()
                .map(|c| {
                    let style = if c.requires_approval { warn() } else { quiet() };
                    Line::from(vec![
                        Span::styled(format!("{:<24}", truncate(&c.id, 24)), data()),
                        Span::styled(truncate(&c.summary, 22), body_text()),
                        Span::styled(
                            if c.requires_approval {
                                "  approval"
                            } else {
                                ""
                            }
                            .to_string(),
                            style,
                        ),
                    ])
                })
                .collect(),
        ),
        View::Team => list(
            state,
            "Team runs",
            state
                .runs
                .iter()
                .map(|r| {
                    let st = r["state"].as_str().unwrap_or("");
                    let style = match st {
                        "done" => ok(),
                        "failed" => fail(),
                        "awaiting_plan" | "paused" => warn(),
                        _ => quiet(),
                    };
                    Line::from(vec![
                        Span::styled(format!("{:<14}", st.replace('_', " ")), style),
                        Span::styled(
                            format!("{:>3}/{:<3} ", r["tasks_done"], r["tasks_total"]),
                            data(),
                        ),
                        Span::styled(truncate(r["title"].as_str().unwrap_or(""), 58), body_text()),
                    ])
                })
                .collect(),
        ),
        View::Inbox => list(
            state,
            "Waiting for you",
            state
                .inbox
                .iter()
                .map(|r| {
                    Line::from(vec![
                        Span::styled(
                            format!("{:<10}", r["kind"].as_str().unwrap_or("")),
                            warn(),
                        ),
                        Span::styled(
                            format!("{:<26}", truncate(r["title"].as_str().unwrap_or(""), 26)),
                            data(),
                        ),
                        Span::styled(truncate(r["detail"].as_str().unwrap_or(""), 58), body_text()),
                    ])
                })
                .collect(),
        ),
        View::Activity => list(
            state,
            "Activity",
            state
                .audit
                .iter()
                .map(|a| {
                    // A plan is not an application, and a refusal is neither.
                    // Labelling all three is the difference between an audit
                    // trail and a list of rows.
                    let (label, style) = if !a.ok {
                        ("refused", fail())
                    } else if a.dry_run {
                        ("plan", quiet())
                    } else {
                        ("applied", ok())
                    };
                    Line::from(vec![
                        Span::styled(head(&a.at, 10), quiet()),
                        Span::raw("  "),
                        Span::styled(format!("{:<12}", truncate(&a.actor, 12)), body_text()),
                        Span::styled(format!("{:<20}", truncate(&a.capability, 20)), data()),
                        Span::styled(format!("{label:<8}"), style),
                    ])
                })
                .collect(),
        ),
        View::Doctor => list(
            state,
            "Doctor",
            state
                .checks
                .iter()
                .map(|c| {
                    let style = match c.level.as_str() {
                        "fail" => fail(),
                        "info" => warn(),
                        _ => ok(),
                    };
                    Line::from(vec![
                        Span::styled(format!("{:<5}", c.level), style),
                        Span::styled(
                            format!("{:<14}", truncate(&c.name, 14)),
                            body_text(),
                        ),
                        Span::styled(truncate(&c.detail, 62), quiet()),
                    ])
                })
                .collect(),
        ),
        View::Dashboard | View::Help => ("".to_string(), Vec::new()),
    }
}

/// A list view with a count in its title and an honest empty state.
fn list(state: &State, title: &str, rows: Vec<Line<'static>>) -> (String, Vec<Line<'static>>) {
    let title = format!("{title} ({})", rows.len());
    if rows.is_empty() {
        return (
            title,
            vec![
                empty_line(state),
                Line::from(""),
                Line::from(Span::styled(
                    format!("  {}", empty_hint(state)),
                    quiet(),
                )),
            ],
        );
    }
    (title, rows)
}

/// A second line for an empty panel: what to press, not just what is missing.
fn empty_hint(state: &State) -> &'static str {
    match state.view {
        View::Projects => "press t to track a repository by path",
        View::Changes if state.repo.is_none() => "press 2 to choose a project, or t to add one",
        View::Changes => "nothing to stage; press c to commit the last state",
        View::History if state.repo.is_none() => "press 2 to choose a project first",
        View::History => "commits appear here after the first one",
        View::Branches if state.repo.is_none() => "press 2 to choose a project first",
        View::Branches => "press n to create a branch",
        View::Capabilities => "press / and type part of a capability id",
        View::Activity => "operations are recorded as they run",
        View::Team => "devd team start \"what you want built\" begins one",
        View::Inbox => "approvals and questions from agents arrive here",
        View::Doctor => "press r to run the checks again",
        _ => "press ? for the keys that apply here",
    }
}

fn empty_line(state: &State) -> Line<'static> {
    let text = match state.view {
        View::Projects => "No repositories yet.".to_string(),
        View::Changes if state.repo.is_none() => {
            "No repository selected - press 2 to choose one, or t to add a path".to_string()
        }
        View::Changes => "Nothing changed, or nothing to show yet".to_string(),
        View::History if state.repo.is_none() => "No repository selected".to_string(),
        View::History => "No commits yet".to_string(),
        View::Branches if state.repo.is_none() => "No repository selected".to_string(),
        View::Branches => "No branches".to_string(),
        View::Capabilities => "No capability matches - press / to search again".to_string(),
        View::Activity => "Nothing has happened yet".to_string(),
        View::Team => "No team runs yet. Start one with `devd team start \"what you want built\"` or in the app.".to_string(),
        View::Inbox => "Nothing is waiting for you.".to_string(),
        View::Doctor => "No checks ran".to_string(),
        _ => "Nothing to show".to_string(),
    };
    Line::from(Span::styled(text, quiet()))
}

fn changes(state: &State) -> (String, Vec<Line<'static>>) {
    let Some(status) = &state.status else {
        return list(state, "Changes", Vec::new());
    };

    let items = status.items();
    // The repository's own name, not the whole path: a deep path is truncated
    // before the name a person uses to recognise it, which is the point of a
    // title. The full path is in Projects and in the detail pane.
    let label = state
        .repo
        .as_deref()
        .map(|repo| {
            let trimmed = repo.trim_end_matches(['/', '\\']);
            let path = if trimmed.is_empty() { repo } else { trimmed };
            std::path::Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| repo.to_string())
        })
        .unwrap_or_else(|| "(no repository)".to_string());
    let title = format!("Changes ({}) - {}", items.len(), label);

    if items.is_empty() {
        let mut lines = vec![Line::from(Span::styled("The working tree is clean", ok()))];
        if status.ahead > 0 || status.behind > 0 {
            lines.push(Line::from(Span::styled(
                format!(
                    "{} ahead, {} behind {}",
                    status.ahead,
                    status.behind,
                    status.upstream.clone().unwrap_or_default()
                ),
                quiet(),
            )));
        }
        return (title, lines);
    }

    let rows = items
        .iter()
        .map(|item| {
            let style = match item.bucket {
                crate::state::Bucket::Conflicted => fail(),
                crate::state::Bucket::Staged => ok(),
                crate::state::Bucket::Unstaged => warn(),
                crate::state::Bucket::Untracked => quiet(),
            };
            Line::from(vec![
                Span::styled(format!("{} ", item.code), style),
                Span::styled(format!("{:<11}", item.bucket.label()), quiet()),
                Span::styled(sanitise(&item.path), body_text()),
            ])
        })
        .collect();
    (title, rows)
}

// ---------------------------------------------------------------------------
// The master/detail pair.
// ---------------------------------------------------------------------------

fn render_list(
    frame: &mut Frame,
    state: &State,
    area: Rect,
    title: &str,
    rows: Vec<Line<'static>>,
) {
    let count = rows.len();
    let block = panel(title, true);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if count == 0 {
        return;
    }

    let height = inner.height as usize;
    let first = window(count, state.cursor, state.scroll, height);
    let visible: Vec<Line> = rows
        .into_iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(index, line)| {
            let selected = index == state.cursor;
            let marker = Span::styled(
                if selected { "▸ " } else { "  " },
                if selected { data() } else { quiet() },
            );
            let mut spans = Vec::with_capacity(line.spans.len() + 1);
            spans.push(marker);
            spans.extend(line.spans);
            let out = Line::from(spans);
            if selected {
                out.style(cursor())
            } else {
                out
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(visible), inner);

    if count > height {
        let mut scroll = ScrollbarState::new(count).position(first);
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(Some("↑"))
                .end_symbol(Some("↓"))
                .track_symbol(Some("│"))
                .thumb_symbol("█")
                .style(quiet()),
            Rect {
                x: area.x + area.width.saturating_sub(1),
                y: area.y + 1,
                width: 1,
                height: area.height.saturating_sub(2),
            },
            &mut scroll,
        );
    }
}

fn render_detail(frame: &mut Frame, state: &State, area: Rect) {
    let (title, lines) = detail(state);
    let block = panel(title, false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        inner,
    );
}

fn blank(lines: &mut Vec<Line<'static>>) {
    lines.push(Line::from(""));
}

fn section(lines: &mut Vec<Line<'static>>, title: &str) {
    blank(lines);
    lines.push(Line::from(Span::styled(format!(" {title}"), heading())));
}

fn field(lines: &mut Vec<Line<'static>>, label: &str, value: impl Into<String>) {
    let value = sanitise(&value.into());
    lines.push(Line::from(vec![
        Span::styled(format!(" {:<10} ", label), quiet()),
        Span::styled(value, data()),
    ]));
}

fn note(lines: &mut Vec<Line<'static>>, text: &str) {
    lines.push(Line::from(vec![
        Span::raw(" "),
        Span::styled(sanitise(text), quiet()),
    ]));
}

fn json_field(lines: &mut Vec<Line<'static>>, label: &str, value: &Value, key: &str) {
    let shown = value
        .get(key)
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_else(|| "-".to_string());
    field(lines, label, shown);
}

/// The right-hand pane: every field of the row the cursor is on, plus the one
/// line that says what the keys do there.
fn detail(state: &State) -> (String, Vec<Line<'static>>) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let title = match state.view {
        View::Projects => match state.selected_project() {
            Some(p) => {
                section(&mut lines, "Repository");
                field(&mut lines, "name", p.name.clone());
                field(&mut lines, "path", p.path.clone());
                field(
                    &mut lines,
                    "branch",
                    p.default_branch.clone().unwrap_or_else(|| "-".to_string()),
                );
                field(
                    &mut lines,
                    "remote",
                    p.remote_url.clone().unwrap_or_else(|| "-".to_string()),
                );
                note(&mut lines, "Enter opens it · d detects its stack · m imports for agents");
                format!("Project · {}", p.name)
            }
            None => {
                note(&mut lines, "No repository under the cursor.");
                note(&mut lines, "press t to track one by path");
                "Project".to_string()
            }
        },
        View::Changes => {
            let mut title = "Changes".to_string();
            match &state.status {
                Some(status) => {
                    section(&mut lines, "Working tree");
                    field(
                        &mut lines,
                        "branch",
                        status
                            .branch
                            .clone()
                            .unwrap_or_else(|| "(detached)".to_string()),
                    );
                    field(
                        &mut lines,
                        "upstream",
                        status.upstream.clone().unwrap_or_else(|| "-".to_string()),
                    );
                    field(&mut lines, "ahead", status.ahead.to_string());
                    field(&mut lines, "behind", status.behind.to_string());
                    field(
                        &mut lines,
                        "state",
                        if status.clean {
                            "clean".to_string()
                        } else {
                            "changes pending".to_string()
                        },
                    );
                    if let Some(progress) = &status.in_progress {
                        field(&mut lines, "in progress", progress.clone());
                    }
                    if let Some(item) = state.selected_change() {
                        section(&mut lines, "Selected path");
                        field(&mut lines, "bucket", item.bucket.label());
                        field(&mut lines, "code", item.code.to_string());
                        field(&mut lines, "path", item.path.clone());
                        title = item.path;
                    }
                    note(
                        &mut lines,
                        "s stage · u unstage · d discard · c commit",
                    );
                }
                None => {
                    note(&mut lines, "No repository selected.");
                    note(&mut lines, "press 2 to choose one, or t to add a path");
                }
            }
            title
        }
        View::History => match state.selected_commit() {
            Some(c) => {
                section(&mut lines, "Commit");
                field(&mut lines, "subject", c.subject.clone());
                field(&mut lines, "hash", c.hash.clone());
                field(&mut lines, "short", c.short.clone());
                field(&mut lines, "author", c.author.clone());
                field(&mut lines, "unix time", c.timestamp.to_string());
                note(&mut lines, "Enter shows the full commit");
                format!("Commit · {}", c.short)
            }
            None => {
                note(&mut lines, "No commit selected.");
                note(&mut lines, "press 2 to choose a repository first");
                "Commit".to_string()
            }
        },
        View::Branches => match state.selected_branch() {
            Some(b) => {
                section(&mut lines, "Branch");
                field(&mut lines, "name", b.name.clone());
                field(&mut lines, "current", if b.current { "yes" } else { "no" });
                field(
                    &mut lines,
                    "upstream",
                    b.upstream.clone().unwrap_or_else(|| "-".to_string()),
                );
                field(
                    &mut lines,
                    "subject",
                    b.subject.clone().unwrap_or_else(|| "-".to_string()),
                );
                note(&mut lines, "Enter switches to this branch");
                format!("Branch · {}", b.name)
            }
            None => {
                note(&mut lines, "No branch selected.");
                "Branch".to_string()
            }
        },
        View::Capabilities => match state.selected_capability() {
            Some(c) => {
                section(&mut lines, "Capability");
                field(&mut lines, "id", c.id.clone());
                field(&mut lines, "tier", c.tier.clone());
                field(
                    &mut lines,
                    "approval",
                    if c.requires_approval { "required" } else { "not required" },
                );
                field(
                    &mut lines,
                    "agent safe",
                    if c.agent_safe { "yes" } else { "no" },
                );
                field(&mut lines, "summary", c.summary.clone());
                note(&mut lines, "Enter describes it · x runs it with arguments");
                format!("Capability · {}", c.id)
            }
            None => {
                note(&mut lines, "No capability matches.");
                note(&mut lines, "press / to search again");
                "Capability".to_string()
            }
        },
        View::Activity => match state.audit.get(state.cursor) {
            Some(a) => {
                let (label, style) = if !a.ok {
                    ("refused", fail())
                } else if a.dry_run {
                    ("plan", quiet())
                } else {
                    ("applied", ok())
                };
                section(&mut lines, "Audit entry");
                field(&mut lines, "at", a.at.clone());
                field(&mut lines, "actor", a.actor.clone());
                field(&mut lines, "capability", a.capability.clone());
                field(&mut lines, "tier", a.tier.clone());
                lines.push(Line::from(vec![
                    Span::styled(" outcome   ", quiet()),
                    Span::styled(label, style),
                ]));
                field(&mut lines, "message", a.message.clone());
                format!("Activity · {}", label)
            }
            None => {
                note(&mut lines, "Nothing has happened yet.");
                "Activity".to_string()
            }
        },
        View::Doctor => match state.checks.get(state.cursor) {
            Some(c) => {
                section(&mut lines, "Check");
                field(&mut lines, "name", c.name.clone());
                field(&mut lines, "level", c.level.clone());
                field(&mut lines, "detail", c.detail.clone());
                note(&mut lines, "press r to run the checks again");
                format!("Check · {}", c.name)
            }
            None => {
                note(&mut lines, "No checks ran.");
                "Check".to_string()
            }
        },
        View::Create => match state.selected_stack() {
            Some(s) => {
                section(&mut lines, "Stack");
                field(&mut lines, "name", s.name.clone());
                field(&mut lines, "id", s.id.clone());
                field(&mut lines, "language", s.language.clone());
                field(&mut lines, "category", s.category.clone());
                field(&mut lines, "summary", s.summary.clone());
                field(&mut lines, "creatable", if s.creatable { "yes" } else { "no" });
                note(&mut lines, "Enter starts the guided flow");
                format!("Stack · {}", s.name)
            }
            None => {
                note(&mut lines, "No stack selected.");
                "Stack".to_string()
            }
        },
        View::Toolchain => match state.selected_tool() {
            Some(t) => {
                section(&mut lines, "Tool");
                field(&mut lines, "name", t.name.clone());
                field(&mut lines, "id", t.id.clone());
                field(&mut lines, "category", t.category.clone());
                field(&mut lines, "installed", if t.installed { "yes" } else { "no" });
                field(
                    &mut lines,
                    "version",
                    t.version.clone().unwrap_or_else(|| "-".to_string()),
                );
                field(&mut lines, "outdated", if t.outdated { "yes" } else { "no" });
                field(
                    &mut lines,
                    "problem",
                    t.problem.clone().unwrap_or_else(|| "-".to_string()),
                );
                if let Some(port) = t.port {
                    field(&mut lines, "port", port.to_string());
                }
                if let Some(healthy) = t.service_healthy {
                    field(
                        &mut lines,
                        "service",
                        if healthy { "healthy" } else { "stopped" },
                    );
                }
                note(&mut lines, "i install · x remove · s start · t stop · l logs");
                format!("Tool · {}", t.name)
            }
            None => {
                note(&mut lines, "No tool selected.");
                "Tool".to_string()
            }
        },
        View::Team => match state.runs.get(state.cursor) {
            Some(r) => {
                section(&mut lines, "Team run");
                json_field(&mut lines, "title", r, "title");
                json_field(&mut lines, "state", r, "state");
                json_field(&mut lines, "tasks", r, "tasks_done");
                json_field(&mut lines, "total", r, "tasks_total");
                json_field(&mut lines, "id", r, "id");
                note(&mut lines, "a approve plan · p pause · c cancel · Enter details");
                format!(
                    "Run · {}",
                    truncate(r["title"].as_str().unwrap_or("run"), 28)
                )
            }
            None => {
                note(&mut lines, "No team run selected.");
                "Run".to_string()
            }
        },
        View::Inbox => match state.inbox.get(state.cursor) {
            Some(r) => {
                section(&mut lines, "Waiting item");
                json_field(&mut lines, "kind", r, "kind");
                json_field(&mut lines, "title", r, "title");
                json_field(&mut lines, "detail", r, "detail");
                json_field(&mut lines, "id", r, "id");
                note(&mut lines, "a approve · d decline · Enter details");
                format!(
                    "Waiting · {}",
                    truncate(r["title"].as_str().unwrap_or("item"), 24)
                )
            }
            None => {
                note(&mut lines, "Nothing is waiting for you.");
                "Waiting".to_string()
            }
        },
        View::Dashboard | View::Help => "".to_string(),
    };
    (title, lines)
}

// ---------------------------------------------------------------------------
// Dashboard: the same facts as cards, in two rows.
// ---------------------------------------------------------------------------

fn dashboard(frame: &mut Frame, state: &State, area: Rect) {
    let cards = dashboard_cards(state);
    if area.width >= 100 && area.height >= 16 {
        let [top, bottom] =
            Layout::vertical([Constraint::Percentage(54), Constraint::Percentage(46)]).areas(area);
        let [env, repo] =
            Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)]).areas(top);
        let [setup, projects, registry] = Layout::horizontal([
            Constraint::Percentage(38),
            Constraint::Percentage(31),
            Constraint::Percentage(31),
        ])
        .areas(bottom);
        render_card(frame, env, &cards[0]);
        render_card(frame, repo, &cards[1]);
        render_card(frame, setup, &cards[2]);
        render_card(frame, projects, &cards[3]);
        render_card(frame, registry, &cards[4]);
    } else {
        let [env, repo, setup, projects, registry] = Layout::vertical([
            Constraint::Percentage(30),
            Constraint::Percentage(22),
            Constraint::Percentage(18),
            Constraint::Percentage(15),
            Constraint::Percentage(15),
        ])
        .areas(area);
        render_card(frame, env, &cards[0]);
        render_card(frame, repo, &cards[1]);
        render_card(frame, setup, &cards[2]);
        render_card(frame, projects, &cards[3]);
        render_card(frame, registry, &cards[4]);
    }
}

fn render_card(frame: &mut Frame, area: Rect, card: &(String, Vec<Line<'static>>)) {
    let block = panel(card.0.clone(), false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(
        Paragraph::new(card.1.clone()).wrap(Wrap { trim: false }),
        inner,
    );
}

fn dashboard_cards(state: &State) -> Vec<(String, Vec<Line<'static>>)> {
    let mut cards = Vec::with_capacity(5);

    // Environment: one sentence first, then only the checks that are not ok.
    let mut environment = Vec::new();
    let failing = state.failing_checks();
    let (summary, style) = if state.checks.is_empty() {
        ("environment not checked yet".to_string(), quiet())
    } else if failing > 0 {
        (format!("{failing} check(s) need attention"), fail())
    } else {
        ("environment is healthy".to_string(), ok())
    };
    environment.push(Line::from(vec![
        Span::styled(" ● ", style),
        Span::styled(summary, style),
    ]));
    if state.checks.is_empty() {
        environment.push(Line::from(Span::styled(" no checks have run", quiet())));
    } else {
        environment.push(Line::from(vec![
            Span::styled(format!(" {} checks", state.checks.len()), quiet()),
            Span::styled(
                if failing > 0 {
                    format!(" · {failing} failing")
                } else {
                    " · all clear".to_string()
                },
                if failing > 0 { fail() } else { ok() },
            ),
        ]));
        for check in state.checks.iter().filter(|c| c.level != "ok").take(6) {
            environment.push(Line::from(vec![
                Span::styled(
                    format!(" {} ", if check.level == "fail" { "!" } else { "·" }),
                    if check.level == "fail" {
                        fail()
                    } else {
                        warn()
                    },
                ),
                Span::styled(
                    format!("{:<10}", truncate(&check.name, 10)),
                    heading(),
                ),
                Span::styled(truncate(&check.detail, 44), quiet()),
            ]));
        }
    }
    cards.push(("Environment".to_string(), environment));

    // Repository: the selected tree, or the one sentence that says why not.
    let mut repository = Vec::new();
    match &state.status {
        Some(status) => {
            repository.push(Line::from(Span::styled(
                format!(" {}", truncate(state.repo.as_deref().unwrap_or("(no path)"), 34)),
                data(),
            )));
            repository.push(Line::from(Span::styled(
                format!(" {}", status.summary()),
                body_text(),
            )));
            if status.ahead > 0 || status.behind > 0 {
                repository.push(Line::from(Span::styled(
                    format!(" {} ahead · {} behind", status.ahead, status.behind),
                    quiet(),
                )));
            }
            if let Some(progress) = &status.in_progress {
                repository.push(Line::from(Span::styled(
                    format!(" {progress} in progress"),
                    fail(),
                )));
            }
            repository.push(Line::from(Span::styled(
                " press 3 for the working tree",
                quiet(),
            )));
        }
        None => {
            repository.push(Line::from(Span::styled(
                " No repository selected",
                quiet(),
            )));
            repository.push(Line::from(Span::styled(
                " press 2 to choose one, or t to add a path",
                quiet(),
            )));
        }
    }
    cards.push(("Repository".to_string(), repository));

    // Setup: what is still missing, and the one key that fixes the first.
    let mut setup = Vec::new();
    let missing: Vec<&Value> = state
        .requirements
        .iter()
        .filter(|r| r["state"] != "ready")
        .collect();
    if missing.is_empty() {
        setup.push(Line::from(Span::styled(
            " ● everything devd needs is ready",
            ok(),
        )));
    } else {
        for r in missing.iter().take(4) {
            let title = r["title"].as_str().unwrap_or("requirement");
            let broken = r["state"] == "broken";
            setup.push(Line::from(vec![
                Span::styled(
                    format!(" {} ", if broken { "!" } else { "-" }),
                    if broken { fail() } else { warn() },
                ),
                Span::styled(format!("{:<16}", truncate(title, 16)), heading()),
                Span::styled(truncate(r["why"].as_str().unwrap_or(""), 30), quiet()),
            ]));
        }
        setup.push(Line::from(Span::styled(
            " press i to install the first one",
            quiet(),
        )));
    }
    cards.push(("Setup".to_string(), setup));

    // Projects: a short list, not the whole table; the Projects view has that.
    let mut projects = Vec::new();
    projects.push(Line::from(Span::styled(
        format!(" {} tracked", state.projects.len()),
        quiet(),
    )));
    if state.projects.is_empty() {
        projects.push(Line::from(Span::styled(
            " No repositories yet.",
            quiet(),
        )));
    }
    for p in state.projects.iter().take(4) {
        projects.push(Line::from(vec![
            Span::styled(" › ", data()),
            Span::styled(truncate(&p.name, 18), body_text()),
            Span::styled(
                p.default_branch
                    .as_deref()
                    .map(|b| format!("  {b}"))
                    .unwrap_or_default(),
                quiet(),
            ),
        ]));
    }
    cards.push(("Projects".to_string(), projects));

    // Registry: how much is available, and where to look at it.
    let mut registry = Vec::new();
    registry.push(Line::from(Span::styled(
        format!(" {} capabilities", state.capabilities.len()),
        quiet(),
    )));
    registry.push(Line::from(Span::styled(
        " press 6 to browse, or : to search",
        quiet(),
    )));
    cards.push(("Registry".to_string(), registry));

    cards
}

// ---------------------------------------------------------------------------
// Help.
// ---------------------------------------------------------------------------

fn help_panel(frame: &mut Frame, area: Rect) {
    let block = panel("Help · every key", true);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(
        Paragraph::new(help_lines()).wrap(Wrap { trim: false }),
        inner,
    );
}

fn help_lines() -> Vec<Line<'static>> {
    let rows: Vec<(&str, &str)> = vec![
        (": / Ctrl+P", "command palette - type the name of a screen or action"),
        ("1..9, 0, -", "jump to a view (0 = Create, - = Toolchain)"),
        ("Create view", "Enter starts a guided flow for the stack; every question comes from its definition, and the exact command is shown before anything runs"),
        ("Toolchain view", "i install, x remove, s start, t stop, l logs; installs ask first"),
        ("Projects view", "d detect the stack and tasks, m import for agents"),
        ("Tab / Shift+Tab", "next / previous view"),
        ("j / k, arrows", "move the cursor"),
        (
            "Enter",
            "open: select a project, toggle a file in the index, show a commit, switch a branch",
        ),
        ("s / u", "stage / unstage the selected file"),
        ("d", "discard the selected file (asks first)"),
        ("a", "stage everything"),
        ("c", "commit (asks for a message)"),
        ("n", "new branch"),
        ("t", "track a repository by path"),
        ("/", "search capabilities"),
        ("x", "run the selected capability (asks for arguments)"),
        ("y / n", "approve / decline the operation being asked about"),
        ("r", "reload the current view"),
        ("? / q", "this help / quit"),
    ];
    let mut lines = vec![Line::from(Span::styled(
        "Keys apply to the view you are in. Nothing that destroys work happens without a plan and a yes.",
        quiet(),
    ))];
    lines.push(Line::from(""));
    for (key, meaning) in rows {
        lines.push(Line::from(vec![
            Span::styled(format!("  {:<16}", key), data()),
            Span::styled(meaning.to_string(), body_text()),
        ]));
    }
    lines
}

// ---------------------------------------------------------------------------
// Status and keys.
// ---------------------------------------------------------------------------

fn render_status(frame: &mut Frame, state: &State, area: Rect) {
    let width = area.width as usize;
    let (glyph, style) = if state.message_is_error {
        ("✗", fail())
    } else {
        ("·", quiet())
    };
    let message = if state.message.is_empty() {
        "ready"
    } else {
        state.message.as_str()
    };
    let line = Line::from(vec![
        Span::styled(format!(" {glyph} "), style),
        Span::styled(truncate(message, width.saturating_sub(3)), style),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_keys(frame: &mut Frame, state: &State, area: Rect) {
    let mut spans: Vec<Span> = vec![Span::raw(" ")];
    for (index, (key, label)) in hints_for(state.view).iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled("  ", quiet()));
        }
        spans.push(Span::styled(*key, keycap()));
        spans.push(Span::styled(format!(" {label}"), quiet()));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn hints_for(view: View) -> &'static [(&'static str, &'static str)] {
    match view {
        View::Dashboard => &[
            ("i", "install missing"),
            ("r", "refresh"),
            ("?", "help"),
            ("q", "quit"),
        ],
        View::Projects => &[
            ("t", "add"),
            ("Enter", "open"),
            ("d", "detect"),
            ("m", "import"),
            ("r", "refresh"),
            ("?", "help"),
        ],
        View::Changes => &[
            ("Enter", "stage/unstage"),
            ("s", "stage"),
            ("u", "unstage"),
            ("d", "discard"),
            ("a", "stage all"),
            ("c", "commit"),
        ],
        View::History => &[("Enter", "show"), ("j/k", "move"), ("r", "refresh")],
        View::Branches => &[("Enter", "switch"), ("n", "new branch"), ("r", "refresh")],
        View::Capabilities => &[
            ("/", "search"),
            ("Enter", "describe"),
            ("x", "run"),
            ("r", "refresh"),
        ],
        View::Create => &[("Enter", "create"), ("r", "refresh")],
        View::Toolchain => &[
            ("i", "install"),
            ("x", "remove"),
            ("s", "start"),
            ("t", "stop"),
            ("l", "logs"),
        ],
        View::Team => &[
            ("a", "approve plan"),
            ("p", "pause"),
            ("c", "cancel"),
            ("Enter", "details"),
        ],
        View::Inbox => &[("a", "approve"), ("d", "decline"), ("Enter", "details")],
        View::Activity | View::Doctor => &[("j/k", "move"), ("r", "refresh"), ("?", "help")],
        View::Help => &[("1-9", "jump"), ("Tab", "next view"), ("q", "quit")],
    }
}

// ---------------------------------------------------------------------------
// Overlays.
// ---------------------------------------------------------------------------

fn render_overlay(frame: &mut Frame, state: &State, area: Rect) {
    match &state.overlay {
        Overlay::None => {}
        Overlay::Prompt { kind, input } => {
            let rect = centered(area, area.width.saturating_sub(8).min(90), 6);
            frame.render_widget(Clear, rect);
            let body = Line::from(vec![
                Span::styled(" › ", data()),
                Span::raw(input.clone()),
                Span::styled("_", quiet()),
            ]);
            let hint = match kind {
                PromptKind::CapabilityArgs => {
                    "JSON object, e.g. {\"repo\":\"D:/app\"}   Enter run   Esc cancel"
                }
                _ => "Enter accept   Esc cancel",
            };
            frame.render_widget(
                Paragraph::new(vec![
                    body,
                    Line::from(""),
                    Line::from(Span::styled(format!(" {hint}"), quiet())),
                ])
                .block(panel(kind.title(), true)),
                rect,
            );
        }
        Overlay::Form { title, lines, input } => {
            let height = (lines.len() as u16 + 6).min(area.height.saturating_sub(2));
            let rect = centered(area, area.width.saturating_sub(8).min(100), height);
            frame.render_widget(Clear, rect);
            let mut body: Vec<Line> = lines
                .iter()
                .map(|l| Line::from(vec![Span::raw(" "), Span::styled(l.clone(), body_text())]))
                .collect();
            body.push(Line::from(""));
            body.push(Line::from(vec![
                Span::styled(" › ", data()),
                Span::raw(input.clone()),
                Span::styled("_", quiet()),
            ]));
            body.push(Line::from(Span::styled(
                " Enter accept (blank keeps the default)   Esc cancel",
                quiet(),
            )));
            frame.render_widget(
                Paragraph::new(body)
                    .wrap(Wrap { trim: false })
                    .block(panel(title.clone(), true)),
                rect,
            );
        }
        Overlay::Detail {
            title,
            lines,
            scroll,
        } => {
            let rect = centered(
                area,
                area.width.saturating_sub(6),
                area.height.saturating_sub(4),
            );
            frame.render_widget(Clear, rect);
            let rendered: Vec<Line> = lines
                .iter()
                .map(|l| Line::from(Span::styled(l.clone(), body_text())))
                .collect();
            frame.render_widget(
                Paragraph::new(rendered)
                    .block(panel(
                        format!("{title} · j/k scroll · Esc close"),
                        true,
                    ))
                    .wrap(Wrap { trim: false })
                    .scroll((*scroll, 0)),
                rect,
            );
        }
        Overlay::Approval(pending) => {
            let rect = centered(area, area.width.saturating_sub(12).min(96), 14);
            frame.render_widget(Clear, rect);

            let destructive = pending
                .plan
                .as_ref()
                .map(|p| p.destructive)
                .unwrap_or(pending.plan.is_none());
            let mut lines: Vec<Line> = Vec::new();
            lines.push(Line::from(vec![
                Span::styled(" ", quiet()),
                Span::styled(pending.id.clone(), data()),
                Span::styled(" needs your decision before it runs", quiet()),
            ]));
            lines.push(Line::from(""));

            match &pending.plan {
                Some(plan) => {
                    lines.push(Line::from(Span::styled(
                        format!(" {}", plan.summary),
                        heading(),
                    )));
                    for step in &plan.steps {
                        lines.push(Line::from(vec![
                            Span::raw("   "),
                            Span::styled("· ", quiet()),
                            Span::styled(step.clone(), body_text()),
                        ]));
                    }
                    for effect in &plan.effects {
                        lines.push(Line::from(Span::styled(format!("   ! {effect}"), warn())));
                    }
                }
                None => lines.push(Line::from(Span::styled(
                    " This operation cannot describe itself in advance. It will still be recorded.",
                    warn(),
                ))),
            }

            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled(" arguments ", quiet()),
                Span::styled(sanitise(&pending.request.args.to_string()), quiet()),
            ]));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled(" y ", ok()),
                Span::styled("approve and run      ", body_text()),
                Span::styled(" n ", fail()),
                Span::styled("decline, and record the refusal", body_text()),
            ]));

            let title = if destructive {
                "Confirm a destructive operation"
            } else {
                "Confirm"
            };
            let mut block = panel(title, true);
            if destructive {
                block = block.border_style(fail());
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .block(block),
                rect,
            );
        }
        Overlay::Palette { input, cursor: position } => {
            let matches = palette_matches(input);
            let height = (matches.len() as u16 + 6)
                .min(area.height.saturating_sub(4))
                .max(7);
            let rect = centered(
                area,
                area.width.saturating_sub(8).min(78),
                height,
            );
            frame.render_widget(Clear, rect);

            let mut lines: Vec<Line> = Vec::new();
            lines.push(Line::from(vec![
                Span::styled(" › ", data()),
                Span::raw(input.clone()),
                Span::styled("_", quiet()),
            ]));
            lines.push(Line::from(Span::styled(
                format!(" {}", "─".repeat(rect.width.saturating_sub(4) as usize)),
                border(),
            )));

            let room = rect.height.saturating_sub(6).max(1) as usize;
            let first = window(matches.len(), *position, 0, room);
            for (index, item) in matches.iter().enumerate().skip(first).take(room) {
                let selected = index == *position;
                let line = Line::from(vec![
                    Span::styled(
                        if selected { "▸ " } else { "  " },
                        if selected { data() } else { quiet() },
                    ),
                    Span::styled(
                        format!("{:<32}", item.label),
                        if selected { heading() } else { body_text() },
                    ),
                    Span::styled(format!("{:>8}", item.hint), quiet()),
                ]);
                lines.push(if selected { line.style(cursor()) } else { line });
            }
            if matches.is_empty() {
                lines.push(Line::from(Span::styled("  no command matches", quiet())));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                " Enter run   ↑↓ choose   Esc cancel",
                quiet(),
            )));
            frame.render_widget(
                Paragraph::new(lines).block(panel("Command palette", true)),
                rect,
            );
        }
    }
}

/// A rectangle centred in `area`, never larger than it.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// The first row to draw, keeping the cursor inside a window of `height` rows.
fn window(count: usize, cursor: usize, desired: usize, height: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let height = height.max(1);
    // Never scrolled past the cursor, and never leaving it below the window.
    let mut first = desired.min(cursor);
    if cursor >= first + height {
        first = cursor + 1 - height;
    }
    first.min(count.saturating_sub(1))
}

/// Make text safe to draw.
///
/// A path or a branch name can contain a control character, and a control
/// character written to a terminal is not text, it is a command. Git refuses
/// most of these, but "most" is not a guarantee, and this is one line to remove
/// the question.
fn sanitise(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// Shorten to `width` characters, marking that it was shortened.
fn truncate(text: &str, width: usize) -> String {
    let cleaned = sanitise(text);
    if cleaned.chars().count() <= width {
        return cleaned;
    }
    let kept: String = cleaned.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// Clip to `width` characters without an ellipsis.
///
/// For fixed-width facts such as an ISO date, where the last character is not
/// the interesting part and an ellipsis would only take the place of a digit.
fn head(text: &str, width: usize) -> String {
    sanitise(text).chars().take(width).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn strip_width(labels: &[(String, bool)]) -> usize {
        labels.iter().map(|(l, _)| l.chars().count()).sum()
    }

    #[test]
    fn the_tab_strip_always_fits_and_always_names_the_current_view() {
        for width in [60usize, 80, 100, 120, 140] {
            for view in View::ALL {
                let labels = tab_labels(view, width);
                assert_eq!(
                    labels.len(),
                    View::ALL.len(),
                    "a tab went missing at {width}"
                );
                assert!(
                    strip_width(&labels) <= width,
                    "the strip is {} wide at {width}",
                    strip_width(&labels)
                );
                let active: Vec<_> = labels.iter().filter(|(_, a)| *a).collect();
                assert_eq!(active.len(), 1);
                assert!(active[0].0.contains(view.title()), "{view:?} at {width}");
            }
        }
    }

    #[test]
    fn a_wide_terminal_names_every_tab() {
        let labels = tab_labels(View::Dashboard, 400);
        for (label, view) in labels.iter().zip(View::ALL) {
            assert!(label.0.contains(view.title()), "{}", label.0);
        }
    }

    use crate::state::{
        AuditRow, BranchRow, CapRow, CheckRow, CommitRow, Overlay, Pending, RepoRow, StatusData,
    };

    fn draw(state: &State) -> String {
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal.draw(|frame| render(frame, state)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let area = buffer.area;
        let mut out = String::new();
        for y in 0..area.height {
            for x in 0..area.width {
                if let Some(cell) = buffer.cell((x, y)) {
                    out.push_str(cell.symbol());
                }
            }
            out.push('\n');
        }
        out
    }

    fn state_with_status() -> State {
        let mut state = State::default();
        state.home = "D:\\devd-test-home".to_string();
        state.git_version = "2.46.0.windows.1".to_string();
        state.repo = Some("D:/tmp/demo".to_string());
        state.status = Some(StatusData::from_json(&serde_json::json!({
            "branch": "main",
            "clean": false,
            "staged": [{ "status": "M", "path": "src/main.rs" }],
            "unstaged": [{ "status": "M", "path": "README.md" }],
            "untracked": ["notes.txt"],
            "conflicted": [],
            "ahead": 1,
            "behind": 0,
            "unborn": false,
            "in_progress": null
        })));
        state
    }

    #[test]
    fn the_header_shows_the_version_the_home_and_git() {
        let mut state = state_with_status();
        state.view = View::Dashboard;
        let screen = draw(&state);
        assert!(screen.contains("devd"));
        assert!(screen.contains("0.3.0") || screen.contains(env!("CARGO_PKG_VERSION")));
        assert!(screen.contains("devd-test-home"));
        assert!(screen.contains("2.46"));
        assert!(screen.contains("Dashboard"), "the tab strip is missing");
    }

    #[test]
    fn the_empty_states_are_sentences_not_blanks() {
        let mut state = State::default();
        state.view = View::Changes;
        let screen = draw(&state);
        assert!(
            screen.contains("No repository selected"),
            "an empty Changes view said nothing:\n{screen}"
        );

        state.view = View::Branches;
        let screen = draw(&state);
        assert!(screen.contains("No repository selected"), "{screen}");
    }

    #[test]
    fn the_changes_panel_shows_the_branch_and_each_file() {
        let mut state = state_with_status();
        state.view = View::Changes;
        let screen = draw(&state);
        assert!(
            screen.contains("main: 1 staged, 1 unstaged, 1 untracked"),
            "{screen}"
        );
        assert!(screen.contains("src/main.rs"), "{screen}");
        assert!(screen.contains("README.md"), "{screen}");
        assert!(screen.contains("notes.txt"), "{screen}");
        assert!(screen.contains("staged"), "{screen}");
        assert!(screen.contains("untracked"), "{screen}");
        // The footer tells the reader what the keys do.
        assert!(screen.contains("d discard"), "{screen}");
    }

    #[test]
    fn a_clean_tree_says_so_rather_than_showing_nothing() {
        let mut state = State::default();
        state.repo = Some("D:/tmp/demo".to_string());
        state.status = Some(StatusData::default());
        state.view = View::Changes;
        let screen = draw(&state);
        assert!(screen.contains("clean"), "{screen}");
    }

    #[test]
    fn history_shows_the_short_hash_and_the_subject() {
        let mut state = State::default();
        state.view = View::History;
        state.commits = vec![CommitRow {
            short: "abc1234".to_string(),
            subject: "Add the thing".to_string(),
            author: "Ian".to_string(),
            ..Default::default()
        }];
        let screen = draw(&state);
        assert!(screen.contains("abc1234"), "{screen}");
        assert!(screen.contains("Add the thing"), "{screen}");
    }

    #[test]
    fn branches_mark_the_current_one() {
        let mut state = State::default();
        state.view = View::Branches;
        state.branches = vec![
            BranchRow {
                name: "main".to_string(),
                current: true,
                ..Default::default()
            },
            BranchRow {
                name: "feature".to_string(),
                current: false,
                ..Default::default()
            },
        ];
        let screen = draw(&state);
        assert!(screen.contains("* main"), "{screen}");
        assert!(screen.contains("  feature"), "{screen}");
    }

    #[test]
    fn the_activity_panel_distinguishes_a_plan_from_an_application_and_a_refusal() {
        let mut state = State::default();
        state.view = View::Activity;
        state.audit = vec![
            AuditRow {
                at: "2026-10-19T00:00:00Z".to_string(),
                actor: "human:tui".to_string(),
                capability: "git.discard".to_string(),
                tier: "destructive".to_string(),
                ok: false,
                dry_run: false,
                message: "declined by the operator".to_string(),
            },
            AuditRow {
                at: "2026-10-19T00:00:01Z".to_string(),
                actor: "human:tui".to_string(),
                capability: "git.reset".to_string(),
                tier: "destructive".to_string(),
                ok: true,
                dry_run: true,
                message: "reset Hard to HEAD".to_string(),
            },
            AuditRow {
                at: "2026-10-19T00:00:02Z".to_string(),
                actor: "human:tui".to_string(),
                capability: "git.stage".to_string(),
                tier: "write".to_string(),
                ok: true,
                dry_run: false,
                message: "staged".to_string(),
            },
        ];
        let screen = draw(&state);
        assert!(screen.contains("refused"), "{screen}");
        assert!(screen.contains("plan"), "{screen}");
        assert!(screen.contains("applied"), "{screen}");
    }

    #[test]
    fn a_failing_check_is_visible_on_the_dashboard() {
        let mut state = State::default();
        state.view = View::Dashboard;
        state.checks = vec![
            CheckRow {
                name: "layout".to_string(),
                level: "ok".to_string(),
                detail: "D:\\devd-test-home".to_string(),
            },
            CheckRow {
                name: "git".to_string(),
                level: "fail".to_string(),
                detail: "git was not found on PATH".to_string(),
            },
        ];
        let screen = draw(&state);
        assert!(screen.contains("1 failing"), "{screen}");
        assert!(screen.contains("git was not found"), "{screen}");
    }

    #[test]
    fn an_approval_prompt_shows_the_plan_the_arguments_and_the_choice() {
        let mut state = State::default();
        state.view = View::Changes;
        let mut plan = devd_core::capability::Plan::new("git.discard", "discard 1 path");
        plan = plan
            .step("git restore -- notes.txt")
            .step("uncommitted changes to notes.txt are lost")
            .destructive(true);
        state.overlay = Overlay::approval(Pending {
            id: "git.discard".to_string(),
            plan: Some(plan),
            request: devd_core::capability::InvokeRequest {
                id: "git.discard".to_string(),
                args: serde_json::json!({ "repo": "D:/tmp/demo", "paths": ["notes.txt"] }),
                dry_run: false,
            },
        });
        let screen = draw(&state);
        assert!(screen.contains("destructive operation"), "{screen}");
        assert!(screen.contains("discard 1 path"), "{screen}");
        assert!(
            screen.contains("uncommitted changes to notes.txt are lost"),
            "{screen}"
        );
        assert!(
            screen.contains("notes.txt"),
            "the arguments are not shown: {screen}"
        );
        assert!(screen.contains("approve and run"), "{screen}");
        assert!(screen.contains("decline"), "{screen}");
    }

    #[test]
    fn an_operation_that_cannot_plan_says_so_in_the_prompt() {
        let mut state = State::default();
        state.overlay = Overlay::approval(Pending {
            id: "git.push.force".to_string(),
            plan: None,
            request: devd_core::capability::InvokeRequest {
                id: "git.push.force".to_string(),
                args: serde_json::json!({}),
                dry_run: false,
            },
        });
        let screen = draw(&state);
        assert!(screen.contains("cannot describe itself"), "{screen}");
    }

    #[test]
    fn a_prompt_shows_the_title_and_the_typed_text() {
        let mut state = State::default();
        state.overlay = Overlay::Prompt {
            kind: PromptKind::CommitMessage,
            input: "fix the parser".to_string(),
        };
        let screen = draw(&state);
        assert!(screen.contains("Commit message"), "{screen}");
        assert!(screen.contains("fix the parser"), "{screen}");
        assert!(screen.contains("Esc cancel"), "{screen}");
    }

    #[test]
    fn the_palette_shows_its_query_and_the_matching_command() {
        let mut state = State::default();
        state.overlay = Overlay::Palette {
            input: "hist".to_string(),
            cursor: 0,
        };
        let screen = draw(&state);
        assert!(screen.contains("Command palette"), "{screen}");
        assert!(screen.contains("hist"), "{screen}");
        assert!(screen.contains("History"), "{screen}");
        assert!(
            !screen.contains("Quit devd"),
            "a non-matching command is still listed:\n{screen}"
        );
    }

    #[test]
    fn the_capability_list_flags_what_needs_approval() {
        let mut state = State::default();
        state.view = View::Capabilities;
        state.capabilities = vec![
            CapRow {
                id: "git.status".to_string(),
                tier: "read".to_string(),
                summary: "Show status".to_string(),
                requires_approval: false,
                agent_safe: true,
            },
            CapRow {
                id: "git.discard".to_string(),
                tier: "destructive".to_string(),
                summary: "Discard changes".to_string(),
                requires_approval: true,
                agent_safe: true,
            },
        ];
        let screen = draw(&state);
        assert!(screen.contains("git.status"), "{screen}");
        assert!(screen.contains("git.discard"), "{screen}");
        assert!(screen.contains("approval"), "{screen}");
    }

    #[test]
    fn the_projects_panel_shows_the_path() {
        let mut state = State::default();
        state.view = View::Projects;
        state.projects = vec![RepoRow {
            name: "demo".to_string(),
            path: "D:/tmp/demo".to_string(),
            default_branch: Some("main".to_string()),
            remote_url: None,
        }];
        let screen = draw(&state);
        assert!(screen.contains("demo"), "{screen}");
        assert!(screen.contains("D:/tmp/demo"), "{screen}");
    }

    #[test]
    fn the_cursor_row_is_marked_and_the_window_follows_it() {
        let mut state = State::default();
        state.view = View::History;
        state.commits = (0..80)
            .map(|i| CommitRow {
                short: format!("hash{i:03}"),
                subject: format!("commit number {i}"),
                ..Default::default()
            })
            .collect();
        state.cursor = 75;
        let screen = draw(&state);
        assert!(
            screen.contains("commit number 75"),
            "the cursor row is off screen:\n{screen}"
        );
        assert!(
            !screen.contains("commit number 0"),
            "the window did not move:\n{screen}"
        );
    }

    #[test]
    fn a_control_character_in_a_path_cannot_reach_the_terminal() {
        // A branch name or path with an escape sequence in it is a command being
        // sent to the reader's terminal, not text. It must be neutralised.
        let mut state = State::default();
        state.view = View::Branches;
        state.branches = vec![BranchRow {
            name: "evil\u{1b}[2Jbranch".to_string(),
            current: false,
            ..Default::default()
        }];
        let screen = draw(&state);
        assert!(!screen.contains('\u{1b}'), "an escape reached the buffer");
        assert!(screen.contains("evil?[2Jbranch"), "{screen}");
    }

    #[test]
    fn the_window_keeps_the_cursor_visible() {
        assert_eq!(window(0, 0, 0, 10), 0);
        assert_eq!(window(100, 0, 0, 10), 0);
        assert_eq!(window(100, 9, 0, 10), 0);
        assert_eq!(window(100, 10, 0, 10), 1);
        assert_eq!(window(100, 50, 0, 10), 41);
        // A desired scroll is honoured as long as the cursor stays visible.
        assert_eq!(window(100, 20, 5, 10), 11);
        let first = window(100, 12, 30, 10);
        assert!(
            first <= 12 && 12 < first + 10,
            "the cursor fell outside the window: first={first}"
        );
    }

    #[test]
    fn head_clips_a_fixed_width_fact_without_hiding_its_last_digit() {
        assert_eq!(head("2026-12-05T07:31:18Z", 10), "2026-12-05");
        assert_eq!(head("abc", 5), "abc");
        // Characters, not bytes: a three-character word is not cut inside one.
        assert_eq!(head("日本語です", 3), "日本語");
    }

    #[test]
    fn clipping_is_character_safe_and_never_passes_a_control_character() {
        let alphabet = ['a', 'é', '日', '—', '😀', '\u{1b}', '\u{7f}', '\n', '\t', ' '];
        let mut seed = 0x51ce_2026u64;
        for _ in 0..2_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let len = 1 + (seed as usize % 40);
            let mut text = String::new();
            for _ in 0..len {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                text.push(alphabet[seed as usize % alphabet.len()]);
            }
            let width = (seed as usize % 20) + 1;
            let short = truncate(&text, width);
            let head = head(&text, width);
            assert!(short.chars().count() <= width, "{short:?} wider than {width}");
            assert!(head.chars().count() <= width, "{head:?} wider than {width}");
            assert!(
                short.chars().all(|c| !c.is_control()),
                "an escape reached the terminal: {short:?}"
            );
            assert!(
                head.chars().all(|c| !c.is_control()),
                "an escape reached the terminal: {head:?}"
            );
        }
    }

    #[test]
    fn truncate_marks_that_it_shortened() {
        assert_eq!(truncate("abc", 5), "abc");
        assert_eq!(truncate("abcdef", 4), "abc…");
        // Multi-byte characters are counted as characters, not bytes.
        assert_eq!(truncate("héllo", 4), "hél…");
    }
}
