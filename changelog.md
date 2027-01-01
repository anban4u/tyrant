# Changelog

Changes made by Claude, newest first. Times are local (IST).

## 2027-01-01

- 16:33 Tyrant on your own phone: `--phone PORT` serves the whole page over Tailscale, only to the
  account that this computer is signed in with. "Use on your phone" in the menu says how.
- 15:09 "Continue in …" also works while an agent is at work: the copied command stops it
  (`tyrant goal take ID N`) and goes on in its copy of the files. Then "Use my work" or
  "Give it back to an agent". Database version 6.
- 15:00 "Continue in Claude Code" and "Continue in Codex" are also on the cards in "Needs you".
- 14:54 A goal can move to another folder as long as no agent left any work, also if tasks
  failed in the old one.
- 14:47 "Continue in Claude Code" or "Continue in Codex" on tasks and sessions copies the command
  that resumes the conversation in the right folder and profile, for any terminal. It
  replaces "Open in terminal"; "Watch in terminal" follows an agent while it works.
- 14:45 What Claude Code was refused is kept and shown with the question or failure, with
  "Allow and try again", for the goal or for all goals of its vision. An answer alone never
  changed a permission. Agents are told what they may run and to stop early if that is not
  enough, and can take over the files of an earlier attempt. Database version 5.
- 14:29 "Open in terminal" on a task and on its session (with `--rex`): a tab in the Rex session
  "Tyrant agents" that shows what the agent says and does while it works, or goes on with
  its conversation afterwards.
- 14:25 What agents write is drawn as Markdown everywhere: headings, lists, tables, quotes, code
  and links in transcripts, briefs, results, notes and cards (`web/text.js`, no library).
  Agents that suggest a goal say what is wrong today and what is better afterwards in
  everyday words, and the details for agents are folded below. The same goes for summaries,
  questions and plans.
- 14:21 The folder of a vision or a goal can be changed: click it under the title, or
  `tyrant goal folder ID DIR`. Suggestions move along with their vision. A goal whose
  work is in a repository already stays there.
- 13:37 Visions come first. Command lists them, each with its goals, what agents suggest for
  it (start or discard it right there) and **Add a goal**. Suggestions are no longer among
  what needs the human. Every goal leads to a vision: a goal without one is refused, and
  `tyrant goal new` asks which one if there are several. The column `kind` is gone, since a
  vision is what has none itself (`src/goals/schema.sql`, version 4). Goals that had no
  vision move to one called "Earlier goals". A Python cache file left the repository.
- 13:17 A vision says that it is one, on its page and in the list. The calmer design had
  dropped the word, and its owner could not tell.
- 12:42 A calmer dashboard (`web/`), drawn first with Claude Design. Of what needs the
  human one card is open, the others are a line each. A goal is a line with one status.
  The tasks of a long goal are shown one group at a time, and activity and notes wait
  behind tabs. Creating things is under **New**; machines, accounts, saved agents, rules
  and the scorecard are in one menu or behind the count of running agents, which also
  says what is wrong. The form for a goal asks three things and folds the rest into a
  line that says what it is. Sessions have two columns; filters open when asked for.
  The page for visitors has the same look.
- 12:09 Only states that exist can be stored, and the database refuses the rest
  (`src/goals/schema.sql`, version 3). `decide`, `follow` and `approve` are one `mode`:
  `ask`, `start` or `decide`, also in the API and the JSON of goals. A goal with another
  mix asks from now on. Flags that only meant something in one state of a task are its
  `phase`. The card of a saved agent no longer counts the failures; the task does.
- 11:56 One file describes the whole database (`src/goals/schema.sql`), and what follows from
  other columns is no longer stored: 1 table, 1 trigger and 13 columns less. The first
  start moves a database of version 1 to version 2. An older Tyrant refuses it after that.
  A session of an attempt before the last one no longer leads to its task for work from
  before the move.
- 12:00 Git is asked again when it trips over a worktree that another process is adding
  (`src/tree.rs`). Seen once under heavy load, where it cost a task an attempt.
- 09:19 A short README that explains the idea with one diagram, and a guide with every
  detail (`docs/guide.md`). New pictures; the demo has a vision (`smoke.py demo`).
- 09:04 Every goal can say what done means, as a list of aims that a command, an agent or
  the human verifies, tested in that order before the merge. Work goes on until all are
  met (`src/goals/watch.rs`, **Done when**, `--aim`, `--test`, `--taste`, `tyrant goal
  aims`, `tyrant goal confirm`). This replaces **Keep alive**: `--watch` is now `--test`
  with `--every`, and `--then` without a command is `--repeat`.
- 09:04 Visions with aims of their own, whose goals agents find and the human starts, and
  labels for goals (`src/goals/visions.rs`, `tyrant goal vision`, `label`, `move`).
  Tried with Claude Haiku on a small repository, from the vision to a merged goal.
- 08:30 Saved agents improve: after three failures among the last six tasks an agent
  proposes new instructions, which the human uses, edits or declines
  (`src/goals/drafts.rs`). Each version has its own record, and Go back returns to
  the one before. Agents of goals run without the Superpowers plugin.
- 08:18 Goals that are kept alive: a command or an agent looks again and again, and
  work starts only when something is wrong (`src/goals/watch.rs`, **Keep alive**,
  `tyrant goal watch`, `--watch`, `--then`, `--every`). The card of a goal offers the
  merge as soon as its last work landed, and a long check no longer makes the page
  scroll sideways on a phone.
- 07:59 A library of agents: saved ways of working with a name, instructions,
  provider, model and edit permission, for tasks, plans and New agent, each with its
  record (`src/goals/saved.rs`, `tyrant goal agents`, `--as NAME`).
- 07:51 One account per provider: a goal never spreads its work over two accounts of
  the same provider, on this computer or others, also not when one is at its limit.
  Existing goals keep their first account (`src/goals/single.rs`).
- 01:39 Sessions started with New agent are managed again after a restart, and a
  running Claude Code answer finishes meanwhile. Tried with real Claude Code; the
  Codex call was checked against the schema that Codex 0.180.0 exports.
- 00:53 Share chosen goals, read-only, over Tailscale: `--share PORT`, a Share
  dialog, `tyrant goal share` (`src/share.rs`, `src/goals/shares.rs`). Tested with
  a fake Tailscale only.
- 00:22 Fixes after a second review: suggested goals show every command they would
  run; the landing check no longer depends on the edit setting; agents' text is
  quoted in prompts; rules and remembered answers are never cut; kept files are
  not deleted without asking; a missing agent program costs no attempt; decisions
  from the command line need a terminal or `--yes`.

## 2026-12-31

- 23:13 One task for many items (up to 5,000), with a trial of three; standing rules
  for all goals or one folder; a scorecard of agents and models
  (`src/goals/`, `src/files.rs`). Tried with real Claude Code agents.
- 22:29 Fixes after an independent review: Claude workers ignore a project's hooks and
  MCP servers unless trusted; reviews need an explicit pass; unlanded work is not
  deleted without asking; edits turned on later get separate copies; Merge spares
  files that are not in Git; launch errors cost no attempt; agents have a time
  limit (`--max-hours`); private file modes; old run folders are removed. The
  protocol between machines is now version 2.
- 21:21 `tyrant goal`: goals from a terminal (`src/cli.rs`). Agents can suggest goals
  and tasks, which wait for the human; `help-agent` prints instructions for them.
- 21:21 Command: machines and accounts fold into one line that shows only problems;
  goals keep their place; filter, example goal, Duplicate, shorter New goal
  dialog that remembers the last choices.
- 20:46 Equal questions and failures share one inbox card; answers are reused; goals
  can start plans and follow-ups or decide by themselves, with a task budget and
  a list of assumptions; browser notifications; Claude limits are also learned
  from interactive sessions.
- 20:46 Tests: at most half the cores' worth of parts at once, so that results do
  not depend on the load.
- 19:57 Goal agents run on other machines over SSH: add a machine on Command, tick
  its agents in a goal. Work travels through Git, agents survive a lost
  connection, and accounts are tracked per machine (`src/machine.rs`,
  `src/host.rs`, `tyrant host`). Tested with a simulated SSH only.
- 19:08 Each task that edits a Git repository works in its own worktree. A check
  command must pass before work lands on the goal's branch; Merge brings it to
  the human's branch. Diff view. Allowed commands per goal for Claude Code
  (`src/tree.rs`).
- 19:08 Tried end to end with real Claude Code agents on a small throwaway
  repository; prompts now ask for build output to be removed and tell reviewers
  what the branch holds.
- 18:29 Usage limits: tasks go to the account with the most limit left; an agent
  that hits a limit no longer uses up an attempt; `--reserve` keeps 10% of every
  account for the human; accounts are shown on Command.
- 18:29 Answers to questions become shared notes for every later agent of the goal.
- 18:29 Tests run in parallel parts: smoke 63 s to 17 s, browser 63 s to 36 s.
- 17:58 Goals screens: Command (decision inbox and goal list, now the start page
  once there is a goal), the goal page with its task board, activity and shared
  notes, and dialogs for new goals, settings and tasks (`web/goals.js`). Keyboard
  control of the inbox. A "Since you were last here" bar.
- 17:58 Sessions: goal agents' transcripts are kept out of the list, under "Goal
  workers", including those of earlier attempts. Long sections load 200 rows at
  a time.
- 17:58 README rewritten around goals. It is updated with every conceptual change.
- 17:27 Goals core (no UI yet): goals, tasks, shared notes and an event log in
  SQLite (`src/goals.rs`); detached worker runs and a dispatcher
  (`src/worker.rs`, `tyrant worker --run`, `--max-agents`); report parsing,
  cross-model review, plan approval, questions, retries; `/api/overview`,
  `/api/goal`, `/api/task`, `/api/goal-action`; demo mode
  (`python3 tests/smoke.py demo`). Smoke test covers 1,000 tasks on fake agents.
- 16:33 Public release prep: README rewritten for new users (quick start, usage,
  troubleshooting), fixture screenshot, MIT `LICENSE`, package metadata.
- 16:30 Header logo enlarged to 40 px.
- 16:25 Logo changed to the "Brat" design (grinning king) in `web/logo.svg` and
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
