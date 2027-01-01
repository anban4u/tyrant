# Tyrant

<img src="docs/tyrant.svg" alt="Tyrant mascot: a pudgy cartoon king, grinning wickedly and pointing" width="150" align="right">

**Say where you want to get. Your coding agents do the rest, and bring you only the
decisions.**

Tyrant runs Codex and Claude Code side by side on your own computer. You say what has
to be true in the end; it splits the work, passes on what agents learn, tests the
result and keeps going until it is met. It also shows every agent conversation on your
machine in one place.

One Rust binary, one page in your browser. No account, no server, no telemetry.

![The Command page: visions with their goals and what agents suggest, and what needs you (test data)](docs/command.png)

## The idea

![A vision finds goals, a goal starts tasks, and what is not met yet starts more of them](docs/idea.svg)

- A **vision** is where you want to get. Everything starts with one.
- A **goal** is a step towards it. Agents suggest goals and you decide which ones start,
  or you add your own. Every goal belongs to one vision.
- Agents work on the **tasks** of a goal, many at a time.
- Both are done when their **aims** are met. That is the only thing Tyrant chases.

## Quick start

You need [Rust](https://rustup.rs) 1.88 or newer, and Codex or Claude Code, signed in.

```sh
git clone https://github.com/anban4u/tyrant.git
cd tyrant
cargo build --release
./target/release/tyrant serve --workspace ~/code    # the folder your projects are in
```

Open `http://127.0.0.1:4317/`. Ctrl-C stops Tyrant; closing the tab stops nothing. For
`tyrant` on your `PATH`, run `cargo install --path .`.

## Your first vision

1. Press **New vision** and say what you want to be true, such as "A tool that strangers
   love". Add an aim or two, and pick the folder, which is best a Git repository.
2. An agent compares the aims with what is there and suggests goals. They appear in the
   vision, in everyday words: what is wrong today and what is better afterwards. Press
   **Start** or discard it.
3. Press **Add a goal** for what you already know. An agent plans its tasks, and you
   approve them. Allow edits if agents should change files.

When its goals are reached, an agent looks again, until the vision is.

![A vision: its aims, its goals grouped by label, and what agents suggest (test data)](docs/vision.png)

Each task works in its own copy of the repository. Your branch changes only when you
press **Merge**.

Agents run in the background. Open a task to read what its agent says, or press **Watch
in terminal** to follow it in [Rex](https://www.superlogical.com/rex/) (start Tyrant with
`--rex`). Once it is done, **Continue in Claude Code** copies the command that takes you
into its conversation. Picked the wrong folder? Click it under the title of the vision or the goal.

## Say what done means

An aim is a target. Choose who can tell that it is met:

| | For example | Costs |
| --- | --- | --- |
| **A command** verifies it | `cargo test` passes | no tokens |
| **An agent** verifies it | Every option is explained in the docs | one agent run |
| **You** judge it | The start page feels calm | your attention |

They are tested in this order, so you are asked about taste only once everything else is
true. What is missing becomes the next task. If agents get nowhere after a few rounds,
they ask you.

Some things should stay true. Choose **Test it again every …**, and Tyrant keeps an eye
on them and starts work only when they break.

## What reaches you

Everything that needs you is in **Needs you**, one decision open at a time, and the rest
stays out of your way. What agents suggest waits in its vision instead: it is never urgent.

- **One card per matter.** If 40 agents ask the same question, you answer once, and
  that answer can become a standing rule.
- **As much freedom as you like.** For each goal, agents ask about everything, start
  follow-up work themselves, or decide and list their assumptions for you.
- **Agents run only what you allow.** Claude Code is refused everything else. You see what
  it needed, and **Allow and try again** permits it for the goal or its whole vision.
- **Your plan is safe.** The last 10% of every account's limit is kept for you.
- **Merging is always yours**, and so is starting what an agent suggests.

## There is more

| You want to | Read |
| --- | --- |
| Run one instruction on hundreds of files | [One instruction, hundreds of items](docs/guide.md#one-instruction-hundreds-of-items) |
| Keep agents that work the way you like, and improve | [A library of agents](docs/guide.md#a-library-of-agents) |
| Use more machines over SSH | [Other machines](docs/guide.md#other-machines) |
| Do all of this from a terminal, or let your agents hand over work | [From a terminal](docs/guide.md#from-a-terminal-and-from-other-agents) |
| Use Tyrant on your own phone | [Use it on your phone](docs/guide.md#use-it-on-your-phone) |
| Let someone follow a goal over your private network | [Share a goal](docs/guide.md#share-a-goal) |
| Find and read any Codex, Claude Code, Gemini CLI or OpenCode conversation | [Browsing sessions](docs/guide.md#browsing-sessions) |
| Change a setting, or fix a problem | [Options](docs/guide.md#options), [Troubleshooting](docs/guide.md#troubleshooting) |

The [guide](docs/guide.md) has every detail.

## Privacy and safety

- Tyrant listens only on your own computer and sends nothing anywhere. It uses `ssh`
  only for machines you name. The agents talk to their providers as they always do.
- It reads the history that agents already keep, and never your tokens or passwords.
- Agents are read-only until you allow edits for a goal. Hooks and servers that a
  repository configures are ignored unless you trust it.
- Commands that verify an aim run with your rights, without a sandbox. One that an agent
  suggests is shown in full before you start its goal.
- Do not run it on a shared computer: other users of it could open your page.

[More about safety](docs/guide.md#privacy-and-safety), and
[what can still be lost](docs/guide.md#many-agents-one-repository).

## Status

An early personal tool, developed on macOS. The tests use fake agents, including a
run of 1,000 tasks. With real agents, goals and a vision were tried on small repositories
with Claude Code only. Linux should work but is untested, and so is Windows. Other
machines, sharing and the phone were tested only with a simulated SSH and Tailscale.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release && python3 tests/smoke.py
```

`tests/smoke.py` runs the release binary against a temporary home directory with
fake `codex`, `claude`, `rex` and `ssh` executables. It never contacts a real
agent. Several of its parts run at a time; `python3 tests/smoke.py limits` runs
one of them. The browser check needs Playwright on `NODE_PATH`:

```sh
python3 tests/smoke.py node tests/browser.cjs
```

How it is built, and why: [docs/design.md](docs/design.md).

## License

[MIT](LICENSE)
