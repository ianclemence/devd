//! The assistant's side panels: a browser and a terminal, beside the conversation.
//!
//! The assistant does its work in a shell and a browser, and the person should be able to watch it, step in, and
//! use the same ones. A strip at the edge of the assistant screen opens each panel; both can be open at once, the
//! browser above the terminal. Each panel has its own header: a tab for every page or shell, a button for another,
//! and a way to close the panel. When the assistant starts the browser, its panel opens, so a page it loads is seen as
//! it loads. The shells are real terminals (`terminal.*`) and the browser is the shared Chromium (`browser.*`):
//! the same ones the project's Terminal tab and the assistant's own tools use.

use devd_app_core::surface;
use gpui::{AnyElement, App, ClickEvent, Context, Div, ElementId, Window, div, prelude::*, px};
use serde_json::json;

use super::pages::read_call;
use super::term::{self, Home, TermUi};
use crate::shell::Shell;
use crate::state::{devd, q};
use crate::theme::{Theme, size, theme};
use crate::ui::{self};

/// How wide the panels are.
pub const WIDTH: f32 = 500.0;

/// The share of the window a pane takes when it is the only one open. A browser beside a
/// conversation is a useful 500px strip; a browser with nothing else open is the thing you are
/// looking at, and giving it half the window was the complaint.
pub const SHARE: f32 = 0.72;

/// The narrowest a pane is drawn: below this a terminal or a page is not usable.
pub const NARROWEST: f32 = 360.0;

/// The narrowest the conversation beside a pane is allowed to become.
pub const CONVERSATION_MIN: f32 = 480.0;

/// The width of the strip of pane buttons at the window's edge.
pub const STRIP: f32 = 44.0;

/// A panel.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    /// The shells of the folder.
    #[default]
    Terminal,
    /// The shared browser.
    Browser,
    /// A connected Android device or emulator.
    Device,
}

/// What the panels remember.
#[derive(Default)]
pub struct PaneUi {
    /// Whether the terminal panel is open.
    pub terminal: bool,
    /// Whether the browser panel is open.
    pub browser: bool,
    /// Whether the device panel is open.
    pub device: bool,
    /// What the device panel remembers.
    pub device_ui: super::device::DeviceUi,
    /// Whether the browser has taken the window: the conversation steps aside so the page is the
    /// thing being looked at, the way a browser outside devd would be.
    pub browser_maximised: bool,
    /// Its shells.
    pub term: TermUi,
    /// Whether the browser was running when last looked at, so a browser that has just started opens its panel.
    browser_was: bool,
}

impl PaneUi {
    /// Open a panel.
    pub fn show(&mut self, tab: Tab) {
        match tab {
            Tab::Terminal => self.terminal = true,
            Tab::Browser => self.browser = true,
            Tab::Device => self.device = true,
        }
    }

    /// Whether any panel is open.
    pub fn any(&self) -> bool {
        self.terminal || self.browser || self.device
    }
}

/// A small square button with an icon, for the headers.
pub fn icon_button(
    id: &'static str,
    icon: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    t: &Theme,
) -> AnyElement {
    let hover = t.hover;
    div()
        .id(id)
        .size(px(28.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size::RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(ui::icon(icon, 15.0, t.muted))
        .on_click(on_click)
        .into_any_element()
}

/// A tab: a label with a way to close it, and a mark in front when it has one.
#[allow(clippy::too_many_arguments)]
pub fn chip(
    id: ElementId,
    label: String,
    lead: Option<AnyElement>,
    on: bool,
    select: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    close: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = theme(cx).clone();
    let hover = t.hover;
    let closer = div()
        .id(ElementId::Name(format!("{id}.x").into()))
        .size(px(18.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .hover(move |s| s.bg(hover))
        .child(ui::icon("x", 11.0, t.faint))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            close(this, window, cx);
            cx.stop_propagation();
        }));
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(7.0))
        .max_w(px(190.0))
        .pl(px(10.0))
        .pr(px(5.0))
        .h(px(30.0))
        .rounded(px(size::RADIUS))
        .cursor_pointer()
        .bg(if on { t.active } else { t.hover.opacity(0.0) })
        .hover(move |s| s.bg(hover))
        .children(lead)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(size::TEXT_SM))
                .text_color(if on { t.text } else { t.muted })
                .child(label),
        )
        .child(closer)
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| select(this, window, cx)))
        .into_any_element()
}

/// A panel's header: its tabs and a button for another on the left, its own controls on the right. With no tab, its name.
pub fn header(
    name: &'static str,
    tabs: Vec<AnyElement>,
    new: AnyElement,
    right: Vec<AnyElement>,
    t: &Theme,
) -> Div {
    let mut left = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden();
    if tabs.is_empty() {
        left = left.child(
            div()
                .px(px(10.0))
                .text_size(px(size::TEXT_SM))
                .text_color(t.muted)
                .child(name),
        );
    }
    left = left.children(tabs).child(new);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .px(px(10.0))
        .h(px(44.0))
        .flex_none()
        .border_b_1()
        .border_color(t.line)
        .child(left)
        .child(div().flex().items_center().gap(px(2.0)).children(right))
}

/// The folder a shell opens in: the one the conversation is about, else the person's home folder. The first
/// project in the list was a guess that looked like an answer: a conversation about kata opened a shell in
/// chitchatter, the project that happened to sort first.
fn folder(cx: &Context<Shell>) -> Option<String> {
    if let Some(root) = devd(cx).link_root.as_ref() {
        return Some(root.display().to_string());
    }
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .filter(|home| !home.is_empty())
        .or_else(|| {
            devd(cx)
                .sync
                .watch(&q::projects())
                .list("")
                .iter()
                .find_map(|p| p["path"].as_str().map(str::to_string))
        })
}

impl Shell {
    /// Open a panel, or close it when it is open.
    pub fn toggle_pane(&mut self, tab: Tab, cx: &mut Context<Self>) {
        match tab {
            Tab::Terminal => self.pane.terminal = !self.pane.terminal,
            Tab::Browser => self.pane.browser = !self.pane.browser,
            Tab::Device => self.pane.device = !self.pane.device,
        }
        self.present(cx);
        cx.notify();
    }
}

/// The strip at the edge of the screen: one button for the browser and one for the terminal.
pub fn strip(shell: &mut Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = theme(cx).clone();
    devd(cx).browser_seen.set(true);
    let status = read_call(cx, &surface::browser::status());
    let running = status
        .data
        .as_deref()
        .is_some_and(|d| d["running"] == json!(true));
    // The assistant started the browser: show it.
    if running && !shell.pane.browser_was && !shell.pane.browser {
        shell.pane.browser = true;
    }
    shell.pane.browser_was = running;

    let terminals = read_call(cx, &surface::terminal::list());
    let shells = terminals
        .list("/terminals")
        .iter()
        .any(|s| s["running"] != json!(false));
    let button = |id: &'static str,
                  icon: &'static str,
                  tab: Tab,
                  on: bool,
                  live: bool,
                  cx: &mut Context<Shell>| {
        let hover = t.hover;
        div()
            .id(id)
            .relative()
            .size(px(34.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(size::RADIUS))
            .cursor_pointer()
            .bg(if on { t.active } else { t.hover.opacity(0.0) })
            .hover(move |s| s.bg(hover))
            // Named on hover, like the rail: a globe and a prompt glyph alone do not say what opens.
            .tooltip(ui::tip(match tab {
                Tab::Browser => "Browser",
                Tab::Device => "Device",
                Tab::Terminal => "Terminal",
            }))
            .child(ui::icon(icon, 16.0, if on { t.text } else { t.muted }))
            .children(live.then(|| {
                div()
                    .absolute()
                    .top(px(6.0))
                    .right(px(6.0))
                    .size(px(6.0))
                    .rounded_full()
                    .bg(t.ok)
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle_pane(tab, cx)))
    };
    let (browser_on, device_on, terminal_on) =
        (shell.pane.browser, shell.pane.device, shell.pane.terminal);
    let device_live = shell.pane.device_ui.frame.is_some();
    div()
        .w(px(44.0))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .pt(px(10.0))
        .border_l_1()
        .border_color(t.line)
        .child(button(
            "pane.browser",
            "globe",
            Tab::Browser,
            browser_on,
            running,
            cx,
        ))
        .child(button(
            "pane.device",
            "device",
            Tab::Device,
            device_on,
            device_live,
            cx,
        ))
        .child(button(
            "pane.terminal",
            "terminal",
            Tab::Terminal,
            terminal_on,
            shells,
            cx,
        ))
        .into_any_element()
}

/// The panels that are open, one above the other.
pub fn pane(shell: &mut Shell, row: f32, room: f32, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if !shell.pane.any() {
        return None;
    }
    let t = theme(cx).clone();
    let open = usize::from(shell.pane.browser)
        + usize::from(shell.pane.device)
        + usize::from(shell.pane.terminal);
    let both = open > 1;
    // Alone, a pane takes the room; beside another pane, it stays the compact column. Either way it never takes
    // the conversation's own minimum: `room` is what is left once that is kept. Taking a share of the window with
    // nothing kept for the conversation squeezed it to a sliver when the terminal opened.
    let wanted = cx.global::<crate::state::Devd>().pane_width.unwrap_or(if both { WIDTH } else { row * SHARE });
    let width = wanted.min(room).max(NARROWEST);
    let grip = ui::grip("pane.grip", crate::state::Edge::Pane, width, true, cx);
    let column = div().w(px(width));
    let mut column = column
        .relative()
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(t.line);

    if shell.pane.browser {
        let parts = super::browser::parts(shell, WIDTH, cx);
        let close = icon_button(
            "pane.browser.close",
            "x",
            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pane(Tab::Browser, cx)),
            &t,
        );
        // Give the browser the whole window, the way a browser outside devd has it. The page is
        // already clickable and scrollable; what it lacked was the room to be the thing looked at.
        let maximised = shell.pane.browser_maximised;
        let maximise = icon_button(
            "pane.browser.maximise",
            if maximised { "chevron-down" } else { "chevron-up" },
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.pane.browser_maximised = !this.pane.browser_maximised;
                cx.notify();
            }),
            &t,
        );
        // Maximised, the tabs step aside with the conversation: the page is the screen, and the
        // strip below still switches between them.
        let tabs = if maximised { Vec::new() } else { parts.tabs };
        let new_tab = if maximised { div().into_any_element() } else { parts.new };
        let mut panel = div().flex().flex_col().flex_1().min_h_0().child(header(
            "Browser",
            tabs,
            new_tab,
            vec![maximise, close],
            &t,
        ));
        panel = panel.child(
            div()
                .id("pane.browser.body")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(parts.body),
        );
        if both {
            panel = panel.border_b_1().border_color(t.line);
        }
        column = column.child(panel);
    }
    if shell.pane.device {
        let close = icon_button(
            "pane.device.close",
            "x",
            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pane(Tab::Device, cx)),
            &t,
        );
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header(
                "Device",
                Vec::new(),
                div().into_any_element(),
                vec![close],
                &t,
            ))
            .child(super::device::view(shell, cx));
        if both {
            panel = panel.border_b_1().border_color(t.line);
        }
        column = column.child(panel);
    }
    if shell.pane.terminal {
        let panel = match folder(cx) {
            Some(dir) => {
                let parts = term::shells(shell, Home::Pane, &dir, 62, None, cx);
                let close = icon_button(
                    "pane.terminal.close",
                    "x",
                    cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pane(Tab::Terminal, cx)),
                    &t,
                );
                let right: Vec<AnyElement> = parts
                    .copy
                    .into_iter()
                    .chain(std::iter::once(close))
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(header("Terminal", parts.tabs, parts.new, right, &t))
                    .child(parts.screen)
            }
            None => {
                let close = icon_button(
                    "pane.terminal.close",
                    "x",
                    cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pane(Tab::Terminal, cx)),
                    &t,
                );
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(div().flex().items_center().justify_between().px(px(10.0)).h(px(44.0)).border_b_1().border_color(t.line).child(div().px(px(10.0)).text_size(px(size::TEXT_SM)).text_color(t.muted).child("Terminal")).child(close))
                    .child(div().p(px(16.0)).child(ui::empty("terminal", "No project yet", "A terminal opens in a project's folder. Add a project, or open a conversation about one.", cx)))
            }
        };
        column = column.child(panel);
    }
    column = column.child(grip);
    Some(
        ui::motion::slide_in(
            column.id("pane.panels"),
            "pane.enter",
            14.0,
            ui::motion::BASE,
        )
        .into_any_element(),
    )
}
