# The native window

The released desktop application is **`devd-app`**, a native window drawn on the
GPU with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui).
There is no webview and no browser engine; the same Rust crates that answer the
command line and the HTTP API also draw the screen.

```text
devd-app
  ├─ GPUI window (Direct3D 11 / Metal / Vulkan)
  ├─ sync engine: cached reads, live events, writes
  └─ loopback HTTP client ──> devd (resident daemon or this process)
                               ├─ capability registry
                               ├─ SQLite state and audit trail
                               └─ workspace: project processes, PTYs, browser
```

The window is a client of the same capability registry as the browser interface,
`devd ui`, the terminal dashboard and MCP. An action taken in the window has the
same schema validation, permission tier, approval record and audit entry as the
same action taken from an agent or a script. There is no privileged path into the
application, and no second implementation of a rule.

## Startup

1. `devd-app` reads `DEVD_HOME` (or the platform default) and asks for the
   instance record.
2. If a devd is already running, the window attaches to it: it opens no store,
   builds no registry, and owns no background work.
3. If nothing is running, `devd-app` starts the resident `devd` daemon and
   attaches to it. The daemon owns scheduled work, the agent host, project
   processes and the audit trail, so closing the window does not stop a run.
4. Only when the daemon cannot be started (`DEVD_RESIDENT=0`, a throwaway test
   home, or a missing `devd` binary) does the window become the instance and
   serve the API itself.
5. The window reads the cached state first, then catches up from the event
   stream. The first frame is written to `startup.json` beside the state so a
   slow launch is a measured number, not an impression.

A route may be passed on the command line, in the same words a link or an agent
uses: `devd-app /sites/blog`, `devd-app /assistant/<id>`, `devd-app /projects/<dir>/changes`.

## Closing and stopping

Closing the window ends the `devd-app` process. It does not stop the resident
daemon, so shares, services and agent runs continue. **Stop devd in the
background** in the command menu (`Ctrl+K`, "stop devd") is the explicit act; it
sends the shutdown signal, stops the agent host and project processes, and
closes the window.

## Files and previews

The Files tab of a project is a tree with breadcrumbs and a recent-file trail;
each file remembers where it was scrolled to. A file is read as text or code,
or as the thing it is:

| File | What the window draws |
|---|---|
| Markdown | The rendered document, 200 blocks at a time with **Show 200 more blocks**, or its source |
| CSV, TSV | A table with a detected separator, quoted fields, row numbers, and a Preview/Source toggle |
| Images | The picture itself |
| Fonts (TTF, OTF, TTC) | A specimen at 14, 22 and 38 px in the font's own family and style |
| Word, OpenDocument, PowerPoint, Excel, EPUB | Paragraphs, slide and sheet text, chapter text |
| PDF | The text drawn by its content streams, with the page count |
| Code and other text | Numbered lines, 400 at a time with **Show more** |
| Binary | Its kind and size, with the system viewer one action away |

Selecting a line number (shift-click to extend) tints the range and offers
**Comment**, which puts the path, range and a fenced quote into the assistant's
message box for the person's note. Attached pictures can be drawn on first:
pen, arrow, text label, eraser, six inks, undo, zoom and pan; **Attach** saves a
new PNG and leaves the original untouched.

The window does not play audio or video, does not lay out PDF or Office pages,
and does not draw WOFF/WOFF2 fonts. It opens those with the system viewer. See
[`limitations.md`](limitations.md).

## Where the data lives

The window and the daemon read the same home:

| Platform | Default `DEVD_HOME` |
|---|---|
| Windows | `%LOCALAPPDATA%\devd` |
| macOS | `~/Library/Application Support/devd` |
| Linux | `~/.local/share/devd` |

`DEVD_HOME` overrides it. The state database, logs, installed runtimes, services,
projects and secrets live there. `startup.json` records the last launch's phases;
`daemon.log` records the resident process.

## Security

- **No webview, no page IPC.** A previewed site is not a script running beside
  the window's state; the Browser pane is a separate browser process driven over
  its own debugging protocol, and the Terminal pane is a real PTY.
- **The session token is held in memory.** It is used for the loopback calls the
  window makes and is never written to disk or put on a command line.
- **The server is the boundary.** The window cannot call a capability directly;
  every action goes through the registry's tier rules and approval queue, with
  the same actor and audit record as the browser.
- **Paths are data.** A path a model writes is not trusted: reading, writing and
  running are capabilities with their own rules, and the project's working folder
  is the boundary for a conversation's tools.

## Building and packaging

Requirements: Rust (the workspace's `rust-version`), a C compiler for the
bundled SQLite, and on Windows the Windows SDK's `fxc.exe` for the release
shader build.

```powershell
cargo build --release -p devd-app
```

A release build ahead of time compiles GPUI's shaders; the CI job puts the SDK's
`fxc.exe` on `PATH` first. Packaging is in `installer/devd-app.nsi` (Windows,
run with NSIS 3), `scripts/package-macos.sh` and `scripts/package-linux.sh`. The
release workflow builds and runs each platform in CI; see
[`releasing.md`](releasing.md).

## If the window does not open

1. Run `devd-app` from a terminal; it prints what stopped it before any window
   exists (no graphics driver, no running devd it can start).
2. Read `startup.json` and `daemon.log` under `DEVD_HOME`.
3. The command line and web interface work without the window: `devd ui` serves
   the same screens at a loopback address, and `devd --help` lists the terminal
   commands.
4. On Linux the window needs Vulkan (`mesa-vulkan-drivers` on most distributions,
   or the vendor driver) and the same libraries a GPU application expects. On
   macOS it needs Metal, which every supported Mac has.
