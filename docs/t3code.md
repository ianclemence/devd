# What devd took from T3 Code

[T3 Code](https://github.com/pingdotgg/t3code) (MIT) is a control plane for
coding agents with a React web client and a desktop shell. It was read as a
product reference, not vendored: no T3 source is copied into this repository. The
features below are reimplemented against devd's own capabilities, so they have
devd's permission tiers, approvals and audit trail.

## Compared

| Surface | T3 | devd before 0.45.5 | This round |
|---|---|---|---|
| Conversation | streamed turns, tool blocks, queued edits, handoff compaction | the same loop, live turns, queued messages, chapters | retained |
| File explorer | tree, breadcrumbs, search, drag to mention | tree, open folders, file search, mention from the composer | retained |
| File preview | source, Markdown, images, PDF, Office, EPUB, audio, video, fonts, CSV | source and Markdown; other files fell through to the text reader | **images are drawn** (PNG, JPEG, GIF, WebP, BMP, TIFF, SVG), **Word/OpenDocument/PowerPoint/Excel/EPUB show their text**, and other binary files are named as binary with their size and the system-viewer action |
| Diffs | per-file unified view, file tree, review annotations | per-file unified diff, staged/unstaged, read marks | retained |
| Preview | web preview, local server discovery, device stream | Browser pane over a real browser, device-testing pack | retained |
| Terminal | tabs, links, split | tabs, split, a real PTY | retained |
| Command menu | threads, projects, settings, themes | capabilities, conversations, projects, sites, screens | retained |
| Source control | worktree per thread, commit, push, PR | worktree per conversation, Git screen, PR link | retained |
| Remote / mobile | iOS, Android, remote access | loopback API; MCP/ACP for outside agents | not a window feature |

## What changed

**Image and binary preview in the project's Files tab**
(`crates/devd-app/src/screens/project.rs`). A picture is detected by its extension
and then checked by its first bytes, so a text file named `notes.png` is still
shown as text. The image is drawn by GPUI's own loader with `object_fit: contain`;
the text reader is not asked for binary content, and the Edit action is not offered
for a picture. A zip, executable, PDF, office document, media file, database or
font is named as binary with its size and the system-viewer action; a NUL byte or
invalid UTF-8 in the first block catches the formats the extension list does not
know. A Word, OpenDocument, PowerPoint, Excel or EPUB file is a zip, so its text
is read out of the archive and drawn as a document preview; the format's layout is
not imitated. The file header is also a breadcrumb trail: every ancestor folder is
a button back to that folder in the tree.

The comparison also confirmed what not to add: devd already has the file tree,
the Markdown preview, the diff review, the Browser pane, the terminal, the
command menu and a worktree per conversation. Adding a second version of those
would be the drift the architecture avoids.

## Not ported, and why

* **PDF and font previews.** A PDF needs a layout engine and a font needs a shaper;
  devd has neither, so they stay binary files with the system-viewer action. Office
  and EPUB are zips of text and are previewed by reading that text (0.45.7); the PDF
  renderer is still the missing one.
* **Device stream canvas.** T3 draws a phone or emulator into a canvas. devd has
  the `mobile` pack and the `device-testing` skill, which reach the same device
  through its own tool server; a second screen for it would not be the same
  feature.
* **Review annotations in a diff.** T3 lets a reviewer attach a comment to a line
  and hand it to the agent. devd's review is a capability with evidence; adding
  inline comments is a separate record and a separate approval, not a UI toggle.
* **The mobile and web clients.** T3 ships an iOS app and a hosted web client.
  devd's equivalent is the loopback API that any client can drive; shipping an
  app store client is not a repository change.

The rule is the same one the rest of the project follows: a feature is ported
only when it can be a view of the same capability registry, with the same rules,
rather than a second implementation beside it.
