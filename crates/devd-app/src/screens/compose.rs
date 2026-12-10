//! The message box: what you type, and what you can reach from it.
//!
//! `/` opens the skills devd can load ("/review", "/frontend"), `@` opens the
//! team ("@qa check the checkout flow"), `+` attaches files and folders, and the
//! row underneath says which model, how much effort and which mode the next
//! message goes out with. Every choice here is passed to `chat.send`; nothing is
//! drawn that does not do something.
//!
//! A skill or a member is written into the message as plain text. devd's
//! assistant reads `/name` as "load this skill first" and `@name` as "hand this
//! to that member" (its prompt says so), so the same words work typed by hand,
//! pasted, or sent by an agent over the API.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use devd_app_core::annotate::{self, Mark, Point, Tool};
use devd_app_core::nav::Route;
use devd_app_core::sync::Mutation;
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, FontWeight, Hsla, MouseButton, Pixels,
    PathPromptOptions, Window, canvas, deferred, div, fill, point, prelude::*, px, relative,
    size as gpui_size,
};
use serde_json::{json, Value};

use crate::shell::Shell;
use crate::ui::input::TextInput;
use crate::state::{devd, q};
use crate::theme::{mono, size, theme};
use crate::ui::{self, Button, ButtonKind, icon};

/// Which popover is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Open {
    /// None.
    #[default]
    Nothing,
    /// The attach menu.
    Plus,
    /// Model and effort.
    Model,
    /// How much it may do without asking.
    Mode,
}

/// The modes `chat.send` accepts, with what each means.
pub const MODES: &[(&str, &str, &str)] = &[
    (
        "auto",
        "Auto",
        "Works on its own and asks before anything risky",
    ),
    ("manual", "Ask first", "Asks before every change it makes"),
    ("plan", "Plan", "Reads and plans; changes nothing"),
    (
        "bypass",
        "Bypass",
        "Never asks. Use it only in a copy you can throw away",
    ),
];

/// The efforts `chat.send` accepts.
pub const EFFORTS: &[(&str, &str)] = &[
    ("none", "Off"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("extra", "Extra"),
    ("max", "Max"),
];

/// The effort level a conversation's stored choice names, as the composer holds it.
///
/// A conversation that never chose one has no level, and the chip then says what the default is
/// rather than what was last picked somewhere else.
pub fn level(effort: Option<&str>) -> Option<&'static str> {
    let effort = effort?;
    EFFORTS
        .iter()
        .find(|(id, _)| *id == effort)
        .map(|(id, _)| *id)
}

/// What the message box has chosen, beyond its text.
#[derive(Default)]
pub struct Compose {
    /// The popover that is open.
    pub open: Open,
    /// The mode chosen, or None to leave it as the conversation has it.
    pub mode: Option<&'static str>,
    /// The effort chosen, or None for the ordinary default.
    pub effort: Option<&'static str>,
    /// The conversation these choices belong to, so the effort can be read from it when it opens
    /// instead of showing whatever was last picked in this window.
    pub thread: Option<String>,
    /// The provider and model chosen, or None for the default one.
    pub model: Option<(String, String)>,
    /// Files and folders attached to the next message.
    pub files: Vec<PathBuf>,
    /// The picture being drawn on, if one is: the panel replaces the text box
    /// while it is open, so nothing around it moves.
    pub annotating: Option<Annotating>,
    /// The highlighted row of the `/` or `@` menu.
    pub selected: usize,
    /// The popover a press outside it just closed, and when: the same press lands on the button that opened it.
    pub dismissed: Option<(Open, std::time::Instant)>,
    /// What scrolls the `/` and `@` menu, so every match can be reached and the highlighted one stays in view.
    pub list_scroll: gpui::ScrollHandle,
    /// The buttons have moved under the text. Once a message needs a second row it keeps the stacked layout until
    /// the box is emptied: the two layouts give the text different widths, and switching back and forth at the
    /// point where it just fits would make the box flicker as you type.
    pub stacked: std::cell::Cell<bool>,
}

impl Compose {
    /// What pressing a popover's button does: open it, or close it when it is open. A press that has just closed
    /// it from outside is that same press arriving at its button, and must not open it again.
    pub fn toggle(&mut self, which: Open) {
        let just_closed = self.dismissed.take().is_some_and(|(was, at)| {
            was == which && at.elapsed() < std::time::Duration::from_millis(300)
        });
        self.open = if self.open == which || just_closed {
            Open::Nothing
        } else {
            which
        };
    }
}

/// A decoded picture and its own size, so a mark can be stored in its pixels.
#[derive(Clone)]
struct Picture {
    image: std::sync::Arc<gpui::RenderImage>,
    width: u32,
    height: u32,
}

/// Drawing on a picture before it is attached.
pub struct Annotating {
    /// The file the picture came from.
    source: PathBuf,
    name: String,
    width: u32,
    height: u32,
    image: std::sync::Arc<gpui::RenderImage>,
    /// Committed marks, in image pixels.
    marks: Vec<Mark>,
    /// The arrow being dragged, or the stroke still arriving.
    live: Option<Mark>,
    /// A label being typed but not yet committed.
    pending: Option<PendingLabel>,
    tool: Tool,
    color: [u8; 3],
    /// Where the picture was drawn, measured during prepaint.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where typing goes while a label is being written.
    focus: gpui::FocusHandle,
    /// How far in the picture is zoomed, and how far it is panned from centre.
    zoom: f32,
    pan: Point,
    panning: Option<(gpui::Point<Pixels>, Point)>,
    dragging: bool,
    error: Option<String>,
}

/// A label's anchor and the text typed so far.
struct PendingLabel {
    at: Point,
    text: String,
}

/// The inks a mark may use. The first is a blue that reads on a light and a
/// dark picture; the last two are for the ones it does not.
const INKS: &[[u8; 3]] = &[
    [37, 99, 235],
    [239, 68, 68],
    [34, 197, 94],
    [168, 85, 247],
    [255, 255, 255],
    [0, 0, 0],
];

fn ink_color(rgb: [u8; 3]) -> Hsla {
    gpui::rgb((u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2])).into()
}

/// A popover that closes when the window is pressed anywhere outside it.
fn dismissable(menu: gpui::Div, which: Open, cx: &mut Context<Shell>) -> impl IntoElement {
    let name = format!("popover.{which:?}");
    let menu = menu
        .id(gpui::ElementId::Name(name.clone().into()))
        .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
            let compose = this.compose_of(this.front_screen());
            if compose.open == which {
                compose.open = Open::Nothing;
                compose.dismissed = Some((which, std::time::Instant::now()));
                cx.notify();
            }
        }));
    // Fade, not rise: the menu is positioned from the box it belongs to, and moving it would move that.
    ui::motion::fade(
        menu,
        gpui::ElementId::Name(format!("{name}.enter").into()),
        ui::motion::FAST,
    )
}

/// One row of the `/` or `@` menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// What goes into the message: `/review`, `@qa`.
    pub insert: String,
    /// The name shown.
    pub title: String,
    /// What it is for.
    pub detail: String,
}

/// The word being typed, when it is a `/` or `@` something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    /// `/` or `@`.
    pub mark: char,
    /// What follows the mark.
    pub query: String,
    /// Where the word starts in the text.
    pub start: usize,
}

/// The `/` or `@` word at the end of the text, if that is what is being typed.
pub fn trigger(text: &str) -> Option<Trigger> {
    let start = text
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let word = &text[start..];
    let mark = word.chars().next().filter(|c| *c == '/' || *c == '@')?;
    let query = &word[1..];
    // A path ("/usr/bin") or an address is not a skill.
    if query
        .chars()
        .any(|c| !(c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')))
    {
        return None;
    }
    Some(Trigger {
        mark,
        query: query.to_string(),
        start,
    })
}

/// The entries that fit what has been typed: names that begin with it first, then names
/// that contain it, then descriptions that do.
pub fn matching(entries: &[Entry], query: &str) -> Vec<Entry> {
    let q = query.to_lowercase();
    let name = |e: &Entry| e.insert[1..].to_lowercase();
    let mut out: Vec<Entry> = entries
        .iter()
        .filter(|e| name(e).starts_with(&q))
        .cloned()
        .collect();
    out.extend(
        entries
            .iter()
            .filter(|e| !name(e).starts_with(&q) && name(e).contains(&q))
            .cloned(),
    );
    out.extend(
        entries
            .iter()
            .filter(|e| {
                !name(e).contains(&q)
                    && (e.title.to_lowercase().contains(&q) || e.detail.to_lowercase().contains(&q))
            })
            .cloned(),
    );
    out
}

/// The text with the word being typed replaced by the chosen entry.
pub fn accept(text: &str, trigger: &Trigger, insert: &str) -> String {
    format!("{}{insert} ", &text[..trigger.start])
}

/// The message as it is sent: what was typed, and the files that go with it.
pub fn with_files(message: &str, files: &[PathBuf]) -> String {
    if files.is_empty() {
        return message.to_string();
    }
    let list: Vec<String> = files.iter().map(|f| format!("- {}", f.display())).collect();
    // The marker is the one the agent reads pictures by, and the list goes last so
    // every path is the last thing in the message whatever was typed above it.
    format!(
        "{message}\n\nAttached files:\n{}\n",
        list.join("\n")
    )
}

/// The attachment markers the model reads. They are not part of what the person
/// wrote, so the transcript hides them and shows the files as chips instead.
const ATTACH_MARKERS: [&str; 2] = [
    "\n\nAttached files:\n",
    "\n\nAttached (read them from disk):\n",
];

/// A message as a person sees it: their words, without the attachment list.
pub fn visible_message(text: &str) -> &str {
    for marker in ATTACH_MARKERS {
        if let Some(at) = text.find(marker) {
            return text[..at].trim_end();
        }
    }
    text
}

/// The paths a message carried, in the order they were attached.
pub fn attached_paths(text: &str) -> Vec<String> {
    for marker in ATTACH_MARKERS {
        if let Some(at) = text.find(marker) {
            return text[at + marker.len()..]
                .lines()
                .filter_map(|line| line.strip_prefix("- "))
                .map(|path| path.trim().to_string())
                .filter(|path| !path.is_empty())
                .collect();
        }
    }
    Vec::new()
}

/// The menu for the word being typed: where it starts and what it offers.
pub fn completion(text: &str, cx: &gpui::App) -> Option<(Trigger, Vec<Entry>)> {
    let trig = trigger(text)?;
    let sync = &devd(cx).sync;
    let entries: Vec<Entry> = if trig.mark == '/' {
        sync.watch(&q::skills())
            .list("")
            .iter()
            .filter_map(|s| {
                let name = s["name"].as_str()?;
                Some(Entry {
                    insert: format!("/{name}"),
                    title: name.to_string(),
                    detail: s["description"].as_str().unwrap_or_default().to_string(),
                })
            })
            .collect()
    } else {
        sync.watch(&q::roles())
            .list("")
            .iter()
            .filter_map(|r| {
                let id = r["id"].as_str()?;
                Some(Entry {
                    insert: format!("@{id}"),
                    title: r["title"].as_str().unwrap_or(id).to_string(),
                    detail: r["summary"].as_str().unwrap_or_default().to_string(),
                })
            })
            .collect()
    };
    let found = matching(&entries, &trig.query);
    (!found.is_empty()).then_some((trig, found))
}

/// The model the next message uses, in words.
fn model_label(held: &Compose, providers: &[Value]) -> String {
    if let Some((_, model)) = &held.model {
        return model.clone();
    }
    providers
        .iter()
        .find(|p| p["is_default"] == serde_json::json!(true))
        .and_then(|p| p["default_model"].as_str())
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "No model yet".to_string())
}

/// The provider of the model the next message uses: its id and its name.
fn model_provider(held: &Compose, providers: &[Value]) -> (String, String) {
    let found = match &held.model {
        Some((id, _)) => providers.iter().find(|p| p["id"].as_str() == Some(id)),
        None => providers
            .iter()
            .find(|p| p["is_default"] == serde_json::json!(true)),
    };
    found
        .map(|p| {
            (
                p["preset"]
                    .as_str()
                    .or(p["id"].as_str())
                    .unwrap_or_default()
                    .to_string(),
                p["label"].as_str().unwrap_or_default().to_string(),
            )
        })
        .unwrap_or_default()
}

/// One row of a popover.
fn option(
    id: gpui::ElementId,
    title: &str,
    detail: &str,
    current: bool,
    on: bool,
    cx: &gpui::App,
) -> gpui::Stateful<gpui::Div> {
    option_with(id, None, title, detail, current, on, cx)
}

/// A row that starts with a vendor's mark, after the tick.
fn option_with(
    id: gpui::ElementId,
    mark: Option<gpui::Div>,
    title: &str,
    detail: &str,
    current: bool,
    on: bool,
    cx: &gpui::App,
) -> gpui::Stateful<gpui::Div> {
    let t = theme(cx);
    ui::row(id, on, cx)
        .min_h(px(34.0))
        .child(
            div()
                .w(px(14.0))
                .flex_none()
                .when(current, |d| d.child(icon("check", 13.0, t.accent))),
        )
        .children(mark)
        .child(
            div()
                .flex_none()
                .text_size(px(size::TEXT))
                .font_weight(FontWeight::MEDIUM)
                .child(title.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(size::TEXT_SM))
                .text_color(t.muted)
                .child(ui::Clip::new(detail.to_string())),
        )
}

/// A row whose words matter as much as its name: the name, and under it what it means, in full and wrapped.
/// What a mode allows is a decision about risk, so none of it is cut short.
fn choice(id: gpui::ElementId, title: &str, detail: &str, current: bool, cx: &gpui::App) -> gpui::Stateful<gpui::Div> {
    let t = theme(cx);
    ui::row(id, false, cx)
        .items_start()
        .py(px(7.0))
        .child(
            div()
                .w(px(14.0))
                .h(px(20.0))
                .flex_none()
                .flex()
                .items_center()
                .when(current, |d| d.child(icon("check", 13.0, t.accent))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(div().text_size(px(size::TEXT)).line_height(px(20.0)).font_weight(FontWeight::MEDIUM).child(title.to_string()))
                .child(div().text_size(px(size::TEXT_SM)).text_color(t.muted).child(detail.to_string())),
        )
}

/// What stands before a row's name: a picture, or the symbol that calls it up.
enum Lead {
    /// An icon from the table.
    Icon(&'static str),
    /// A character typed to reach this: `/` for a skill, `@` for a teammate.
    Symbol(char),
}

/// A row of the attach menu or of the `/` and `@` menu. Its first element is a small tile holding the
/// icon or symbol, so every row reads the same way: what it is, then its name, then a word about it.
fn menu_row(
    id: gpui::ElementId,
    lead: Lead,
    title: &str,
    detail: &str,
    on: bool,
    cx: &gpui::App,
) -> gpui::Stateful<gpui::Div> {
    let t = theme(cx);
    // The icon or symbol stands on its own, in a fixed column so the names line up: no tile around it.
    let tile = div()
        .w(px(14.0))
        .h(px(20.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    let tile = match lead {
        Lead::Icon(name) => tile.child(icon(name, 14.0, t.muted)),
        Lead::Symbol(mark) => tile.child(
            div()
                .font_family(crate::theme::mono())
                .text_size(px(size::TEXT))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.accent)
                .child(mark.to_string()),
        ),
    };
    // The mark belongs to its name, so it sits close to it; the description keeps its distance.
    ui::row(id, on, cx)
        .min_h(px(38.0))
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.0))
                .child(tile)
                .child(
                    div()
                        .text_size(px(size::TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(size::TEXT_SM))
                .text_color(t.muted)
                .child(ui::Clip::new(detail.to_string())),
        )
}

/// A floating list tied to the message box. It opens above the box, or below it where the box sits too
/// near the top of the window to leave room, as it does on Home.
fn popover(cx: &gpui::App, below: bool) -> gpui::Div {
    let t = theme(cx);
    let at = div().absolute().left(px(0.0));
    (if below {
        at.top(relative(1.0)).mt(px(8.0))
    } else {
        at.bottom(relative(1.0)).mb(px(8.0))
    })
    .p(px(5.0))
    .flex()
    .flex_col()
    .gap(px(1.0))
    .rounded(px(size::RADIUS_L))
    .border_1()
    .border_color(t.line_strong)
    .bg(t.raised)
    .shadow_lg()
    .occlude()
}

/// The message box, its menus and the row of choices under it.
pub fn view(
    shell: &Shell,
    screen: crate::shell::ComposerScreen,
    hint: &'static str,
    widest: f32,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = theme(cx).clone();
    // The screen this box is drawn on, kept where the box's own buttons can find it: the Assistant's
    // box and Home's are separate controls with separate attachments and choices.
    shell.composer_screen.set(screen);
    let input = shell.composer_of(screen);
    let text = input.read(cx).text().to_string();
    let compose = match screen {
        crate::shell::ComposerScreen::Home => &shell.compose,
        crate::shell::ComposerScreen::Assistant => &shell.chat_compose,
    };
    let inventory = devd(cx).sync.watch(&q::inventory());
    let providers: Vec<Value> = inventory.list("/providers").to_vec();
    let sendable = !text.trim().is_empty();
    let below = matches!(shell.history.current(), devd_app_core::nav::Route::Home);

    let mut root = div()
        .relative()
        .w_full()
        .max_w(px(widest))
        .mx_auto()
        .flex()
        .flex_col()
        .gap(px(6.0));

    // What `/` or `@` offers, above the box.
    if let Some((trig, found)) = completion(&text, cx) {
        let at = compose.selected.min(found.len() - 1);
        let mut menu = popover(cx, below).w_full();
        let heading = format!(
            "{} · {}",
            if trig.mark == '/' { "SKILLS" } else { "THE TEAM" },
            found.len()
        );
        menu = menu.child(div().px(px(10.0)).py(px(4.0)).child(ui::eyebrow(heading, cx)));
        // Every match, in a list about eight rows tall that scrolls; the highlighted row is kept in view as the
        // arrow keys move it.
        let mut list = div()
            .id("compose.completions")
            .max_h(px(336.0))
            .overflow_y_scroll()
            .track_scroll(&compose.list_scroll)
            .flex()
            .flex_col();
        for (n, entry) in found.iter().enumerate() {
            let (insert, from) = (entry.insert.clone(), trig.clone());
            list = list.child(
                div()
                    .child(
                        menu_row(
                            ui::nid(
                                if trig.mark == '/' {
                                    "compose.skill"
                                } else {
                                    "compose.member"
                                },
                                n,
                            ),
                            Lead::Symbol(trig.mark),
                            entry.insert.trim_start_matches(trig.mark),
                            &entry.detail,
                            n == at,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                let now = holding(this).read(cx).text().to_string();
                                let text = accept(&now, &from, &insert);
                                this.composer
                                    .update(cx, |input, cx| input.set_text(text, cx));
                            },
                        )),
                    )
                    .into_any_element(),
            );
        }
        menu = menu.child(list);
        root = root.child(deferred(menu).with_priority(10));
    }

    match compose.open {
        Open::Plus => {
            let menu = popover(cx, below)
                .w(px(330.0))
                .child(
                    menu_row(
                        "compose.add.files".into(),
                        Lead::Icon("file"),
                        "Add files",
                        "Attach them to this message",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.attach(false, cx))),
                )
                .child(
                    menu_row(
                        "compose.add.folder".into(),
                        Lead::Icon("folder"),
                        "Add a folder",
                        "Give it everything inside",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.attach(true, cx))),
                )
                .child(div().h(px(1.0)).mx(px(8.0)).my(px(3.0)).bg(t.line))
                .child(
                    menu_row(
                        "compose.add.skill".into(),
                        Lead::Symbol('/'),
                        "Use a skill",
                        "Load its instructions first",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_word("/", cx))),
                )
                .child(
                    menu_row(
                        "compose.add.member".into(),
                        Lead::Symbol('@'),
                        "Ask a team member",
                        "Hand it to one teammate",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_word("@", cx))),
                );
            root = root.child(deferred(dismissable(menu, Open::Plus, cx)).with_priority(10));
        }
        Open::Model => {
            // Wide enough for the effort row: its label and six choices did not fit in 340px, and "Max" was cut off.
            let mut menu = popover(cx, below).w(px(420.0));
            menu = menu.child(
                div()
                    .px(px(10.0))
                    .py(px(4.0))
                    .child(ui::eyebrow("MODEL", cx)),
            );
            let current = model_label(compose, &providers);
            let mut shown = 0;
            // Providers with a key, and the default one even without: its models are what
            // the next message would use, and a row that says it needs a key beats an empty list.
            for provider in providers.iter().filter(|p| {
                p["configured"] == serde_json::json!(true)
                    || p["is_default"] == serde_json::json!(true)
            }) {
                let pid = provider["id"].as_str().unwrap_or_default().to_string();
                let ready = provider["configured"] == serde_json::json!(true);
                for model in provider["models"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[])
                    .iter()
                    .take(6)
                {
                    let mid = model["model_id"].as_str().unwrap_or_default().to_string();
                    let name = provider["label"].as_str().unwrap_or_default().to_string();
                    let label = if ready {
                        name.clone()
                    } else {
                        format!("{name} · needs a key")
                    };
                    let (p2, m2) = (pid.clone(), mid.clone());
                    menu = menu.child(
                        option_with(
                            ui::nid("compose.model", shown),
                            Some(ui::brand(
                                provider["preset"].as_str().unwrap_or(&pid),
                                &name,
                                18.0,
                                cx,
                            )),
                            &mid,
                            &label,
                            mid == current,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                held(this).open = Open::Nothing;
                                if ready {
                                    held(this).model = Some((p2.clone(), m2.clone()));
                                    cx.notify();
                                } else {
                                    // It cannot answer without a key: go where one is added.
                                    this.go(Route::Intelligence, cx);
                                }
                            },
                        )),
                    );
                    shown += 1;
                }
            }
            if shown == 0 {
                menu = menu.child(
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .text_size(px(size::TEXT_SM))
                        .text_color(t.muted)
                        .child("No model is ready. Add a key in Intelligence."),
                );
            }
            menu = menu.child(
                option(
                    "compose.model.more".into(),
                    "More models",
                    "in Intelligence",
                    false,
                    false,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    held(this).open = Open::Nothing;
                    this.go(Route::Intelligence, cx);
                })),
            );
            let mut efforts = div()
                .px(px(10.0))
                .py(px(6.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .w(px(56.0))
                        .text_size(px(size::TEXT_SM))
                        .text_color(t.muted)
                        .child("Effort"),
                );
            for (n, (id, label)) in EFFORTS.iter().enumerate() {
                let on =
                    compose.effort == Some(*id) || (compose.effort.is_none() && *id == "medium");
                let pick = *id;
                efforts = efforts.child(
                    Button::new(ui::nid("compose.effort", n), *label)
                        .kind(if on {
                            ButtonKind::Secondary
                        } else {
                            ButtonKind::Ghost
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            held(this).effort = Some(pick);
                            cx.notify();
                        })),
                );
            }
            let menu = menu.child(div().h(px(1.0)).mx(px(8.0)).my(px(4.0)).bg(t.line)).child(efforts);
            root = root.child(deferred(dismissable(menu, Open::Model, cx)).with_priority(10));
        }
        Open::Mode => {
            let mut menu = popover(cx, below).w(px(340.0));
            menu = menu.child(
                div()
                    .px(px(10.0))
                    .py(px(4.0))
                    .child(ui::eyebrow("WHAT IT MAY DO", cx)),
            );
            for (n, (id, label, detail)) in MODES.iter().enumerate() {
                let pick = *id;
                menu = menu.child(
                    choice(
                        ui::nid("compose.mode", n),
                        label,
                        detail,
                        compose.mode.unwrap_or("auto") == *id,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            held(this).mode = Some(pick);
                            held(this).open = Open::Nothing;
                            cx.notify();
                        },
                    )),
                );
            }
            root = root.child(deferred(dismissable(menu, Open::Mode, cx)).with_priority(10));
        }
        Open::Nothing => {}
    }

    // The box: files attached, the text, and the buttons. A picture is shown as itself, the way
    // the page's composer shows it: a thumbnail with its name and a press to open it full size.
    // Anything else keeps its file mark and its name.
    let mut files = div().flex().flex_wrap().gap(px(6.0));
    for (n, file) in compose.files.iter().enumerate() {
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| file.display().to_string());
        let attach = Button::icon_only(ui::nid("compose.unattach", n), "x").on_click(
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                if n < held(this).files.len() {
                    held(this).files.remove(n);
                }
                cx.notify();
            }),
        );
        let chip = match preview(file) {
            Some(picture) => {
                // Pressing the picture draws on it; the file itself is still one
                // click away in the project's Files view.
                let source = file.clone();
                let drawing = picture.clone();
                div()
                    .w(px(74.0))
                    .rounded(px(size::RADIUS))
                    .border_1()
                    .border_color(t.line)
                    .bg(t.surface)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(56.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(t.bg)
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                                let name = source
                                    .file_name()
                                    .map(|name| name.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                held(this).annotating = Some(Annotating {
                                    source: source.clone(),
                                    name,
                                    width: drawing.width,
                                    height: drawing.height,
                                    image: drawing.image.clone(),
                                    marks: Vec::new(),
                                    live: None,
                                    pending: None,
                                    tool: Tool::Draw,
                                    color: INKS[0],
                                    bounds: Rc::new(Cell::new(None)),
                                    focus: cx.focus_handle(),
                                    zoom: 1.0,
                                    pan: Point::new(0.0, 0.0),
                                    panning: None,
                                    dragging: false,
                                    error: None,
                                });
                                cx.notify();
                            }))
                            .child(
                                gpui::img(gpui::ImageSource::Render(picture.image))
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Contain),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .right(px(3.0))
                                    .bottom(px(3.0))
                                    .p(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(t.raised)
                                    .child(ui::icon("pen", 11.0, t.text)),
                            ),
                    )
                    .child(
                        div()
                            .px(px(4.0))
                            .py(px(2.0))
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .text_size(px(size::TEXT_XS))
                            .child(div().flex_1().min_w_0().child(ui::Clip::new(name)))
                            .child(attach),
                    )
            }
            None => {
                let kind = if file.is_dir() { "folder" } else { "file" };
                div()
                    .h(px(26.0))
                    .pl(px(8.0))
                    .pr(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(size::RADIUS))
                    .border_1()
                    .border_color(t.line)
                    .bg(t.surface)
                    .text_size(px(size::TEXT_SM))
                    .child(icon(kind, 13.0, t.faint))
                    .child(div().max_w(px(180.0)).child(ui::Clip::new(name)))
                    .child(attach)
            }
        };
        files = files.child(chip);
    }
    let mut boxed = div()
        .px(px(8.0))
        .py(px(8.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .rounded(px(size::RADIUS_L))
        .border_1()
        .border_color(t.line_strong)
        .bg(t.raised)
        .text_size(px(size::TEXT_MD))
        .line_height(px(22.0));
    if !compose.files.is_empty() {
        boxed = boxed.child(div().px(px(4.0)).child(files));
    }
    if let Some(annotating) = &compose.annotating {
        boxed = boxed.child(annotation_panel(annotating, screen, cx));
    }
    let plus = Button::icon_only("compose.plus", "plus").on_click(cx.listener(
        |this, _: &ClickEvent, _, cx| {
            held(this).toggle(Open::Plus);
            cx.notify();
        },
    ));
    let field = div()
        .flex_1()
        .min_w_0()
        .py(px(3.0))
        .child(input.clone());
    // Next to send: hand this message to the team instead. A project-shaped request used to
    // become a single agent's conversation with no plan, no worktree and no verdict, because
    // the only way to start a run was to know the phrase "have the team ..." - this is the
    // one visible way to choose it. The plan still comes back for approval before any work.
    let team = Button::new("composer.team", "Team")
                    .disabled(!sendable)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        let goal = holding(this).read(cx).text().trim().to_string();
                        if goal.is_empty() {
                            return;
                        }
                        this.confirm(
                            "Hand this to the team?",
                            format!(
                                "A planner will propose a plan for:\n\n{}\n\nNothing is built until you approve that plan.",
                                goal
                            ),
                            "Start a run",
                            false,
                            Mutation::new("team.start", json!({ "goal": goal })),
                            window,
                            cx,
                        );
                    }));
    let send = Button::icon_only("composer.send", "arrow-up")
        .kind(ButtonKind::Primary)
        .disabled(!sendable)
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.submit_composer(window, cx)
        }));
    // A one-line message is one row: attach, the text, send. Once it runs to a second row the text takes the
    // box's whole width and the buttons sit in a row of their own under it, as in every editor people write long
    // prompts in: beside the text, they took a column out of every line of a long message.
    let stacked = !text.is_empty()
        && (compose.stacked.get() || text.contains('\n') || input.read(cx).rows() > 1);
    compose.stacked.set(stacked);
    if stacked {
        boxed = boxed.child(field).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(plus)
                .child(div().flex_1())
                .child(team)
                .child(send),
        );
    } else {
        boxed = boxed.child(
            div()
                .flex()
                .items_end()
                .gap(px(8.0))
                .child(plus)
                .child(field)
                .child(team)
                .child(send),
        );
    }
    root = root.child(boxed);

    // Under the box: the model, the effort and the mode the next message goes out with.
    let chip = |id: &'static str, label: String, open: Open, cx: &mut Context<Shell>| {
        Button::new(id, label)
            .icon(if open == Open::Model {
                "models"
            } else {
                "lock"
            })
            .kind(ButtonKind::Ghost)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                held(this).toggle(open);
                cx.notify();
            }))
    };
    let effort = EFFORTS
        .iter()
        .find(|(id, _)| Some(*id) == compose.effort)
        .map(|(_, l)| *l)
        .unwrap_or("Medium");
    let effort = if effort == "Off" { "Thinking off".to_string() } else { effort.to_string() };
    let mode = MODES
        .iter()
        .find(|(id, _, _)| Some(*id) == compose.mode)
        .map(|(_, l, _)| *l)
        .unwrap_or("Auto");
    let mut under = div().px(px(2.0)).flex().items_center().gap(px(4.0));
    // The model chip carries its vendor's mark, so which model is answering is seen at a glance.
    let (provider_id, provider_name) = model_provider(compose, &providers);
    let model_chip = div()
        .id("compose.model.chip")
        .h(px(size::CONTROL))
        .px(px(8.0))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .rounded(px(size::RADIUS))
        .text_size(px(size::TEXT_SM))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.muted)
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .child(ui::brand(&provider_id, &provider_name, 18.0, cx))
        .child(format!("{} · {effort}", model_label(compose, &providers)))
        .child(icon("chevron-down", 12.0, t.faint))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            held(this).toggle(Open::Model);
            cx.notify();
        }));
    under =
        under
            .child(model_chip)
            .child(chip("compose.mode.chip", mode.to_string(), Open::Mode, cx));
    under = under.child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .justify_end()
            .text_size(px(size::TEXT_XS))
            .text_color(t.faint)
            .font_family(mono())
            .child(ui::Clip::new(hint)),
    );
    root.child(under).into_any_element()
}

impl Shell {
    /// Send what is in the box.
    pub fn submit_composer(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.send(window, cx);
    }

    /// The text of a screen's box changed: close any popover, restart the menu at its first row,
    /// and give the arrows to the menu while one is showing.
    pub fn compose_changed(&mut self, screen: crate::shell::ComposerScreen, cx: &mut Context<Self>) {
        let input = self.composer_of(screen).clone();
        let text = input.read(cx).text().to_string();
        let showing = completion(&text, cx).is_some();
        input.update(cx, |input, _| input.steer(showing));
        let compose = self.compose_of(screen);
        compose.selected = 0;
        compose.list_scroll.scroll_to_item(0);
        compose.open = Open::Nothing;
        cx.notify();
    }

    /// Move the highlight in the `/` or `@` menu.
    pub fn compose_step(&mut self, screen: crate::shell::ComposerScreen, by: isize, cx: &mut Context<Self>) {
        let text = self.composer_of(screen).read(cx).text().to_string();
        if let Some((_, found)) = completion(&text, cx) {
            let n = found.len() as isize;
            let compose = self.compose_of(screen);
            compose.selected = (compose.selected as isize + by).rem_euclid(n) as usize;
            compose.list_scroll.scroll_to_item(compose.selected);
            cx.notify();
        }
    }

    /// Enter in the box: take the highlighted entry if a menu is showing. True when it did.
    pub fn compose_pick(&mut self, screen: crate::shell::ComposerScreen, cx: &mut Context<Self>) -> bool {
        let input = self.composer_of(screen).clone();
        let text = input.read(cx).text().to_string();
        let Some((trig, found)) = completion(&text, cx) else {
            return false;
        };
        let at = self.compose_of(screen).selected.min(found.len() - 1);
        let next = accept(&text, &trig, &found[at].insert);
        input.update(cx, |input, cx| input.set_text(next, cx));
        true
    }

    /// Escape in the box: close what is open.
    pub fn compose_cancel(&mut self, screen: crate::shell::ComposerScreen, cx: &mut Context<Self>) {
        self.compose_of(screen).open = Open::Nothing;
        cx.notify();
    }

    /// Open a new conversation with `text` in the Assistant's box, ready to finish and send. Used
    /// where a screen hands a task to the assistant, such as Make a theme in Settings.
    pub fn ask_assistant(&mut self, text: &str, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.go(devd_app_core::nav::Route::Assistant(None), cx);
        let _ = self.sync_draft(cx);
        let input = self.chat_composer.clone();
        input.update(cx, |input, cx| input.set_text(text.to_string(), cx));
        window.focus(&gpui::Focusable::focus_handle(input.read(cx), cx));
        cx.notify();
    }

    /// Begin a `/` or `@` word at the end of the message, in the box of the screen in front.
    pub fn start_word(&mut self, mark: &str, cx: &mut Context<Self>) {
        let input = self.composer_of(self.front_screen()).clone();
        let mut text = input.read(cx).text().to_string();
        if !text.is_empty() && !text.ends_with(char::is_whitespace) {
            text.push(' ');
        }
        text.push_str(mark);
        input.update(cx, |input, cx| input.set_text(text, cx));
    }
    /// Ask for files or folders and attach what is chosen.
    pub fn attach(&mut self, folders: bool, cx: &mut Context<Self>) {
        self.compose_of(self.front_screen()).open = Open::Nothing;
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                this.update(cx, |this, cx| {
                    for path in paths {
                        if !held(this).files.contains(&path) {
                            held(this).files.push(path);
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        cx.notify();
    }
}

/// The box of the screen the panel belongs to, not whichever composer is in front.
fn compose_at(shell: &mut Shell, screen: crate::shell::ComposerScreen) -> &mut Compose {
    shell.compose_of(screen)
}

/// The picture as the panel draws it: a header, the tools, the picture and its
/// marks. While this is open the text box waits; nothing around it moves.
fn annotation_panel(
    anim: &Annotating,
    screen: crate::shell::ComposerScreen,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let t = theme(cx).clone();
    let marked = anim.marks.clone();
    let live = anim.live.clone();
    let pending = anim
        .pending
        .as_ref()
        .map(|label| (label.at, label.text.clone()));
    let ink = anim.color;
    let (zoom, pan) = (anim.zoom, anim.pan);
    let (iw, ih) = (anim.width, anim.height);
    let measured = anim.bounds.clone();

    let tool = |id: &'static str, label: &'static str, wanted: Tool, cx: &mut Context<Shell>| {
        Button::new(id, label)
            .kind(if anim.tool == wanted {
                ButtonKind::Secondary
            } else {
                ButtonKind::Ghost
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let Some(anim) = compose_at(this, screen).annotating.as_mut() else {
                    return;
                };
                if anim.tool != wanted {
                    commit_pending(anim);
                    anim.tool = wanted;
                }
                if wanted == Tool::Text {
                    let focus = anim.focus.clone();
                    window.focus(&focus);
                }
                cx.notify();
            }))
    };
    let mut toolbar = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(tool("annotate.draw", "Draw", Tool::Draw, cx))
        .child(tool("annotate.arrow", "Arrow", Tool::Arrow, cx))
        .child(tool("annotate.text", "Text", Tool::Text, cx))
        .child(tool("annotate.erase", "Erase", Tool::Erase, cx));
    for (n, ink) in INKS.iter().enumerate() {
        let selected = anim.color == *ink;
        toolbar = toolbar.child(
            div()
                .id(ui::nid("annotate.ink", n))
                .w(px(18.0))
                .h(px(18.0))
                .rounded_full()
                .bg(ink_color(*ink))
                .border_2()
                .border_color(if selected { t.text } else { t.line })
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                        if let Some(anim) = compose_at(this, screen).annotating.as_mut() {
                            anim.color = *ink;
                        }
                        cx.notify();
                    }),
                ),
        );
    }
    toolbar = toolbar
        .child(
            div()
                .px(px(4.0))
                .text_size(px(size::TEXT_XS))
                .text_color(t.faint)
                .child(format!("{:.0}%", anim.zoom * 100.0)),
        )
        .child(
            Button::new("annotate.reset", "Reset view")
                .kind(ButtonKind::Ghost)
                .disabled(anim.zoom == 1.0 && anim.pan.x == 0.0 && anim.pan.y == 0.0)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(anim) = compose_at(this, screen).annotating.as_mut() {
                        anim.zoom = 1.0;
                        anim.pan = Point::new(0.0, 0.0);
                    }
                    cx.notify();
                })),
        )
        .child(div().flex_1())
        .child(
            Button::new("annotate.undo", "Undo")
                .kind(ButtonKind::Ghost)
                .disabled(anim.marks.is_empty())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(anim) = compose_at(this, screen).annotating.as_mut() {
                        anim.marks.pop();
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("annotate.clear", "Clear")
                .kind(ButtonKind::Ghost)
                .disabled(anim.marks.is_empty())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(anim) = compose_at(this, screen).annotating.as_mut() {
                        anim.marks.clear();
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("annotate.cancel", "Cancel")
                .kind(ButtonKind::Ghost)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    compose_at(this, screen).annotating = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("annotate.save", "Attach")
                .kind(ButtonKind::Primary)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    save_annotation(this, screen, cx);
                })),
        );

    let surface = div()
        .relative()
        .w_full()
        .h(px(420.0))
        .rounded(px(size::RADIUS))
        .overflow_hidden()
        .border_1()
        .border_color(t.line)
        .bg(t.bg)
        .child(
            gpui::img(gpui::ImageSource::Render(anim.image.clone()))
                .size_full()
                .object_fit(gpui::ObjectFit::Contain),
        )
        .child(
            canvas(
                move |bounds, _, _| measured.set(Some(bounds)),
                move |bounds, _, window, _| {
                    let fitted = annotate::zoomed(
                        annotate::fit(
                            f32::from(bounds.size.width),
                            f32::from(bounds.size.height),
                            iw,
                            ih,
                        ),
                        zoom,
                        pan,
                    );
                    for mark in marked.iter().chain(live.iter()) {
                        paint_mark(window, bounds, &fitted, (iw, ih), mark);
                    }
                    if let Some((at, text)) = &pending {
                        paint_label(
                            window,
                            bounds,
                            &fitted,
                            (iw, ih),
                            *at,
                            text,
                            fitted.width(20.0),
                            ink_color(ink),
                            true,
                        );
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                annotation_start(this, screen, ev.position, window, cx);
            }),
        )
        .on_mouse_move(
            cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                annotation_move(this, screen, ev.position, ev.pressed_button, cx);
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _: &gpui::MouseUpEvent, _, cx| {
                annotation_end(this, screen, cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _: &gpui::MouseUpEvent, _, cx| {
                annotation_end(this, screen, cx);
            }),
        )
        .on_scroll_wheel(cx.listener(
            move |this, ev: &gpui::ScrollWheelEvent, window, cx| {
                let Some(anim) = compose_at(this, screen).annotating.as_mut() else {
                    return;
                };
                let delta = f64::from(ev.delta.pixel_delta(window.line_height()).y);
                if delta != 0.0 {
                    let factor = if delta < 0.0 { 1.1 } else { 1.0 / 1.1 };
                    anim.zoom = (anim.zoom * factor).clamp(0.5, 8.0);
                    cx.notify();
                }
                cx.stop_propagation();
            },
        ))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                if let Some(anim) = compose_at(this, screen).annotating.as_mut() {
                    anim.panning = Some((ev.position, anim.pan));
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, _: &gpui::MouseUpEvent, _, cx| {
                if let Some(anim) = compose_at(this, screen).annotating.as_mut() {
                    anim.panning = None;
                }
                cx.notify();
            }),
        );

    let note = anim.error.clone().map(|why| {
        div()
            .px(px(4.0))
            .text_size(px(size::TEXT_XS))
            .text_color(t.danger)
            .child(why)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(6.0))
        .rounded(px(size::RADIUS))
        .bg(t.surface)
        .track_focus(&anim.focus)
        .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
            annotation_key(this, screen, ev, cx);
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(size::TEXT_SM))
                        .text_color(t.text)
                        .child(format!("Draw on {}", anim.name)),
                )
                .child(
                    div()
                        .text_size(px(size::TEXT_XS))
                        .text_color(t.faint)
                        .child("Marks are saved into the attached picture. The original is not changed."),
                ),
        )
        .child(toolbar)
        .child(surface)
        .children(note)
}

/// The pointer in the picture's own pixels, and the fit that put it there.
fn annotation_point(
    anim: &Annotating,
    position: gpui::Point<Pixels>,
) -> Option<(Point, annotate::Fit)> {
    let bounds = anim.bounds.get()?;
    let fitted = annotation_fit(anim)?;
    let point = fitted.to_image(
        f32::from(position.x - bounds.origin.x),
        f32::from(position.y - bounds.origin.y),
    )?;
    Some((point, fitted))
}

fn annotation_start(
    shell: &mut Shell,
    screen: crate::shell::ComposerScreen,
    position: gpui::Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let Some(anim) = compose_at(shell, screen).annotating.as_mut() else {
        return;
    };
    let Some((point, fitted)) = annotation_point(anim, position) else {
        return;
    };
    if anim.tool == Tool::Text {
        anim.pending = Some(PendingLabel {
            at: point,
            text: String::new(),
        });
        let focus = anim.focus.clone();
        window.focus(&focus);
        cx.notify();
        return;
    }
    if anim.tool == Tool::Erase {
        annotate::erase(&mut anim.marks, point);
        cx.notify();
        return;
    }
    let width = fitted.width(4.0);
    match anim.tool {
        Tool::Text | Tool::Erase => {}
        Tool::Draw => anim.marks.push(Mark::Stroke {
            points: vec![point],
            width,
            color: anim.color,
        }),
        Tool::Arrow => {
            anim.live = Some(Mark::Arrow {
                from: point,
                to: point,
                width,
                color: anim.color,
            });
        }
    }
    anim.dragging = true;
    cx.notify();
}

fn annotation_move(
    shell: &mut Shell,
    screen: crate::shell::ComposerScreen,
    position: gpui::Point<Pixels>,
    pressed: Option<MouseButton>,
    cx: &mut Context<Shell>,
) {
    let Some(anim) = compose_at(shell, screen).annotating.as_mut() else {
        return;
    };
    // A right drag moves the picture under the hand; the left button draws.
    if pressed == Some(MouseButton::Right) {
        if let Some((start, origin)) = anim.panning {
            anim.pan = Point::new(
                origin.x + f32::from(position.x - start.x),
                origin.y + f32::from(position.y - start.y),
            );
            cx.notify();
        }
        return;
    }
    if !anim.dragging {
        return;
    }
    if pressed != Some(MouseButton::Left) {
        anim.dragging = false;
        return;
    }
    let Some((point, fitted)) = annotation_point(anim, position) else {
        return;
    };
    match anim.tool {
        Tool::Draw => {
            if let Some(Mark::Stroke { points, .. }) = anim.marks.last_mut() {
                let last = points.last().copied().unwrap_or(point);
                // A pixel of travel is enough; anything smaller is the same
                // point arriving twice.
                if (point.x - last.x).hypot(point.y - last.y) * fitted.scale >= 1.0 {
                    points.push(point);
                }
            }
        }
        Tool::Arrow => {
            if let Some(Mark::Arrow { to, .. }) = anim.live.as_mut() {
                *to = point;
            }
        }
        Tool::Text => {}
        Tool::Erase => {}
    }
    cx.notify();
}

fn annotation_end(
    shell: &mut Shell,
    screen: crate::shell::ComposerScreen,
    cx: &mut Context<Shell>,
) {
    let Some(anim) = compose_at(shell, screen).annotating.as_mut() else {
        return;
    };
    anim.dragging = false;
    if let Some(mark @ Mark::Arrow { .. }) = anim.live.take() {
        anim.marks.push(mark);
    }
    cx.notify();
}

fn annotation_fit(anim: &Annotating) -> Option<annotate::Fit> {
    let bounds = anim.bounds.get()?;
    let fit = annotate::fit(
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
        anim.width,
        anim.height,
    );
    Some(annotate::zoomed(fit, anim.zoom, anim.pan))
}

/// Turn the label being typed into a mark, if it has any words.
fn commit_pending(anim: &mut Annotating) {
    let Some(pending) = anim.pending.take() else {
        return;
    };
    let text = pending.text.trim().to_string();
    if text.is_empty() {
        return;
    }
    let size = annotation_fit(anim)
        .map(|fitted| fitted.width(20.0))
        .unwrap_or(20.0);
    anim.marks.push(Mark::Text {
        at: pending.at,
        text,
        size,
        color: anim.color,
    });
}

/// Typing while a label is open: letters go into it, Enter commits, Escape
/// throws it away, Backspace takes one character back.
fn annotation_key(
    shell: &mut Shell,
    screen: crate::shell::ComposerScreen,
    ev: &gpui::KeyDownEvent,
    cx: &mut Context<Shell>,
) {
    let Some(anim) = compose_at(shell, screen).annotating.as_mut() else {
        return;
    };
    if anim.pending.is_none() {
        // D/A/T/E choose a tool whenever no label is being typed, the same keys
        // the reference overlay uses.
        let tool = match ev.keystroke.key.to_ascii_lowercase().as_str() {
            "d" => Some(Tool::Draw),
            "a" => Some(Tool::Arrow),
            "t" => Some(Tool::Text),
            "e" => Some(Tool::Erase),
            _ => None,
        };
        if let Some(tool) = tool
            && !ev.keystroke.modifiers.control
            && !ev.keystroke.modifiers.alt
        {
            if anim.tool != tool {
                commit_pending(anim);
                anim.tool = tool;
            }
            cx.stop_propagation();
            cx.notify();
        }
        return;
    }
    let typed = ev.keystroke.key_char.clone();
    match ev.keystroke.key.as_str() {
        "enter" => commit_pending(anim),
        "escape" => anim.pending = None,
        "backspace" => {
            if let Some(pending) = anim.pending.as_mut() {
                pending.text.pop();
            }
        }
        "space" => {
            if let Some(pending) = anim.pending.as_mut() {
                pending.text.push(' ');
            }
        }
        _ => {
            if let (Some(pending), Some(typed)) = (anim.pending.as_mut(), typed)
                && !typed.is_empty()
                && !ev.keystroke.modifiers.control
                && !ev.keystroke.modifiers.alt
            {
                pending.text.push_str(&typed);
            }
        }
    }
    cx.stop_propagation();
    cx.notify();
}

fn paint_mark(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    fitted: &annotate::Fit,
    image: (u32, u32),
    mark: &Mark,
) {
    let to_view = |p: Point| {
        let v = fitted.to_view(p);
        point(bounds.origin.x + px(v.x), bounds.origin.y + px(v.y))
    };
    let mut stroke = |from: gpui::Point<Pixels>,
                      to: gpui::Point<Pixels>,
                      color: Hsla,
                      width: f32| {
        let (dx, dy) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
        let length = dx.hypot(dy);
        let step = (width * 0.5).max(1.0);
        let steps = ((length / step).ceil() as usize).max(1);
        for n in 0..=steps {
            let t = n as f32 / steps as f32;
            let x = from.x + px(dx * t);
            let y = from.y + px(dy * t);
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(x - px(width / 2.0), y - px(width / 2.0)),
                        gpui_size(px(width), px(width)),
                    ),
                    color,
                )
                .corner_radii(px(width / 2.0)),
            );
        }
    };
    match mark {
        Mark::Stroke {
            points,
            width,
            color,
        } => {
            let color = ink_color(*color);
            let width = (width * fitted.scale).max(2.0);
            if points.len() == 1 {
                let p = to_view(points[0]);
                stroke(p, p, color, width);
            }
            for pair in points.windows(2) {
                stroke(to_view(pair[0]), to_view(pair[1]), color, width);
            }
        }
        Mark::Arrow {
            from,
            to,
            width,
            color,
        } => {
            let Some(shape) = annotate::arrow(*from, *to, *width, image.0, image.1) else {
                return;
            };
            let color = ink_color(*color);
            let width = (width * fitted.scale).max(2.0);
            stroke(to_view(shape.from), to_view(shape.tip), color, width);
            stroke(to_view(shape.tip), to_view(shape.left), color, width);
            stroke(to_view(shape.tip), to_view(shape.right), color, width);
        }
        Mark::Text {
            at,
            text,
            size,
            color,
        } => {
            paint_label(
                window,
                bounds,
                fitted,
                image,
                *at,
                text,
                *size,
                ink_color(*color),
                false,
            );
        }
    }
}

/// Draw a label with the same 3×5 glyphs the rasterizer writes, so the overlay
/// and the saved PNG are the same words.
#[allow(clippy::too_many_arguments)] // the window, where, the picture, the label, and whether to show a caret
fn paint_label(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    fitted: &annotate::Fit,
    image: (u32, u32),
    at: Point,
    text: &str,
    size: f32,
    color: Hsla,
    caret: bool,
) {
    let measure = if text.is_empty() { " " } else { text };
    let Some(placed) = annotate::label(at, measure, size, image.0, image.1) else {
        return;
    };
    let origin = fitted.to_view(placed.at);
    let origin = point(
        bounds.origin.x + px(origin.x),
        bounds.origin.y + px(origin.y),
    );
    let unit = (placed.unit * fitted.scale).max(1.0);
    let mut x = origin.x;
    for c in text.chars() {
        for (row, bits) in annotate::glyph(c).iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << (2 - col)) != 0 {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(x + px(unit * col as f32), origin.y + px(unit * row as f32)),
                            gpui_size(px(unit), px(unit)),
                        ),
                        color,
                    ));
                }
            }
        }
        x += px(unit * 4.0);
    }
    if caret {
        window.paint_quad(fill(
            Bounds::new(point(x, origin.y), gpui_size(px(1.0), px(unit * 5.0))),
            color,
        ));
    }
}

/// Draw the marks into the original pixels, write a new PNG under devd's
/// uploads, and attach that. The original file is never modified.
fn save_annotation(
    shell: &mut Shell,
    screen: crate::shell::ComposerScreen,
    cx: &mut Context<Shell>,
) {
    let Some(anim) = shell.compose_of(screen).annotating.as_mut() else {
        return;
    };
    // A label still being typed when Attach is pressed is part of the drawing.
    commit_pending(anim);
    let (source, name, marks) = (anim.source.clone(), anim.name.clone(), anim.marks.clone());
    if marks.is_empty() {
        shell.compose_of(screen).annotating = None;
        cx.notify();
        return;
    }
    let result = (|| -> Result<PathBuf, String> {
        let mut pixels = image::open(&source)
            .map_err(|why| format!("the picture could not be read again: {why}"))?
            .into_rgba8();
        let (width, height) = (pixels.width(), pixels.height());
        annotate::rasterize(pixels.as_mut(), width, height, &marks);
        let uploads = std::path::Path::new(&devd(cx).conn.home).join("uploads");
        std::fs::create_dir_all(&uploads)
            .map_err(|why| format!("devd's uploads folder could not be made: {why}"))?;
        let stem: String = name
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(&name)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .take(48)
            .collect();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = uploads.join(format!("annotated-{stem}-{stamp}.png"));
        image::save_buffer(
            &path,
            pixels.as_raw(),
            pixels.width(),
            pixels.height(),
            image::ColorType::Rgba8,
        )
        .map_err(|why| format!("the drawing could not be saved: {why}"))?;
        Ok(path)
    })();
    match result {
        Ok(path) => {
            let compose = shell.compose_of(screen);
            // The annotated copy replaces the picture in this message; the
            // original stays on disk and is not sent a second time.
            compose.files.retain(|file| file != &source);
            compose.files.push(path);
            compose.annotating = None;
        }
        Err(why) => {
            if let Some(anim) = shell.compose_of(screen).annotating.as_mut() {
                anim.error = Some(why);
            }
        }
    }
    cx.notify();
}

/// A picture read from a path, ready to draw.
///
/// Only what really is a picture by its first bytes is decoded, so a file merely named `.png` is
/// shown as a file rather than as a broken image. Each path is decoded once and kept: a redraw of
/// the composer must not read and decode the same photograph again.
fn preview(path: &Path) -> Option<Picture> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashMap<std::path::PathBuf, Option<Picture>>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = seen.lock()
        && let Some(found) = map.get(path)
    {
        return found.clone();
    }
    let found = read_picture(path);
    if let Ok(mut map) = seen.lock() {
        map.insert(path.to_path_buf(), found.clone());
    }
    found
}

fn read_picture(path: &Path) -> Option<Picture> {
    if !path.is_file() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    // The GPU takes its pixels blue-first, as gpui's own loader gives them.
    let mut rgba = image::load_from_memory(&bytes).ok()?.into_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Picture {
        image: std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(rgba)])),
        width,
        height,
    })
}

/// Open the drawing panel on a picture, for looking at the UI while building
/// it. Debug builds only: `DEVD_DEMO_ANNOTATE=<picture>` at launch.
#[cfg(debug_assertions)]
pub(crate) fn demo_annotate(compose: &mut Compose, path: &Path, cx: &mut Context<Shell>) {
    let Some(picture) = preview(path) else {
        return;
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    compose.files.push(path.to_path_buf());
    compose.annotating = Some(Annotating {
        source: path.to_path_buf(),
        name,
        width: picture.width,
        height: picture.height,
        image: picture.image,
        marks: Vec::new(),
        live: None,
        pending: None,
        tool: Tool::Text,
        color: INKS[0],
        bounds: Rc::new(Cell::new(None)),
        focus: cx.focus_handle(),
        zoom: 1.0,
        pan: Point::new(0.0, 0.0),
        panning: None,
        dragging: false,
        error: None,
    });
}

/// What the box of the screen in front has chosen.
fn held(shell: &mut Shell) -> &mut Compose {
    shell.compose_of(shell.front_screen())
}

/// The box of the screen in front.
fn holding(shell: &Shell) -> gpui::Entity<TextInput> {
    shell.composer_of(shell.front_screen()).clone()
}

/// The name a path is shown by.
#[allow(dead_code)]
fn leaf(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, detail: &str) -> Entry {
        Entry {
            insert: format!("/{name}"),
            title: name.to_string(),
            detail: detail.to_string(),
        }
    }

    #[test]
    fn a_slash_or_at_word_at_the_end_is_a_trigger() {
        assert_eq!(
            trigger("/rev").unwrap(),
            Trigger {
                mark: '/',
                query: "rev".into(),
                start: 0
            }
        );
        assert_eq!(
            trigger("ask @qa").unwrap(),
            Trigger {
                mark: '@',
                query: "qa".into(),
                start: 4
            }
        );
        assert_eq!(trigger("fix it\n/").unwrap().start, 7);
        assert_eq!(trigger("/").unwrap().query, "");
    }

    #[test]
    fn a_path_a_finished_word_or_plain_text_is_not() {
        assert!(trigger("look in /usr/bin").is_none());
        assert!(trigger("/review ").is_none(), "a space ends the word");
        assert!(trigger("mail me@example.com").is_none());
        assert!(trigger("hello").is_none());
        assert!(trigger("").is_none());
    }

    #[test]
    fn names_that_begin_with_the_word_come_first() {
        let all = [
            entry("code-review", "reads a diff"),
            entry("review", "reviews work"),
            entry("ship", "release it; review first"),
        ];
        let names: Vec<String> = matching(&all, "rev").into_iter().map(|e| e.title).collect();
        assert_eq!(names, ["review", "code-review", "ship"]);
        assert_eq!(matching(&all, "").len(), 3);
        assert!(matching(&all, "zzz").is_empty());
    }

    #[test]
    fn accepting_replaces_only_the_word() {
        let text = "please /rev";
        let trig = trigger(text).unwrap();
        assert_eq!(accept(text, &trig, "/review"), "please /review ");
    }

    #[test]
    fn attached_files_are_listed_for_the_agent() {
        assert_eq!(with_files("hi", &[]), "hi");
        let said = with_files("look", &[PathBuf::from("a.txt"), PathBuf::from("src")]);
        assert!(
            said.starts_with("look\n\nAttached files:\n- a.txt\n- src"),
            "{said}"
        );
        // The person sees their words and the files, never the marker.
        assert_eq!(visible_message(&said), "look");
        assert_eq!(attached_paths(&said), vec!["a.txt", "src"]);
        assert_eq!(visible_message("plain"), "plain");
        assert!(attached_paths("plain").is_empty());
        // The same marker the agent reads pictures by: a picture attached from
        // the window reached the model as a bare path when the words were its own.
        assert!(said.trim_end().ends_with("- src"), "the list ends the message");
    }
}
