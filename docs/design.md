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
- **Across restarts.** The table `managed` holds which sessions were started here,
  never their text. After a restart they can be continued: Claude Code with
  `--resume`, Codex with `thread/resume` and the exact stored thread ID, and only
  when the human sends something. A Claude turn runs in a detached wrapper, like a
  goal worker, so it finishes on its own. A session that another process holds
  open, or that changed within the last minute, needs a confirmation first.
- **Claude Code, managed.** One `claude -p --output-format stream-json` process
  per turn, in plan mode with permission prompts denied, continued with
  `--resume`. The launcher chooses the profile.
- **Guards.** Every action carries a one-time request ID and the session
  version it was issued against. New sessions are confined to `--workspace`.
  Events are matched on thread ID and turn ID before they change state.

### Goals

A goal is an outcome with a brief and a board of tasks. It is the unit the
operator manages; sessions are detail underneath it.

- **Tyrant is the only coordinator.** For each ready task it starts one headless
  agent (a *worker*) with a prompt composed from the goal brief, the shared
  notes, the results of the tasks it depends on, and the task itself. Agents
  never talk to each other. What one learns reaches the others through its
  report.
- **Plain text in, plain text out.** A worker ends its reply with a fenced
  `tyrant` block holding one JSON object: `status` (`done`, `blocked`,
  `failed`), `summary`, optional `notes`, an `ask` for the human, proposed
  `tasks`, and a `verdict` for reviews. Any model that can follow instructions
  can take part, in any sandbox, on any machine. A reply without a block counts
  as done-but-unreported when the agent exited cleanly, and as a failure
  otherwise, with the agent's own error message as the reason.
- **Task states.** `proposed` (suggested by a plan, waiting for the human),
  `todo`, `running`, `asking` (the worker asked a question), `checking` (a
  review task is verifying it), `failed` (after three attempts), `done`,
  `cancelled`. A task is ready when it is `todo` and every task it comes after
  is done or cancelled.
- **Durable state, disposable processes.** Goals, tasks, notes and an event
  log live in SQLite at `~/.tyrant/tyrant.db`. One file has every table and says
  what each column is for (`src/goals/schema.sql`). What follows from other columns
  is not stored, and the database refuses what cannot be true together. More about a
  state is its `phase`: a task that is `checking` is under review or lands. Each attempt runs in its own
  directory under `~/.tyrant/runs/` through `tyrant worker --run DIR`, which
  writes the agent's output and exit code there and outlives the server. After
  a restart the dispatcher adopts runs that are still going and finalizes those
  that ended meanwhile. A run counts as alive only while its wrapper process
  can be identified by its command line, so a reused process ID is never
  signalled.
- **Dispatch.** One thread starts ready tasks, lowest number first, rotating
  between goals, up to each goal's own limit and the global `--max-agents`.
  Runners (agent, Claude profile, model) are listed per goal. Work alternates
  between them and a retry moves to the next one.
- **One account per provider** (`src/goals/single.rs`). Runners of one goal that
  share a provider must be the same account, so Tyrant never moves work between
  two accounts of one provider, also not when one is at its limit. This is checked
  when a goal is saved and again at every start, since a sign-in can change. Two
  Claude profiles on one computer never count as the same. Across machines the
  accounts are compared by a hash of the e-mail address and organisation, which
  each side reads from its own CLIs: a remote machine when it connects, this one
  every ten minutes. What is not known counts as different. Two goals may still
  use different accounts, because the human chose them. Goals from before keep
  the first account they had.
- **Saved agents improve from their record** (`src/goals/drafts.rs`). Each failed
  first attempt keeps what it was told. Three among the last six tasks since the
  instructions changed, or since the human last decided, add one task of the kind
  `improve` to the goal where the last one failed. Crashes, limits, questions and
  merge conflicts do not count. Its prompt has the instructions, earlier versions
  with their records, and the failures, all quoted: also those from other goals,
  so the provider that writes the proposal may see parts of them. The answer is a
  proposal and never more, because it comes from text that agents wrote. It is
  dropped if the instructions changed meanwhile, and a run that fails is never
  retried or reported to the human. `versions` has the record of every version.
- **Plugins with a workflow of their own are off** for the agents of goals, by
  `--settings` for that run only. Superpowers is the one that is known: it has an
  agent ask, plan and hand out work, which Tyrant does. Sessions started with New
  agent keep it.
- **Done is a list of aims** (`src/goals/watch.rs`). An aim is a target that a command
  or an agent can verify, or a matter of taste, which only the human can judge. Each
  goal has a row in `watches`: its aims, what the last test said about each, and when
  the next test is due, which is never while a task is open. The order is the cost:
  commands, then one `judge` task for all aims in words, then a card. A failure stops
  there and starts one task with what is missing, so agents do not judge what a command
  already refused, and the human never judges what is not ready. An aim that the agent
  does not mention is not met, and a test that was not possible is never a pass: both
  go on to more work or to the human. The judge works read-only, prefers another
  provider than the last work, and is told that reports are no proof.
- **The test comes before the merge**, in the worktree that lands work, and `tested`
  holds the commit that passed. So a merge of that commit ends the goal without
  another test, unless a command is about something live. What the human said about
  taste stays while agents work on other aims, and is asked anew once someone adds
  work to the goal.
- **Keeping alive is the same test again**, after an interval. First the goal branch
  moves up to the human's branch, if that has all of its work; if not, the human has
  yet to merge. A first failure of a command only brings the next test forward by up to
  a minute. The task for a gap comes after the last such task, so it sees what was
  tried, and the row counts the rounds since all aims were met. An answer that comes
  after the settings changed, or after someone added a task, is dropped.
- **A vision is a goal of another `kind`** (`src/goals/visions.rs`), so it is tested,
  limited, paused and shared by the same code. It differs in what a gap starts: a
  read-only `discover` task, whose goals are stored as suggestions, each with its own
  aims, the agents and the check of the vision. They need the human's Start, because
  they come from text that agents wrote. A vision is not tested while one of its goals
  is open, and looks for more only if a goal was reached since it last looked, so it
  cannot spend tokens without progress. Titles of discarded suggestions are kept and
  shown to the next agent that looks. There is one level: visions have no visions, and
  goals have no goals.
- **Saved agents** (`src/goals/saved.rs`) are ways of working, not roles: there are
  no titles, managers or reporting lines. A task holds the number of one, or none.
  Its instructions go into the prompt as the human's own words. Its provider is
  required, never a preference, so a task whose provider is at its limit waits
  while others go on. A change that would leave an open task without its provider
  is refused. It can only take permissions away: a goal that does not allow edits
  stays read-only. Plans are offered those that fit the goal; a name that is
  unknown or does not fit counts as none. Removed ones stay in the table for
  their tasks. Outcomes record which one did the work, counted anew when its
  instructions, provider, model or edit permission change.
- **Accounts are budgets.** An account is an agent plus, for Claude Code, a
  profile. Workers report Claude's limit windows as they run; Codex is asked
  every five minutes while an active goal uses it. A worker starts only on an
  account that is not on hold and has more than `--reserve` percent left in
  every window. The one with the most room wins, and those within ten points of
  it take turns. A run that ends at a limit returns its task to the queue
  without counting the attempt and puts the account on hold until the reset. A
  goal whose accounts are all closed waits; that is shown, never asked.
- **Decisions are shared.** An answer from the human also becomes a note that
  starts with "Decision:", which is kept in later prompts ahead of agents'
  notes. Agents cannot write one.
- **Every writing task works in its own copy.** In a Git repository a task gets
  a worktree and branch, `tyrant/<goal>-<n>-<start>`, from the tip of the goal
  branch `tyrant/<goal>`. The wrapper commits what the agent leaves and runs the
  human's check. Landing is serial per goal: merge on a detached HEAD in the
  goal's own worktree, check again if the branch moved, and only then advance
  the branch in the step that marks the task done. A restart therefore never
  finds an unchecked merge on it. Conflicts and failed checks go back to an
  agent, which is told the branch of the earlier attempt. Git runs without the
  human's hooks and signing there, and refuses any name that is not the goal's.
- **Other machines are more hands, not more heads.** The hub keeps one SSH
  connection per machine the human added and speaks one JSON object per line to
  `tyrant host` there, which starts, polls and stops the same detached workers.
  All goal state stays on the hub. A bare repository per goal on the far side
  receives the goal's branch; each run gets a worktree there, and its branch is
  fetched back and lands like local work. `start` is idempotent by run name and
  refused from a superseded connection, so neither a lost link nor a restart of
  the hub runs a task twice. A run on an unreachable machine stays `running`
  until the machine answers or the human cancels it.
- **Merging is the human's act.** Only the Merge button changes their checkout.
  It needs the original branch checked out and no uncommitted changes, uses
  their hooks and signing, and aborts on a conflict.
- **Cross-model review.** With review on, finished work goes to a review task
  that prefers a different agent than the one that did it. A failed verdict
  sends the task back with the reviewer's feedback.
- **The human decides only what is theirs.** Questions, proposed plans, tasks
  that gave up, approvals from interactive sessions, used-up task budgets and
  finished goals form one inbox, capped at 50 cards per response. Equal
  questions, and failures that differ only in numbers, hashes or paths, share
  one card and one action. An answer returns the tasks to the queue; the next
  worker sees the question and the answer. The same question later in the goal
  gets the same answer, at most twice per task.
- **Many items, tried first.** One template and up to 5,000 items make one task
  each. With a trial, three start and the others stay `proposed` in every mode
  until the human continues, changes the template or stops.
- **Rules belong to the human.** A rule holds everywhere or in one folder, is part
  of every prompt there, and answers the exact question it came from. Only the
  human can create one.
- **Outcomes are recorded.** The fate of every started attempt at a work task is one row
  with agent, model and duration. The scorecard reads them; routing does not.
- **Agents' words are quoted.** What an agent wrote reaches another prompt on one
  line or behind `> `, and cannot open a section or pass for a decision.
- **Sharing is reading.** `--share` opens a second loopback listener with its own
  router, no actions and no path to the main API. Identity comes from Tailscale
  Serve's `Tailscale-User-Login`; a request without exactly one is refused, which
  covers Funnel and tagged devices. A visitor gets a projection whose fields are
  listed one by one, with this computer's folders blanked out, and a goal that is
  not theirs looks like one that does not exist. Local programs could forge the
  header, as they could call the main API.
- **Agents may suggest, the human starts.** `tyrant goal` talks to the running
  server, the only writer, through its HTTP API and `server.json` (mode 0600). A
  caller with an agent's environment variables counts as an agent: its goals are
  created as `suggested`, its added tasks as `proposed`, and decisions are
  refused. A worker cannot use `new` or `add`; it has its report for that. This
  is a guard rail, not a security boundary.
- **Autonomy is a setting of the goal.** Three independent choices: approve
  plans, start follow-up tasks, settle open questions. In `decide` mode a worker
  is told to take the option that is easiest to undo and to report it as a note
  that starts with "Assumption:". A task budget bounds what starts without the
  human. Merging and raising the budget are never automatic.
- **A pass must be said.** Only an explicit verdict passes a review. A reviewer
  that gives none, or cannot run, uses up attempts of the review; after three the
  work is `failed` for the human to judge, with its branch intact.
- **Nothing unlanded disappears silently.** Closing a goal with unlanded branches
  needs a confirmation, accepting work whose branch is gone is refused, and a
  nested repository in the work fails the attempt and keeps the worktree. Run
  folders of goals done for 30 days are removed; the database keeps the history.
- **Projects are not trusted.** Claude Code workers get `--setting-sources user
  --strict-mcp-config`, so hooks, permissions and MCP servers of a repository are
  ignored. A goal can opt in, but never for reviews or for branches that change
  those files.
- **Failure to start is not failure.** A worker that cannot be launched returns
  its task uncounted, and launches pause with a growing delay. An agent program
  that is not installed rests its account for ten minutes. A goal that no agent
  can work on any more becomes a card for the human. An agent is
  stopped after `--max-hours`, with TERM and then KILL to its group.
- **Permissions stay explicit.** Workers are read-only unless the goal allows
  edits: Claude Code runs in plan mode or `acceptEdits`, Codex in the
  `read-only` or `workspace-write` sandbox, both without interactive prompts.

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
Security Policy, no inline script or style, bodies capped at 64 KB (12 MB for
`/api/goal-action`, which takes long item lists).

## Known limits

- A restart of Tyrant interrupts the running turn of a managed Codex session,
  whose app-server speaks over stdio.
- The page polls. There is no event stream and no token-by-token output beyond
  the current reply of a managed session.
- A peer sends its whole history snapshot each time.
- If a worker's wrapper is killed while its agent survives, the task is tried again
  while the first agent still works: in its own copy, or in the shared folder if
  the goal has no copies.
- Claude Code sessions run in plan mode. There is no approval path for them.
- Live status for sessions Tyrant did not start is a hint: Claude's own agent
  list, and which Codex rollouts a Codex process holds open.
- Two sessions with the same native ID in two Claude profiles would share one
  row. Session IDs are random UUIDs, so this is not expected.
- Claude limit windows are only known for sessions whose status line runs the
  wrapper, or that Tyrant manages.
- The same account on two machines has its limits tracked once per machine, so a
  task may be tried on the second one before both rest.
- Someone who signs in to another account on a connected machine is noticed at the
  next connection.
- A goal does not see a squashed or rebased merge that was made
  outside of Tyrant: it waits until its own commits are on the branch.
- Commands that verify aims run on the computer of the server only, one at a time for
  each goal.
- A vision judges the folder as the human has it, so work that is not merged yet does
  not count for its aims.
- With `--no-live` nobody looks up who is signed in, so a goal uses each provider
  on one machine only.

- Open question: the `machines` smoke test failed once in more than twenty runs,
  on a badly overloaded computer, because of a task's extra attempt, machine or
  commit. The cause is unknown. The test now prints the reason of extra attempts.
- Open question: a browser check once timed out waiting for work to land after
  "Accept without review". 168 repetitions of that step all landed.

## Planned

In rough order:

1. **More agents** as workers. Both candidates need work before they can keep the
   promises above. OpenCode (tried: 1.17.8) runs plugins and MCP servers of the
   repository unless `OPENCODE_DISABLE_PROJECT_CONFIG=1` and `--pure` stop it,
   which is not verified, and two runs at the same time can fail with "database
   is locked". Gemini CLI (0.7.0) has no switch to ignore a project's settings.
2. **Rex bindings.** Join a pane to a session only through a trusted runtime
   signal or an explicit user binding, re-verified on reconnect.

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

## Where things are

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Arguments, startup, background threads |
| `src/sources.rs` | Discover and parse each agent's native history |
| `src/library.rs` | Session model, search text, persistent organization |
| `src/agents.rs` | Launch and control managed Codex and Claude Code sessions |
| `src/connect.rs` | Live status, SSH peers, optional Rex integration |
| `src/usage.rs` | Accounts, limit windows, Claude status-line capture |
| `src/goals.rs`, `src/goals/` | Goals, visions, aims, tasks, notes and events; prompts and reports; many items, the library, rules, scorecard |
| `src/files.rs` | File patterns |
| `src/worker.rs` | Runs goal agents and decides what starts next |
| `src/machine.rs`, `src/host.rs` | Agents on other machines: this side and the far side |
| `src/tree.rs` | Git worktrees, landing and merging |
| `src/cli.rs` | `tyrant goal` |
| `src/share.rs` | The read-only page for people you share a goal with |
| `src/web.rs` | HTTP API and embedded page |
| `web/` | The dashboard: plain HTML, CSS and JavaScript, no build step |
| `scripts/` | Claude status-line wrapper |
| `docs/design.md` | Design, current state and roadmap |
