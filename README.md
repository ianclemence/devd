# devd

> **Everything behind the code.**
>
> One agent native environment for your projects, services, and runtimes. All running on your machine, with visibility and control over every action.

---

## What devd does for you

devd is the development server you would otherwise assemble by hand: a web server, a database, a few runtimes, a hosts file, and every piece wired to every other. It knows what is installed, what is running and what each project needs, and it shows all of it in one place.

- **It finds your project.** Browse to the folder with your operating system's own dialog. devd reads what is inside — the stack, the package manager, the runtimes it asks for, the services it talks to — and sets it up from there.
- **It gives every project a name.** `blog.test`, over HTTPS, with a certificate from devd's own certificate authority. A Laravel app, a Next.js site, a Django API and a Rails app all sit in the same list.
- **It serves your dev servers too.** Point a hostname at a program that is already running — `devd site create api --upstream 3000` — and a Node, Python or Rails dev server gets the same `.test` name and HTTPS.
- **It runs the services.** PHP, nginx or Apache, MariaDB, Redis and a mail catcher are installed (or adopted from where they already are), started, health-checked and kept running. A service is "Ready" only after it has answered, not because its port is open.
- **It fits around what you already run.** Park a folder and every project in it becomes a site; use the Apache and Redis you have as they are; move a database off an existing MySQL with one command; start the stack when you sign in.
- **It sees what you already have.** MySQL, Redis, PostgreSQL and Docker are detected, never assumed healthy and never replaced. You decide whether devd uses them, watches them or leaves them alone.
- **It works while you do something else.** Start the team from a template, or on a schedule: every weekday at nine, run the security review on this project.
- **It has its own agents.** An assistant, and a team of fifteen specialists (planner, product, designer, architect, engineers, QA, security, infrastructure, docs). Give the team a goal and a definition of done: a planner proposes the work, you approve it, and specialists do it in isolated copies of the project until the evidence shows it is done.
- **It keeps running.** One small resident process (`devd daemon`, started at sign-in) runs scheduled work, rotates logs, keeps the audit trail and download cache within bounds, answers for `.test` names without a hosts entry, and is what the window and the command line attach to. [How it works](docs/daemon.md).
- **It can take it back.** Before a file is overwritten or deleted, or a database dropped, devd saves what would be lost and gives you the id that restores it. It updates itself only from releases signed with its own key.
- **It keeps the record.** What was asked, what ran, what it changed and who approved it.
- **It shows the work.** The Files view reads code, Markdown, images, CSV/TSV as tables, font specimens, and Word/OpenDocument/PowerPoint/Excel/EPUB/PDF text; draw on a picture before attaching it, quote a line range into a review comment, and send the note with the message.

You say what you want. devd does the rest, and it asks before it does anything consequential.

---

## Two rules

Everything in devd follows from these, and they are why it can be trusted with your machine.

- **One implementation.** Every action is declared once, in a capability registry. The command line, the terminal dashboard, the application window and the MCP server are views of that registry. None of them holds business logic of its own, so they cannot disagree about what is possible.
- **Approval is enforced, not suggested.** Destructive, privileged and remote operations return a plan and wait for an explicit human decision. An agent cannot approve its own action, and a declined operation never runs, from any interface.

```
you or an agent → capability registry → plan, tier, approval, audit → the work
```

Machine-level changes are always their own approved step. Creating a site never edits your hosts file; `devd hosts sync` does, and asks first.

---

## Projects for any stack

devd creates, imports and runs projects across languages, driven by structured stack definitions with links to each framework's official documentation: Next.js, Nuxt, Astro, SvelteKit, Vite, Vue, Express, Laravel, Slim, Django, Flask, FastAPI, Rails, Go, Rust, Spring Boot, ASP.NET, Expo and React Native.

A project can declare its dev processes in `devd.yml`. devd shows the exact commands and runs nothing until you approve that exact file; edit it and the approval is withdrawn. See [`docs/devd-yml.md`](docs/devd-yml.md) and [`docs/stacks.md`](docs/stacks.md).

## An agent team that works and proves it

Describe what you want built (`devd team start "…" --project .`, or Assistant → Team runs in the window). A planner proposes tasks; you approve the plan; specialists work in parallel in isolated copies of the project. A task counts only when devd can see the files that changed and a check that passed. Configure providers, and which model does which work, under **Models**. See [`docs/agent-runtime.md`](docs/agent-runtime.md).

A conversation, a team run, a scheduled job and an API call write the same record: steps, capability calls, evidence, approvals and a replayable timeline. The conversation header and the team run open that record in place; there is no separate place to look. See [`docs/runs.md`](docs/runs.md).

---

## Platforms

| | Windows | Linux | macOS |
|---|---|---|---|
| Status | Supported and tested | Written and compiled, not yet run on a real machine | Written and compiled, not yet run on a real machine |
| nginx, MariaDB, PHP | Downloaded from the publisher and checked against its digest | Adopted from your package manager after it confirms the file is intact | Adopted from Homebrew |
| Trust the local CA | `certutil` | p11-kit `trust` | `security` |
| Default ports | 80 / 443 | 8080 / 8443 | 8080 / 8443 |

On Linux and macOS devd does not download a second copy of nginx or MariaDB. It asks the package manager who owns the installed file and whether it is still what was installed, and it refuses a file that differs. [`docs/platforms.md`](docs/platforms.md) says how that works and exactly what has and has not been verified.

---

## Requirements

- **Windows 10/11 x64**, **macOS 11 or newer** (Apple silicon or Intel), or **Linux x86_64** (Debian 12, Ubuntu 22.04 or newer; other distributions use the `.tar.gz`).
- The window is drawn on the GPU, so the machine needs a graphics driver that supports it: Direct3D 11 on Windows, Metal on macOS, **Vulkan** on Linux (`mesa-vulkan-drivers` on most distributions, or the vendor's own). There is no browser or WebView inside it.
- No Rust and no administrator rights are needed to install a release. Git on your `PATH`, for the Git features.
- To build from source: Rust 1.88 or newer and a C compiler for the bundled SQLite.

---

## Install

Download the file for your system from the [latest release](https://github.com/ianclemence/devd/releases/latest). Each release lists `SHA256SUMS.txt`, so you can check what you downloaded.

### Windows

Run **`devd-<version>-windows-x64-setup.exe`**. It installs for the current user only, adds `devd` to `PATH`, registers `devd://` links and creates Start Menu entries. Uninstalling keeps your sites and data in `%LOCALAPPDATA%\devd`. A portable **`devd-<version>-windows-x64.zip`** holds the same two programs.

The installer is not code-signed, so SmartScreen warns once: choose More info, then Run anyway.

### macOS

Open **`devd-<version>-macos-arm64.dmg`** (Apple silicon) or **`devd-<version>-macos-x86_64.dmg`** (Intel) and drag devd to Applications. The app is signed ad hoc and not with an Apple Developer ID, so the first time, right-click devd and choose Open. The command line is inside the app, at `devd.app/Contents/MacOS/devd`.

### Linux

On Debian or Ubuntu: `sudo apt install ./devd_<version>_amd64.deb`. It installs `devd` and `devd-app`, a menu entry, and the libraries they need. On other distributions, unpack `devd-<version>-linux-x86_64.tar.gz` and follow `INSTALL.txt`.

### Updating

devd tells you in its footer when a newer release is out. On a release whose checksums are signed, one click downloads it, checks its signature against the key built into your copy, replaces itself and restarts, keeping your sites and data. A release that is not signed is not installed from inside devd; the footer opens its page and you install it as above, over the old one. `devd update check` and `devd update apply` do the same from a terminal.

### If the window does not open

- Run `devd-app` from a terminal: the first line it prints says what stopped it (no graphics driver, or no running devd it can start).
- The command line works without the window: `devd ui` serves the same interface at a loopback address.

### From source

```bash
git clone https://github.com/ianclemence/devd.git
cd devd
cargo build --release
./target/release/devd doctor
```

On Windows, if your `cargo` is the MSVC toolchain, run `. .\scripts\dev-env.ps1` first. It puts the GNU toolchain this project targets first on `PATH` for the session. On Linux, `./scripts/install-linux.sh --binary target/release/devd` installs per user.

---

## Quick start

```bash
devd setup --yes          # install what is missing, start it, create a first site
devd ui                   # open the application
```

After that, a normal project site is three commands:

```bash
devd site create blog             # directory, starter page, certificate, web server block
devd hosts sync -y                # publish blog.test (needs an elevated shell on Windows)
devd tls trust -y                 # add devd's certificate authority to your trust store
```

A few more:

```bash
devd site create api --upstream 3000   # serve a running dev server at api.test
devd runtime install php@8.4           # install a runtime
devd service start nginx               # waits until the port answers
devd capabilities                      # everything devd can do
devd doctor                            # what is wrong with this machine, and the fix
```

`devd <command> --help` documents every flag. Every command, the settings table and how approval works are in [`docs/reference.md`](docs/reference.md).

---

## Where your data lives

State is in `%LOCALAPPDATA%\devd` on Windows and `~/.local/share/devd` on Linux; `DEVD_HOME` overrides it.

```text
settings.toml     preferences
state.db          sites, services, runtimes and the audit trail
www/              projects
runtimes/         PHP, Node.js and Go
services/         nginx and MariaDB
certs/            the authority and per-site certificates
logs/             service and session logs
```

---

## Documentation

Start with the first two. The rest are there when a question about a specific
part comes up.

| Document | Contents |
|---|---|
| [`docs/reference.md`](docs/reference.md) | Every command, the settings table and how approval works. |
| [`docs/architecture.md`](docs/architecture.md) | The registry, the dispatcher, the state store and the crates. |
| [`docs/domain.md`](docs/domain.md) | What a project, site, runtime, service and external MCP server are, and who owns each. |
| [`docs/security.md`](docs/security.md) | The threat model and the specific protections. |
| [`docs/platforms.md`](docs/platforms.md) | Windows, Linux and macOS: what differs and what is verified. |
| [`docs/limitations.md`](docs/limitations.md) | What carries over from other stacks, what is replaced only with approval, and what devd will not do. |
| [`docs/app.md`](docs/app.md), [`docs/design.md`](docs/design.md), [`docs/themes.md`](docs/themes.md), [`docs/generative-ui.md`](docs/generative-ui.md), [`docs/tui.md`](docs/tui.md) | The window and API, the design system, the theme file, the blocks an agent draws, and the terminal dashboard. |
| [`docs/mcp.md`](docs/mcp.md) | The MCP surface: the five tools, the agent actor and approvals. |
| [`docs/acp.md`](docs/acp.md) | The Agent Client Protocol surface for editors and engines driving devd as a builder. |
| [`docs/agent-runtime.md`](docs/agent-runtime.md) | The assistant, the team, skills, models and the runs they record. |
| [`docs/runs.md`](docs/runs.md) | Runs, evidence, approvals, context, events and recovery. |
| [`docs/autonomy.md`](docs/autonomy.md) | The rules a feature must keep if it lets devd act without being asked. |
| [`docs/operations.md`](docs/operations.md) | The server operations: env, cron, workers, deploys, backups, servers. |
| [`docs/workflows.md`](docs/workflows.md) | Reviews, agent memory and instruction files. |
| [`docs/shared-state.md`](docs/shared-state.md) | Todos, scratchpads and handoff between agents. |
| [`docs/stacks.md`](docs/stacks.md), [`docs/stacks-engine.md`](docs/stacks-engine.md) | Supported stacks and how they are defined. |
| [`docs/devd-yml.md`](docs/devd-yml.md) | Declaring a project's processes. |
| [`docs/git-cli.md`](docs/git-cli.md) | The Git commands and the capabilities behind them. |
| [`docs/daemon.md`](docs/daemon.md) | The resident process, service ownership, maintenance, names and signed updates. |
| [`docs/desktop.md`](docs/desktop.md) | The native window: startup, data, security, packaging and troubleshooting. |
| [`docs/invariants.md`](docs/invariants.md) | The rules the window and the harness rely on, and how each is checked. |
| [`docs/setup.md`](docs/setup.md) | What devd needs on a machine and how each requirement is met. |
| [`docs/releasing.md`](docs/releasing.md) | How a release is built, signed and published. |
| [`CHANGELOG.md`](CHANGELOG.md) | Release history. |

---

## Development

```bash
cargo test --workspace            # everything
.\scripts\cross-check.ps1         # type-check for Linux and macOS from Windows
```

---

## License

MIT. See [`LICENSE`](LICENSE).

devd downloads the runtimes it manages — PHP, Node.js, Go, nginx and MariaDB — from their publishers on first use, and verifies each against the digest the publisher gives; where a publisher gives none, the install says so rather than pretending. Nothing else is shipped as a separate binary.

The one native library in the build is [`portable-pty`](https://crates.io/crates/portable-pty) (MIT, from the wezterm project), which is what gives the integrated terminal a real PTY on Windows, Linux and macOS. It is compiled in rather than downloaded.


