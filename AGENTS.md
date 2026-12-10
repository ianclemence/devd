# Instructions for coding agents

devd is one native window over one loopback capability registry. The CLI, HTTP
API, MCP server and window are views of that registry; none gets its own rule.

## Before you change code

- Read the docs that match the change: `docs/architecture.md` for the core,
  `docs/agent-runtime.md` for the assistant/team/models, `docs/runs.md` for
  evidence and approvals, `docs/app.md` and `docs/desktop.md` for the window,
  `docs/mcp.md` and `docs/acp.md` for the surfaces.
- Load the skill the task names with `skills.get`; do not invent a process when
  one exists.
- State what would prove the change. A bug fix starts with a failing test; a UI
  change starts with a screenshot at two widths.

## What no test decides

- Make the smallest change that fully answers the request. Do not broaden it.
- Never hard-code a provider, model or vendor. devd is model-agnostic.
- A claim of success needs a command you ran and its output. Never say a check
  passed unless you saw it pass.
- Keep a person's data and secrets out of prompts, logs and arguments.
- If a credential or a product decision is the person's to make, ask one
  question and stop.

## House rules

- Add the regression test or lint before deleting prose that describes the rule.
  `cargo test -p devd-cli --test agent_context` checks this file's budget, the
  docs it names, the capability names in the prompts and skills, and the
  changelog version.
- Never name the reference product (the one devd is an alternative to) in code,
  docs, issues or release notes.
- Clear build caches after release verification; keep the installed devd current.
