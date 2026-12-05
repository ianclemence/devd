//! Print the dashboard's screens into a `TestBackend`, so the layout can be
//! looked at without a terminal. This is a development aid, not a shipped
//! surface: `cargo run -p devd-tui --example preview`.

use devd_tui::state::{
    AuditRow, BranchRow, CapRow, CheckRow, CommitRow, Overlay, RepoRow, State, StatusData, ToolRow,
    View,
};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

fn screen(state: &State, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| devd_tui::view::render(frame, state))
        .unwrap();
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

fn sample() -> State {
    let mut state = State::default();
    state.home = "D:\\devd".to_string();
    state.git_version = "2.47.1.windows.1".to_string();
    state.version = "0.46.0".to_string();
    state.repo = Some("D:\\devd\\www\\devd".to_string());
    state.message = "refreshed".to_string();
    state.checks = vec![
        CheckRow {
            name: "layout".to_string(),
            level: "ok".to_string(),
            detail: "D:\\devd".to_string(),
        },
        CheckRow {
            name: "git".to_string(),
            level: "ok".to_string(),
            detail: "2.47.1".to_string(),
        },
        CheckRow {
            name: "daemon".to_string(),
            level: "info".to_string(),
            detail: "not running; start it with devd daemon run".to_string(),
        },
    ];
    state.status = Some(StatusData::from_json(&serde_json::json!({
        "branch": "main",
        "upstream": "origin/main",
        "ahead": 2,
        "behind": 0,
        "clean": false,
        "unborn": false,
        "in_progress": null,
        "staged": [{ "status": "M", "path": "crates/devd-tui/src/view.rs" }],
        "unstaged": [{ "status": "M", "path": "crates/devd-tui/src/state.rs" }],
        "untracked": ["notes.md"],
        "conflicted": []
    })));
    state.projects = vec![
        RepoRow {
            name: "devd".to_string(),
            path: "D:\\devd\\www\\devd".to_string(),
            default_branch: Some("main".to_string()),
            remote_url: Some("github.com/ianclemence/devd".to_string()),
        },
        RepoRow {
            name: "site".to_string(),
            path: "D:\\devd\\www\\site".to_string(),
            default_branch: Some("main".to_string()),
            remote_url: None,
        },
    ];
    state.capabilities = vec![
        CapRow {
            id: "git.status".to_string(),
            tier: "read".to_string(),
            summary: "Show the working tree".to_string(),
            requires_approval: false,
            agent_safe: true,
        },
        CapRow {
            id: "git.discard".to_string(),
            tier: "destructive".to_string(),
            summary: "Discard uncommitted changes".to_string(),
            requires_approval: true,
            agent_safe: true,
        },
        CapRow {
            id: "git.push.force".to_string(),
            tier: "destructive".to_string(),
            summary: "Force-push a branch".to_string(),
            requires_approval: true,
            agent_safe: false,
        },
    ];
    state.commits = vec![
        CommitRow {
            short: "5fc3775".to_string(),
            hash: "5fc3775a1b".to_string(),
            subject: "0.45.4: checking is a moment".to_string(),
            author: "Ian".to_string(),
            timestamp: 1_764_000_000,
        },
        CommitRow {
            short: "2c56855".to_string(),
            hash: "2c56855a1b".to_string(),
            subject: "The strip keeps a whole answer".to_string(),
            author: "Ian".to_string(),
            timestamp: 1_763_900_000,
        },
    ];
    state.branches = vec![
        BranchRow {
            name: "main".to_string(),
            current: true,
            upstream: Some("origin/main".to_string()),
            subject: Some("0.45.4: checking is a moment".to_string()),
        },
        BranchRow {
            name: "tui-redesign".to_string(),
            current: false,
            upstream: None,
            subject: None,
        },
    ];
    state.tools = vec![
        ToolRow {
            id: "git".to_string(),
            name: "Git".to_string(),
            category: "vcs".to_string(),
            installed: true,
            version: Some("2.47.1".to_string()),
            outdated: false,
            problem: None,
            service_healthy: None,
            port: None,
        },
        ToolRow {
            id: "postgres".to_string(),
            name: "PostgreSQL".to_string(),
            category: "database".to_string(),
            installed: true,
            version: Some("16.4".to_string()),
            outdated: false,
            problem: None,
            service_healthy: Some(true),
            port: Some(5432),
        },
    ];
    state.audit = vec![AuditRow {
        at: "2026-11-30T12:04:00Z".to_string(),
        actor: "human:tui".to_string(),
        capability: "git.discard".to_string(),
        tier: "destructive".to_string(),
        ok: false,
        dry_run: false,
        message: "declined by the operator".to_string(),
    }];
    state
}

fn main() {
    let mut state = sample();
    for view in [
        View::Dashboard,
        View::Changes,
        View::Capabilities,
        View::Toolchain,
        View::Activity,
    ] {
        state.view = view;
        state.cursor = 0;
        state.scroll = 0;
        println!("=== {view:?} (120x32) ===");
        print!("{}", screen(&state, 120, 32));
    }

    state.view = View::History;
    state.overlay = Overlay::Palette {
        input: "cap".to_string(),
        cursor: 0,
    };
    println!("=== Command palette (120x32) ===");
    print!("{}", screen(&state, 120, 32));

    state.overlay = Overlay::None;
    state.view = View::Changes;
    let mut plan = devd_core::capability::Plan::new("git.discard", "discard 1 path");
    plan = plan
        .step("git restore -- crates/devd-tui/src/state.rs")
        .step("uncommitted changes to state.rs are lost")
        .destructive(true);
    state.overlay = Overlay::approval(devd_tui::state::Pending {
        id: "git.discard".to_string(),
        plan: Some(plan),
        request: devd_core::capability::InvokeRequest {
            id: "git.discard".to_string(),
            args: serde_json::json!({ "repo": "D:/devd/www/devd", "paths": ["crates/devd-tui/src/state.rs"] }),
            dry_run: false,
        },
    });
    println!("=== Approval (120x32) ===");
    print!("{}", screen(&state, 120, 32));

    state.overlay = Overlay::None;
    state.view = View::Dashboard;
    println!("=== Dashboard, narrow (80x24) ===");
    print!("{}", screen(&state, 80, 24));
}
