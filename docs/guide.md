# The Tyrant guide

Everything in detail. New here? Start with the [README](../README.md).

**Steer:** [Visions](#visions) · [Goals](#goals) · [Definition of done](#definition-of-done) ·
[Many agents, one repository](#many-agents-one-repository) ·
[One instruction, hundreds of items](#one-instruction-hundreds-of-items) ·
[A library of agents](#a-library-of-agents) · [Your attention](#your-attention) · [Limits](#limits)

**Reach:** [Share a goal](#share-a-goal) · [From a terminal](#from-a-terminal-and-from-other-agents) ·
[Other machines](#other-machines) · [Several Claude accounts](#several-claude-accounts) ·
[Browsing sessions](#browsing-sessions)

**Look up:** [Options](#options) · [Where it looks](#where-it-looks) ·
[Claude Code usage limits](#claude-code-usage-limits) · [Privacy and safety](#privacy-and-safety) ·
[Troubleshooting](#troubleshooting)

## Visions

Everything starts with a vision, such as "A tool people love", and every goal leads to
one. A vision has a brief that every agent on its goals reads, and a definition of done
with the same [kinds of aims](#definition-of-done) as a goal. Press **New vision**, or:

```sh
tyrant goal vision "A tool people love" --aim "A stranger is productive in ten minutes" --taste "It feels fast"
tyrant goal new "Fast start" --vision ID --label "first use"   # --vision only if you have several
tyrant goal move ID VISION      # a goal that fits another vision better
```

- **Goals are found on the way.** While an aim of the vision is not met and none of
  its goals is open, an agent looks at what is there and suggests up to five goals,
  each with its own aims. Agents that work on a goal can suggest others too.
- **You decide.** A goal that was found is listed in its vision. Click it to see all it
  would do, then press **Start**, or discard it, and it is not suggested again. It
  says in everyday words what is wrong today and what is better afterwards. What only
  the agents need is below, under "Details for the agents".
- **You add your own** with **Add a goal** in the vision.
- **It stops by itself.** If no goal was reached since the last look, or no agent finds
  another one, you get a card. **Look for more** looks again at any time.
- **Labels** group goals: a goal can have several, and agents reuse those that exist.
  The page of a vision is grouped by them, and the search on Command finds them.

Goals do not nest further. A vision has goals, and a goal has tasks. Goals from before
every goal had a vision are in one called **Earlier goals**: move them, or judge it done.

## Goals

How a goal runs:

1. **Plan.** Give Tyrant your own tasks, or let an agent propose them. Proposed
   tasks wait for your approval.
2. **Run.** Tyrant starts one headless agent per ready task, mixing Codex and
   Claude Code as you choose, up to the limit you set for the goal.
3. **Coordinate.** Agents never talk to each other. Each one ends with a short
   report, and Tyrant passes its result and notes to the tasks that need them.
4. **Review.** Optionally, a second agent checks each finished task, preferring a
   different one from the agent that did the work. Only a clear pass counts. Work
   that fails goes back with the feedback, and work that no agent could review
   comes to you.
5. **Decide.** Questions, plans, tasks that failed three times and finished goals
   land in one inbox. Everything else stays out of your way.

![A goal: its tasks by state, and what the agents are doing (test data)](goal.png)

| To do this | Do this |
| --- | --- |
| Clear your decisions quickly | On Command one card is open at a time. J / K open the next or the last one, 1 to 9 choose, Enter types an answer |
| Catch up after a break | Read the "Since you were last here" bar on Command |
| See why a task failed, or what it found | Open the goal and click the task. "Open transcript" shows the whole conversation |
| Watch an agent at work | "Watch in terminal" on the task, with `--rex`. Agents run in the background, so this opens a tab in the Rex session "Tyrant agents" that follows it |
| Continue an agent's conversation yourself | "Continue in Claude Code" or "Continue in Codex" on a question or failure in "Needs you", on a task that you open, and on its session. It copies a command that goes to the right folder and resumes the conversation: paste it into any terminal, as often as you like. If the agent is still at work, the command first stops it, and you go on in its copy of the files. When you are done, press "Use my work", or "Give it back to an agent", which goes on from your files. Once the agent is done and its copy is gone, you go on in the folder of the goal |
| Let agents run what they were refused | The question or the failure lists it. Choose what is fine and press "Allow and try again", for the goal or for all goals of its vision. An answer alone changes no permission |
| Slow down or stop | "Pause" starts no new agents and lets running ones finish. "Cancel task" stops one agent |
| Change the limit, the agents or their permissions | "Settings" on the goal |
| Work in another folder | Click the folder under the title of a vision or a goal. What agents suggested for a vision moves along. Once the work of a goal is in a repository it stays there: "Duplicate" it instead |
| Find the agents' transcripts | Sessions, "Goal workers". They are kept out of your own session list |

## Definition of done

Say under **Done when** how you will know that a goal is done. It is a list of aims,
and for each you choose who can tell:

| Aim | Example | Who tells | Cost |
| --- | --- | --- | --- |
| Verified by a command | `cargo test` passes | Tyrant runs it | no tokens |
| Verified by an agent | A new user gets through the setup alone | an agent, with proof | one agent run |
| A matter of taste | The start page feels calm | you | your attention |

Once all tasks are over, Tyrant tests the aims in that order. You are only asked about
taste when everything that can be verified is true. If an aim is not met, a new task
closes the gap: it gets the output, what the agent found missing, or what you wrote.
After three rounds that were not enough (one for a failing command, if agents may not
edit), you get a card. Every agent on the goal sees the aims.

The work is tested before you merge it. Tick **Only once the work is merged** for a
command about something live. Without any aim, a goal is done when you say so.

**Keep it true.** Some goals are never finished: the tests pass, the site answers.
Choose **Test it again every …** and Tyrant keeps testing. A command has to fail twice
in a row before work starts, nothing starts while earlier work waits for your merge,
and the limit on tasks counts for each day. Or choose **Never: an agent repeats a
task** for work that comes again, such as reading new issues.

```sh
tyrant goal new "Setup without help" --edit --test "cargo test" \
  --aim "The README covers every option" --taste "The first screen feels calm"
tyrant goal new "The tests pass" --edit --test "cargo test" --every 6h
tyrant goal new "Bugs are triaged" --repeat "Read the new issues and propose a task for each real bug"
tyrant goal aims ID --now                       # or --aim, --test, --taste, --every 1d|never
tyrant goal confirm ID --missing "3: too loud"  # or without --missing, if all is met
```

- An agent that verifies an aim reads files. It runs only the commands that you allow
  for the goal, so use a command for what has to be tried out.
- Commands run with your rights and without a sandbox. One that an agent suggests is
  shown to you in full before you start its goal. Only you can keep a goal alive.
- Tyrant tests the newest commit of your branch with the work of the goal, not edits
  you have not committed. A goal without copies for its tasks tests the folder as it is.
- It tests while `tyrant serve` runs, on this computer. After a break there is one
  test, not all that were missed.

## Many agents, one repository

When you let agents edit files in a Git repository, each task gets its own copy
(a Git worktree), so agents cannot trip over each other:

1. The agent works in its copy. Tyrant commits what it leaves there.
2. Your **check** runs, for example `cargo test`. If it fails, the task goes back
   to an agent with the output.
3. A second agent reviews the change, if you turned review on.
4. The work is merged into the goal's branch, `tyrant/<goal>`. If other work
   landed meanwhile, the check runs again on the result. A conflict goes back to
   an agent, not to you.
5. When the goal is finished, look at **Show changes** and press **Merge**. Until
   then, your own checkout is not touched.

Files that Git ignores (`.env`, `node_modules`) are not in the copies. If your
check needs them, let the check command set them up.

**What can still be lost.** Cancelling a task deletes its unfinished work. Marking
a goal done warns you first if work has not landed. Merging refuses to overwrite
files of yours that are not in Git.

Claude Code agents may only run commands you list under "Commands agents may run
without asking", such as `cargo test`. Codex follows its own sandbox.

Agents are read-only unless you allow edits for that goal. Goals are saved in
`~/.tyrant/tyrant.db`, and running agents carry on if Tyrant restarts.

## One instruction, hundreds of items

Choose **The same task for many items** to run one instruction on every file,
folder or line of a list, up to 5,000. Write `{item}` where the item belongs, and
let "Fill in files…" list files by a pattern such as `src/**/*.py`.

**Try a few first** runs three items and then waits. Look at the results, change
the instruction if you need to, and only then let the rest go.

![Three of 61 items were tried; the rest wait for your decision (test data)](each.png)

```sh
tyrant goal new "Type hints" --edit --check "mypy src" \
  --each "Add type hints to {item}. Change nothing else." --files "src/**/*.py"
```

## A library of agents

Under **Saved agents** in the menu at the top (⋯) you keep agents to use again. Each is a way of
working: what it is good for, how it works, whether it may edit files and, if you
like, which provider and model it needs. "Add five to start with" gives you
*Find the cause*, *Check claims*, *Cover with tests*, *Make it smaller* and
*Write for readers*.

- Choose one under **Done by** when you add tasks, or let a plan choose: it sees
  what each is good for and names one where it clearly fits.
- There is no hierarchy. A saved agent has no boss and manages nobody; a task that
  names none goes to any agent of the goal.
- Each one shows how many of its tasks passed the first time since you last
  changed how it works, so you can see whether a change helped.
- **They get better.** When three of its last six tasks failed the first time, an
  agent looks at what went wrong and proposes new instructions. A card shows what
  would change, and you use it, edit it first or keep what you have. The record
  starts again with each version, next to the one before, and **Go back** returns
  to that. If the instructions were not the reason, you are not asked.
- In **New**, then **Session**, they set up a conversation: the instructions follow your task.
- Only you can change the library. Reviews do not use it yet.

## Your attention

- **One card per matter.** If 40 agents ask the same question or fail for the same
  reason, you see one card and answer once.
- **Never twice.** Your answer is shared with every later agent on that goal, and
  the same question is answered for you if it comes up again.
- **Standing rules.** Tick "Remember for all goals in this folder" when you
  answer, and the answer holds for every goal there. Add your own under
  **Rules**. Agents see the rules that apply in every task; they cannot create
  them. The rules of one folder may have 8,000 characters together.
- **While you are away.** For each goal, choose whether Tyrant asks you about
  everything, starts plans and follow-up tasks by itself, or also decides open
  questions. In the last mode agents take the option that is easiest to undo and
  list it under **Assumptions**, where you can correct it later. A limit on the
  number of tasks keeps this in bounds.
- **Always yours:** merging into your branch and raising that limit.
- **Scorecard.** See how often each agent and model passes the first time, how
  long it takes and what goes wrong, to decide whom to trust with what.
- **Notifications.** Turn on **Notify me** in the menu to be told about new decisions while the
  Tyrant page is open in the background.

## Limits

Each task is a real agent run and uses your plan's limits. Tyrant treats an
account (Codex, or one Claude Code profile) as a budget:

- **One account per provider.** A goal can mix Claude Code and Codex, but never
  two accounts of the same one. You choose the account, and Tyrant does not
  switch to another when its limit is reached.
- Work goes to the provider with the most limit left. If both are about equal
  they take turns, so models stay mixed.
- An agent that hits a limit does not use up one of its task's three attempts.
  The task moves to the other provider, or waits until the limit resets. You are
  not asked about it.
- The last 10% of every account is kept for your own work. Change it with
  `--reserve`.
- Command shows what is left on each account and when it resets. "Try now"
  puts an account back to work early.

## Share a goal

You can let someone follow a goal, over your private
[Tailscale](https://tailscale.com) network only. They can read; they can change
nothing.

1. Start Tyrant with `--share 4318`.
2. Run `tailscale serve --bg 4318` once. Tyrant never changes your Tailscale
   settings itself.
3. On the goal, press **Share**, enter the person's email and send them the link.

They sign in to Tailscale, for example with Google, and Tailscale tells Tyrant who
they are. The person must be in your Tailscale network or accept a share of your
computer.

![What a visitor sees (test data)](visitor.png)

Visitors see the goal, its tasks and their results. Shared notes and code changes
are included only if you tick them. Folders, commands, accounts, questions,
failures and transcripts are never sent. Agents' own words are sent as they wrote
them, and code changes show everything on the goal's branch, so look before you
share.

Do not publish the share port in any other way: Tyrant trusts the name that
Tailscale puts on each request. Visitors from the public internet (Tailscale
Funnel) are refused.

## Use it on your phone

You get the whole page on your own phone, over your private
[Tailscale](https://tailscale.com) network. Nothing is opened to the internet.

1. Install Tailscale on the phone and sign in to the same account as on this
   computer.
2. Start Tyrant with `--phone 4319`.
3. Run `tailscale serve --bg --https=8443 4319` once. Tyrant never changes your
   Tailscale settings itself. Tailscale may ask you to turn on HTTPS for your
   network first.
4. Open **More → Use on your phone** in Tyrant. It shows the address. Your browser
   can add it to the home screen.

Whoever gets in can do all that you can, so Tyrant lets in only the account that
this computer is signed in to Tailscale with. Everyone else in your network, and
visitors from the public internet (Tailscale Funnel), are refused. So is everybody
while Tailscale forwards plain TCP to this port, because names could then be made
up. A lost phone stays signed in: remove it in the Tailscale admin console.

To turn it off: `tailscale serve --https=8443 off`.

## From a terminal, and from other agents

While `tyrant serve` runs, `tyrant goal` does the same from a shell:

```sh
tyrant goal new "Port the tests to the new runner" --edit --check "cargo test"
tyrant goal inbox          # everything that waits for you
tyrant goal wait ID        # exits with 0 finished, 2 needs you, 3 timeout
tyrant goal --help
```

Your agents can use it too. `tyrant goal help-agent` prints a short text for your
`CLAUDE.md` or `AGENTS.md`, so that an agent in any terminal can hand large work
to Tyrant and pick up the result.

What an agent hands over is a **suggestion**: it waits in its vision and nothing
runs until you press Start. There you see every command the goal would run. The
command refuses to let agents answer, approve, retry, cancel or merge; for you,
those need a terminal or `--yes`. This prevents mistakes; it is not a security
boundary, because any program you run could call Tyrant's local API.

## Other machines

### Run agents there

Click the number of running agents at the top, press **Add machine** and enter a name that `ssh NAME` accepts
without a password. Then tick that machine's agents when you create a goal.

The other machine needs `git`, signed-in agent CLIs, and the `tyrant` binary on
its `PATH` or in `~/.tyrant/bin`. Nothing else: no open port, no copy of your
repository, no configuration.

- Tyrant connects only to machines you add, never to others in your SSH
  configuration.
- The goal's branch travels there and the finished work comes back through Git
  over the same SSH access. Everything lands on this computer.
- Because of that, the goal's folder must be in a Git repository, and goals that
  edit files must give each task its own copy.
- If the connection drops, agents there keep working. Tyrant picks up their
  results when it is back and does not start the same run twice.
- Credentials stay on the machine they belong to.
- To use the same provider on several machines in one goal, they must be signed in
  to the same account. Each machine sends a fingerprint of its account when it
  connects. If Tyrant cannot tell, it uses only one of them.
- Git LFS files and submodules are not sent.

### See their history

```sh
tyrant serve --peer my-laptop
```

Every two minutes Tyrant runs `tyrant snapshot` on that machine and lists its
conversations, read-only. This is separate from running agents there.

## Several Claude accounts

If you run Claude Code under more than one config directory (`~/.claude`,
`~/.claude-work`, a custom `$CLAUDE_CONFIG_DIR`), Tyrant scans all of them. Each
session is matched to the account of its own profile, and a new session lets you
choose which profile to start under. A goal uses one of them: ticking another
Claude account replaces the first.

## Browsing sessions

![The Sessions page (test data)](screenshot.png)

| To do this | Do this |
| --- | --- |
| Find a conversation | Type in the search box (Cmd/Ctrl+K). It searches titles, projects, labels and message text |
| Narrow the list | Press the filter button next to the search: Needs you, Live, Pinned, Managed, or a group, label, account or machine |
| Change how the list is sectioned | "Group by", in the same place: attention, group, status, agent, account, project, machine or model |
| Read a conversation | Click its row. Each message has a Copy button |
| See a session's subagents | Click "N subagents" under its row. They stay collapsed until you do |
| Rename, pin, group or label | The menu (⋯) of the open session: **Pin** or **Organize**. This never changes the agent's own files |
| Check account and limits | **Account and usage** in that menu: who is signed in, the plan, how much of each limit is left and when it resets |
| Start an agent | **New**, then **Session**: choose Codex or Claude Code, a working directory and a prompt |
| Follow up | Type in the box under a session Tyrant started. While a Codex turn is running you can steer or interrupt it |
| Answer an approval request | A Codex session that needs you shows the directory and exact command. Allow it once or decline it there |

Sessions started outside Tyrant are not under its control: you can read, search
and organize them. Tyrant only sends prompts to sessions it started itself, or
to a Codex thread you name by its exact thread ID.

Sessions you start here survive a restart of Tyrant for 14 days. A Claude Code
answer that is being written goes on meanwhile; a Codex turn is interrupted, and
your next message continues the conversation. If a session may be open in another
program, Tyrant says so and asks before it uses it.

## Options

```text
tyrant [serve] [--port 4317] [--data-dir DIR] [--workspace DIR] [--read-only]
              [--rex] [--peer SSH_ALIAS] [--no-live] [--max-agents N]
              [--max-hours N] [--share PORT] [--phone PORT]
              [--reserve PERCENT]
tyrant goal           Create, watch and answer goals. See tyrant goal --help
tyrant check          Count local conversations without printing their contents
tyrant snapshot       Write local session history to stdout for a trusted SSH peer
tyrant claude-usage   Read a Claude status-line event on stdin and store just its limits
```

| Flag | Effect |
| --- | --- |
| `--workspace DIR` | New sessions may only start in `DIR` or below. Defaults to the current directory |
| `--port N` | Listen on another port. Default 4317 |
| `--max-agents N` | How many goal agents may run at once across all goals. 1 to 512, default 8 |
| `--max-hours N` | An agent that works longer than this on one task is stopped. 1 to 72, default 6 |
| `--reserve P` | Goal agents leave this percentage of every account's limit for you. 0 to 90, default 10 |
| `--share PORT` | Serves shared goals, read-only, for Tailscale to pass on. Off by default. See [Share a goal](#share-a-goal) |
| `--phone PORT` | Serves the whole page to your own devices, for Tailscale to pass on. Off by default. See [Use it on your phone](#use-it-on-your-phone) |
| `--read-only` | Disables every agent action. Organization edits still work |
| `--no-live` | Skips live status and account checks. History scanning stays on |
| `--data-dir DIR` | Where Tyrant keeps its own files. Defaults to `~/.tyrant` |
| `--rex` | Enables the [Rex](https://www.superlogical.com/rex/) pane picker: list agent panes, preview a screen, jump to a pane. Also opens the agents of goals in a terminal |
| `--peer ALIAS` | Shows read-only history from another machine. Repeatable. See [Other machines](#see-their-history) |

`tyrant check` is a quick way to confirm what Tyrant can see before you open the
page.

## Where it looks

| Agent | Location read |
| --- | --- |
| Codex | `~/.codex/sessions` and `archived_sessions` (or `$CODEX_HOME`) |
| Claude Code | `~/.claude/projects`, every `~/.claude-*/projects`, and `$CLAUDE_CONFIG_DIR/projects` |
| Gemini CLI | `~/.gemini/tmp` |
| OpenCode | `~/.local/share/opencode/opencode.db`, opened read-only |

Tyrant's own files (your names, groups, labels and pins, recorded Claude limits,
goals and the output of their agents) live in `~/.tyrant`.

## Claude Code usage limits

Claude Code reports its limit windows only to its status line. To record them,
put Tyrant's wrapper in front of your status line:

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

If you have no status line, leave out the part after the script name.

The wrapper passes the event to your own status line unchanged, so the display
stays as it was. Tyrant stores window names, remaining percentages and reset
times under `~/.tyrant/claude-usage/`, one small file per session. It never
stores the status-line payload, prompts, tokens or keys.

`~/.tyrant/bin/tyrant` is a separate copy of the binary. Copy it again after you
rebuild.

## Privacy and safety

- **Local only.** The listener binds to IPv4 loopback. Tyrant has no telemetry
  and makes no outbound connections of its own; the only network use is the
  `ssh` to machines you add or name with `--peer`, and whatever the agent CLIs do
  themselves.
- **Requests are checked.** Each one must carry the expected `Host`, a
  same-origin `Origin` and a per-process token. Pages are served with a strict
  Content Security Policy and no inline script.
- **A repository cannot command your agents.** Claude Code normally runs hooks and
  starts MCP servers that a project configures. Goal agents ignore those, and
  only read the project's `CLAUDE.md` or `AGENTS.md`. Turn on "Use this project's
  own Claude settings" for a goal only if you trust the repository. Sessions
  you start with **New**, then **Session**, do use the project's settings.
- **One user per computer.** Any user account on the same computer can open
  Tyrant's page and act as you. Do not run it on a shared computer.
- **Prompts never go astray.** A prompt goes only to a session Tyrant started,
  or to a Codex thread named by its exact UUID. Tyrant never picks a target from
  a title, a process ID, a working directory or the focused terminal.
- **No replays.** Every action carries a one-time request ID and the session
  version it was issued against. A stale or repeated request is rejected.
- **Approvals are explicit.** Agent requests Tyrant does not understand are
  declined. Approvals are shown with their directory and exact command.
- **A token file for the command line.** `~/.tyrant/server.json` lets `tyrant
  goal` reach the server. Only your user can read it, and its token is useless
  once that server has ended.
- **No credential files.** Account details come from the CLIs' own commands
  (`codex app-server`, `claude auth status`).

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| The port is already in use | Start with `--port 4400` (any free port) |
| "Another Tyrant process is using this data directory" | Tyrant is already running. Stop it, or give the second one its own `--data-dir` |
| No conversations appear | Run `tyrant check`. If it counts none, the agents keep their history somewhere other than the locations above |
| "Access expired. Reload Tyrant." | Tyrant was restarted. Reload the page |
| The **New** button is missing | Tyrant was started with `--read-only` |
| Claude limits are empty | Install the status-line wrapper, then send one message in that Claude session |
| A machine says to update Tyrant there | Both sides need the same version. Copy the new binary to that machine |
| A machine says "Tyrant is not installed there" | Copy the binary to `~/.tyrant/bin/tyrant` on that machine. It must be built for its system |
| A peer shows nothing | Check that `ssh ALIAS tyrant check` works from this machine without a prompt |
