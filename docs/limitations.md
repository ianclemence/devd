# What carries over from other development stacks

devd does not insist on being the only way to run your machine. This page says
what it will use as it is, what it will replace only with your say-so, and what
it will not do at all. Nothing on this page happens on its own.

## It adopts what you already run

| What | What devd does |
|---|---|
| **Apache or nginx** already installed | `service.adopt` records the program you have and uses it. devd asks the package manager which package owns the file and whether it is still what was installed, and refuses one that differs. |
| **MariaDB or MySQL** already running | Detected and reported, never assumed healthy. `services.decide` records whether devd adopts it, watches it only, treats it as an external instance on a port, or ignores it. |
| **Redis, PostgreSQL, Docker** | The same: detected, shown with the state it reports, and left alone unless you decide otherwise. |
| **PHP** installed outside devd | Reported, not silently swapped. A site is served through a FastCGI listener devd runs, which is built from a runtime devd downloaded and verified; adopting a foreign PHP is a separate, explicit decision. |
| **A folder of projects** | `site.park` makes a site for each web project in it. Nothing is written into the folders. |
| **An existing database** | `db.copy` brings a database over from another MySQL or MariaDB instance into devd's own, with one command, and says what was and was not carried over. |
| **Your shell session** | `autostart enable` starts the stack when you sign in, using what each platform gives an account without administrator rights. |

## What it moves you away from, with your approval

Replacing an installation is never a side effect of something else. It is its
own operation, it is destructive, and it asks first:

- installing a service where one already answers leaves yours alone and reports
  the conflict;
- removing anything devd installed keeps the data directory unless you say
  otherwise, and saves a snapshot before it deletes anything;
- switching to a version of PHP, Node.js or Go only changes what devd serves,
  not your `PATH`, unless you run `runtime.use`.

## What it does not do

- **It does not deploy to production by itself.** `deploy.run` runs a site's own
  deploy script locally. A deploy that reaches another machine (`remote.*`) and a
  push are remote actions that wait for a person's approval, and an agent cannot
  approve its own.
- **It does not open ports** to another machine. The window, the HTTP API and the
  MCP server are loopback only.
- **It does not edit the hosts file on its own.** `devd hosts sync` does, and
  asks first; a declined plan never runs.
- **It does not take a port from a program it did not start.** A stranger on
  MariaDB's port is reported as `ambiguous_owner` and left running.
- **It does not promise more on Linux and macOS than has been verified.** See
  [`platforms.md`](platforms.md), which records exactly what has and has not been
  run on a real machine.

## What the window does not render yet

These are known limits of the current native window, not silent fallbacks:

- **Audio and video are opened by the system player.** A font gets a real specimen; sound and moving
  pictures do not play inside the window.
- **PDF and Office documents are text previews.** The words are read; page layout, images, tables and
  embedded fonts are not drawn. Open the file in its own program to see the document as designed.
- **WOFF and WOFF2 fonts are not drawn.** TTF, OTF and TTC are; compressed web fonts are described and
  opened elsewhere.
- **Large files are paged or chunked, not virtualised.** Code shows 400 lines at a time; Markdown shows
  200 blocks at a time. Very large files stay responsive, but the viewer does not virtualise every row.
- **The Assistant is one transcript.** There is no inline details-card lane beside the thread; thread facts
  and actions live in its header and menus.
- **The file explorer has no drag-to-mention.** A file is attached with the picker; the recent trail keeps
  the last files one click away.
- **There is no HTML live preview from the Files tab.** HTML files are opened by the system browser; the
  Browser pane previews loopback addresses.
- **The window, API and MCP server are loopback only.** There is no phone pairing and no mobile client;
  `devd ui` can be opened in a browser on the same machine.

These surfaces are tracked as issue
[#60](https://github.com/ianclemence/devd/issues/60), with the dependency and acceptance criteria for
each.

## What does not carry over yet

- A tool that is installed but reports no version is shown as installed, with
  the reason; devd does not guess a version and does not treat it as healthy.
- A service started outside devd is not health-checked on the same schedule as
  devd's own services. It is watched only if you asked for that.
- Settings that live inside another stack's own configuration file (an Apache
  `httpd.conf` you keep by hand, for example) are read, never rewritten.
