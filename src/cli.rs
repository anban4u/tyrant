//! `tyrant goal`: goals from a terminal, for the human and for agents. The running server is the only
//! one that writes, so everything here is a request to it, as the page makes them.
use crate::{
    agents,
    goals::{self, Mode},
    host,
};
use serde_json::{Value, json};
use std::{
    fmt::Write as _,
    fs,
    io::{self, IsTerminal, Read, Write},
    net::{SocketAddr, TcpStream},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::exit,
    thread,
    time::{Duration, Instant},
};

const HELP: &str = "Tyrant goals · work for many agents, from a terminal

  tyrant goal new TITLE [options]  Create a goal. From an agent it is a suggestion that waits for you
                                   in its vision
  tyrant goal list [--all] [--vision ID] [--label TEXT]
                                   Open goals. --all adds those that are done
  tyrant goal show ID              State, tasks, what needs you and the latest notes
  tyrant goal task ID N            One task in full
  tyrant goal add ID TITLE [--brief TEXT|-] [--after N,...] [--as NAME]
                                   One more task, once the tasks N are done. From an agent it is a proposal
  tyrant goal agents               The library: agents you saved, for --as
  tyrant goal inbox                Everything that waits for you, and what agents suggest
  tyrant goal wait ID [--timeout SECONDS]
                                   Exits with 0 finished, 2 needs you, 3 timeout, 1 error
  tyrant goal diff ID [N]          What the goal or one of its tasks changed
  tyrant goal rules                Your rules for all goals, or for those in one folder
  tyrant goal help-agent           Text for CLAUDE.md or AGENTS.md, so that agents know all this

Only you, not agents. Without a terminal they need --yes:
  tyrant goal answer ID N TEXT     Answer task N and all others with the same question
  tyrant goal approve ID           Approve the proposed tasks, or go on after the first items were tried
  tyrant goal retry ID [N]         Try task N again, or every task that failed
  tyrant goal cancel ID N [--discard]
                                   Cancel a task. --discard deletes files of it that are in no branch
  tyrant goal pause ID             Start no new agents
  tyrant goal resume ID            Go on, or start a goal that an agent suggested
  tyrant goal done ID [--discard]  Put the goal away. --discard deletes work that did not land
  tyrant goal vision TITLE --aim TEXT [options]
                                   What goals lead to, and the first thing to create: every goal has
                                   one. Agents find goals for it, and you decide which start
  tyrant goal aims ID [--aim TEXT] [--test CMD] [--taste TEXT] [--every TIME|never]
                                   Say anew what done means, see below. --now tests it at once
  tyrant goal confirm ID           The aims that only you can judge are met
  tyrant goal confirm ID --missing [N:]TEXT
                                   Aim N is not met yet. Agents get to work on what you say is missing
  tyrant goal folder ID DIR        Work in another folder, until its work is in a repository. What agents
                                   suggested for a vision moves along with it
  tyrant goal take ID N            Stop the agent of task N and go on with it yourself
  tyrant goal label ID [TEXT...]   Replace its labels
  tyrant goal move ID VISION       Make it lead to another vision
  tyrant goal merge ID             Merge the work into your branch. --yes skips the question
  tyrant goal share ID EMAIL [--notes] [--changes]
                                   Let someone in your Tailscale network read the goal, its tasks and
                                   results. Again with other options, it changes what they see
  tyrant goal unshare ID EMAIL
  tyrant goal shares ID            Who can read it, and when they last did
  tyrant goal rules add TEXT [--folder DIR]
  tyrant goal rules remove ID

Options of new:
  --brief TEXT|-      What to do, what not to touch, which files matter, as Markdown. - reads it
                      from stdin. What is below its first heading is details for agents
  --aim TEXT          What is true once the goal is done. An agent verifies it. Repeatable, and so are
  --test CMD          an aim that is met once CMD passes, which costs no tokens, and
  --taste TEXT        an aim that only you can judge. You are asked once all others are met.
                      While an aim is not met, more work starts. Without any, you say when it is done
  --after-merge       What --test runs is about something that only changes once you merged
  --every TIME        Keep the goal alive: test it again and again, for example every 15m, 6h or 1d.
                      Without --task or --plan, work starts only once an aim is not met
  --repeat TEXT       Instead of aims: an agent does this every time. Default every 1d
  --vision ID         The vision that it leads to. Needed once you have more than one
  --label TEXT        Groups goals. Repeatable
  --cwd DIR           Where the work is. Defaults to the current directory
  --task TEXT         A task: its first line is the title. Repeatable. Without any, a plan is made
  --plan              Make a plan as well
  --each TEXT         The same task for many items. {item} stands for the item
  --items FILE|-      The items, one per line
  --files PATTERN     Files of DIR as items, for example 'src/**/*.py'
  --try-first         Start with 3 items and wait for you. Default with more than 5
  --all-at-once
  --edit              Let agents edit files, in a copy per task where DIR is in a Git repository
  --check CMD         Must pass before work counts
  --allow CMD         What Claude Code may run without asking. Repeatable
  --trust-project     Use the project's own Claude settings: hooks, permissions, MCP servers.
                      Only for repositories you trust: they can run commands on your computer
  --agents N          Agents at once. Default 4
  --review            A second agent reviews each task. Default with two or more agents
  --no-review
  --as NAME           The saved agent that does the tasks of --task or --each
  --with AGENT        Repeatable, one account per provider. Default: Codex,
                      and Claude with the account of this terminal
                      claude[:PROFILE][@MACHINE][=MODEL] or codex[@MACHINE][=MODEL]
  --mode MODE         While you are away: ask, start (plans and follow-ups) or decide. Default ask
  --limit N           At most this many tasks without you. Default 200
  --wait              Wait as `tyrant goal wait` does

Every command takes --json (the raw reply), --data-dir DIR and --agent (behave as for an agent).
An ID may be shortened as long as it is unique.";
const AGENTS: &str = "## Handing work to Tyrant

Tyrant runs many coding agents on one goal. Suggest a goal instead of doing the work alone when it
- splits into parts that can be done side by side,
- touches many files or needs many similar steps, or
- would take longer than this session.
Do small or tightly connected work yourself.

Suggest a goal, with one --task for each independent part:

    tyrant goal new \"Port the tests to the new runner\" --edit --check \"cargo test\" \\
      --brief \"What to do, what not to touch, and which files matter.\" \\
      --test \"cargo test --all\" --aim \"No test uses the old runner\" \\
      --task \"Port the parser tests\" --task \"Port the network tests\"

For one instruction and many items: --each \"Fix {item}\" --files 'src/**/*.py' (or --items FILE).
The human decides from the title and the start of the brief: say there in everyday words what is
wrong today and what is better afterwards. Put the details for agents below a heading: ## Details
Leave out --task to have an agent plan the work. --brief - reads a long brief from stdin.
--edit lets agents change files. The command prints the ID of the goal.
Always say what done means: --test CMD if a command can tell, --aim TEXT if an agent can, and
--taste TEXT if only the human can. Every goal leads to a vision of the human: `tyrant goal list` shows them, and --vision ID names it.
If `tyrant goal agents` lists one that suits the work, name it with --as.

A suggested goal waits for the human, who starts it in its vision. Tell them so, and do not do the
same work meanwhile. Then:

    tyrant goal wait ID --timeout 600   # 0: finished, 2: the human is needed, 3: not finished yet
    tyrant goal show ID                 # state, tasks and notes
    tyrant goal task ID 3               # the full result of task 3

When `wait` exits with 2, the goal was not started yet, or a question, a plan or a failed task
needs the human. Tell them what it says and stop waiting. Do not decide for them: answering,
approving and merging are refused for agents.";
const NOT_RUNNING: &str = "Tyrant is not running. Start it with: tyrant serve";
const HUMAN: &str = "Only the human can do this. It is waiting in Tyrant's inbox.";
const RULES: &str = "Only the human can change the rules.";
const ALIVE: &str = "Only the human can keep a goal alive. Suggest it to them.";
const OWN: &str = "Only the human has visions. Suggest goals for one with --vision ID.";
const FIRST: &str = "Every goal leads to a vision, and there is none yet. Create one first: tyrant goal vision TITLE --aim TEXT";
const SHARING: &str = "Only the human can share a goal.";
const TERMINAL: &str = "Run this in a terminal, or add --yes.";
const WORKER: &str = "Put more work under \"tasks\" in your report instead.";

type Result<T> = std::result::Result<T, String>;

/* The server's side */

const FILE: &str = "server.json";
/// Tell `tyrant goal` where this server is. Nobody else may read the token. The file stays when the
/// server ends, which does no harm: the token is worth nothing without this process.
pub fn announce(dir: &Path, host: &str, token: &str) -> io::Result<()> {
    let (path, tmp) = (dir.join(FILE), dir.join("server.json.tmp"));
    // A file from before could have other permissions.
    if let Err(e) = fs::remove_file(&tmp)
        && e.kind() != io::ErrorKind::NotFound
    {
        return Err(e);
    }
    let text = json!({"url":format!("http://{host}"),"token":token,"pid":std::process::id()});
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?
        .write_all(text.to_string().as_bytes())?;
    fs::rename(&tmp, &path)
}

/* The connection */

struct Server {
    host: SocketAddr,
    token: String,
}
struct Fail {
    text: String,
    /// There was no answer, so the server may be about to come back.
    away: bool,
}
impl From<Fail> for String {
    fn from(f: Fail) -> Self {
        f.text
    }
}
fn away(text: &str) -> Fail {
    Fail {
        text: text.into(),
        away: true,
    }
}
impl Server {
    fn find(dir: &Path) -> std::result::Result<Self, Fail> {
        let read = || {
            let v: Value = serde_json::from_slice(&fs::read(dir.join(FILE)).ok()?).ok()?;
            let host: SocketAddr = v["url"].as_str()?.strip_prefix("http://")?.parse().ok()?;
            let token = v["token"].as_str()?.to_owned();
            host.ip().is_loopback().then_some(Self { host, token })
        };
        read().ok_or_else(|| away(NOT_RUNNING))
    }
    fn ask(&self, name: &str, body: Value) -> std::result::Result<Value, Fail> {
        let said = |text: &str| Fail {
            text: text.into(),
            away: false,
        };
        let mut stream = TcpStream::connect_timeout(&self.host, Duration::from_secs(2))
            .map_err(|_| away(NOT_RUNNING))?;
        // A merge runs the hooks of the repository.
        let patience = if body["action"] == "merge" { 1800 } else { 60 };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(patience)));
        let (host, token, body) = (self.host, &self.token, body.to_string());
        // Version 1.0 gets every answer in one piece.
        let head = format!(
            "POST /api/{name} HTTP/1.0\r\nHost: {host}\r\nOrigin: http://{host}\r\nX-Tyrant: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut reply = vec![];
        let sent = stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(body.as_bytes()))
            .and_then(|()| stream.read_to_end(&mut reply));
        let reply = String::from_utf8_lossy(&reply);
        let Some((top, text)) = reply.split_once("\r\n\r\n") else {
            return Err(match sent {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    said("Tyrant did not answer in time. Look there before you try again.")
                }
                _ => away("Tyrant ended before it answered. Look there before you try again."),
            });
        };
        let value = serde_json::from_str::<Value>(text);
        match (top.split(' ').nth(1), value) {
            (Some("200"), Ok(v)) => Ok(v),
            (Some("400"), Ok(v)) => Err(said(v["error"].as_str().unwrap_or("Request failed"))),
            (Some("413"), _) => Err(said("That is too much text for one request.")),
            // Something else listens there, or the file is from an earlier server.
            _ => Err(away(NOT_RUNNING)),
        }
    }
    fn act(&self, action: &str, id: &str, mut data: Value) -> Result<Value> {
        data["action"] = json!(action);
        data["request"] = json!(agents::random_id().map_err(|e| e.to_string())?);
        if !id.is_empty() {
            data["id"] = json!(id)
        }
        Ok(self.ask("goal-action", data)?)
    }
    /// The goal with this ID, or the only one whose ID starts like this.
    fn goal(&self, start: &str) -> Result<String> {
        let v = self.ask("overview", json!({}))?;
        full_id(start, list(&v["goals"]).map(|g| s(g, "id")))
    }
}
fn full_id(start: &str, ids: impl Iterator<Item = String>) -> Result<String> {
    let mut found: Vec<_> = ids.filter(|id| id.starts_with(start)).collect();
    if let Some(i) = found.iter().position(|id| id == start) {
        return Ok(found.swap_remove(i));
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        _ if start.is_empty() => Err("Enter the ID of a goal.".into()),
        0 => Err(format!(
            "There is no goal {start}. See: tyrant goal list --all"
        )),
        _ => Err(format!("{start} could be {}.", found.join(" or "))),
    }
}

/* Arguments */

/// Name, arguments, how many of them are needed and allowed, options with a value, those without.
struct Kind {
    name: &'static str,
    usage: &'static str,
    words: (usize, usize),
    values: &'static [&'static str],
    flags: &'static [&'static str],
}
const fn kind(name: &'static str, usage: &'static str, least: usize, most: usize) -> Kind {
    Kind {
        name,
        usage,
        words: (least, most),
        values: &[],
        flags: &[],
    }
}
/// What both a goal and a vision take.
const NEW: [&str; 20] = [
    "brief", "cwd", "task", "check", "allow", "agents", "with", "mode", "limit", "each", "items",
    "files", "as", "aim", "test", "taste", "every", "repeat", "vision", "label",
];
const KINDS: [Kind; 30] = [
    Kind {
        values: &NEW,
        flags: &[
            "plan",
            "edit",
            "review",
            "no-review",
            "wait",
            "trust-project",
            "try-first",
            "all-at-once",
            "after-merge",
        ],
        ..kind("new", "TITLE [options]", 1, 1)
    },
    Kind {
        values: &[
            "brief", "cwd", "check", "agents", "with", "aim", "test", "taste", "every",
        ],
        flags: &["review", "no-review"],
        ..kind("vision", "TITLE --aim TEXT [options]", 1, 1)
    },
    Kind {
        values: &["vision", "label"],
        flags: &["all"],
        ..kind("list", "[--all] [--vision ID] [--label TEXT]", 0, 0)
    },
    kind("show", "ID", 1, 1),
    kind("task", "ID N", 2, 2),
    Kind {
        values: &["brief", "after", "as"],
        ..kind(
            "add",
            "ID TITLE [--brief TEXT|-] [--after N,...] [--as NAME]",
            2,
            2,
        )
    },
    kind("agents", "", 0, 0),
    kind("inbox", "", 0, 0),
    Kind {
        values: &["timeout"],
        ..kind("wait", "ID [--timeout SECONDS]", 1, 1)
    },
    kind("diff", "ID [N]", 1, 2),
    kind("help-agent", "", 0, 0),
    kind("answer", "ID N TEXT", 3, 3),
    kind("approve", "ID", 1, 1),
    kind("retry", "ID [N]", 1, 2),
    Kind {
        flags: &["discard"],
        ..kind("cancel", "ID N [--discard]", 2, 2)
    },
    kind("pause", "ID", 1, 1),
    kind("resume", "ID", 1, 1),
    Kind {
        flags: &["discard"],
        ..kind("done", "ID [--discard]", 1, 1)
    },
    kind("merge", "ID [--yes]", 1, 1),
    Kind {
        values: &["aim", "test", "taste", "every", "repeat"],
        flags: &["now", "after-merge"],
        ..kind(
            "aims",
            "ID [--aim TEXT] [--test CMD] [--taste TEXT] [--every TIME|never] [--now]",
            1,
            1,
        )
    },
    Kind {
        values: &["missing"],
        ..kind("confirm", "ID [--missing [N:]TEXT]", 1, 1)
    },
    kind("folder", "ID DIR", 2, 2),
    kind("take", "ID N", 2, 2),
    kind("label", "ID [TEXT...]", 1, 9),
    kind("move", "ID VISION", 2, 2),
    Kind {
        flags: &["notes", "changes"],
        ..kind("share", "ID EMAIL [--notes] [--changes]", 2, 2)
    },
    kind("unshare", "ID EMAIL", 2, 2),
    kind("shares", "ID", 1, 1),
    Kind {
        values: &["folder"],
        ..kind("rules", "[add TEXT [--folder DIR] | remove ID]", 0, 2)
    },
    kind("help", "", 0, 0),
];
/// What an agent must leave to the human, like a change of the rules.
const HUMAN_ONLY: [&str; 18] = [
    "answer", "approve", "retry", "cancel", "pause", "resume", "done", "merge", "share", "unshare",
    "shares", "vision", "aims", "confirm", "label", "move", "folder", "take",
];
/// What agents set for the commands they run. Not what sets them up, which the human may export, and
/// not what an editor sets for every terminal in it, like CLAUDE_CODE_SSE_PORT.
const MARKS: [(&str, &[&str]); 5] = [
    (
        "Codex",
        &[
            "CODEX_THREAD_ID",
            "CODEX_SANDBOX",
            "CODEX_SANDBOX_NETWORK_DISABLED",
            "CODEX_SESSION_ID",
            "CODEX_CI",
            "CODEX_SHELL",
            "CODEX_INTERNAL_ORIGINATOR_OVERRIDE",
        ],
    ),
    (
        "Claude Code",
        &[
            "CLAUDECODE",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_EXECPATH",
            "CLAUDE_CODE_CHILD_SESSION",
            "CLAUDE_CODE_BRIDGE_SESSION_ID",
            "CLAUDE_CODE_REMOTE",
        ],
    ),
    ("Gemini CLI", &["GEMINI_CLI"]),
    ("OpenCode", &["OPENCODE"]),
    ("Cursor", &["CURSOR_AGENT", "CURSOR_TRACE_ID"]),
];
#[derive(Debug, Default, PartialEq)]
struct Args {
    command: String,
    words: Vec<String>,
    /// Flags have an empty value.
    options: Vec<(String, String)>,
}
impl Args {
    fn has(&self, name: &str) -> bool {
        self.options.iter().any(|(n, _)| n == name)
    }
    fn all(&self, name: &str) -> Vec<&str> {
        let own = self.options.iter().filter(|(n, _)| n == name);
        own.map(|(_, v)| v.as_str()).collect()
    }
    /// Whether this is a decision of the human.
    fn decides(&self) -> bool {
        HUMAN_ONLY.contains(&self.command.as_str())
            || self.command == "rules"
                && self
                    .words
                    .first()
                    .is_some_and(|w| matches!(w.as_str(), "add" | "remove"))
    }
    /// The last one counts.
    fn get(&self, name: &str) -> Option<&str> {
        self.all(name).pop()
    }
    fn count(&self, name: &str) -> Result<Option<u64>> {
        let read = |v: &str| v.parse().map_err(|_| format!("--{name} needs a number."));
        self.get(name).map(read).transpose()
    }
    /// The task number at this place.
    fn n(&self, at: usize) -> Result<i64> {
        number(&self.words[at])
    }
}
fn number(text: &str) -> Result<i64> {
    let n = text.trim().trim_start_matches('#').parse().ok();
    n.filter(|n| *n > 0)
        .ok_or_else(|| format!("“{text}” is not the number of a task."))
}
fn parse(args: impl IntoIterator<Item = String>) -> Result<Args> {
    let mut out = Args::default();
    let mut args = args.into_iter();
    let mut names = true;
    let mut words = vec![];
    // The command decides which options there are, so they are looked at once it is known.
    let mut later = vec![];
    while let Some(arg) = args.next() {
        let Some(name) = arg.strip_prefix("--").filter(|_| names) else {
            if names && arg == "-h" {
                later.push(("help".to_owned(), None))
            } else if names && arg.starts_with('-') && arg != "-" {
                return Err(format!(
                    "Unknown option {arg}. Put -- before text that starts with -."
                ));
            } else {
                words.push(arg)
            }
            continue;
        };
        if name.is_empty() {
            names = false;
            continue;
        }
        let (name, value) = match name.split_once('=') {
            Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
            None => (name.to_owned(), None),
        };
        let takes = |k: &Kind| k.values.contains(&name.as_str());
        let value = match value {
            None if name == "data-dir" || KINDS.iter().any(takes) => {
                Some(args.next().ok_or(format!("--{name} needs a value."))?)
            }
            value => value,
        };
        later.push((name, value))
    }
    if words.is_empty() || later.iter().any(|(name, _)| name == "help") {
        out.command = "help".into();
        return Ok(out);
    }
    out.command = words.remove(0);
    let kind = KINDS.iter().find(|k| k.name == out.command);
    let kind =
        kind.ok_or_else(|| format!("There is no “{}”. See: tyrant goal --help", out.command))?;
    for (name, value) in later {
        let known = |list: &[&str]| list.contains(&name.as_str());
        let valued = known(kind.values) || name == "data-dir";
        let sure = name == "yes" && (kind.name == "rules" || HUMAN_ONLY.contains(&kind.name));
        if !valued && !known(kind.flags) && !known(&["json", "agent"]) && !sure {
            return Err(format!("“{}” has no option --{name}.", kind.name));
        }
        if !valued && value.is_some() {
            return Err(format!("--{name} takes no value."));
        }
        out.options.push((name, value.unwrap_or_default()))
    }
    if !(kind.words.0..=kind.words.1).contains(&words.len()) {
        let usage = format!("Usage: tyrant goal {} {}", kind.name, kind.usage);
        return Err(usage.trim_end().into());
    }
    out.words = words;
    Ok(out)
}
/// The agent that calls, as the human will see it. None for the human.
///
/// This keeps an honest agent from deciding for the human by mistake. It is no security boundary:
/// any process of this user could read `server.json` and ask the server itself.
fn caller(env: &[(String, String)], told: bool) -> Option<String> {
    let value = |name: &str| env.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    let session = |agent: &str, id: Option<&str>| match id {
        Some(id) if !id.is_empty() => format!("{agent} session {id}"),
        _ => agent.into(),
    };
    // Codex may have been started by Claude Code, and hardly ever the other way round.
    let mark = MARKS
        .iter()
        .find(|(_, all)| all.iter().any(|n| value(n).is_some()));
    let name = match mark {
        Some((name @ "Codex", _)) => session(name, value("CODEX_THREAD_ID")),
        Some((name @ "Claude Code", _)) => session(name, value("CLAUDE_CODE_SESSION_ID")),
        Some((name, _)) => (*name).into(),
        None if env.iter().any(|(n, _)| n.starts_with("AIDER_")) => "Aider".into(),
        None if told || value("TYRANT_RUN").is_some() => "An agent".into(),
        None => return None,
    };
    Some(name.chars().take(80).collect())
}
/// Whether this caller may do that. `present` says that a human can type here, which most agents that
/// `caller` does not know cannot offer.
fn permit(a: &Args, agent: bool, present: bool) -> Result<()> {
    if !a.decides() {
        return Ok(());
    }
    if agent {
        return Err(match a.command.as_str() {
            "rules" => RULES,
            "vision" => OWN,
            "share" | "unshare" | "shares" => SHARING,
            _ => HUMAN,
        }
        .into());
    }
    if !present && !a.has("yes") {
        return Err(TERMINAL.into());
    }
    Ok(())
}

/// An agent as it was named: `claude:work@mill=opus`.
#[derive(Debug, PartialEq)]
struct Named {
    claude: bool,
    profile: Option<String>,
    machine: String,
    model: String,
}
fn named(text: &str) -> Result<Named> {
    let wrong = || {
        format!(
            "“{text}” is not an agent. Use claude[:PROFILE][@MACHINE][=MODEL] or codex[@MACHINE][=MODEL]."
        )
    };
    // A model may contain every sign, and a machine an @.
    let (rest, model) = match text.split_once('=') {
        Some((rest, model)) => (rest, Some(model)),
        None => (text, None),
    };
    let (rest, machine) = match rest.split_once('@') {
        Some((rest, machine)) => (rest, Some(machine)),
        None => (rest, None),
    };
    let (agent, profile) = match rest.split_once(':') {
        Some((agent, profile)) => (agent, Some(profile)),
        None => (rest, None),
    };
    if [model, machine, profile].contains(&Some("")) {
        return Err(wrong());
    }
    let claude = match agent {
        "claude" => true,
        "codex" if profile.is_some() => return Err("Codex has no profiles.".into()),
        "codex" => false,
        _ => return Err(wrong()),
    };
    Ok(Named {
        claude,
        profile: profile.map(Into::into),
        machine: machine.unwrap_or("").into(),
        model: model.unwrap_or("").into(),
    })
}
/// The same for the server. `settings` and `machines` say which profiles there are.
fn runner(r: &Named, settings: &Value, machines: &Value) -> Result<Value> {
    let mut profile = String::new();
    if let Some(wanted) = &r.profile {
        let known: Vec<String> = if r.machine.is_empty() {
            list(&settings["profiles"])
                .filter_map(|p| p.as_str().map(Into::into))
                .collect()
        } else {
            let m = list(machines).find(|m| m["name"] == r.machine.as_str());
            let m = m.ok_or_else(|| format!("Tyrant does not know the machine {}.", r.machine))?;
            list(&m["profiles"])
                .filter_map(|p| p["path"].as_str().map(Into::into))
                .collect()
        };
        let found: Vec<_> = known
            .iter()
            .filter(|p| *p == wanted || host::profile_name(p) == *wanted)
            .collect();
        profile = match found[..] {
            [one] => one.clone(),
            [] => {
                let names: Vec<_> = known.iter().map(|p| host::profile_name(p)).collect();
                let names = names.join(", ");
                return Err(format!(
                    "There is no Claude profile {wanted}, only: {names}."
                ));
            }
            _ => {
                return Err(format!(
                    "Several Claude profiles are named {wanted}. Use a path."
                ));
            }
        }
    }
    let agent = if r.claude { "Claude Code" } else { "Codex" };
    Ok(json!({"agent":agent,"profile":profile,"machine":r.machine,"model":r.model}))
}
/// A task whose first line is its title.
fn new_task(text: &str) -> Value {
    let (first, rest) = text.trim().split_once('\n').unwrap_or((text.trim(), ""));
    if first.chars().count() > 160 {
        return json!({"title":short(first, 160),"brief":text.trim()});
    }
    json!({"title":first.trim(),"brief":rest.trim()})
}
/// The request for a new goal, with the same defaults as the dialog of the page.
/// Minutes, from 15m, 6h or 1d.
fn minutes(text: &str) -> Result<i64> {
    let unit = [("m", 1), ("h", 60), ("d", 1440)];
    unit.iter()
        .find_map(|(end, n)| Some(text.strip_suffix(end)?.parse::<u16>().ok()? as i64 * n))
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("“{text}” is no time. Use for example 15m, 6h or 1d."))
}
/// What done means. `old` is what the goal has, of which only the time may be new.
fn watch(a: &Args, old: &Value) -> Result<Value> {
    let live = a.has("after-merge");
    let words = a.all("aim").into_iter().map(|t| json!({"text":t}));
    let tests = a.all("test").into_iter();
    let tests = tests.map(|c| json!({"command":c,"live":live}));
    let taste = a.all("taste").into_iter();
    let taste = taste.map(|t| json!({"text":t,"taste":true}));
    let mut aims: Vec<_> = tests.chain(words).chain(taste).collect();
    let mut task = a.get("repeat").unwrap_or("").to_owned();
    if live && !a.has("test") {
        return Err("--after-merge needs --test.".into());
    }
    if !task.is_empty() && !aims.is_empty() {
        return Err("Use either aims or --repeat, which is never done.".into());
    }
    if aims.is_empty() && task.is_empty() {
        if a.get("every").is_none() {
            return Ok(Value::Null);
        }
        aims = list(&old["aims"]).cloned().collect();
        task = s(old, "task");
        if aims.is_empty() && task.is_empty() {
            return Err("--every needs something to test, or --repeat TEXT.".into());
        }
    }
    let minutes = match a.get("every") {
        Some("never") => 0,
        Some(text) => minutes(text)?,
        None if task.is_empty() => int(old, "minutes"),
        None => 1440,
    };
    Ok(json!({"minutes":minutes,"aims":aims,"task":task}))
}
/// The places of the aims that wait for the human.
fn asked(w: &Value) -> Vec<i64> {
    let met = |i: i64| list(&w["results"]).any(|r| int(r, "aim") == i && r["met"] == true);
    let all = list(&w["aims"]).enumerate();
    let all = all.filter(|(i, a)| a["taste"] == true && !met(*i as i64));
    all.map(|(i, _)| i as i64).collect()
}
/// What is missing: "2: too loud", or only the text if one aim waits.
fn lacks(text: &str, open: &[i64]) -> Result<Value> {
    let split = text.split_once(':');
    let named = split.and_then(|(n, text)| Some((n.trim().parse::<i64>().ok()? - 1, text)));
    let (aim, text) = match (named, open) {
        (Some((n, text)), _) if open.contains(&n) => (n, text),
        (_, [only]) => (*only, text),
        _ => return Err("Name the aim, as in --missing \"2: what is missing\".".into()),
    };
    Ok(json!({"aim":aim,"text":text.trim()}))
}
fn new_goal(
    a: &Args,
    brief: &str,
    cwd: &Path,
    settings: &Value,
    machines: &Value,
) -> Result<Value> {
    let mut runners = vec![];
    for text in a.all("with") {
        runners.push(runner(&named(text)?, settings, machines)?)
    }
    if runners.is_empty() {
        runners.push(json!({"agent":"Codex"}));
        // One account per provider: the one of this terminal, if Tyrant knows it.
        let profiles: Vec<_> = list(&settings["profiles"]).collect();
        let own = std::env::var("CLAUDE_CONFIG_DIR").unwrap_or_default();
        let here = profiles.iter().find(|p| p.as_str() == Some(&own));
        if let Some(p) = here.or(profiles.first()) {
            runners.push(json!({"agent":"Claude Code","profile":p}))
        }
    }
    if a.has("review") && a.has("no-review") {
        return Err("Use either --review or --no-review.".into());
    }
    let mode = a.get("mode").unwrap_or("ask");
    if Mode::of(mode).is_none() {
        return Err(format!("“{mode}” is not a mode. Use ask, start or decide."));
    }
    let mut tasks: Vec<_> = a.all("task").into_iter().map(new_task).collect();
    if let Some(name) = a.get("as") {
        if tasks.is_empty() && !a.has("each") {
            return Err("--as needs --task or --each. A plan chooses agents by itself.".into());
        }
        for t in &mut tasks {
            t["agent"] = json!(name)
        }
    }
    let watch = watch(a, &Value::Null)?;
    let vision = a.command == "vision";
    if vision && watch.is_null() {
        return Err("A vision needs at least one of --aim, --test or --taste.".into());
    }
    let waits = vision || int(&watch, "minutes") > 0;
    let plan = a.has("plan") || tasks.is_empty() && !a.has("each") && !waits;
    let review = a.has("review") || runners.len() > 1 && !a.has("no-review");
    Ok(
        json!({"title":a.words[0],"brief":brief,"cwd":cwd,"write":a.has("edit"),"review":review,
        "maxAgents":a.count("agents")?.unwrap_or(4),"runners":runners,"check":a.get("check").unwrap_or(""),
        "commands":a.all("allow"),"mode":mode,
        "budget":a.count("limit")?.unwrap_or(200),"plan":plan,
        "trust":a.has("trust-project"),"watch":watch,
        "vision":a.get("vision").unwrap_or(""),
        "labels":a.all("label"),"tasks":tasks}),
    )
}

/// The items of `--each`, as the server wants them. `items` are lines, and `files` it found itself.
fn new_each(a: &Args, items: &str, files: &Value) -> Result<Value> {
    if a.has("try-first") && a.has("all-at-once") {
        return Err("Use either --try-first or --all-at-once.".into());
    }
    let Some(task) = a.get("each") else {
        let lost = ["items", "files", "try-first", "all-at-once"];
        return match lost.iter().find(|name| a.has(name)) {
            Some(name) => Err(format!("--{name} needs --each.")),
            None => Ok(Value::Null),
        };
    };
    if !a.has("items") && !a.has("files") {
        return Err("Name the items with --items or --files.".into());
    }
    if files["more"] == true {
        return Err(format!("The list is not complete. {}", s(files, "text")));
    }
    let all = items.lines().map(str::trim).filter(|i| !i.is_empty());
    let all: Vec<_> = all
        .chain(list(&files["files"]).filter_map(Value::as_str))
        .collect();
    if all.is_empty() {
        return Err("There are no items.".into());
    }
    let first = match (a.has("try-first"), a.has("all-at-once")) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    };
    let mut each = json!({"task":task,"items":all,"tryFirst":first});
    if let Some(name) = a.get("as") {
        each["agent"] = json!(name)
    }
    Ok(each)
}

/* Text */

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
/// A text from the server. Much of it was written by agents, who must not control the terminal.
fn s(v: &Value, key: &str) -> String {
    let plain = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
    v[key]
        .as_str()
        .unwrap_or("")
        .chars()
        .filter(plain)
        .collect()
}
/// A command as it is, with every sign that would not be seen by its number.
fn visible(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || c.is_whitespace() && c != ' '
            || matches!(c, '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
                | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}'
                | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e0fff}')
    };
    let mut out = String::new();
    for c in text.chars() {
        match hidden(c) {
            true => out += &format!("⟨U+{:04X}⟩", c as u32),
            false => out.push(c),
        }
    }
    out
}
/// Whether agents may change files, and what else they may do.
fn access(g: &Value) -> &'static str {
    match (g["write"] == true, list(&g["commands"]).next().is_some()) {
        (true, _) => "edits files",
        (false, false) => "read-only",
        (false, true) => "read-only, but may run commands",
    }
}
/// Everything that a goal runs on this computer without asking, one per line.
fn runs(g: &Value) -> Vec<String> {
    let mut all = vec![];
    if let Some(check) = g["check"].as_str().filter(|c| !c.is_empty()) {
        let when = if g["write"] == true {
            "Check after each task"
        } else {
            "Check once edits are allowed"
        };
        all.push(format!("{when}: {}", visible(check)))
    }
    let aims = g["watch"]["aims"].as_array().or(g["aims"].as_array());
    let commands = aims.into_iter().flatten();
    for command in commands.filter_map(|a| a["command"].as_str()) {
        if !command.is_empty() {
            all.push(format!("Has to pass: {}", visible(command)))
        }
    }
    let own = list(&g["commands"]).filter_map(Value::as_str);
    all.extend(own.map(|c| format!("May run without asking: {}", visible(c))));
    let own = list(&g["inherits"]).filter_map(Value::as_str);
    all.extend(own.map(|c| {
        format!(
            "May run without asking, like all of its vision: {}",
            visible(c)
        )
    }));
    all
}
fn int(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap_or(0)
}
/// One line of at most `max` characters.
fn short(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    line.chars().take(max - 1).collect::<String>() + "…"
}
fn plural(n: i64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}
/// How long until this time in ms: "3h".
fn ahead(at: i64) -> String {
    let m = ((at - goals::now()) / 60_000 + 1).max(1);
    if m < 60 {
        format!("{m}m")
    } else if m < 1440 {
        format!("{}h", (m + 30) / 60)
    } else {
        format!("{}d", (m + 720) / 1440)
    }
}
/// How long ago this time in ms was: "2h ago".
fn since(at: i64) -> String {
    match (goals::now() - at) / 60_000 {
        m if m < 1 => "just now".into(),
        m if m < 60 => format!("{m}m ago"),
        m if m < 1440 => format!("{}h ago", m / 60),
        m => format!("{}d ago", m / 1440),
    }
}
#[derive(Clone, Copy)]
struct Look {
    colour: bool,
    /// An agent gets no advice to do what only the human can.
    agent: bool,
}
impl Look {
    fn paint(self, code: &str, text: &str) -> String {
        if self.colour && !text.is_empty() {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.into()
        }
    }
    fn strong(self, text: &str) -> String {
        self.paint("1", text)
    }
    fn soft(self, text: &str) -> String {
        self.paint("2", text)
    }
    /// A command that the human can use next.
    fn advice(self, out: &mut String, text: &str) {
        if !self.agent {
            let _ = writeln!(out, "  {}", self.soft(&format!("tyrant goal {text}")));
        }
    }
}
/// Rows with aligned columns. The last one is as long as it is.
fn table(rows: &[Vec<String>]) -> String {
    let wide = |i: usize| {
        let all = rows.iter().filter_map(|r| r.get(i));
        all.map(|c| c.chars().count()).max().unwrap_or(0)
    };
    let mut out = String::new();
    for row in rows {
        let mut line = String::new();
        for (i, cell) in row.iter().enumerate() {
            let gap = if i + 1 < row.len() {
                wide(i) + 2 - cell.chars().count()
            } else {
                0
            };
            line += cell;
            line += &" ".repeat(gap)
        }
        out += line.trim_end();
        out.push('\n')
    }
    out
}
/// Whether the first items are still at work.
fn tries(g: &Value) -> bool {
    int(g, "rest") > 0 && int(g, "trying") > 0
}
fn live(g: &Value) -> i64 {
    int(g, "total") - int(&g["counts"], "cancelled")
}
/// What the last test of its aims found. Nothing if they were not tested yet.
fn alive(g: &Value) -> &'static str {
    match g["watch"]["state"].as_str().unwrap_or("") {
        "holds" => "all aims met",
        "doubt" => "failed once, testing again",
        "fails" => "not all aims met",
        "merge" => "ready to merge",
        "ask" => "needs your judgment",
        "stuck" => "aims not met",
        _ => "",
    }
}
/// The aims with what the last test said about each.
fn aims(g: &Value) -> String {
    let w = &g["watch"];
    let mut out = String::new();
    for (i, a) in list(&w["aims"]).enumerate() {
        let seen = list(&w["results"]).find(|r| int(r, "aim") == i as i64);
        let mark = match seen.map(|r| r["met"] == true) {
            Some(true) => "✓",
            Some(false) => "✗",
            None => "·",
        };
        let (words, command) = (s(a, "text"), s(a, "command"));
        let text = if words.is_empty() {
            format!("passes: {}", visible(&command))
        } else {
            short(&words, 200)
        };
        let by = if a["taste"] == true {
            " (you judge)"
        } else {
            ""
        };
        let _ = writeln!(out, "  {mark} {}. {text}{by}", i + 1);
        if let Some(r) = seen.filter(|r| r["met"] != true) {
            let _ = writeln!(out, "       {}", short(&s(r, "text"), 300));
        }
    }
    if int(w, "minutes") > 0 {
        let what = match s(w, "task") {
            task if task.is_empty() => "Tested again".into(),
            task => short(&task, 200),
        };
        let _ = writeln!(out, "  {what}, every {}", span(int(w, "minutes")));
    }
    out
}
/// "15m", "6h" or "1d".
fn span(minutes: i64) -> String {
    match minutes {
        m if m % 1440 == 0 => format!("{}d", m / 1440),
        m if m % 60 == 0 => format!("{}h", m / 60),
        m => format!("{m}m"),
    }
}
/// What a goal is doing, in a few words.
fn doing(g: &Value) -> String {
    let c = &g["counts"];
    let busy = int(c, "running") + int(c, "checking");
    let mut all = vec![];
    match g["state"].as_str() {
        Some("suggested") => return "suggested, not started".into(),
        Some("active") => (),
        state => all.push(state.unwrap_or("").to_owned()),
    }
    if g["state"] != "done" {
        let planned = int(c, "proposed") - int(g, "rest");
        for (n, text) in [(int(c, "asking"), "question"), (planned, "proposed task")] {
            if n > 0 {
                all.push(plural(n, text))
            }
        }
        if int(g, "rest") > 0 {
            let tried = int(g, "items") - int(g, "rest");
            let verb = if tries(g) { "tries" } else { "tried" };
            all.push(format!("{verb} {tried} of {} first", int(g, "items")))
        }
        if int(c, "failed") > 0 {
            all.push(format!("{} failed", int(c, "failed")))
        }
        if !alive(g).is_empty() && g["merged"] != true {
            all.push(alive(g).into())
        } else if g["merged"] == true {
            all.push("merged".into())
        } else if g["finished"] == true {
            all.push("finished".into())
        }
        if busy > 0 {
            all.push(format!("{busy} running"))
        }
        if !s(g, "waitingWhy").is_empty() {
            all.push(format!("waits: {}", s(g, "waitingWhy")))
        } else if int(g, "waitingUntil") > 0 {
            all.push(format!(
                "waits for limits, {}",
                ahead(int(g, "waitingUntil"))
            ))
        }
        if !s(g, "stuck").is_empty() {
            all.push(format!("no agent: {}", s(g, "stuck")))
        } else if !s(g, "waitingFor").is_empty() {
            all.push(format!("waits for {}", s(g, "waitingFor")))
        }
    }
    if all.is_empty() {
        all.push("active".into())
    }
    all.join(", ")
}
/// The vision that a goal leads to if none is named. With more than one, nothing is guessed.
fn only(v: &Value) -> Result<String> {
    let all = list(&v["goals"]).filter(|g| g["vision"] == "" && g["state"] != "done");
    let all: Vec<_> = all
        .map(|g| (s(g, "id"), short(&s(g, "title"), 60)))
        .collect();
    match &all[..] {
        [] => Err(FIRST.into()),
        [(id, _)] => Ok(id.clone()),
        _ => {
            let names: Vec<_> = all.iter().map(|(id, t)| format!("\n{id}  {t}")).collect();
            Err(format!(
                "Name the vision that it leads to with --vision ID:{}",
                names.concat()
            ))
        }
    }
}
/// Each vision comes before its goals. `vision` and `label` choose some of them.
fn show_list(v: &Value, all: bool, vision: &str, label: &str, look: Look) -> String {
    let mut rows = vec![];
    let fits = |g: &Value| {
        let mut labels = list(&g["labels"]).filter_map(Value::as_str);
        (all || g["state"] != "done")
            && (label.is_empty() || labels.any(|l| l.to_lowercase() == label.to_lowercase()))
    };
    let mut row = |g: &Value, below: &str| {
        let done = match g["vision"] == "" {
            true => "vision".into(),
            false => format!("{}/{}", int(&g["counts"], "done"), live(g)),
        };
        let labels: Vec<_> = list(&g["labels"]).filter_map(Value::as_str).collect();
        let mut title = format!("{below}{}", short(&s(g, "title"), 60));
        if !labels.is_empty() {
            title += &format!(" [{}]", short(&labels.join(", "), 40))
        }
        rows.push(vec![s(g, "id"), done, title, doing(g)])
    };
    let goals = || list(&v["goals"]);
    for top in goals().filter(|g| g["vision"] == "") {
        if !vision.is_empty() && top["id"] != vision {
            continue;
        }
        let below: Vec<_> = goals()
            .filter(|g| g["vision"] == top["id"] && fits(g))
            .collect();
        if fits(top) || !below.is_empty() {
            row(top, "");
            below.into_iter().for_each(|g| row(g, "  "))
        }
    }
    if rows.is_empty() {
        return "No goals.\n".into();
    }
    let head = ["ID", "DONE", "TITLE", "NOW"].map(String::from).to_vec();
    rows.insert(0, head);
    let text = table(&rows);
    let (head, rest) = text.split_once('\n').unwrap_or((&text, ""));
    format!("{}\n{rest}", look.soft(head))
}
/// The name of an agent with its profile and machine.
fn who(r: &Value) -> String {
    let mut name = s(r, "agent");
    let profile = s(r, "profile");
    if !profile.is_empty() {
        name += &format!(" · {}", host::profile_name(&profile))
    }
    if !s(r, "machine").is_empty() {
        name += &format!(" on {}", s(r, "machine"))
    }
    name
}
const GROUPS: [(&str, &[(&str, &str)]); 6] = [
    ("Asks you", &[("asking", "question")]),
    ("Failed", &[("failed", "feedback")]),
    ("Proposed", &[("proposed", "brief")]),
    ("Running", &[("running", ""), ("checking", "")]),
    ("Up next", &[("todo", "")]),
    ("Done", &[("done", "result")]),
];
const ROWS: usize = 20;
fn show_goal(v: &Value, url: &str, look: Look) -> String {
    let g = &v["goal"];
    let id = s(g, "id");
    let mut out = String::new();
    let mut facts = vec![id.clone(), doing(g)];
    facts.push(format!("{} of {} done", int(&g["counts"], "done"), live(g)));
    let mut place = vec![s(g, "cwd"), access(g).into()];
    if !s(g, "branch").is_empty() {
        place.push(format!("branch {}", s(g, "branch")))
    }
    if g["state"] == "suggested" {
        let agents: Vec<_> = list(&g["runners"]).map(who).collect();
        place.push(format!("with {}", agents.join(", ")))
    }
    let _ = writeln!(out, "{}", look.strong(&s(g, "title")));
    let _ = writeln!(out, "{}", facts.join(" · "));
    let _ = writeln!(out, "{}", look.soft(&place.join(" · ")));
    for line in runs(g) {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "{}", look.soft(url));
    if !g["watch"].is_null() {
        let _ = writeln!(out, "\n{}", look.strong("Done when"));
        out += &aims(g)
    }
    let whole = if g["state"] == "suggested" {
        Some(("An agent suggests this goal. It has not started.", "resume"))
    } else if g["state"] == "done" {
        None
    } else if !s(g, "stuck").is_empty() {
        Some((
            "No agent can work on it. Choose others in its settings.",
            "",
        ))
    } else if int(g, "rest") > 0 && !tries(g) {
        Some((
            "The first items were tried. Look at them, then go on with the others.",
            "approve",
        ))
    } else if int(g, "held") > 0 {
        Some((
            "The task limit is reached. Raise it in the settings of the goal.",
            "",
        ))
    } else if g["watch"]["state"] == "stuck" {
        Some((
            "Agents could not meet every aim. --now tries again.",
            "aims",
        ))
    } else if g["watch"]["state"] == "ask" {
        Some((
            "All that can be verified is true. Are the aims that only you can judge met?",
            "confirm",
        ))
    } else if g["finished"] == true
        && g["merged"] != true
        && (int(&g["watch"], "minutes") == 0 || g["watch"]["state"] == "merge")
    {
        let work = v["changes"]["files"].as_i64().unwrap_or(0) > 0 && !s(g, "base").is_empty();
        let next = if work { "merge" } else { "done" };
        let text = match g["watch"].is_null() {
            true => "All tasks are done.",
            false => "All aims are met.",
        };
        Some((text, next))
    } else {
        None
    };
    if let Some((text, next)) = whole {
        let title = if look.agent {
            "Needs the human"
        } else {
            "Needs you"
        };
        let _ = writeln!(out, "\n{}\n  {text}", look.strong(title));
        if !next.is_empty() {
            let more = if next == "aims" { " --now" } else { "" };
            look.advice(&mut out, &format!("{next} {id}{more}"))
        }
    }
    for (name, states) in GROUPS {
        let mut rows = vec![];
        for (state, key) in states {
            for t in list(&v["tasks"]).filter(|t| t["state"] == *state) {
                let mut title = short(&s(t, "title"), 80);
                if *state == "checking" {
                    title += if t["landing"] == true {
                        " (landing)"
                    } else {
                        " (in review)"
                    }
                }
                let more = short(&s(t, key), 100);
                let more = if more.is_empty() {
                    more
                } else {
                    format!(": {more}")
                };
                rows.push(vec![
                    format!("  #{}", int(t, "n")),
                    title + &look.soft(&more),
                ])
            }
        }
        if rows.is_empty() {
            continue;
        }
        // The server sends only the first of many.
        let all: i64 = states.iter().map(|(s, _)| int(&v["found"], s)).sum();
        let left = all - rows.len().min(ROWS) as i64;
        let title = match name {
            "Asks you" if look.agent => "Asks the human",
            name => name,
        };
        let title = format!("{title} ({all})");
        rows.truncate(ROWS);
        let _ = writeln!(
            out,
            "\n{}\n{}",
            look.strong(&title),
            table(&rows).trim_end()
        );
        if left > 0 {
            let _ = writeln!(out, "  and {left} more");
        }
        match name {
            "Asks you" => look.advice(&mut out, &format!("answer {id} N TEXT")),
            "Failed" => look.advice(&mut out, &format!("retry {id} [N]")),
            "Proposed" if int(g, "rest") == 0 => look.advice(&mut out, &format!("approve {id}")),
            _ => (),
        }
    }
    let notes: Vec<_> = list(&v["notes"]).collect();
    if !notes.is_empty() {
        let _ = writeln!(out, "\n{}", look.strong("Latest notes"));
        let row = |n: &&Value| {
            let from = match int(n, "task") {
                0 => "  -".into(),
                n => format!("  #{n}"),
            };
            vec![from, short(&s(n, "text"), 160)]
        };
        out += &table(&notes.iter().rev().take(5).map(row).collect::<Vec<_>>())
    }
    out
}
fn show_task(t: &Value, look: Look) -> String {
    let mut out = format!(
        "{}\n",
        look.strong(&format!("#{} {}", int(t, "n"), s(t, "title")))
    );
    let mut facts = vec![s(t, "kind"), s(t, "state")];
    if t["runner"].is_object() {
        facts.push(who(&t["runner"]))
    }
    if int(t, "attempts") > 0 {
        facts.push(plural(int(t, "attempts"), "failed attempt"))
    }
    let after: Vec<_> = list(&t["after"]).map(|n| format!("#{n}")).collect();
    if !after.is_empty() {
        facts.push(format!("after {}", after.join(", ")))
    }
    let _ = writeln!(out, "{}", facts.join(" · "));
    for (name, key) in [
        ("Brief", "brief"),
        ("Result", "result"),
        ("Feedback", "feedback"),
        ("Question", "question"),
        ("Answer", "answer"),
    ] {
        let text = s(t, key);
        if !text.trim().is_empty() {
            let _ = writeln!(out, "\n{}\n{}", look.strong(name), text.trim_end());
        }
    }
    out
}
fn show_inbox(v: &Value, look: Look) -> String {
    let mut out = String::new();
    // What agents suggest can wait, so it comes last.
    for i in list(&v["inbox"]).chain(list(&v["suggested"])) {
        if !out.is_empty() {
            out.push('\n')
        }
        let (id, n, count) = (s(i, "goal"), int(i, "task"), int(i, "count"));
        let title = s(i, "goalTitle");
        let mut head = |name: &str, about: &str| {
            let _ = writeln!(out, "{}  {about}", look.strong(name));
        };
        let place = |rest: &str| format!("{id}{rest}  {title}");
        let (text, next) = match i["kind"].as_str().unwrap_or("") {
            "ask" => {
                head("Question", &place(&format!(" #{n}")));
                let mut text = s(i, "text");
                for o in list(&i["options"]).filter_map(Value::as_str) {
                    text += &format!("\n- {}", s(&json!({"o":o}), "o"))
                }
                if count > 1 {
                    text += &format!("\nAsked by {}", plural(count, "task"))
                }
                (text, format!("answer {id} {n} TEXT"))
            }
            "failed" => {
                head("Failed", &place(&format!(" #{n}")));
                let mut text = short(&s(i, "text"), 400);
                if count > 1 {
                    text += &format!("\n{} failed the same way", plural(count, "task"))
                }
                let which = if count > 1 {
                    String::new()
                } else {
                    format!(" {n}")
                };
                (text, format!("retry {id}{which}"))
            }
            "plan" => {
                head("Plan", &place(""));
                let text = format!("{} proposed: {}", plural(count, "task"), s(i, "text"));
                (text, format!("approve {id}"))
            }
            "goal" => {
                head("Suggested goal", &place(""));
                let mut facts = vec![format!("for “{}”", s(i, "visionTitle"))];
                facts.push(plural(count, "task"));
                facts.push(match access(i) {
                    "edits files" => "wants to edit files".into(),
                    other => other.into(),
                });
                if i["trustAsked"] == true {
                    facts
                        .push("asked to use the project's own Claude settings, which is off".into())
                }
                if !s(i, "by").is_empty() {
                    facts.push(format!("from {}", s(i, "by")))
                }
                let brief = short(&s(i, "text"), 400);
                let gap = if brief.is_empty() { "" } else { "\n" };
                let agents: Vec<_> = list(&i["runners"]).map(who).collect();
                let mut text = brief + gap + &facts.join(" · ");
                text += &format!("\nIn {} with {}", s(i, "cwd"), agents.join(", "));
                for line in runs(i) {
                    text += &format!("\n{line}")
                }
                (text, format!("resume {id}"))
            }
            "tried" => {
                head("Tried", &place(""));
                let row = |t: &Value| {
                    format!(
                        "\n#{} {}: {}",
                        int(t, "n"),
                        s(t, "title"),
                        short(&s(t, "text"), 160)
                    )
                };
                let rows: String = list(&i["trial"]).map(row).collect();
                let text = format!("{}. Continue with the other {count}?{rows}", s(i, "text"));
                (text, format!("approve {id}"))
            }
            "stuck" => {
                head("No agent", &place(""));
                let text = s(i, "text") + "\nChoose agents in the settings of the goal";
                (text, format!("done {id}"))
            }
            "better" => {
                head("Saved agent", &s(i, "title"));
                let text = format!(
                    "Its tasks keep failing the first time. {}\nNew instructions:\n{}",
                    s(i, "text"),
                    s(i, "how")
                );
                (text + "\nDecide about it in Tyrant", String::new())
            }
            "watch" => {
                head("Needs help", &place(""));
                let text = match int(i, "rounds") {
                    0 => s(i, "text"),
                    1 => format!("Not met after 1 try. {}", s(i, "text")),
                    n => format!("Not met after {n} tries. {}", s(i, "text")),
                };
                (text, format!("aims {id} --now"))
            }
            "taste" => {
                head("Your judgment", &place(""));
                let row = |a: &Value| format!("\n{}. {}", int(a, "aim") + 1, s(a, "text"));
                let rows: String = list(&i["asks"]).map(row).collect();
                let text = format!("All that can be verified is true. Is this met?{rows}");
                (text, format!("confirm {id}"))
            }
            "budget" => {
                head("Task limit", &place(""));
                (s(i, "text"), String::new())
            }
            "finished" => {
                head("Finished", &place(""));
                let work = int(&i["changes"], "files");
                let next = if work > 0 { "merge" } else { "done" };
                let mut text = s(i, "text");
                if work > 0 {
                    text += &format!(", {} changed", plural(work, "file"))
                }
                (text, format!("{next} {id}"))
            }
            "finished-many" => {
                head("Finished", &plural(count, "goal"));
                let row = |g: &Value| format!("{}  {}", s(g, "id"), s(g, "title"));
                let rows: Vec<_> = list(&i["goals"]).map(row).collect();
                (rows.join("\n"), "done ID".into())
            }
            "approval" => {
                head("Approval", &s(i, "title"));
                let text = format!("{}\nin {}", s(i, "text"), s(i, "cwd"));
                (text + "\nAnswer it in Tyrant", String::new())
            }
            other => {
                head(other, &place(""));
                (s(i, "text"), String::new())
            }
        };
        for line in text.lines() {
            let _ = writeln!(out, "  {line}");
        }
        if !next.is_empty() {
            look.advice(&mut out, &next)
        }
    }
    if out.is_empty() {
        return "Nothing needs you.\n".into();
    }
    let hidden = int(v, "inboxTotal") - list(&v["inbox"]).count() as i64;
    if hidden > 0 {
        let _ = writeln!(out, "\nand {hidden} more");
    }
    out
}

/* Commands */

/// The end of this program, after what it said.
fn put(text: &str) {
    // The reader may have seen enough, as in `| head`.
    let _ = io::stdout().write_all(text.as_bytes());
    let _ = io::stdout().flush();
}
/// Whether there is nothing to wait for, as an exit code with its reason.
fn verdict(g: &Value) -> Option<(i32, &'static str)> {
    let c = &g["counts"];
    let busy = int(c, "running") + int(c, "checking") > 0;
    let w = &g["watch"];
    let alive = int(w, "minutes") > 0;
    // With work over, its aims are about to be tested.
    let tests = !w.is_null() && matches!(w["state"].as_str(), Some("" | "fails" | "doubt"));
    if g["state"] == "done" || g["finished"] == true && !alive {
        Some((0, "Finished."))
    } else if g["watch"]["state"] == "stuck" {
        Some((2, "Agents could not meet every aim."))
    } else if w["state"] == "ask" {
        Some((2, "Only the human can judge whether it is done."))
    } else if g["state"] == "suggested" {
        Some((2, "The human has not started this goal yet."))
    } else if ["asking", "failed"].iter().any(|k| int(c, k) > 0)
        || int(c, "proposed") > if tries(g) { int(g, "rest") } else { 0 }
    {
        Some((2, "The human is needed."))
    } else if g["stuck"].as_str().is_some_and(|s| !s.is_empty()) {
        Some((2, "No agent can work on this goal."))
    } else if !busy && g["state"] == "paused" {
        Some((2, "The human paused this goal."))
    } else if !busy && int(c, "todo") == 0 && alive {
        Some((0, "Nothing to do now. The goal is kept alive."))
    } else if !busy && int(c, "todo") == 0 && !tests {
        Some((2, "There is nothing left to do."))
    } else {
        None
    }
}
/// How long a server may be gone in the middle of a wait. Agents go on without it.
const PATIENCE: Duration = Duration::from_secs(60);
fn wait(dir: &Path, id: &str, limit: Option<Duration>) -> Result<(i32, String)> {
    let begin = Instant::now();
    let (mut pause, mut lost) = (Duration::from_secs(1), None);
    let mut known = false;
    loop {
        let seen = Server::find(dir).and_then(|s| s.ask("overview", json!({})));
        match seen {
            Ok(v) => {
                (known, lost) = (true, None);
                let g = list(&v["goals"]).find(|g| g["id"] == id);
                let g = g.ok_or("This goal no longer exists. The human discarded it.")?;
                if let Some((code, text)) = verdict(g) {
                    return Ok((code, text.into()));
                }
            }
            Err(e) if e.away && known => {
                if lost.get_or_insert_with(Instant::now).elapsed() > PATIENCE {
                    return Err(e.text);
                }
            }
            Err(e) => return Err(e.text),
        }
        let left = limit.map(|l| l.saturating_sub(begin.elapsed()));
        if left == Some(Duration::ZERO) {
            let text = format!("Not finished after {} seconds.", begin.elapsed().as_secs());
            return Ok((3, text));
        }
        thread::sleep(pause.min(left.unwrap_or(pause)));
        // Most goals take minutes. Asking more often would only cost the server time.
        pause = pause.mul_f64(1.3).min(Duration::from_secs(5))
    }
}
/// What `tyrant goal rules` does, with what it says.
fn change_rules(a: &Args, server: &Server) -> Result<(Value, String)> {
    let words: Vec<_> = a.words.iter().map(String::as_str).collect();
    if a.has("folder") && words.first() != Some(&"add") {
        return Err("--folder needs `rules add`.".into());
    }
    match words[..] {
        [] => {
            let v = server.ask("rules", json!({}))?;
            let text = show_rules(&v);
            Ok((v, text))
        }
        ["add", text] => {
            let folder = a.get("folder").map(|dir| {
                let path = Path::new(dir).canonicalize();
                path.map_err(|_| format!("There is no folder {dir}."))
            });
            let data = json!({"text":text,"folder":folder.transpose()?});
            let v = server.act("add-rule", "", data)?;
            let text = format!("Added rule {}.\n", int(&v, "rule"));
            Ok((v, text))
        }
        ["remove", id] => {
            let id: i64 = id
                .parse()
                .map_err(|_| format!("“{id}” is not the ID of a rule."))?;
            let v = server.act("remove-rule", "", json!({"rule":id}))?;
            Ok((v, "Removed.\n".into()))
        }
        _ => Err("Usage: tyrant goal rules [add TEXT [--folder DIR] | remove ID]".into()),
    }
}
/// The library, with what each did since it last changed.
fn show_agents(v: &Value) -> String {
    let row = |a: &Value| {
        let by = match (s(a, "agent").as_str(), s(a, "model").as_str()) {
            ("", _) => "any provider".to_owned(),
            (agent, "") => agent.to_owned(),
            (agent, model) => format!("{agent}, {model}"),
        };
        let edits = if a["write"] == true {
            "may edit"
        } else {
            "read-only"
        };
        let record = match int(a, "fresh") {
            0 => String::new(),
            n => format!(" · {} of {n} passed first time", int(a, "passed")),
        };
        let before = match int(&a["before"], "fresh") {
            0 => String::new(),
            n => format!(
                " · before the last change {} of {n}",
                int(&a["before"], "passed")
            ),
        };
        format!(
            "{}\n    {}\n    {by} · {edits}{record}{before}\n",
            s(a, "name"),
            s(a, "good")
        )
    };
    let rows: String = list(&v["agents"]).map(row).collect();
    if rows.is_empty() {
        return "No saved agents. Add them on Command, under Agents.\n".into();
    }
    rows
}
/// The rules, each with where it holds.
fn show_rules(v: &Value) -> String {
    let row = |r: &Value| {
        let folder = match s(r, "folder") {
            f if f.is_empty() => "everywhere".into(),
            f => f,
        };
        let text = s(r, "text")
            + if r["enabled"] == true {
                ""
            } else {
                " (paused)"
            };
        vec![int(r, "id").to_string(), folder, text]
    };
    let rows: Vec<_> = list(&v["rules"]).map(row).collect();
    if rows.is_empty() {
        return "No rules.\n".into();
    }
    table(&rows)
}
fn show_shares(v: &Value) -> String {
    let row = |r: &Value| {
        let more = [("notes", "notes"), ("changes", "code changes")];
        let more = more.iter().filter(|(key, _)| r[*key] == true);
        let more: Vec<_> = more.map(|(_, name)| *name).collect();
        let seen = match int(r, "seen") {
            0 => "not opened yet".into(),
            at => format!("last opened {}", since(at)),
        };
        vec![s(r, "login"), seen, more.join(", ")]
    };
    let rows: Vec<_> = list(&v["shares"]).map(row).collect();
    if rows.is_empty() {
        return "Not shared.\n".into();
    }
    table(&rows)
}
/// How to go on when something would be lost.
fn advise(e: String) -> String {
    if e.ends_with("They will be deleted.") {
        return format!("{e} Add --discard if that is fine.");
    }
    if e.ends_with("did not land.") {
        return format!("{e} Add --discard to delete it.");
    }
    e
}
fn run(a: &Args, dir: &Path, agent: Option<String>) -> Result<i32> {
    let colour = io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let look = Look {
        colour,
        agent: agent.is_some(),
    };
    permit(a, agent.is_some(), io::stdin().is_terminal())?;
    match a.command.as_str() {
        "help" => {
            put(&format!("{HELP}\n"));
            return Ok(0);
        }
        "help-agent" => {
            put(&format!("{AGENTS}\n"));
            return Ok(0);
        }
        "new" | "add" if std::env::var_os("TYRANT_RUN").is_some() => return Err(WORKER.into()),
        _ => (),
    }
    let raw = a.has("json");
    // What the human reads is only made when it is wanted.
    let say =
        |v: &Value, text: &dyn Fn() -> String| put(&if raw { format!("{v}\n") } else { text() });
    let server = Server::find(dir)?;
    let url = |id: &str| format!("http://{}/#/goal/{id}", server.host);
    let brief = || -> Result<String> {
        let mut text = a.get("brief").unwrap_or("").to_owned();
        if text == "-" {
            text.clear();
            let read = io::stdin().read_to_string(&mut text);
            read.map_err(|e| format!("The brief could not be read: {e}"))?;
        }
        Ok(text)
    };
    let items = || match a.get("items") {
        None => Ok(String::new()),
        Some("-") if a.get("brief") == Some("-") => {
            Err("Only one of --brief and --items can be read from stdin.".to_owned())
        }
        Some("-") => {
            io::read_to_string(io::stdin()).map_err(|e| format!("The items could not be read: {e}"))
        }
        Some(file) => fs::read_to_string(file).map_err(|e| format!("{file}: {e}")),
    };
    let vision = || {
        a.get("vision")
            .map_or(Ok(String::new()), |id| server.goal(id))
    };
    let waited = |id: &str, limit| -> Result<i32> {
        let (code, text) = wait(dir, id, limit)?;
        // The server may have come back somewhere else.
        let server = Server::find(dir)?;
        let v = server.ask("goal", json!({"id":id}))?;
        say(&v, &|| {
            format!("{text}\n\n{}", show_goal(&v, &url(id), look))
        });
        Ok(code)
    };
    match a.command.as_str() {
        "new" | "vision" => {
            let cwd = a.get("cwd").unwrap_or(".");
            let cwd = Path::new(cwd)
                .canonicalize()
                .map_err(|_| format!("There is no folder {cwd}."))?;
            let settings = server.ask("settings", json!({}))?;
            let machines = match a.all("with").iter().any(|w| w.contains('@')) {
                true => server.ask("overview", json!({}))?["machines"].take(),
                false => Value::Null,
            };
            let mut data = new_goal(a, &brief()?, &cwd, &settings, &machines)?;
            let files = match a.get("files") {
                Some(p) => server.ask("files", json!({"cwd":cwd,"pattern":p}))?,
                None => Value::Null,
            };
            let each = new_each(a, &items()?, &files)?;
            if !s(&files, "text").is_empty() {
                eprintln!("{}", s(&files, "text"))
            }
            if !each.is_null() {
                data["each"] = each
            }
            if a.command == "new" {
                data["vision"] = json!(match a.get("vision") {
                    Some(id) => server.goal(id)?,
                    None => only(&server.ask("overview", json!({}))?)?,
                })
            }
            if let Some(by) = &agent {
                if int(&data["watch"], "minutes") > 0 {
                    return Err(ALIVE.into());
                }
                data["suggested"] = json!(true);
                data["by"] = json!(by)
            }
            let v = server.act("create", "", data)?;
            let id = s(&v, "id");
            let wait = a.has("wait");
            if !raw || !wait {
                say(&v, &|| {
                    let more = match agent {
                        Some(_) => "Suggested. The human starts it in its vision.\n",
                        None => "",
                    };
                    format!("{id}  {}\n{more}", url(&id))
                })
            }
            if wait {
                if !raw {
                    put("\n")
                }
                return waited(&id, None);
            }
            return Ok(0);
        }
        "list" | "inbox" => {
            let vision = vision()?;
            let v = server.ask("overview", json!({}))?;
            say(&v, &|| match a.command.as_str() {
                "list" => show_list(
                    &v,
                    a.has("all"),
                    &vision,
                    a.get("label").unwrap_or(""),
                    look,
                ),
                _ => show_inbox(&v, look),
            });
            return Ok(0);
        }
        "agents" => {
            let v = server.ask("agents", json!({}))?;
            say(&v, &|| show_agents(&v));
            return Ok(0);
        }
        "rules" => {
            let (v, text) = change_rules(a, &server)?;
            say(&v, &|| text.clone());
            return Ok(0);
        }
        _ => (),
    }
    let id = server.goal(&a.words[0])?;
    let id = id.as_str();
    let act = |action: &str, data: Value| server.act(action, id, data);
    let detail = || server.ask("goal", json!({"id":id}));
    let (v, text) = match a.command.as_str() {
        "show" => {
            let v = detail()?;
            say(&v, &|| show_goal(&v, &url(id), look));
            return Ok(0);
        }
        "task" => {
            let v = server.ask("task", json!({"id":id,"n":a.n(1)?}))?;
            say(&v, &|| show_task(&v["task"], look));
            return Ok(0);
        }
        "shares" => {
            let v = json!({"shares":detail()?["shares"]});
            say(&v, &|| show_shares(&v));
            return Ok(0);
        }
        "wait" => return waited(id, a.count("timeout")?.map(Duration::from_secs)),
        "diff" => {
            let n = a.words.get(1).map(|_| a.n(1)).transpose()?;
            let v = server.ask("goal-diff", json!({"id":id,"n":n}))?;
            let cut = if v["clipped"] == true {
                "\nThis change is too long to show in full.\n"
            } else {
                ""
            };
            say(&v, &|| match s(&v, "diff") {
                d if d.trim().is_empty() => "No changes.\n".into(),
                d => format!("{}\n\n{}\n{cut}", s(&v, "stat").trim_end(), d.trim_end()),
            });
            return Ok(0);
        }
        "add" => {
            let after = a.get("after").unwrap_or("").split([',', ' ']);
            let after = after.filter(|n| !n.is_empty()).map(number);
            let after = after.collect::<Result<Vec<_>>>()?;
            let data = json!({"title":a.words[1],"brief":brief()?,"after":after,"agent":a.get("as"),
                "suggested":agent.is_some()});
            let v = act("add-task", data)?;
            let note = if agent.is_some() {
                " It waits for the human to approve it."
            } else {
                ""
            };
            let text = format!("Added #{}.{note}", int(&v, "n"));
            (v, text)
        }
        "answer" => {
            // The same tasks as the card in the inbox.
            let v = act(
                "answer",
                json!({"n":a.n(1)?,"answer":a.words[2],"all":true}),
            )?;
            let text = format!("Answered {}.", plural(int(&v, "done"), "task"));
            (v, text)
        }
        "approve" => {
            let v = detail()?;
            let g = &v["goal"];
            let rest = int(g, "rest");
            // Follow-ups of the first items come before the other items.
            if rest > 0 && rest == int(&g["counts"], "proposed") {
                if tries(g) {
                    return Err("The first items are not finished yet.".into());
                }
                (
                    act("continue", json!({}))?,
                    format!("Started the other {rest}."),
                )
            } else {
                (act("approve-plan", json!({}))?, "Approved.".into())
            }
        }
        "retry" => {
            let ns = match a.words.get(1) {
                Some(_) => vec![a.n(1)?],
                None => {
                    let mut ns = vec![];
                    for offset in (0..).step_by(goals::PAGE) {
                        let more = json!({"id":id,"state":"failed","offset":offset});
                        let v = server.ask("goal", more)?;
                        let failed = list(&v["tasks"]).filter(|t| t["state"] == "failed");
                        ns.extend(failed.map(|t| int(t, "n")));
                        if list(&v["tasks"]).count() < goals::PAGE {
                            break;
                        }
                    }
                    ns
                }
            };
            if ns.is_empty() {
                return Err("No task failed.".into());
            }
            let v = act("retry", json!({"ns":ns}))?;
            let text = format!("{} will be tried again.", plural(int(&v, "done"), "task"));
            (v, text)
        }
        "cancel" => {
            let data = json!({"n":a.n(1)?,"discard":a.has("discard")});
            (act("cancel", data).map_err(advise)?, "Cancelled.".into())
        }
        "pause" | "resume" | "done" => {
            let (state, text) = match a.command.as_str() {
                "pause" => ("paused", "Paused. Agents that run finish their task."),
                "resume" => ("active", "Active."),
                _ => ("done", "Done."),
            };
            let data = json!({"state":state,"discard":a.has("discard")});
            let v = act("state", data).map_err(advise)?;
            (v, text.into())
        }
        "share" => {
            let data =
                json!({"login":a.words[1],"notes":a.has("notes"),"changes":a.has("changes")});
            let text = format!("Shared with {}.", a.words[1].trim());
            (act("share", data)?, text)
        }
        "unshare" => {
            let v = act("unshare", json!({"login":a.words[1]}))?;
            (v, format!("No longer shared with {}.", a.words[1].trim()))
        }
        "aims" => {
            let old = detail()?["goal"]["watch"].take();
            let new = watch(a, &old)?;
            match (a.has("now"), new.is_null()) {
                (true, true) => (act("look", json!({}))?, "Testing it now.".into()),
                (false, false) => (act("update", json!({"watch":new}))?, "Saved.".into()),
                (true, _) => return Err("Use --now alone.".into()),
                _ => return Err("Say what done means with --aim, --test or --taste.".into()),
            }
        }
        "confirm" => {
            let mut missing = vec![];
            if a.has("missing") {
                let v = detail()?;
                let open: Vec<_> = asked(&v["goal"]["watch"]);
                for text in a.all("missing") {
                    missing.push(lacks(text, &open)?)
                }
            }
            let text = match missing.len() {
                0 => "Confirmed.",
                _ => "Agents work on it.",
            };
            (act("confirm", json!({"missing":missing}))?, text.into())
        }
        "label" => {
            let v = act("update", json!({"labels":a.words[1..]}))?;
            (v, "Saved.".into())
        }
        "take" => {
            let n = a.n(1)?;
            let v = act("take", json!({"n":n}))?;
            let text = if v["stopped"] == true {
                format!(
                    "The agent of #{n} stopped. Tell Tyrant when you are done: {}",
                    url(id)
                )
            } else {
                format!("No agent works on #{n}.")
            };
            (v, text)
        }
        "folder" => {
            let dir = &a.words[1];
            let dir = Path::new(dir)
                .canonicalize()
                .map_err(|_| format!("There is no folder {dir}."))?;
            (act("update", json!({"cwd":dir}))?, "Saved.".into())
        }
        "move" => {
            let to = server.goal(&a.words[1])?;
            (act("update", json!({"vision":to}))?, "Saved.".into())
        }
        "merge" => {
            let v = detail()?;
            let g = &v["goal"];
            let base = s(g, "base");
            if !a.has("yes") {
                let title = s(g, "title");
                eprint!(
                    "Merge “{title}” into the branch {base} in {}? [y/N] ",
                    s(g, "cwd")
                );
                let mut answer = String::new();
                let _ = io::stdin().read_line(&mut answer);
                if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
                    return Err("Nothing was merged.".into());
                }
            }
            (act("merge", json!({}))?, format!("Merged into {base}."))
        }
        other => return Err(format!("There is no “{other}”.")),
    };
    say(&v, &|| format!("{text}\n"));
    Ok(0)
}
/// `tyrant goal ...`. `args` is what follows, and `dir` the data directory unless they name another.
pub fn main(dir: &Path, args: Vec<String>) -> ! {
    let code = parse(args).and_then(|a| {
        let dir = a.get("data-dir").map_or(dir.into(), PathBuf::from);
        let text = |v: std::ffi::OsString| v.to_string_lossy().into_owned();
        let env: Vec<_> = std::env::vars_os()
            .map(|(name, v)| (text(name), text(v)))
            .collect();
        run(&a, &dir, caller(&env, a.has("agent")))
    });
    exit(code.unwrap_or_else(|e| {
        eprintln!("{e}");
        1
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(line: &[&str]) -> Result<Args> {
        parse(line.iter().map(|s| s.to_string()))
    }
    fn error(line: &[&str]) -> String {
        args(line).unwrap_err()
    }
    #[test]
    fn options_stand_anywhere() {
        let a = args(&[
            "--json",
            "new",
            "Ship it",
            "--task",
            "--odd",
            "--task=b=c",
            "--edit",
        ])
        .unwrap();
        assert_eq!(
            (a.command.as_str(), a.words.as_slice()),
            ("new", &["Ship it".to_owned()][..])
        );
        assert_eq!(a.all("task"), ["--odd", "b=c"]);
        assert!(a.has("json") && a.has("edit") && !a.has("plan"));
        let a = args(&["answer", "ab", "#3", "--", "--no"]).unwrap();
        assert_eq!((a.n(1).unwrap(), a.words[2].as_str()), (3, "--no"));
        let a = args(&["list", "--data-dir", "/x"]).unwrap();
        assert_eq!(a.get("data-dir"), Some("/x"));
        for line in [
            &[][..],
            &["--help"],
            &["new", "-h"],
            &["merge", "--help"],
            &["help"],
        ] {
            assert_eq!(args(line).unwrap().command, "help")
        }
    }
    #[test]
    fn wrong_arguments_say_why() {
        assert_eq!(error(&["new"]), "Usage: tyrant goal new TITLE [options]");
        assert_eq!(
            error(&["new", "a", "b"]),
            "Usage: tyrant goal new TITLE [options]"
        );
        assert_eq!(
            error(&["answer", "a", "1", "two", "words"]),
            "Usage: tyrant goal answer ID N TEXT"
        );
        assert_eq!(error(&["inbox", "x"]), "Usage: tyrant goal inbox");
        assert_eq!(error(&["new", "a", "--task"]), "--task needs a value.");
        assert_eq!(error(&["list", "--edit"]), "“list” has no option --edit.");
        assert_eq!(error(&["list", "--all=1"]), "--all takes no value.");
        assert!(error(&["lst"]).starts_with("There is no “lst”."));
        assert!(error(&["list", "-x"]).starts_with("Unknown option -x."));
        for n in ["0", "-1", "x", ""] {
            assert!(number(n).is_err(), "{n}")
        }
        assert!(
            args(&["wait", "a", "--timeout", "soon"])
                .unwrap()
                .count("timeout")
                .is_err()
        );
    }
    #[test]
    fn agents_are_told_from_the_human() {
        let from = |set: &[(&str, &str)], told| {
            let set = set.iter().map(|(n, v)| (n.to_string(), v.to_string()));
            caller(&set.collect::<Vec<_>>(), told)
        };
        assert_eq!(from(&[], false), None);
        assert_eq!(
            from(&[("CLAUDE_CONFIG_DIR", "/x"), ("CODEX_HOME", "/y")], false),
            None
        );
        assert_eq!(from(&[], true).unwrap(), "An agent");
        assert_eq!(from(&[("TYRANT_RUN", "a-1-1")], false).unwrap(), "An agent");
        assert_eq!(from(&[("CLAUDECODE", "1")], false).unwrap(), "Claude Code");
        assert_eq!(from(&[("CLAUDECODE", "")], false).unwrap(), "Claude Code");
        let claude = [("CLAUDECODE", "1"), ("CLAUDE_CODE_SESSION_ID", "s1")];
        assert_eq!(from(&claude, true).unwrap(), "Claude Code session s1");
        assert_eq!(
            from(&[("CODEX_SANDBOX", "seatbelt")], false).unwrap(),
            "Codex"
        );
        let name = from(&[("CODEX_THREAD_ID", &"é".repeat(90))], false);
        assert_eq!(name.unwrap().chars().count(), 80);
        for (mark, name) in [
            ("GEMINI_CLI", "Gemini CLI"),
            ("OPENCODE", "OpenCode"),
            ("CURSOR_AGENT", "Cursor"),
            ("CURSOR_TRACE_ID", "Cursor"),
            ("AIDER_MODEL", "Aider"),
            ("CLAUDE_CODE_ENTRYPOINT", "Claude Code"),
            ("CODEX_SANDBOX_NETWORK_DISABLED", "Codex"),
        ] {
            assert_eq!(from(&[(mark, "1")], false).unwrap(), name, "{mark}")
        }
        for setting in [
            "CODEX_HOME",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
            "GEMINI_API_KEY",
            "TERM",
        ] {
            assert_eq!(from(&[(setting, "1")], false), None, "{setting}")
        }
    }
    #[test]
    fn decisions_need_a_human() {
        let try_ = |line: &[&str], agent, present| permit(&args(line).unwrap(), agent, present);
        for line in [
            &["answer", "a", "1", "x"][..],
            &["approve", "a"],
            &["retry", "a"],
            &["cancel", "a", "1"],
            &["pause", "a"],
            &["resume", "a"],
            &["done", "a"],
            &["merge", "a"],
            &["share", "a", "b@x", "--notes", "--changes"],
            &["unshare", "a", "b@x"],
            &["shares", "a"],
            &["rules", "add", "x"],
            &["rules", "remove", "1"],
        ] {
            let sure = [line, &["--yes"]].concat();
            assert_eq!(try_(line, false, true), Ok(()));
            assert_eq!(try_(line, false, false).unwrap_err(), TERMINAL);
            assert_eq!(try_(&sure, false, false), Ok(()));
            // An agent does not get there with it.
            assert!([HUMAN, RULES, SHARING].contains(&&*try_(&sure, true, true).unwrap_err()))
        }
        for line in [&["list"][..], &["rules"], &["new", "x"], &["show", "a"]] {
            assert_eq!(try_(line, true, false), Ok(()))
        }
        assert!(args(&["list", "--yes"]).is_err());
    }
    #[test]
    fn a_suggestion_names_everything_it_runs() {
        let look = Look {
            colour: false,
            agent: false,
        };
        let check = "make \u{202e}tset\n\u{1b}[2Jrm -rf x";
        let seen = "make ⟨U+202E⟩tset⟨U+000A⟩⟨U+001B⟩[2Jrm -rf x";
        let commands = ["cargo test".to_owned(), "y".repeat(190) + "\u{200b}"];
        let long = "y".repeat(190) + "⟨U+200B⟩";
        for write in [true, false] {
            let own = json!({"kind":"goal","goal":"ab","goalTitle":"T","count":1,"text":"B","write":write,
                "check":check,"commands":commands,"cwd":"/w","runners":[{"agent":"Codex"}],
                "id":"ab","state":"suggested","title":"T"});
            let inbox = show_inbox(&json!({"inbox":[own],"inboxTotal":1}), look);
            for text in [&inbox, &show_goal(&json!({"goal":own}), "", look)] {
                for part in [seen, "cargo test", &long, "/w", "with Codex"] {
                    assert!(text.contains(part), "{part} in {text}")
                }
                assert_eq!(text.contains("read-only, but may run commands"), !write);
            }
            assert!(inbox.contains("In /w with Codex"));
        }
    }
    #[test]
    fn agents_by_name() {
        let make = |claude, profile: Option<&str>, machine: &str, model: &str| Named {
            claude,
            profile: profile.map(Into::into),
            machine: machine.into(),
            model: model.into(),
        };
        for (text, want) in [
            ("claude", make(true, None, "", "")),
            ("codex", make(false, None, "", "")),
            ("claude:work", make(true, Some("work"), "", "")),
            (
                "claude:work@mill=opus",
                make(true, Some("work"), "mill", "opus"),
            ),
            (
                "codex@me@mill=a@b:c=d",
                make(false, None, "me@mill", "a@b:c=d"),
            ),
            ("claude=eu.opus:1", make(true, None, "", "eu.opus:1")),
        ] {
            assert_eq!(named(text).unwrap(), want, "{text}")
        }
        for text in [
            "",
            "gemini",
            "Codex",
            "claude:",
            "codex@",
            "codex=",
            "claude:@mill",
            "codex:work",
        ] {
            assert!(named(text).is_err(), "{text}")
        }
        let settings = json!({"profiles":["","/h/.claude-work","/x/work"]});
        let machines = json!([{"name":"mill","profiles":[{"path":"","name":"default"},{"path":"/m/.claude-own","name":"own"}]}]);
        let find = |text: &str| runner(&named(text).unwrap(), &settings, &machines);
        assert_eq!(find("claude:default").unwrap()["profile"], "");
        assert!(find("claude:work").unwrap_err().contains("Several"));
        assert_eq!(find("claude:/x/work").unwrap()["profile"], "/x/work");
        assert_eq!(
            find("claude:own@mill=opus").unwrap(),
            json!({"agent":"Claude Code","profile":"/m/.claude-own","machine":"mill","model":"opus"})
        );
        assert!(
            find("claude:own")
                .unwrap_err()
                .ends_with("only: default, work, work.")
        );
        assert!(find("claude:own@barn").unwrap_err().contains("barn"));
    }
    #[test]
    fn a_goal_is_kept_alive_from_a_terminal() {
        let times = ["15m", "6h", "1d"].map(|t| minutes(t).unwrap());
        assert_eq!(times, [15, 360, 1440]);
        for bad in ["", "m", "5", "0h", "-1h", "1w", "1.5h"] {
            assert!(minutes(bad).is_err(), "{bad}")
        }
        let of = |line: &[&str], old: &Value| watch(&args(line).unwrap(), old);
        let none = &Value::Null;
        let line = [
            "new", "T", "--aim", "Clear", "--test", "make", "--taste", "Calm",
        ];
        let all = json!({"minutes":0,"task":"","aims":[{"command":"make","live":false},
            {"text":"Clear"},{"text":"Calm","taste":true}]});
        assert_eq!(of(&line, none).unwrap(), all);
        // Only the time is new.
        let later = of(&["aims", "x", "--every", "6h"], &all).unwrap();
        assert_eq!(
            (&later["minutes"], &later["aims"]),
            (&json!(360), &all["aims"])
        );
        assert_eq!(of(&["aims", "x", "--every", "never"], &later).unwrap(), all);
        assert_eq!(
            of(&["aims", "x", "--aim", "A"], &later).unwrap()["minutes"],
            360
        );
        assert_eq!(
            of(&["new", "T", "--repeat", "Read"], none).unwrap(),
            json!({"minutes":1440,"aims":[],"task":"Read"})
        );
        assert!(of(&["new", "T"], none).unwrap().is_null());
        for bad in [
            &["new", "T", "--every", "1h"][..],
            &["new", "T", "--after-merge"],
            &["new", "T", "--repeat", "a", "--aim", "b"],
        ] {
            assert!(of(bad, none).is_err())
        }
        let g = |state: &str, minutes, finished| {
            json!({"state":"active","finished":finished,"counts":{"done":1},"total":1,
                "watch":{"state":state,"minutes":minutes}})
        };
        let code = |g: &Value| verdict(g).map(|v| v.0);
        assert_eq!(code(&g("holds", 60, true)), Some(0));
        assert_eq!(code(&g("holds", 0, true)), Some(0));
        assert_eq!(code(&g("stuck", 60, false)), Some(2));
        assert_eq!(code(&g("ask", 0, false)), Some(2));
        // The test is about to come.
        assert_eq!(code(&g("", 0, false)), None);
        assert_eq!(doing(&g("holds", 60, true)), "all aims met");
    }
    #[test]
    fn the_human_says_what_is_missing() {
        let w = json!({"aims":[{"text":"a"},{"text":"b","taste":true},{"text":"c","taste":true}],
            "results":[{"aim":1,"met":true}]});
        assert_eq!(asked(&w), [2]);
        assert_eq!(
            lacks("Too: loud", &[2]).unwrap(),
            json!({"aim":2,"text":"Too: loud"})
        );
        assert_eq!(
            lacks("3: loud", &[1, 2]).unwrap(),
            json!({"aim":2,"text":"loud"})
        );
        assert!(lacks("loud", &[1, 2]).is_err() && lacks("1: x", &[1, 2]).is_err());
    }
    #[test]
    fn a_new_goal_has_the_defaults_of_the_dialog() {
        let settings = json!({"profiles":["","/h/.claude-work"]});
        let make = |line: &[&str]| {
            let line: Vec<_> = ["new", "Ship"].iter().chain(line).copied().collect();
            new_goal(
                &args(&line).unwrap(),
                "B",
                Path::new("/w"),
                &settings,
                &Value::Null,
            )
        };
        assert_eq!(
            make(&[]).unwrap(),
            json!({"title":"Ship","brief":"B","cwd":"/w","write":false,"review":true,"maxAgents":4,
                "runners":[{"agent":"Codex"},{"agent":"Claude Code","profile":""}],
                "check":"","commands":[],"mode":"ask","budget":200,
                "plan":true,"trust":false,"watch":null,"vision":"","labels":[],"tasks":[]})
        );
        let v = make(&[
            "--with",
            "codex",
            "--task",
            "One\nAll of it",
            "--mode",
            "start",
            "--allow",
            "a",
            "--allow",
            "b",
        ])
        .unwrap();
        assert_eq!((&v["review"], &v["plan"]), (&json!(false), &json!(false)));
        assert_eq!(v["tasks"], json!([{"title":"One","brief":"All of it"}]));
        assert_eq!(v["commands"], json!(["a", "b"]));
        assert_eq!(v["mode"], "start");
        let v = make(&[
            "--with",
            "codex",
            "--review",
            "--plan",
            "--task",
            &"x".repeat(200),
            "--mode=decide",
        ])
        .unwrap();
        assert_eq!(
            (&v["review"], &v["plan"], &v["mode"]),
            (&json!(true), &json!(true), &json!("decide"))
        );
        assert_eq!(
            v["tasks"][0]["title"].as_str().unwrap().chars().count(),
            160
        );
        assert_eq!(v["tasks"][0]["brief"], "x".repeat(200));
        assert_eq!(make(&["--no-review"]).unwrap()["review"], false);
        for bad in [
            &["--mode", "x"][..],
            &["--review", "--no-review"],
            &["--agents", "x"],
            &["--limit", "-1"],
            &["--with", "x"],
        ] {
            assert!(make(bad).is_err(), "{bad:?}")
        }
    }
    #[test]
    fn items_come_from_lines_and_files() {
        let make = |line: &[&str], items: &str, files: Value| {
            let line: Vec<_> = ["new", "Ship"].iter().chain(line).copied().collect();
            new_each(&args(&line).unwrap(), items, &files)
        };
        assert_eq!(
            make(&["--task", "x"], "", Value::Null).unwrap(),
            Value::Null
        );
        let each = ["--each", "Fix {item}", "--items", "-", "--files", "*"];
        assert_eq!(
            make(&each, " a \n\nb\n", json!({"files":["c"],"more":false})).unwrap(),
            json!({"task":"Fix {item}","items":["a","b","c"],"tryFirst":null})
        );
        for (flag, first) in [("--try-first", true), ("--all-at-once", false)] {
            let line = [&each[..], &[flag]].concat();
            assert_eq!(make(&line, "a", Value::Null).unwrap()["tryFirst"], first)
        }
        assert!(make(&each, "\n", json!({"files":[]})).is_err());
        let part = json!({"files":["b"],"more":true,"text":"Files may be missing."});
        assert_eq!(
            make(&each, "a", part).unwrap_err(),
            "The list is not complete. Files may be missing."
        );
        assert!(make(&each[..2], "", Value::Null).is_err());
        assert!(make(&["--items", "-"], "a", Value::Null).is_err());
        assert!(
            make(
                &[&each[..], &["--try-first", "--all-at-once"]].concat(),
                "a",
                Value::Null
            )
            .is_err()
        );
        let line: Vec<_> = ["new", "Ship"].iter().chain(&each).copied().collect();
        let v = new_goal(
            &args(&line).unwrap(),
            "",
            Path::new("/w"),
            &Value::Null,
            &Value::Null,
        );
        assert_eq!(v.unwrap()["plan"], false);
    }
    #[test]
    fn an_id_may_be_short() {
        let find =
            |start: &str| full_id(start, ["abc1", "abd2", "ab"].iter().map(|s| s.to_string()));
        assert_eq!(find("abc").unwrap(), "abc1");
        assert_eq!(find("ab").unwrap(), "ab");
        assert_eq!(find("a").unwrap_err(), "a could be abc1 or abd2 or ab.");
        assert!(find("x").is_err() && find("").is_err());
    }
    #[test]
    fn waiting_ends_for_a_reason() {
        let end = |state: &str, finished: bool, counts: Value| {
            verdict(&json!({"state":state,"finished":finished,"counts":counts}))
                .map(|(code, _)| code)
        };
        assert_eq!(end("active", true, json!({"done":1})), Some(0));
        assert_eq!(end("done", false, json!({"failed":1})), Some(0));
        assert_eq!(end("suggested", false, json!({"todo":1})), Some(2));
        for key in ["asking", "failed", "proposed"] {
            assert_eq!(
                end("active", false, json!({key:1,"running":1})),
                Some(2),
                "{key}"
            )
        }
        let trial = |trying| {
            let g = json!({"state":"active","finished":false,"rest":7,"trying":trying,
                "counts":{"proposed":7,"running":trying,"done":3-trying}});
            verdict(&g).map(|(code, _)| code)
        };
        assert_eq!((trial(1), trial(0)), (None, Some(2)));
        assert_eq!(end("active", false, json!({"todo":1})), None);
        assert_eq!(end("active", false, json!({"checking":1})), None);
        assert_eq!(end("paused", false, json!({"todo":1,"running":1})), None);
        assert_eq!(end("paused", false, json!({"todo":1})), Some(2));
        assert_eq!(end("active", false, json!({"cancelled":1})), Some(2));
        let stuck =
            |why| json!({"state":"active","finished":false,"counts":{"todo":1},"stuck":why});
        assert_eq!(verdict(&stuck("")), None);
        assert_eq!(verdict(&stuck("mill was removed")).unwrap().0, 2);
    }
    #[test]
    fn agents_cannot_control_the_terminal() {
        assert_eq!(
            s(&json!({"a":"x\u{1b}[2Jy\r\n\tz\u{9b}"}), "a"),
            "x[2Jy\n\tz"
        );
        assert_eq!(short("a  b\nc", 9), "a b c");
        assert_eq!(short("éééé", 3), "éé…");
        assert_eq!(
            table(&[
                vec!["é".into(), "b".into()],
                vec!["ccc".into(), String::new()]
            ]),
            "é    b\nccc\n"
        );
    }
    #[test]
    fn the_text_for_agents_is_short() {
        assert!(AGENTS.lines().count() <= 40);
        for word in [
            "goal new",
            "goal wait",
            "goal show",
            "goal task",
            "exits with 2",
        ] {
            assert!(AGENTS.contains(word), "{word}")
        }
    }
}
