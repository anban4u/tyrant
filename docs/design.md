# Tyrant design

Tyrant is a personal dashboard for coding agents: one operator, the agent CLIs
already installed, and machines reachable through SSH. This document states the
principles, what is built today, and what is planned. Where the two differ, the
"Built" sections describe the code.

## Principles

- **One binary.** A single Rust executable serves embedded HTML, CSS and plain
  JavaScript on loopback. No frontend build, no database server, no mandatory
  terminal multiplexer.
- **The agents own their history.** Tyrant reads each agent's native transcripts
  and keeps only what it adds: organization, and small usage snapshots.
- **Identity is the conversation, never the terminal.** A session is keyed by
  machine, agent and the agent's own conversation ID. Tyrant never routes by
  title, process ID, working directory, focused pane or "most recent".
- **Actions depend on what a session supports.** *Observed* sessions show
  history and live hints. *Managed* sessions, which Tyrant started through the
  agent's own protocol, accept prompts, interrupts and approvals.
- **Never guess, never replay.** An ambiguous target or an uncertain delivery is
  reported, not retried.
- **Each machine keeps its credentials.** Tyrant asks the local CLI about the
  account; it does not read credential files or move them between machines.
- **Closing the browser changes nothing.** Agents keep running.

## Built

### Architecture

```text
Browser ── HTTP on 127.0.0.1, polled every 3.5 s
   │
Tyrant process
   ├── scanner thread (3 s) ──── native history: Codex, Claude Code (all
   │                             profiles), Gemini CLI, OpenCode
   ├── live thread (12 s) ────── `claude agents --json` per profile,
   │                             open Codex rollouts via lsof (macOS)
   ├── peer threads (120 s) ──── `ssh ALIAS tyrant snapshot`, read-only
   ├── managed jobs ──────────── `codex app-server --stdio` (one per session),
   │                             `claude -p` (one process per turn)
   └── ~/.tyrant ──────────────── organization.json, claude-usage/, tyrant.lock
```

| File | Responsibility |
| --- | --- |
| `src/main.rs` | Arguments, startup, background threads |
| `src/sources.rs` | Discover and parse native history; Claude profile discovery |
| `src/library.rs` | Session model, search text, persistent organization |
| `src/agents.rs` | Managed Codex and Claude Code sessions |
| `src/connect.rs` | Live status, SSH peers, optional Rex integration |
| `src/usage.rs` | Accounts, limit windows, Claude status-line capture |
| `src/web.rs` | HTTP API, request checks, embedded page |
| `web/` | Dashboard |

### Session library

- **Sources.** Codex rollouts (`.jsonl`, `.jsonl.zst`, legacy `.json`) with
  titles and creator IDs from its index and state database; Claude Code project
  transcripts and their `subagents/` files; Gemini CLI chats merged with its
  prompt log; OpenCode's SQLite database, opened read-only.
- **Identity.** `machine:agent:native-id`. Organization is keyed on it, so a
  provider title change or a rescan keeps the user's edits.
- **Claude profiles.** Every Claude config directory is scanned: `~/.claude`,
  each `~/.claude-*` that has a `projects` folder, and `$CLAUDE_CONFIG_DIR`. A
  session records its profile. The profile is not part of the ID. Commands that
  ask Claude about a profile run with `CLAUDE_CONFIG_DIR` set to it, or removed
  for the default profile.
- **Subagents.** A session records its parent's native ID (Claude subagent
  files, Codex `parent_thread_id`, OpenCode `parent_id`). The page nests
  subagents, collapsed, under the parent row.
- **Caching.** Files are re-parsed only when their modification time or size
  changes. Search is a lowercase substring match over an in-memory text blob per
  session.
- **Organization.** Display name, one optional group, any number of labels, and
  a pin. Group and label names match case-insensitively and reuse the existing
  spelling. Written atomically to `~/.tyrant/organization.json`.

### Control

- **Codex, managed.** `initialize`, `thread/start` (read-only or
  workspace-write sandbox, approvals on request), `turn/start`, `turn/steer`
  with the expected turn ID, `turn/interrupt`. Command and file-change approvals
  are shown with their directory and exact command and answered once. Any other
  server request is declined.
- **Codex, existing thread.** `codex queue --thread <uuid> --message <text>` for
  a local thread named by its exact UUID. Reported as queued, not as executed.
- **Claude Code, managed.** One `claude -p --output-format stream-json` process
  per turn, in plan mode with permission prompts denied, continued with
  `--resume`. The launcher chooses the profile.
- **Guards.** Every action carries a one-time request ID and the session
  version it was issued against. New sessions are confined to `--workspace`.
  Events are matched on thread ID and turn ID before they change state.

### Accounts and usage

- **Codex.** `account/read` and `account/rateLimits/read` from a short-lived
  `codex app-server`. Historical snapshots come from `token_count` events in the
  rollout.
- **Claude Code.** `claude auth status --json` per profile. Limit windows come
  from `rate_limit_event` messages of managed sessions and from the status-line
  wrapper (`scripts/claude-statusline.sh`), which stores window names,
  percentages and reset times per session under `~/.tyrant/claude-usage/`.
- **Attribution.** The account cache is keyed by agent and profile. A session's
  recorded owner and workspace are compared with the current account, and the
  page says whether they match, differ or cannot be verified. Current limits are
  always shown apart from the snapshot recorded in the chat.
- **Gemini CLI and OpenCode** expose no limits; the page says so.

### Other machines and Rex

- **Peers.** `tyrant snapshot` over SSH every two minutes. Sessions are
  namespaced by the SSH alias, shown read-only, and marked offline with their
  last transcript when the host is unreachable.
- **Rex** (`--rex`). Lists panes whose foreground program is a known agent,
  previews a screen, and focuses a pane on request after re-checking that the
  same process is still there. Panes are not joined to sessions and Tyrant does
  not type into terminals.

### Request safety

Loopback listener only. `Host` must match, `Origin` must be same-origin, and
every POST carries a per-process token delivered in the page. Strict Content
Security Policy, no inline script or style, bodies capped at 64 KB.

## Known limits

- Managed sessions live in memory. Restarting Tyrant ends its control of them;
  their transcripts stay in the agent's own history.
- The page polls. There is no event stream and no token-by-token output beyond
  the current reply of a managed session.
- Remote machines are read-only, and a peer sends its whole snapshot each time.
- Claude Code sessions run in plan mode. There is no approval path for them.
- Live status for sessions Tyrant did not start is a hint: Claude's own agent
  list, and which Codex rollouts a Codex process holds open.
- Two sessions with the same native ID in two Claude profiles would share one
  row. Session IDs are random UUIDs, so this is not expected.
- Claude limit windows are only known for sessions whose status line runs the
  wrapper, or that Tyrant manages.

## Planned

In rough order:

1. **Durable managed sessions.** A per-session append-only journal with a
   monotonic sequence, so a restart can reattach, the browser can replay missed
   output exactly once, and unread positions can be kept.
2. **Event stream** from the service to the page, replacing polling for managed
   sessions.
3. **Remote control through a worker.** The same binary in a worker role on the
   other machine, reached through SSH, with commands saved at the worker before
   they are forwarded and "delivery unknown" reported when acceptance is unclear.
4. **Fuller Claude integration.** A persistent stream-json input per session and
   a verified permission path before write access is offered.
5. **More agents through ACP**, starting with OpenCode.
6. **Account overview.** One view of every account's remaining limits across
   providers and profiles.
7. **Attention.** Notifications when an agent needs input or finishes.
8. **Worktrees.** Offer a separate Git worktree when a second agent starts in a
   repository that already has an active writer.
9. **Rex bindings.** Join a pane to a session only through a trusted runtime
   signal or an explicit user binding, re-verified on reconnect. Terminal input
   stays a separate, explicit operation and is reported as "sent to pane".

## Acceptance checks for the planned work

1. Two sessions in one repository on different worktrees: a reply to one appears
   in that thread only.
2. A turn finishes while a steering request is in flight: the next turn receives
   nothing unexpected.
3. A pending approval shown in two tabs resolves once and clears both.
4. The browser closes during a long turn and reopens: the output in between
   appears exactly once.
5. A remote machine disconnects during a task and reconnects: output is
   recovered and no prompt runs twice.
6. A Rex pane moves, switches conversation, then exits to a shell: no stale
   binding ever redirects a prompt to the focused terminal.
7. Tyrant restarts and rediscovers a conversation through both the agent and
   Rex: one row, with its original name, group and labels.
