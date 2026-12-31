# Changelog

Changes made by Claude, newest first. Times are local (IST).

## 2026-12-31

- 17:55 Goals core (no UI yet): goals, tasks, shared notes and an event log in
  SQLite (`src/goals.rs`); detached worker runs and a dispatcher
  (`src/worker.rs`, `tyrant worker --run`, `--max-agents`); report parsing,
  cross-model review, plan approval, questions, retries; `/api/overview`,
  `/api/goal`, `/api/task`, `/api/goal-action`; demo mode
  (`python3 tests/smoke.py demo`). Smoke test covers 1,000 tasks on fake agents.
- 16:50 Public release prep: README rewritten for new users (quick start, usage,
  troubleshooting), fixture screenshot, MIT `LICENSE`, package metadata.
- 16:35 Header logo enlarged to 40 px.
- 16:30 Logo changed to the "Brat" design (grinning king) in `web/logo.svg` and
  `docs/tyrant.svg`.
- 16:23 README: logo, subagent nesting, usage side panel.
- 16:22 Renamed the project from Relay to Tyrant: crate and binary, default data
  directory (`~/.tyrant`), request header (`X-Tyrant`), page token, peer snapshot
  tag (`tyrant-snapshot-1`), lock file, tests, wrapper script and docs.
- 16:22 Added the logo: `web/logo.svg` (header mark and favicon, served at
  `/logo.svg`) and `docs/tyrant.svg` (full version).
- 16:16 Dashboard redesign: top bar with search, filter rail (views, groups,
  labels, accounts, machines), session list, detail pane, and an account and
  usage side panel in place of the dialog. Responsive down to 390 px.
- 16:16 Subagents: sessions record their parent (`Session.parent`) for Claude
  Code, Codex and OpenCode, and are nested, collapsed, under the parent row.
- 15:55 Claude profiles: every Claude config directory is scanned, each session
  records its profile, and account details and new Claude sessions use the
  session's own profile.
- 15:48 `scripts/claude-statusline.sh`: generic wrapper that takes the original
  status-line command as arguments and leaves its output unchanged.
- 15:45 Added `README.md`; rewrote `docs/design.md` to match the code.
