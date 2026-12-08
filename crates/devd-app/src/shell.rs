//! The window's frame: where you are, how you get anywhere else, and what is
//! waiting for you.
//!
//! Three fixed parts surround every screen. The **rail** on the left is the
//! eight places there are. The **top bar** says where you are and opens the
//! command menu, which reaches everything else. The **status strip** along the
//! bottom is the machine's pulse: health, who is working, which devd.
//!
//! Everything the frame can do is a command in one table (see
//! `devd_app_core::command`), so the rail, the keys and the menu cannot
//! disagree about what exists.

use devd_app_core::command::{Command, Commands, Section};
use devd_app_core::fuzzy;
use devd_app_core::nav::{History, Route};
use devd_app_core::status::{self, Level};
use devd_app_core::sync::Mutation;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, KeyBinding,
    MouseButton, Subscription, Window, actions, div, prelude::*, px,
};
use serde_json::json;

use crate::screens;
use crate::state::{Devd, devd, q};
use crate::theme::{Theme, Tone, size, theme};
use crate::ui::input::{InputEvent, TextInput};
use crate::ui::{self, Button, ButtonKind, icon, kbd, live_dot, tint};

actions!(
    devd,
    [
        OpenPalette,
        Back,
        Forward,
        NewConversation,
        ToggleTheme,
        ToggleRail,
        Go1,
        Go2,
        Go3,
        Go4,
        Go5,
        Go6,
        Go7,
        Go8,
        Go9,
        PaletteUp,
        PaletteDown,
        Refresh,
        CloseModal,
        AcceptModal,
        FocusNext,
        FocusPrev,
    ]
);

/// The keys the frame answers to. All of them use a modifier, so none can be
/// typed by accident into a text field.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-k", OpenPalette, None),
        KeyBinding::new("secondary-p", OpenPalette, None),
        KeyBinding::new("secondary-n", NewConversation, None),
        KeyBinding::new("secondary-r", Refresh, None),
        KeyBinding::new("secondary-[", Back, None),
        KeyBinding::new("secondary-]", Forward, None),
        KeyBinding::new("secondary-shift-l", ToggleTheme, None),
        KeyBinding::new("secondary-b", ToggleRail, None),
        KeyBinding::new("secondary-1", Go1, None),
        KeyBinding::new("secondary-2", Go2, None),
        KeyBinding::new("secondary-3", Go3, None),
        KeyBinding::new("secondary-4", Go4, None),
        KeyBinding::new("secondary-5", Go5, None),
        KeyBinding::new("secondary-6", Go6, None),
        KeyBinding::new("secondary-7", Go7, None),
        KeyBinding::new("secondary-8", Go8, None),
        KeyBinding::new("secondary-9", Go9, None),
        // A dialog is put away by Escape and answered by Enter. A text field has its own Enter and Escape, which win while it has the focus.
        KeyBinding::new("escape", CloseModal, Some("Shell")),
        KeyBinding::new("enter", AcceptModal, Some("Shell")),
        // Tab moves between the fields of a dialog, as every dialog should.
        KeyBinding::new("tab", FocusNext, Some("Shell")),
        KeyBinding::new("shift-tab", FocusPrev, Some("Shell")),
        // A shell is typed into: the keys the frame would take for itself belong to the program in it.
        KeyBinding::new("tab", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("shift-tab", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("enter", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("escape", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("secondary-k", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("secondary-p", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("secondary-n", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("secondary-r", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("secondary-[", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("secondary-]", gpui::NoAction, Some("Terminal")),
        KeyBinding::new("up", PaletteUp, Some("Palette")),
        KeyBinding::new("down", PaletteDown, Some("Palette")),
    ]);
}

/// The table of everything the frame can do.
pub fn commands() -> Commands {
    let mut table = Commands::new();
    for (n, route) in Route::primary().iter().enumerate() {
        let id = format!("go.{}", route.segment());
        let detail = match route {
            Route::Home => "What needs you, and what is running",
            Route::Inbox => "Approvals, questions and proposals waiting for a decision",
            Route::Assistant(_) => "Conversations with devd",
            Route::Runs(_) => "Team runs: plans, tasks and evidence",
            Route::Projects(None) => "Every project devd knows",
            Route::Projects(Some(_)) | Route::Project(..) => {
                "One project: its files, its git, what it runs"
            }
            Route::Sites(_) => "Addresses, HTTPS and what serves them",
            Route::Team => "The roster: who does what, and what each must prove",
            Route::Server => "Services, runtimes and health",
            Route::Intelligence => "Providers, models, and what the work costs",
            _ => "",
        };
        table.add(
            Command::new(&id, route.title(), detail, Section::Navigate)
                .key(&format!("secondary-{}", n + 1)),
        );
    }
    table.add(
        Command::new(
            "go.activity",
            "Activity",
            "Everything that ran, and who approved it",
            Section::Navigate,
        )
        .keywords(&["audit", "log", "history"]),
    );
    table.add(
        Command::new(
            "go.settings",
            "Settings",
            "Preferences and diagnostics",
            Section::Navigate,
        )
        .keywords(&["preferences", "doctor"]),
    );
    for page in devd_app_core::pages::PAGES {
        table.add(
            Command::new(
                &format!("go.{}", page.id),
                page.title,
                page.summary,
                Section::Navigate,
            )
            .keywords(&[page.id]),
        );
    }
    table.add(
        Command::new(
            "go.back",
            "Back",
            "Return to where you were",
            Section::Navigate,
        )
        .key("secondary-["),
    );
    table.add(
        Command::new("go.forward", "Forward", "Undo Back", Section::Navigate).key("secondary-]"),
    );
    table.add(
        Command::new(
            "conversation.new",
            "New conversation",
            "Ask devd something, or give it work",
            Section::Create,
        )
        .key("secondary-n")
        .keywords(&["chat", "ask", "prompt"]),
    );
    table.add(
        Command::new(
            "server.start",
            "Start what is needed",
            "Start every service a project needs",
            Section::Machine,
        )
        .keywords(&["services", "nginx", "boot", "machine"]),
    );
    table.add(
        Command::new(
            "server.hosts",
            "Publish hostnames",
            "Write the .test names to the hosts file (asks first)",
            Section::Machine,
        )
        .keywords(&["hosts", "dns", "sync"])
        .consequential(),
    );
    table.add(
        Command::new(
            "skills.remotion",
            "Install the Remotion skills",
            "Fetch Remotion's official agent skills for the motion designer",
            Section::Machine,
        )
        .keywords(&["video", "film", "animation", "motion", "remotion"]),
    );
    table.add(
        Command::new(
            "intelligence.catalogue",
            "Update the model catalogue",
            "Fetch current models and prices from models.dev",
            Section::Machine,
        )
        .keywords(&["models", "prices", "refresh", "providers"]),
    );
    table.add(
        Command::new(
            "intelligence.fetch",
            "Fetch every provider's models",
            "Ask each provider what its key may use",
            Section::Machine,
        )
        .keywords(&["models", "list", "refresh"]),
    );
    table.add(
        Command::new(
            "view.palette",
            "Command menu",
            "Search every action and place",
            Section::View,
        )
        .key("secondary-k"),
    );
    table.add(
        Command::new(
            "view.rail",
            "Hide or show the navigation",
            "Put the left-hand navigation away, so the screen has the whole window",
            Section::View,
        )
        .key("secondary-b")
        .keywords(&["sidebar", "navbar", "collapse", "menu"]),
    );
    table.add(
        Command::new(
            "view.list",
            "Hide or show the conversation list",
            "Put the list of conversations away, or bring it back",
            Section::View,
        )
        .keywords(&["sidebar", "collapse", "conversations"]),
    );
    table.add(
        Command::new(
            "view.theme",
            "Next theme",
            "Change how the whole window looks",
            Section::View,
        )
        .key("secondary-shift-l")
        .keywords(&["appearance", "colour"]),
    );
    table.add(
        Command::new(
            "view.theme.stone",
            "Use the Stone theme",
            "The graphite workbench, with volt",
            Section::View,
        )
        .keywords(&["appearance", "colour", "dither"]),
    );
    table.add(
        Command::new(
            "view.theme.shepherd",
            "Use the Shepherd theme",
            "Wool, olive and dawn",
            Section::View,
        )
        .keywords(&["appearance", "colour", "dither"]),
    );
    table.add(
        Command::new(
            "view.theme.harp",
            "Use the Harp theme",
            "Indigo and gold",
            Section::View,
        )
        .keywords(&["appearance", "colour", "dither"]),
    );
    table.add(
        Command::new(
            "app.stop_background",
            "Quit devd completely",
            "Stop devd in the background too. Running team work pauses until devd is opened again.",
            Section::View,
        )
        .keywords(&["stop", "daemon", "background", "exit", "quit"]),
    );
    table.add(
        Command::new(
            "view.refresh",
            "Refresh this screen",
            "Ask devd again for what this screen shows",
            Section::View,
        )
        .key("secondary-r")
        .keywords(&["reload"]),
    );
    table
}

/// One row of the command menu.
#[derive(Clone)]
struct Entry {
    icon: &'static str,
    title: String,
    detail: String,
    key: Option<String>,
    highlight: Vec<usize>,
    run: Target,
}

/// What choosing a row does.
#[derive(Clone)]
enum Target {
    Command(String),
    Route(Route),
}

/// The open command menu.
struct Palette {
    input: Entity<TextInput>,
    selected: usize,
    _watch: Subscription,
}

/// The root view.
/// Which of the two composers is on the screen in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComposerScreen {
    /// Home's box: a new message.
    #[default]
    Home,
    /// The Assistant's box: a message in the open conversation.
    Assistant,
}

pub struct Shell {
    /// Where the window is, and has been.
    pub history: History,
    /// Which runs the Runs list shows.
    pub runs_filter: screens::runs::Filter,
    /// The agent shown beside a run's page: the run, and the task's key.
    pub run_focus: Option<(String, String)>,
    focus: FocusHandle,
    commands: Commands,
    palette: Option<Palette>,
    /// The message box of Home's own composer.
    pub composer: Entity<TextInput>,
    /// The message box of the Assistant's composer. The two are separate controls: what is attached
    /// to a message on Home is Home's, and must not appear in the Assistant's box as well.
    pub chat_composer: Entity<TextInput>,
    /// Whether the screen in front is the Assistant (its composer) or anything else (Home's).
    /// Kept as the screen is drawn, because a composer sends from the controls it drew.
    pub composer_screen: std::cell::Cell<ComposerScreen>,
    /// What is typed but not sent, kept for each conversation, and which one the message box now holds.
    drafts: std::collections::HashMap<String, String>,
    draft_of: String,
    /// What each message box has chosen besides its text: Home's, and the Assistant's.
    pub compose: screens::compose::Compose,
    pub chat_compose: screens::compose::Compose,
    /// The conversation on screen, prepared for drawing.
    pub transcript: screens::assistant::Transcript,
    /// What the Intelligence screen has open.
    pub intel: screens::intelligence::View,
    /// The form for adding a member of the team.
    pub role_form: screens::roles::Form,
    /// Whether Activity also lists what only looked at things.
    pub activity_reads: bool,
    /// The dialog on screen: a confirmation, a form, or one thing in full.
    pub modal: Option<screens::modal::Modal>,
    /// What the page of the project on screen remembers.
    pub project_ui: screens::project::ProjectUi,
    /// The shared browser page.
    pub browser_ui: screens::browser::BrowserUi,
    /// The assistant's side pane: shells and the browser.
    pub pane: screens::pane::PaneUi,
    /// Whether the conversation's own menu is open: fork, settle, rename, link, delete.
    pub conversation_menu: bool,
    /// The events of Home's message box and the Assistant's.
    _watch: (Subscription, Subscription),
}

impl Shell {
    /// The frame, opened on Home.
    pub fn new(start: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The words this window spell-checks against: its own, any fuller dictionary
        // on this machine, and the person's, one word per line, in devd's data folder.
        let personal = std::env::var_os("DEVD_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
            .join("dictionary.txt");
        let dictionary = std::sync::Arc::new(devd_app_core::spell::Dictionary::for_this_machine(
            &personal,
        ));
        crate::mark(&crate::DICT_MS);
        let composer = cx.new(|cx| {
            // Twelve rows before it scrolls: room to read back a long prompt without reaching for the wheel.
            TextInput::new("Ask devd anything. / for skills, @ for a teammate", cx)
                .multiline(12)
                .spelling(dictionary.clone())
                .linking()
        });
        let watch = cx.subscribe_in(
            &composer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                this.composer_event(ComposerScreen::Home, event, window, cx)
            },
        );
        // The Assistant's box is a second control of its own, with its own events: see
        // `composer_event`. It exists from the start so a draft can be handed between conversations.
        let chat_composer = cx.new(|cx| {
            TextInput::new("Ask devd anything. / for skills, @ for a teammate", cx)
                .multiline(12)
                .spelling(dictionary.clone())
                .linking()
        });
        let chat_watch = cx.subscribe_in(
            &chat_composer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                this.composer_event(ComposerScreen::Assistant, event, window, cx)
            },
        );
        let focus = cx.focus_handle();
        window.focus(&focus);
        // A scaffold belongs to this process when the window owns devd. Closing
        // then would kill it before it can register the project, so ask first.
        window.on_window_should_close(cx, |_window, cx| {
            let state = cx.global::<Devd>();
            if state.allow_close.get() || !state.running.iter().any(|run| run.run_id.is_some()) {
                return true;
            }
            state.close_asked.set(true);
            cx.refresh_windows();
            false
        });
        let intel = screens::intelligence::View::new(window, cx);
        let role_form = screens::roles::Form::new(cx);
        crate::mark(&crate::SHELL_MS);
        let shell = Self {
            intel,
            role_form,
            activity_reads: false,
            modal: None,
            project_ui: screens::project::ProjectUi::default(),
            browser_ui: screens::browser::BrowserUi::default(),
            pane: screens::pane::PaneUi::default(),
            conversation_menu: false,
            history: History::new(start),
            runs_filter: Default::default(),
            run_focus: None,
            focus,
            commands: commands(),
            palette: None,
            composer,
            chat_composer,
            composer_screen: std::cell::Cell::new(ComposerScreen::Home),
            drafts: Default::default(),
            draft_of: String::new(),
            compose: Default::default(),
            chat_compose: Default::default(),
            transcript: screens::assistant::Transcript::new(),
            _watch: (watch, chat_watch),
        };
        // A debug-only way to look at the drawing panel with a real picture.
        #[cfg(debug_assertions)]
        let mut shell = shell;
        #[cfg(debug_assertions)]
        if let Ok(path) = std::env::var("DEVD_DEMO_ANNOTATE") {
            screens::compose::demo_annotate(
                &mut shell.compose,
                std::path::Path::new(&path),
                cx,
            );
        }
        // A debug-only way to look at a review selection: <dir>|<file>|<from>|<to>.
        #[cfg(debug_assertions)]
        if let Ok(spec) = std::env::var("DEVD_DEMO_REVIEW") {
            let parts: Vec<&str> = spec.split('|').collect();
            if let [dir, file, from, to] = parts.as_slice()
                && let (Ok(from), Ok(to)) = (from.parse::<u32>(), to.parse::<u32>())
            {
                let file = file.replace('\\', "/");
                shell.project_ui.reveal(dir, &file, None);
                shell.project_ui.select_lines(&file, from, to);
                shell.go(
                    devd_app_core::nav::Route::Project(
                        (*dir).to_string(),
                        devd_app_core::project::ProjectTab::Files,
                    ),
                    cx,
                );
            }
        }
        shell
    }

    /// One of the two message boxes got an event. Each does what the box on its own screen does;
    /// neither reads or writes the other's text or attachments.
    fn composer_event(
        &mut self,
        screen: ComposerScreen,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // Enter takes the highlighted skill or member when a menu is showing, and sends otherwise.
            InputEvent::Submitted => {
                if !self.compose_pick(screen, cx) {
                    self.send(window, cx);
                }
            }
            InputEvent::Changed => self.compose_changed(screen, cx),
            InputEvent::Up => self.compose_step(screen, -1, cx),
            InputEvent::Down => self.compose_step(screen, 1, cx),
            InputEvent::Cancelled => self.compose_cancel(screen, cx),
            InputEvent::Saved => {}
        }
    }

    /// The frame's focus, which a dialog hands back to when it closes so Escape and Enter keep reaching it.
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Switch theme, keeping the current light or dark choice, and remember it.
    pub fn choose_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let next = Theme::resolve(id, crate::theme::Library::of(cx));
        let _ = crate::theme::save(std::path::Path::new(&devd(cx).conn.home), &next);
        cx.set_global(next);
        cx.refresh_windows();
    }

    /// Go to a place.
    pub fn go(&mut self, route: Route, cx: &mut Context<Self>) {
        // A menu belongs to the screen that opened it, not to the next one.
        self.conversation_menu = false;
        self.history.select(route);
        self.present(cx);
        cx.notify();
    }

    /// Tell the room where the person is, so agents can know what they are looking at.
    pub(crate) fn present(&self, cx: &mut Context<Self>) {
        use devd_app_core::presence::{Doing, Place, Presence, Who};
        let route = self.history.current().clone();
        // On a project's page, which project and which file, change or commit has been picked.
        let (project, file, detail) = self.project_ui.looking_at(&route);
        // What is open beside the conversation is part of what the person is looking at.
        let mut panels = Vec::new();
        if self.pane.browser {
            panels.push(match self.browser_ui.looking_at() {
                Some(url) => format!("the browser panel is open on {url}"),
                None => "the browser panel is open".to_string(),
            });
        }
        if self.pane.terminal {
            panels.push(
                "the terminal panel is open (terminal.list and terminal.read show it)".to_string(),
            );
        }
        let detail = match (detail, panels.is_empty()) {
            (d, true) => d,
            (Some(d), false) => Some(format!("{d}; {}", panels.join("; "))),
            (None, false) => Some(panels.join("; ")),
        };
        let place = Place {
            screen: Some(route.path()),
            thread: matches!(route, Route::Assistant(_))
                .then(|| route.selection().map(str::to_string))
                .flatten(),
            project,
            file,
            ..Place::default()
        };
        cx.global_mut::<Devd>().room.seen(
            "you",
            Presence {
                who: Who::You,
                place,
                doing: Doing::Viewing,
            },
            std::time::Instant::now(),
        );
        // So an agent asking "what is the person looking at?" gets an answer.
        devd(cx).sync.mutate(Mutation::new(
            "app.report",
            json!({ "route": route.path(), "detail": detail }),
        ));
    }

    /// Put the conversation list away, or bring it back. Reading a long reply on a narrow window
    /// should be able to use the whole width, and the way back has to be visible.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let state = cx.global_mut::<crate::state::Devd>();
        state.sidebar_collapsed = !state.sidebar_collapsed;
        cx.notify();
    }

    /// Run a command by id. The rail, the keys, the menu and an agent all end here.
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commands.used(id);
        match id {
            "go.back" => {
                self.history.back();
            }
            "go.forward" => {
                self.history.forward();
            }
            "conversation.new" => {
                self.history.go(Route::Assistant(None));
                window.focus(&self.chat_composer.focus_handle(cx));
            }
            "view.palette" => return self.open_palette(window, cx),
            "app.stop_background" => {
                let home = devd(cx).conn.home.clone();
                crate::backend::stop_resident(&home);
                devd(cx).allow_close.set(true);
                cx.quit();
                return;
            }
            "view.rail" => {
                let state = cx.global_mut::<Devd>();
                state.rail_hidden = !state.rail_hidden;
                cx.notify();
                return;
            }
            "view.list" => {
                self.toggle_sidebar(cx);
                return;
            }
            "view.theme" => {
                let next = theme(cx).next(crate::theme::Library::of(cx));
                let _ = crate::theme::save(std::path::Path::new(&devd(cx).conn.home), &next);
                cx.set_global(next);
                cx.refresh_windows();
            }
            "view.refresh" => {
                let sync = devd(cx).sync.clone();
                for domain in [
                    "site", "service", "health", "chat", "team", "inbox", "project", "provider",
                    "models", "runtime", "approval",
                ] {
                    sync.invalidate(domain);
                }
            }
            "server.start" => {
                devd(cx)
                    .sync
                    .mutate(Mutation::new("stack.start", json!({})).invalidating("service"));
            }
            "skills.remotion" => {
                devd(cx).sync.mutate(Mutation::new(
                    "skills.install",
                    json!({ "source": "remotion-dev/skills" }),
                ));
            }
            "intelligence.catalogue" => {
                devd(cx)
                    .sync
                    .mutate(Mutation::new("models.refresh", json!({})).invalidating("models"));
            }
            "intelligence.fetch" => {
                let sync = devd(cx).sync.clone();
                let ids: Vec<String> = sync
                    .watch(&q::inventory())
                    .list("/providers")
                    .iter()
                    .filter(|p| p["configured"] == json!(true))
                    .filter_map(|p| p["id"].as_str().map(str::to_string))
                    .collect();
                for id in ids {
                    sync.mutate(Mutation::new("provider.models", json!({ "id": id })));
                }
            }
            "server.hosts" => {
                devd(cx).sync.mutate(
                    Mutation::new("hosts.sync", json!({ "elevate": true })).invalidating("site"),
                );
            }
            other => {
                if let Some(theme) = other.strip_prefix("view.theme.") {
                    self.choose_theme(theme, cx);
                } else if let Some(route) = other.strip_prefix("go.").and_then(Route::parse) {
                    // The Assistant is where your conversation is: going back to it returns to the one you were in,
                    // not to an empty start screen. A new conversation is its own command.
                    let route = match route {
                        Route::Assistant(None) => Route::Assistant(self.history.last_conversation()),
                        other => other,
                    };
                    self.history.go(route);
                }
            }
        }
        self.present(cx);
        cx.notify();
    }

    /// The message box of a screen.
    pub(crate) fn composer_of(&self, screen: ComposerScreen) -> &Entity<TextInput> {
        match screen {
            ComposerScreen::Home => &self.composer,
            ComposerScreen::Assistant => &self.chat_composer,
        }
    }

    /// What a screen's box has chosen besides its text.
    pub(crate) fn compose_of(&mut self, screen: ComposerScreen) -> &mut screens::compose::Compose {
        match screen {
            ComposerScreen::Home => &mut self.compose,
            ComposerScreen::Assistant => &mut self.chat_compose,
        }
    }

    /// The box of the screen in front: the Assistant's when a conversation is, Home's otherwise.
    pub(crate) fn front_screen(&self) -> ComposerScreen {
        if matches!(self.history.current(), Route::Assistant(_)) {
            ComposerScreen::Assistant
        } else {
            ComposerScreen::Home
        }
    }

    /// Send what is in the message box: to the open conversation, or as a new one.
    ///
    /// The box of the screen in front is the one read, with what was attached to it and the choices
    /// made under it: Home's box is not the Assistant's, even though both look alike.
    pub(crate) fn send(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.front_screen();
        let input = self.composer_of(screen).clone();
        let text = input.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        let thread = match self.history.current() {
            Route::Assistant(Some(id)) => Some(id.clone()),
            _ => None,
        };
        let compose = self.compose_of(screen);
        let text = screens::compose::with_files(&text, &compose.files);
        let mut args = json!({ "message": text });
        // Only what was chosen is sent; the rest stays as the conversation has it.
        if let Some(mode) = compose.mode {
            args["permission"] = json!(mode);
        }
        if let Some(effort) = compose.effort {
            args["effort"] = json!(effort);
        }
        if let Some((provider, model)) = &compose.model {
            args["provider"] = json!(provider);
            args["model"] = json!(model);
        }
        let mut mutation = Mutation::new("chat.send", json!({}));
        if let Some(id) = &thread {
            args["thread"] = json!(id);
            // The message appears in the conversation before devd has stored it.
            mutation = mutation.optimistic(devd_app_core::sync::Patch::append_row(
                q::thread(id),
                "/events",
                json!({ "id": i64::MAX, "kind": "user", "data": { "text": text, "pending": true } }),
            ));
        }
        mutation.args = args;
        devd(cx).sync.mutate(mutation);
        // In a room, a message is said to the team, not only to the assistant: the run's tasks get
        // it as a direction, so speaking while it works steers the work instead of waiting for the
        // assistant to relay it. A conversation outside a run has no one else to tell.
        if let Some(run) = thread
            .as_ref()
            .and_then(|id| screens::assistant::run_of_self(id, cx))
            .filter(|run| screens::assistant::run_open(run, cx))
        {
            devd(cx).sync.mutate(
                Mutation::new("team.say", json!({ "run": run, "text": text }))
                    .invalidating("team"),
            );
        }
        self.compose_of(screen).files.clear();
        input.update(cx, |input, cx| input.clear(cx));
        if thread.is_none() {
            self.history.go(Route::Assistant(None));
        }
        cx.notify();
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let input =
            cx.new(|cx| TextInput::new("Search actions, conversations, sites and projects", cx));
        let watch =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Changed => {
                        if let Some(palette) = this.palette.as_mut() {
                            palette.selected = 0;
                        }
                        cx.notify();
                    }
                    InputEvent::Submitted => this.choose(None, window, cx),
                    InputEvent::Cancelled => this.close_palette(window, cx),
                    InputEvent::Saved => {}
                    InputEvent::Up | InputEvent::Down => {}
                },
            );
        window.focus(&input.focus_handle(cx));
        self.palette = Some(Palette {
            input,
            selected: 0,
            _watch: watch,
        });
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        window.focus(&self.focus);
        cx.notify();
    }

    /// What the menu lists for what has been typed: commands first, then the
    /// conversations, sites and projects devd already told the window about.
    /// What the command menu offers before anything is typed: the latest conversations and projects, then the screens.
    fn starting_entries(&self, cx: &App) -> Vec<Entry> {
        let sync = &devd(cx).sync;
        let mut out: Vec<Entry> = Vec::new();
        if let Some(snap) = sync.peek(&q::threads()) {
            for thread in snap
                .list("")
                .iter()
                .filter(|th| !th["team"]["role"].is_string())
                .take(4)
            {
                let id = thread["id"].as_str().unwrap_or_default().to_string();
                let project = thread["project"]
                    .as_str()
                    .map(|p| ui::leaf(p).to_string())
                    .unwrap_or_else(|| "Conversation".to_string());
                out.push(Entry {
                    icon: "assistant",
                    title: thread["title"]
                        .as_str()
                        .unwrap_or("Conversation")
                        .to_string(),
                    detail: project,
                    key: None,
                    highlight: Vec::new(),
                    run: Target::Route(Route::Assistant(Some(id))),
                });
            }
        }
        if let Some(snap) = sync.peek(&q::projects()) {
            for project in snap
                .list("")
                .iter()
                .filter(|p| p["exists"] != json!(false))
                .take(3)
            {
                let path = project["path"].as_str().unwrap_or_default().to_string();
                out.push(Entry {
                    icon: "folder",
                    title: project["name"]
                        .as_str()
                        .unwrap_or(ui::leaf(&path))
                        .to_string(),
                    detail: "Project".to_string(),
                    key: None,
                    highlight: Vec::new(),
                    run: Target::Route(Route::Projects(Some(path))),
                });
            }
        }
        // The screens, in the order of the rail.
        for id in [
            "go.home",
            "go.assistant",
            "go.projects",
            "go.sites",
            "go.server",
            "go.team",
            "go.runs",
            "go.intelligence",
            "go.settings",
        ] {
            if let Some(command) = self.commands.get(id) {
                out.push(Entry {
                    icon: Route::parse(id.trim_start_matches("go."))
                        .as_ref()
                        .map(ui::screen_icon)
                        .unwrap_or("arrow-right"),
                    title: command.title.clone(),
                    detail: command.detail.clone(),
                    key: command.key.clone(),
                    highlight: Vec::new(),
                    run: Target::Command(command.id.clone()),
                });
            }
        }
        out
    }

    fn entries(&self, cx: &App) -> Vec<Entry> {
        let Some(palette) = &self.palette else {
            return Vec::new();
        };
        let query = palette.input.read(cx).text().to_string();
        // With nothing typed the menu is not a list of what was used last (which put a screen visited once above Home): it is
        // where the person was working, then the screens in the order of the rail.
        if query.trim().is_empty() {
            return self.starting_entries(cx);
        }
        let mut out: Vec<Entry> = self
            .commands
            .search(&query, 8)
            .into_iter()
            .map(|hit| Entry {
                icon: match hit.command.section {
                    Section::Navigate => Route::parse(hit.command.id.trim_start_matches("go."))
                        .as_ref()
                        .map(ui::screen_icon)
                        .unwrap_or("arrow-right"),
                    Section::Create => "plus",
                    Section::Machine => "machine",
                    _ => "command",
                },
                title: hit.command.title.clone(),
                detail: hit.command.detail.clone(),
                key: hit.command.key.clone(),
                highlight: hit.highlight,
                run: Target::Command(hit.command.id.clone()),
            })
            .collect();
        if query.trim().is_empty() {
            return out;
        }
        let sync = &devd(cx).sync;
        let mut places: Vec<(i32, Entry)> = Vec::new();
        let mut consider = |icon: &'static str, title: String, detail: String, route: Route| {
            if let Some(m) = fuzzy::matches(&query, &title) {
                places.push((
                    m.score,
                    Entry {
                        icon,
                        title,
                        detail,
                        key: None,
                        highlight: m.positions,
                        run: Target::Route(route),
                    },
                ));
            }
        };
        if let Some(snap) = sync.peek(&q::threads()) {
            for thread in snap.list("") {
                if thread["team"]["role"].is_string() {
                    continue;
                }
                let id = thread["id"].as_str().unwrap_or_default().to_string();
                let project =
                    ui::leaf(thread["project"].as_str().unwrap_or("no project")).to_string();
                consider(
                    "assistant",
                    thread["title"]
                        .as_str()
                        .unwrap_or("Conversation")
                        .to_string(),
                    project,
                    Route::Assistant(Some(id)),
                );
            }
        }
        if let Some(snap) = sync.peek(&q::sites()) {
            for site in snap.list("") {
                let name = site["site"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                consider(
                    "globe",
                    site["site"]["host"].as_str().unwrap_or(&name).to_string(),
                    "Site".into(),
                    Route::Sites(Some(name)),
                );
            }
        }
        if let Some(snap) = sync.peek(&q::projects()) {
            for project in snap.list("") {
                let path = project["path"].as_str().unwrap_or_default().to_string();
                consider(
                    "folder",
                    project["name"]
                        .as_str()
                        .unwrap_or(ui::leaf(&path))
                        .to_string(),
                    path.clone(),
                    Route::Projects(Some(path)),
                );
            }
        }
        places.sort_by_key(|place| std::cmp::Reverse(place.0));
        out.extend(places.into_iter().take(8).map(|(_, entry)| entry));
        out
    }

    fn choose(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.entries(cx);
        let index = index
            .or(self.palette.as_ref().map(|p| p.selected))
            .unwrap_or(0);
        let Some(entry) = entries.get(index).cloned() else {
            return;
        };
        self.close_palette(window, cx);
        match entry.run {
            Target::Command(id) => self.run(&id, window, cx),
            Target::Route(route) => self.go(route, cx),
        }
    }

    fn step_palette(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.entries(cx).len();
        if let Some(palette) = self.palette.as_mut().filter(|_| count > 0) {
            palette.selected = (palette.selected as isize + by).rem_euclid(count as isize) as usize;
        }
        cx.notify();
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let current = self.history.current().clone();
        // The Inbox badge counts everything open, and speaks in the colour of the most urgent
        // thing in it: a failed run is red even when other messages only need a look. Decisions
        // waiting for an answer are at least a warning.
        let inbox = devd(cx).sync.watch(&q::inbox());
        let mut inbox_level = Level::Neutral;
        let mut waiting = devd(cx).decisions.len();
        for message in inbox.list("").iter().filter(|m| m["state"] == json!("open")) {
            waiting += 1;
            inbox_level =
                inbox_level.worse(status::inbox(message["kind"].as_str().unwrap_or(""), true).level);
        }
        if !devd(cx).decisions.is_empty() {
            inbox_level = inbox_level.worse(Level::Warn);
        }
        // Runs going now, and runs held: the badge counts what holds the run up first, and keeps
        // the colour of the worst state in that group. The dot on its foot says work is still
        // going on elsewhere.
        let (going, held, going_level, held_level) =
            devd(cx).sync.watch(&q::runs()).list("").iter().fold(
                (0usize, 0usize, Level::Neutral, Level::Neutral),
                |(g, h, gl, hl), r| {
                    let said = status::of(r["state"].as_str().unwrap_or_default());
                    if said.needs_you {
                        (g, h + 1, gl, hl.worse(said.level))
                    } else if said.live {
                        (g + 1, h, gl.worse(said.level), hl)
                    } else {
                        (g, h, gl, hl)
                    }
                },
            );
        let mut rail = div()
            .w(px(size::RAIL))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .py(px(10.0))
            .bg(t.surface)
            .border_r_1()
            .border_color(t.line);
        // The mark: the same artwork the installed application carries, so the window
        // and the app on the taskbar are one thing.
        rail = rail.child(
            gpui::img(gpui::SharedString::from("brand/devd-logo-rail.png"))
                .mb(px(10.0))
                .size(px(28.0))
                .flex_none()
                .rounded(px(7.0)),
        );
        let item = |route: Route, tip: String, badge: usize, tone: gpui::Hsla, also: Option<gpui::Hsla>, cx: &mut Context<Self>| {
            let selected = current.on_rail(&route);
            let color = if selected { t.text } else { t.faint };
            let hover = t.hover;
            let id = format!("go.{}", route.segment());
            let mut el = div()
                .id(gpui::ElementId::Name(
                    format!("rail.{}", route.segment()).into(),
                ))
                .relative()
                .size(px(38.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(size::RADIUS + 2.0))
                .cursor_pointer()
                // An icon alone does not say where it goes. The name and its shortcut appear on hover.
                .tooltip(ui::tip(tip))
                .child(icon(ui::screen_icon(&route), 17.0, color))
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| this.run(&id, window, cx)),
                );
            el = if selected {
                el.bg(t.active)
            } else {
                el.hover(move |s| s.bg(hover))
            };
            if selected {
                // Where you are: a short bar of the signal colour at the rail's edge.
                el = el.child(
                    div()
                        .absolute()
                        .left(px(-9.0))
                        .top(px(11.0))
                        .w(px(3.0))
                        .h(px(16.0))
                        .rounded_full()
                        .bg(t.accent),
                );
            }
            if badge > 0 {
                el = el.child(
                    div()
                        .absolute()
                        .top(px(3.0))
                        .right(px(3.0))
                        .min_w(px(14.0))
                        .h(px(14.0))
                        .px(px(3.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(tone)
                        .text_size(px(9.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.bg)
                        .child(badge.to_string()),
                );
            }
            // Something else is also true of it: a small dot of that colour at the foot of the button.
            if let Some(also) = also {
                el = el.child(
                    div()
                        .absolute()
                        .bottom(px(4.0))
                        .right(px(5.0))
                        .size(px(8.0))
                        .rounded_full()
                        .border_2()
                        .border_color(t.surface)
                        .bg(also),
                );
            }
            el
        };
        // The rail answers three questions, and a hairline marks where one ends: what needs you (Home, Inbox), who does
        // the thinking (Assistant, Runs, Team, Intelligence), and what it works on (Projects, Sites, Server).
        let divider = || div().w(px(20.0)).h(px(1.0)).my(px(6.0)).flex_none().bg(t.line);
        for (n, route) in Route::primary().into_iter().enumerate() {
            if n == 2 || n == 6 {
                rail = rail.child(divider());
            }
            let tip = format!("{}  ·  Ctrl+{}", route.title(), n + 1);
            // One badge, one colour: the colour of the most urgent state it counts. The Inbox and
            // the Runs button therefore cannot disagree with a red or amber row inside them.
            let (badge, tone, also) = match route {
                Route::Inbox => (waiting, t.tone(Tone::from(inbox_level)), None),
                Route::Runs(_) if held > 0 => (
                    held,
                    t.tone(Tone::from(held_level)),
                    (going > 0).then(|| t.tone(Tone::from(going_level))),
                ),
                Route::Runs(_) => (going, t.tone(Tone::from(going_level)), None),
                _ => (0, t.warn, None),
            };
            rail = rail.child(item(route, tip, badge, tone, also, cx));
        }
        rail.child(div().flex_1())
            .child(item(Route::Activity, "Activity".to_string(), 0, t.warn, None, cx))
            .child(item(Route::Settings, "Settings".to_string(), 0, t.warn, None, cx))
    }

    fn topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let route = self.history.current().clone();
        let arrow =
            |name: &'static str, enabled: bool, command: &'static str, cx: &mut Context<Self>| {
                let hover = t.hover;
                let el = div()
                    .id(command)
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(size::RADIUS))
                    .child(icon(
                        name,
                        14.0,
                        if enabled { t.muted } else { tint(t.faint, 0.5) },
                    ));
                if enabled {
                    el.cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.run(command, window, cx)
                        }))
                } else {
                    el
                }
            };
        let mut crumbs = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .text_size(px(size::TEXT));
        // A page that is one tab of an area says the area first, "Team › Schedules", as the area's own tab does: on
        // its own, "Schedules" did not say where in the window you were.
        if let Route::Page(id) = &route
            && let Some(page) = devd_app_core::pages::find(id)
        {
            crumbs = crumbs
                .child(div().font_weight(FontWeight::MEDIUM).text_color(t.text).child(page.area.home().title()))
                .child(icon("chevron-right", 11.0, t.faint))
                .child(div().text_color(t.muted).child(page.title));
        } else {
            crumbs = crumbs.child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text)
                    .child(route.title()),
            );
        }
        if let Some(selection) = route.selection() {
            crumbs = crumbs.child(icon("chevron-right", 11.0, t.faint)).child(
                div()
                    .max_w(px(360.0))
                    .text_color(t.muted)
                    .child(ui::Clip::new(self.selection_label(&route, selection, cx))),
            );
        }
        let hover = t.hover;
        let search = div()
            .id("topbar.search")
            .h(px(size::CONTROL))
            .w(px(280.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(size::RADIUS))
            .border_1()
            .border_color(t.line)
            .bg(t.surface)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(icon("search", 13.0, t.faint))
            .child(
                div()
                    .flex_1()
                    .text_size(px(size::TEXT_SM))
                    .text_color(t.faint)
                    .child("Search or run a command"),
            )
            .child(kbd("secondary-k", cx))
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.open_palette(window, cx)),
            );
        // Everyone else in the room: each face has its role's colour, says who it is and what it is doing when the pointer
        // rests on it, and leads to where it is working when pressed.
        let mut faces = div().flex().items_center().gap(px(4.0));
        // Which team member owns a conversation is in the conversation list: kept read on every screen, so a
        // member writing shows its own face wherever the person is.
        let _ = devd(cx).sync.watch(&q::threads());
        let others: Vec<_> = devd(cx)
            .room
            .everyone()
            .into_iter()
            .filter(|p| p.who != devd_app_core::presence::Who::You)
            .collect();
        for (n, presence) in others.iter().take(5).enumerate() {
            use devd_app_core::presence::Who;
            let color = match &presence.who {
                Who::Member(role) => ui::role_color(role, cx),
                Who::Assistant => t.accent,
                _ => t.muted,
            };
            let label = format!("{} · {}", presence.who.label(), presence.doing.phrase());
            let mut face = div()
                .id(ui::nid("topbar.face", n))
                .tooltip(ui::tip(label))
                .child(ui::face_in(
                    presence.who.initials(),
                    color,
                    presence.doing.active(),
                ));
            if let Some(route) = presence.place.route() {
                face = face.cursor_pointer().on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.go(route.clone(), cx)),
                );
            }
            faces = faces.child(face);
        }
        if others.len() > 5 {
            faces = faces.child(
                div()
                    .text_size(px(size::TEXT_XS))
                    .text_color(t.faint)
                    .child(format!("+{}", others.len() - 5)),
            );
        }
        div()
            .h(px(size::TOPBAR))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(t.line)
            .child(arrow("sidebar", true, "view.rail", cx))
            .child(arrow("arrow-left", self.history.can_back(), "go.back", cx))
            .child(arrow(
                "arrow-right",
                self.history.can_forward(),
                "go.forward",
                cx,
            ))
            .child(crumbs)
            .child(div().flex_1())
            .child(faces)
            .child(search)
    }

    /// The name of what is selected, as devd knows it: a title, not an id.
    fn selection_label(&self, route: &Route, selection: &str, cx: &App) -> String {
        let sync = &devd(cx).sync;
        match route {
            Route::Assistant(_) => sync
                .peek(&q::threads())
                .and_then(|s| {
                    s.list("")
                        .iter()
                        .find(|t| t["id"] == json!(selection))
                        .and_then(|t| t["title"].as_str().map(str::to_string))
                })
                .unwrap_or_else(|| "Conversation".into()),
            Route::Runs(_) => sync
                .peek(&q::runs())
                .and_then(|s| {
                    s.list("")
                        .iter()
                        .find(|r| r["id"] == json!(selection))
                        .and_then(|r| r["title"].as_str().map(str::to_string))
                })
                .unwrap_or_else(|| "Run".into()),
            Route::Projects(_) | Route::Project(..) => ui::leaf(selection).to_string(),
            _ => selection.to_string(),
        }
    }

    fn status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let state = devd(cx);
        let health = state.sync.watch(&q::health());
        let (tone, headline) = match health.data.as_deref() {
            _ if !state.online && health.data.is_none() => {
                (Tone::Neutral, "Connecting to devd…".to_string())
            }
            Some(data) => {
                let tone = match data["state"].as_str().unwrap_or_default() {
                    "healthy" => Tone::Ok,
                    "critical" => Tone::Danger,
                    "degraded" | "setup_incomplete" => Tone::Warn,
                    _ => Tone::Neutral,
                };
                // Healthy is one short sentence here; the notes behind it are on the Server screen, where a person
                // goes to read them. "Healthy, 4 optional notes" made a good day sound like homework.
                let headline = if data["state"] == json!("healthy") {
                    "Everything is running".to_string()
                } else {
                    data["headline"].as_str().unwrap_or("Checking").to_string()
                };
                (tone, headline)
            }
            None => (Tone::Neutral, "Checking the machine…".to_string()),
        };
        let working = state.room.working();
        let waiting = state.room.waiting();
        let pending = state.sync.pending_mutations();
        let mut strip = div()
            .h(px(size::STATUS))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.0))
            .px(px(12.0))
            .border_t_1()
            .border_color(t.line)
            .bg(t.surface)
            .text_size(px(size::TEXT_XS))
            .text_color(t.faint)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(ui::dot(tone, cx))
                    .child(div().text_color(t.muted).child(headline)),
            );
        if working > 0 {
            strip = strip.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(live_dot("status.working", Tone::Info, cx))
                    .child(format!(
                        "{working} agent{} working",
                        if working == 1 { "" } else { "s" }
                    )),
            );
        }
        // Stopped, not busy: an agent held for a decision is named for what it needs, so a run that
        // is paused reads as paused and the person knows the next move is theirs.
        if waiting > 0 {
            strip = strip.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(ui::dot(Tone::Warn, cx))
                    .child(format!(
                        "{waiting} agent{} waiting for your approval",
                        if waiting == 1 { "" } else { "s" }
                    )),
            );
        }
        if let Some(run) = state.running.first() {
            strip = strip.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(live_dot("status.saving", Tone::Info, cx))
                    .child(div().text_color(t.muted).child(run.text.clone())),
            );
        } else if pending > 0 {
            strip = strip.child(
                div()
                    .text_color(t.muted)
                    .child("Saving…"),
            );
        }
        if !state.online {
            strip = strip.child(
                div()
                    .text_color(t.warn)
                    .child("Offline. Reconnecting…"),
            );
        }
        // A newer release: say so here, where it can always be seen, and install it from the same place.
        let found = state
            .sync
            .watch(&devd_app_core::sync::QueryKey::bare("update.check"))
            .data
            .as_deref()
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        if found["newer"] == json!(true) {
            let latest = found["latest"]
                .as_str()
                .unwrap_or("a newer version")
                .to_string();
            // An update is installed only from a release whose checksum is signed; any other is fetched by hand.
            let signed = found["signed"] == json!(true) && found["asset"].is_string();
            let accent = t.accent;
            strip = strip.child(
                div()
                    .id("status.update")
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(t.accent_soft)
                    .text_color(accent)
                    .hover(move |s| s.opacity(0.8))
                    .child(ui::icon("arrow-down", 11.0, accent))
                    .child(if signed { format!("Update to {latest}") } else { format!("{latest} is available") })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if signed {
                            this.run_act(
                                screens::pages::Act::new("Update", "update.apply", json!({})).busy("Updating devd…").ask(
                                    format!("Update devd to {latest}?"),
                                    "devd downloads the new version, checks its signature against the key built into this program, and restarts itself. Your sites and data are kept.",
                                    "Update devd",
                                ),
                                window,
                                cx,
                            );
                        } else {
                            cx.open_url("https://github.com/ianclemence/devd/releases/latest");
                        }
                    })),
            );
        }
        // The version, and nothing else: which process serves the window and on which port is a diagnostic, kept
        // for the moment someone asks, on hover, instead of being read on every screen.
        let serving = format!(
            "{} on 127.0.0.1:{}",
            if state.conn.owner { "This window is devd" } else { "Connected to devd" },
            state.conn.port
        );
        strip
            .child(div().flex_1())
            .child(
                div()
                    .id("status.version")
                    .tooltip(ui::tip(serving))
                    .child(format!("devd {}", state.conn.version)),
            )
    }

    fn palette_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let t = theme(cx).clone();
        let entries = self.entries(cx);
        let mut list = div().flex().flex_col().p(px(6.0)).gap(px(1.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .px(px(10.0))
                    .py(px(18.0))
                    .text_size(px(size::TEXT))
                    .text_color(t.muted)
                    .child("Nothing matches. Try a screen, a site or a conversation title."),
            );
        }
        for (n, entry) in entries.iter().enumerate() {
            let selected = n == palette.selected;
            let mut title = div().flex();
            for (offset, ch) in entry.title.char_indices() {
                let lit = entry.highlight.contains(&offset);
                title = title.child(
                    div()
                        .text_color(if lit { t.accent } else { t.text })
                        .font_weight(if lit {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(ch.to_string()),
                );
            }
            let mut line =
                ui::row(
                    gpui::ElementId::Name(format!("palette.{n}").into()),
                    selected,
                    cx,
                )
                .child(icon(
                    entry.icon,
                    15.0,
                    if selected { t.accent } else { t.faint },
                ))
                .child(div().flex_none().whitespace_nowrap().child(title))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(size::TEXT_SM))
                        .text_color(t.faint)
                        .child(ui::Clip::new(entry.detail.clone())),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.choose(Some(n), window, cx)
                }));
            if let Some(key) = &entry.key {
                line = line.child(kbd(key, cx));
            }
            list = list.child(line);
        }
        let panel = ui::motion::rise(
            div()
                .id("palette.panel")
                .w(px(620.0))
                .max_h(px(460.0))
                .flex()
                .flex_col()
                .rounded(px(size::RADIUS_L + 2.0))
                .border_1()
                .border_color(t.line_strong)
                .bg(t.raised)
                .shadow_lg()
                .overflow_hidden()
                .key_context("Palette")
                .on_action(cx.listener(|this, _: &PaletteUp, _, cx| this.step_palette(-1, cx)))
                .on_action(cx.listener(|this, _: &PaletteDown, _, cx| this.step_palette(1, cx)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .h(px(46.0))
                        .px(px(14.0))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(10.0))
                        .border_b_1()
                        .border_color(t.line)
                        .text_size(px(size::TEXT_MD))
                        .line_height(px(22.0))
                        .text_color(t.text)
                        .child(icon("search", 15.0, t.faint))
                        .child(palette.input.clone()),
                )
                .child(
                    div()
                        .id("palette.list")
                        .flex_1()
                        .overflow_y_scroll()
                        .child(list),
                )
                .child(
                    div()
                        .h(px(30.0))
                        .px(px(12.0))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(14.0))
                        .border_t_1()
                        .border_color(t.line)
                        .text_size(px(size::TEXT_XS))
                        .text_color(t.faint)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(kbd("↑ ↓", cx))
                                .child("move"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(kbd("enter", cx))
                                .child("run"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(kbd("escape", cx))
                                .child("close"),
                        ),
                ),
            "palette.enter",
            6.0,
            ui::motion::FAST,
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .pt(px(96.0))
                .bg(t.scrim)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }

    /// The plan of an operation that waits for the person, with the two answers.
    fn decision_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let decision = devd(cx).decisions.first()?.clone();
        let t = theme(cx).clone();
        let plan = &decision.plan["plan"];
        let summary = plan["summary"]
            .as_str()
            .or(decision.plan["summary"].as_str())
            .unwrap_or("This operation needs your approval.")
            .to_string();
        let mut body = div().flex().flex_col().gap(px(6.0));
        for step in plan["steps"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .chain(plan["effects"].as_array().map(Vec::as_slice).unwrap_or(&[]))
            .filter(|s| !s.as_str().is_some_and(|x| x.starts_with("BLOCKED: ")))
        {
            let text = step
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| step.to_string());
            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        div()
                            .mt(px(7.0))
                            .size(px(4.0))
                            .flex_none()
                            .rounded_full()
                            .bg(t.faint),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(size::TEXT))
                            .text_color(t.muted)
                            .child(text),
                    ),
            );
        }
        // What devd already knows cannot run here is not offered for approval: approving it would only fail with the same
        // reason. The dialog says why, and closing it declines.
        let blocked: Vec<String> = plan["effects"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .filter_map(|e| e.as_str())
            .filter_map(|e| e.strip_prefix("BLOCKED: "))
            .map(str::to_string)
            .collect();
        let destructive = plan["destructive"] == json!(true)
            || matches!(
                decision.plan["tier"].as_str(),
                Some("destructive" | "admin")
            );
        let (approved, denied) = (decision.clone(), decision.clone());
        let answer = |approve: bool, decision: crate::state::Decision| {
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| crate::state::answer_decision(cx, decision.clone(), approve)
        };
        let panel = div()
            .w(px(520.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(20.0))
            .rounded(px(size::RADIUS_L + 2.0))
            .border_1()
            .border_color(t.line_strong)
            .bg(t.raised)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(
                        if destructive || !blocked.is_empty() { "alert" } else { "lock" },
                        16.0,
                        if destructive { t.danger } else { t.warn },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(size::TEXT_LG))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child(if blocked.is_empty() { "Approve this?" } else { "This can't run here" }),
                    )
                    .child(div().flex_none().child(ui::pill(decision.capability.clone(), Tone::Neutral, cx))),
            )
            .child(
                div()
                    .min_w_0()
                    .text_size(px(size::TEXT_MD))
                    .text_color(t.text)
                    .child(summary),
            )
            .children((!blocked.is_empty()).then(|| {
                let mut why = div().flex().flex_col().gap(px(4.0));
                for reason in &blocked {
                    let mut said = reason.clone();
                    if let Some(first) = said.get(..1) {
                        said = format!("{}{}.", first.to_uppercase(), said[1..].trim_end_matches('.'));
                    }
                    why = why.child(div().min_w_0().child(said));
                }
                ui::Banner::new(Tone::Warn).body(why).render(cx)
            }))
            .child(body)
            .child(
                div()
                    .text_size(px(size::TEXT_SM))
                    .text_color(t.faint)
                    .child(if blocked.is_empty() {
                        "Nothing has changed yet. Declining is recorded too."
                    } else {
                        "Nothing was changed. Fix what is above and ask again."
                    }),
            )
            .child({
                let buttons = div().flex().justify_end().gap(px(8.0));
                if blocked.is_empty() {
                    buttons
                        .child(Button::new("decision.deny", "Decline").on_click(answer(false, denied.clone())))
                        .child(
                            Button::new("decision.approve", "Approve")
                                .kind(if destructive { ButtonKind::Danger } else { ButtonKind::Primary })
                                .on_click(answer(true, approved)),
                        )
                } else {
                    buttons.child(Button::new("decision.close", "Close").kind(ButtonKind::Primary).on_click(answer(false, denied)))
                }
            });
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(t.scrim)
                .occlude()
                .child(panel)
                .into_any_element(),
        )
    }

    fn toasts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme(cx).clone();
        let (running, toasts) = {
            let state = devd(cx);
            (state.running.clone(), state.toasts.clone())
        };
        if toasts.is_empty() && running.is_empty() {
            return None;
        }
        let mut column = div()
            .absolute()
            .bottom(px(size::STATUS + 14.0))
            .right(px(16.0))
            .flex()
            .flex_col()
            .gap(px(8.0));
        // Work that has not answered yet. It stays until the write settles, so a
        // scaffold that takes a minute never looks like nothing happened.
        for (n, run) in running.iter().rev().take(3).enumerate() {
            let mut row = div()
                .id(ui::nid("running", n))
                .w(px(420.0))
                .p(px(12.0))
                .flex()
                .items_center()
                .gap(px(9.0))
                .rounded(px(size::RADIUS_L))
                .border_1()
                .border_color(t.line_strong)
                .bg(t.raised)
                .shadow_md()
                .child(ui::live_dot(ui::nid("running.dot", n), Tone::Info, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(size::TEXT))
                        .line_height(px(19.0))
                        .text_color(t.text)
                        .child(run.text.clone()),
                );
            if let Some(run_id) = &run.run_id {
                let id = run_id.clone();
                row = row.child(
                    Button::new(ui::nid("running.stop", n), "Stop")
                        .kind(ButtonKind::Ghost)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let act = crate::screens::pages::Act::new("Stop", "stacks.cancel", serde_json::json!({ "run_id": id.clone() }))
                                .ask("Stop creating this project?", "The files it has made so far stay in the folder for you to inspect. This cannot be undone.", "Stop creating");
                            this.run_act(act, window, cx);
                        })),
                );
            }
            column = column.child(row);
        }
        for toast in toasts.iter().rev().take(3) {
            let go = toast.go.clone();
            let failed = toast.failed;
            let text = toast.text.clone();
            let at = toast.at.elapsed().as_millis() as usize;
            column = column.child(
                div()
                    .id(ui::nid("toast", at))
                    .w(px(420.0))
                    .p(px(12.0))
                    .flex()
                    .items_start()
                    .cursor_pointer()
                    // A click opens what it is about, when it names a place, and
                    // puts it away. A failure stays long enough to read, not forever.
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(route) = go.as_deref().and_then(Route::parse) {
                            this.go(route, cx);
                        }
                        cx.global_mut::<Devd>().toasts.clear();
                        cx.refresh_windows();
                    }))
                    .gap(px(9.0))
                    .rounded(px(size::RADIUS_L))
                    .border_1()
                    .border_color(if failed {
                        tint(t.danger, 0.4)
                    } else {
                        t.line_strong
                    })
                    .bg(t.raised)
                    .shadow_md()
                    .child(icon(
                        if failed { "alert" } else { "check" },
                        15.0,
                        if failed { t.danger } else { t.ok },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(size::TEXT))
                            .line_height(px(19.0))
                            .text_color(t.text)
                            .child(text),
                    ),
            );
        }
        // The stack fades in as it changes. (Fade, not rise: it is positioned from the corner, and moving it would move that.)
        Some(
            ui::motion::fade(
                column.id("toasts"),
                gpui::ElementId::Name(format!("toasts.{}.{}", toasts.len(), running.len()).into()),
                ui::motion::FAST,
            )
            .into_any_element(),
        )
    }
}

/// Write down how long this launch took to draw something, once.
///
/// The reading is kept beside the state so `perf.measure` can report the last launch instead of
/// guessing, and so the Speed card shows what a person actually waited for rather than what the
/// runtime thinks of itself. It is written on the first frame and never again in the process.
fn note_first_frame(home: &str) {
    static WRITTEN: std::sync::Once = std::sync::Once::new();
    WRITTEN.call_once(|| {
        let Some(started) = crate::STARTED.get() else {
            return;
        };
        let record = serde_json::json!({
            "ms": started.elapsed().as_secs_f64() * 1000.0,
            "connect_ms": crate::CONNECTED_MS.get().copied(),
            "bootstrap_ms": crate::BOOTSTRAP_MS.get().copied(),
            "serve_ms": crate::SERVE_MS.get().copied(),
            "theme_ms": crate::THEME_MS.get().copied(),
            "state_ms": crate::STATE_MS.get().copied(),
            "dict_ms": crate::DICT_MS.get().copied(),
            "shell_ms": crate::SHELL_MS.get().copied(),
            "window_ms": crate::WINDOW_MS.get().copied(),
            "version": env!("CARGO_PKG_VERSION"),
            "at": chrono::Utc::now().to_rfc3339(),
        });
        let _ = std::fs::write(
            std::path::Path::new(home).join("startup.json"),
            record.to_string(),
        );
    });
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Arriving at another conversation, the words you had for it are back and the box is ready to type in.
        if self.sync_draft(cx) && matches!(self.history.current(), Route::Assistant(_)) && self.modal.is_none() && self.palette.is_none() {
            window.focus(&gpui::Focusable::focus_handle(self.chat_composer.read(cx), cx));
        }
        // The first frame is the number a person feels, so it is written down once per launch.
        note_first_frame(&devd(cx).conn.home);
        // Which conversation is in front is decided again every frame, by the screen that draws one.
        cx.global_mut::<Devd>().open_thread = None;
        // The close button was pressed while a scaffold ran: ask before losing it.
        if devd(cx).close_asked.replace(false) {
            let run_ids: Vec<String> = devd(cx)
                .running
                .iter()
                .filter_map(|run| run.run_id.clone())
                .collect();
            if !run_ids.is_empty() && self.modal.is_none() {
                self.warn_before_closing(run_ids, window, cx);
            }
        }
        // A conversation forked from the one on screen: the new one opens, as one started from Home does.
        if matches!(self.history.current(), Route::Assistant(Some(_)))
            && let Some(fork) = cx.global_mut::<Devd>().opened_thread.take()
        {
            self.history.go(Route::Assistant(Some(fork)));
        }
        // A link to a file in a project: the project's files, the file open, the line marked.
        if let Some((dir, rel, line)) = cx.global_mut::<Devd>().pending_file.take() {
            self.project_ui.reveal(&dir, &rel, line);
            self.history.go(Route::project(dir, devd_app_core::project::ProjectTab::Files));
            cx.notify();
        }
        // An agent asked to show the person something.
        if let Some(wanted) = cx.global_mut::<Devd>().pending_go.take() {
            // The browser and the terminal are panes of the assistant's screen.
            match wanted.trim_matches('/') {
                "browser" => self.pane.show(screens::pane::Tab::Browser),
                "device" => self.pane.show(screens::pane::Tab::Device),
                "terminal" => self.pane.show(screens::pane::Tab::Terminal),
                _ => {}
            }
            if let Some(route) = Route::parse(&wanted) {
                // A place that names a project is a place that exists: the project's page reads the
                // folder itself, so a folder devd has not imported (this one, when the window is run
                // from the source) opens instead of being a link to a page that can only say it is
                // missing. The list is read first so its row is there when the page asks for it.
                if let Route::Projects(Some(dir)) | Route::Project(dir, _) = &route {
                    let list = devd(cx).sync.watch(&crate::state::q::projects());
                    let known = list.list("").iter().any(|p| {
                        p["path"].as_str().is_some_and(|p| {
                            p.replace('\\', "/").eq_ignore_ascii_case(&dir.replace('\\', "/"))
                        })
                    });
                    if !known && std::path::Path::new(dir).is_dir() {
                        devd(cx).sync.mutate(
                            Mutation::new("project.import", json!({ "path": dir })).invalidating("project"),
                        );
                    }
                }
                self.history.go(route);
            }
            self.present(cx);
        }
        // A button the assistant drew was pressed.
        for act in std::mem::take(&mut cx.global_mut::<Devd>().pending_ui) {
            self.ui_action(act, window, cx);
        }
        let t = theme(cx).clone();
        let route_key = self.history.current().path();
        let screen = match self.history.current().clone() {
            Route::Home => screens::home::render(self, window, cx),
            Route::Assistant(thread) => screens::assistant::render(self, thread, window, cx),
            Route::Inbox => screens::lists::inbox(self, cx),
            Route::Runs(run) => screens::runs::render(self, run, cx),
            Route::Projects(None) => screens::lists::projects(self, cx),
            Route::Projects(Some(dir)) => screens::project::render(
                self,
                dir,
                devd_app_core::project::ProjectTab::Overview,
                cx,
            ),
            Route::Project(dir, tab) => screens::project::render(self, dir, tab, cx),
            Route::Sites(_) => screens::lists::sites(self, cx),
            Route::Server => screens::lists::server(self, cx),
            Route::Intelligence => screens::intelligence::render(self, cx),
            Route::Team => screens::lists::team(self, cx),
            Route::Activity => screens::activity::activity(self, cx),
            Route::Settings => screens::activity::settings(self, cx),
            Route::Page(id) => screens::pages::render(self, &id, cx),
        };
        let go = |n: usize| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let id = format!("go.{}", Route::primary()[n].segment());
                this.run(&id, window, cx);
            }
        };
        div()
            .size_full()
            .relative()
            .flex()
            .bg(t.bg)
            .text_color(t.text)
            .text_size(px(size::TEXT))
            .font_family(crate::theme::SANS)
            .key_context("Shell")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CloseModal, window, cx| this.close_modal(window, cx)))
            .on_action(
                cx.listener(|this, _: &AcceptModal, window, cx| this.accept_modal(window, cx)),
            )
            .on_action(cx.listener(|_, _: &FocusNext, window, _| window.focus_next()))
            .on_action(cx.listener(|_, _: &FocusPrev, window, _| window.focus_prev()))
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NewConversation, window, cx| {
                this.run("conversation.new", window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleTheme, window, cx| this.run("view.theme", window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleRail, window, cx| this.run("view.rail", window, cx)))
            .on_action(
                cx.listener(|this, _: &Refresh, window, cx| this.run("view.refresh", window, cx)),
            )
            .on_action(cx.listener(|this, _: &Back, window, cx| this.run("go.back", window, cx)))
            .on_action(
                cx.listener(|this, _: &Forward, window, cx| this.run("go.forward", window, cx)),
            )
            .on_action(cx.listener({
                let f = go(0);
                move |this, _: &Go1, window, cx| f(this, window, cx)
            }))
            .on_action(cx.listener({
                let f = go(1);
                move |this, _: &Go2, window, cx| f(this, window, cx)
            }))
            .on_action(cx.listener({
                let f = go(2);
                move |this, _: &Go3, window, cx| f(this, window, cx)
            }))
            .on_action(cx.listener({
                let f = go(3);
                move |this, _: &Go4, window, cx| f(this, window, cx)
            }))
            .on_action(cx.listener({
                let f = go(4);
                move |this, _: &Go5, window, cx| f(this, window, cx)
            }))
            .on_action(cx.listener({
                let f = go(5);
                move |this, _: &Go6, window, cx| f(this, window, cx)
            }))
            .on_action(cx.listener({
                let f = go(6);
                move |this, _: &Go7, window, cx| f(this, window, cx)
            }))
            .on_action(cx.listener({
                let f = go(7);
                move |this, _: &Go8, window, cx| f(this, window, cx)
            }))
            .on_action(cx.listener({
                let f = go(8);
                move |this, _: &Go9, window, cx| f(this, window, cx)
            }))
            // A wash across the window when the theme has one, then one field behind every screen, in the theme's
            // pattern.
            .child(ui::wash(cx))
            .child(ui::picture(cx))
            .child(ui::art(cx))
            .children((!devd(cx).rail_hidden).then(|| self.rail(cx)))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                if devd(cx).drag.is_some() {
                    if ev.pressed_button == Some(gpui::MouseButton::Left) {
                        this.drag_to(f32::from(ev.position.x), window, cx);
                    } else {
                        cx.global_mut::<Devd>().drag = None;
                    }
                }
            }))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|_, _: &gpui::MouseUpEvent, _, cx| {
                cx.global_mut::<Devd>().drag = None;
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.topbar(cx))
                    .child(
                        div().flex_1().min_h_0().child(ui::motion::rise(
                            div()
                                .size_full()
                                .id(gpui::ElementId::Name(format!("screen.{route_key}").into()))
                                .child(screen),
                            gpui::ElementId::Name(format!("screen.enter.{route_key}").into()),
                            6.0,
                            ui::motion::FAST,
                        )),
                    )
                    .child(self.status(cx)),
            )
            .children(self.toasts(cx))
            .children(self.modal_overlay(cx))
            .children(self.decision_overlay(cx))
            .children(self.palette_overlay(cx))
    }
}

impl Shell {
    /// Move the edge being dragged to where the pointer is. A column keeps a width a screen can use: the list stays
    /// readable, the pane stays usable, and the conversation always keeps what it needs.
    fn drag_to(&mut self, x: f32, window: &Window, cx: &mut Context<Self>) {
        use crate::state::Edge;
        let Some((edge, from, start)) = devd(cx).drag else {
            return;
        };
        let view = f32::from(window.viewport_size().width) - size::RAIL;
        let moved = x - from;
        let state = cx.global_mut::<Devd>();
        match edge {
            // Each list keeps its own width: the runs list and the conversations list are two
            // different screens, and widening one is not a request to widen the other.
            Edge::List => state.list_width = (start + moved).clamp(200.0, (view * 0.5).max(240.0)),
            Edge::Runs => state.runs_width = (start + moved).clamp(200.0, (view * 0.5).max(240.0)),
            Edge::Pane => {
                // The most the pane may take is what is left once the list keeps its width and the
                // conversation keeps its minimum. A window too narrow for both leaves the pane at
                // its own smallest, which is still a usable column.
                let room = view - state.list_width - screens::pane::STRIP - screens::pane::CONVERSATION_MIN;
                let most = room.max(screens::pane::NARROWEST);
                state.pane_width = Some((start - moved).clamp(screens::pane::NARROWEST, most));
            }
        }
        cx.notify();
    }
}

impl Shell {
    /// Give each conversation its own unsent words.
    ///
    /// Only the Assistant's box is per-conversation: on arriving at another conversation, what was
    /// typed in its box is put by and that conversation's own words are brought back. A new
    /// conversation starts with an empty box. Home has a box of its own with nothing to swap: what
    /// is typed there stays there, and is not the Assistant's.
    pub(crate) fn sync_draft(&mut self, cx: &mut Context<Self>) -> bool {
        if !matches!(self.history.current(), Route::Assistant(_)) {
            return false;
        }
        let here = match self.history.current() {
            Route::Assistant(Some(id)) => id.clone(),
            Route::Assistant(None) => String::new(),
            _ => return false,
        };
        if here == self.draft_of {
            return false;
        }
        let typed = self.chat_composer.read(cx).text().to_string();
        let left = std::mem::replace(&mut self.draft_of, here);
        if typed.is_empty() {
            self.drafts.remove(&left);
        } else {
            self.drafts.insert(left, typed);
        }
        let kept = self.drafts.remove(&self.draft_of).unwrap_or_default();
        self.chat_composer.update(cx, |input, cx| input.set_text(kept, cx));
        true
    }
}
