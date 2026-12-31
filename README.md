# Tyrant

<img src="docs/tyrant.svg" alt="Tyrant mascot: a pudgy cartoon king, grinning wickedly and pointing" width="160" align="right">

A personal, local-first dashboard for your AI coding agents. One Rust binary
serves one page on loopback and shows every Codex, Claude Code, Gemini CLI and
OpenCode conversation on the machine, whichever terminal or app started it.

Tyrant reads the history each agent already keeps. It does not copy transcripts
into its own database, needs no server, and has no frontend build step.

## What it does

- **One searchable library.** Finds sessions from Codex (JSONL, Zstandard and
  legacy JSON rollouts), Claude Code (every profile, including subagents),
  Gemini CLI and OpenCode (read-only SQLite). Search covers titles, projects and
  message text.
- **Subagents stay with their parent.** A session's subagents are nested under
  its row, collapsed until you open them.
- **Organization that survives.** Rename, pin, group and label any session.
  Group the list by custom group, status, agent, account profile, project,
  machine or model. Edits are stored in `~/.tyrant/organization.json` and never
  touch the agent's own files.
- **Managed sessions.** Start Codex or Claude Code from the page and follow up.
  Codex runs through its App Server protocol, with steering, interrupt and
  per-request approvals. Claude Code runs in plan mode, one process per turn.
- **Queue to an existing Codex thread** by its exact thread UUID.
- **Account and usage details.** In a side panel, for each session: the signed-in account, plan
  and workspace, remaining usage per limit window, and the exact reset time.
  Current account limits are kept apart from the snapshot recorded in the
  conversation, and a chat recorded under another account is marked as such.
- **Several Claude profiles.** Every Claude config directory (`~/.claude`,
  `~/.claude-*`, `$CLAUDE_CONFIG_DIR`) is scanned, and each session is matched to
  the account of its own profile.
- **Optional Rex integration** (`--rex`): list agent panes, preview a screen and
  jump to a pane.
- **Read-only history from other machines** over SSH (`--peer`).

## Requirements

- macOS or Linux, and a recent stable Rust toolchain (edition 2024).
- The agent CLIs you want to see or control (`codex`, `claude`) on `PATH`.
- Optional: [Rex](https://www.superlogical.com/rex/) for the pane picker, `ssh`
  for peers.

## Build and run

```sh
cargo build --release
./target/release/tyrant serve --workspace ~/code
```

Open the printed address (default `http://127.0.0.1:4317/`). Closing the browser
does not stop anything.

```text
tyrant [serve] [--port 4317] [--data-dir DIR] [--workspace DIR] [--read-only]
              [--rex] [--peer SSH_ALIAS] [--no-live]
tyrant check          Count local conversations without printing their contents
tyrant snapshot       Write local session history to stdout for a trusted SSH peer
tyrant claude-usage   Read a Claude status-line event on stdin and store just its limits
```

| Flag | Effect |
| --- | --- |
| `--workspace DIR` | New sessions may only start in `DIR` or below. Defaults to the current directory |
| `--read-only` | Disables every agent action. Organization edits still work |
| `--rex` | Enables the Rex pane picker |
| `--peer ALIAS` | Pulls `tyrant snapshot` from that SSH host every two minutes. Repeatable. `tyrant` must be on the peer's `PATH` |
| `--no-live` | Skips live status and account checks. History scanning stays on |
| `--data-dir DIR` | Where Tyrant keeps its own files. Defaults to `~/.tyrant` |

## Claude Code usage limits

Claude Code reports its limit windows only to its status line. To record them,
install Tyrant's wrapper in front of your existing status line:

```sh
mkdir -p ~/.tyrant/bin
cp target/release/tyrant ~/.tyrant/bin/tyrant
cp scripts/claude-statusline.sh ~/.tyrant/
```

Then, in the `settings.json` of each Claude profile:

```json
"statusLine": {
  "type": "command",
  "command": "bash ~/.tyrant/claude-statusline.sh <your existing status line command>"
}
```

The wrapper passes the event to your own status line unchanged, so the display
stays as it was. Tyrant stores window names, remaining percentages and reset
times under `~/.tyrant/claude-usage/`, one small file per session. It never
stores the status-line payload, prompts, tokens or keys.

`~/.tyrant/bin/tyrant` is a separate copy of the binary. Copy it again after you
rebuild.

## Safety model

- The listener binds to IPv4 loopback only. Requests must carry the expected
  `Host`, a same-origin `Origin` and a per-process token. Pages are served with a
  strict Content Security Policy and no inline script.
- A prompt goes only to a session Tyrant started, or to a Codex thread named by
  its exact UUID. Tyrant never picks a target from a title, a process ID, a
  working directory or the focused terminal.
- Every action carries a one-time request ID and the session version it was
  issued against. A stale or repeated request is rejected, not replayed.
- Agent requests Tyrant does not understand are declined. Approvals are shown
  with their directory and exact command, and resolve once.
- Account details come from the CLIs' own commands (`codex app-server`,
  `claude auth status`). Tyrant does not read credential files.
- Each machine keeps its own credentials. A peer only sends transcripts.

## Tests

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release && python3 tests/smoke.py
```

`tests/smoke.py` runs the release binary against a temporary home directory with
fake `codex`, `claude`, `rex` and `ssh` executables. It never contacts a real
agent. The browser check needs Playwright on `NODE_PATH`:

```sh
python3 tests/smoke.py node tests/browser.cjs
```

## Layout

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Arguments, startup, background threads |
| `src/sources.rs` | Discover and parse each agent's native history |
| `src/library.rs` | Session model, search text, persistent organization |
| `src/agents.rs` | Launch and control managed Codex and Claude Code sessions |
| `src/connect.rs` | Live status, SSH peers, optional Rex integration |
| `src/usage.rs` | Accounts, limit windows, Claude status-line capture |
| `src/web.rs` | HTTP API and embedded page |
| `web/` | The dashboard: plain HTML, CSS and JavaScript |
| `scripts/` | Claude status-line wrapper |
| `docs/design.md` | Design, current state and roadmap |

## Status

Tyrant is an early personal tool. Managed sessions live in memory, so restarting
Tyrant ends its control of them (their transcripts remain). Remote machines are
read-only. See [docs/design.md](docs/design.md) for what is built and what is
planned.
