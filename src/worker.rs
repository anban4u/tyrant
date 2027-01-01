use crate::{
    agents, connect,
    goals::{
        Found, GONE, Landing, Look, Outcome, Running, Seen, Start, Status, Store, Sweep, Task, now,
        parse_report,
    },
    host,
    library::{Library, private},
    machine,
    tree::{GIT_ENV, Merge, Trees},
    usage::{self, History},
};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, RwLock,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// A check that takes longer has failed.
const CHECK_TIME: Duration = Duration::from_secs(20 * 60);
/// How long an agent has to end once it is told to.
const GRACE: Duration = Duration::from_secs(10);
/// A wrapper that says nothing for so long will not start.
const LATE: Duration = Duration::from_secs(30);
/// How long nothing starts here after an agent could not be started. It doubles each time.
const REST: Duration = Duration::from_secs(30);
const LONGEST_REST: Duration = Duration::from_secs(600);
/// How long an account that was looked up is taken as known.
const SIGN_INS: Duration = Duration::from_secs(10 * 60);
const DAY: Duration = Duration::from_secs(24 * 3600);
/// Run directories of a goal go this many days after it is done.
const KEEP_DAYS: i64 = 30;
/// An agent that is silent for fewer minutes is only thinking.
const QUIET: u64 = 10;
/// Claude Code then ignores what the project itself wants it to run or allow.
const OWN_SETTINGS: [&str; 3] = ["--setting-sources", "user", "--strict-mcp-config"];
/// Plugins that bring a workflow of their own. They would have an agent ask, plan and hand out work,
/// which Tyrant does. The human's own sessions keep them.
const PLUGINS: &str = r#"{"enabledPlugins":{"superpowers@claude-plugins-official":false,"superpowers@superpowers-marketplace":false}}"#;
/// What a reviewer in Claude Code may run to see the change.
const LOOK: [&str; 3] = ["git diff", "git log", "git show"];

/// Rename into place, so a reader never sees half a file.
fn publish(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    fs::write(&tmp, text)?;
    fs::rename(tmp, dir.join(name))
}
pub fn number(dir: &Path, name: &str) -> Option<i32> {
    fs::read_to_string(dir.join(name)).ok()?.trim().parse().ok()
}

/// `tyrant worker --run DIR`: run one agent to its end, independent of the server.
pub fn run(dir: &Path) -> Result<()> {
    // The agent runs in another directory, so its output path must be absolute.
    let dir = dir.canonicalize()?;
    publish(&dir, "wpid", &std::process::id().to_string())?;
    let code = agent(&dir).unwrap_or(-1);
    Ok(publish(&dir, "exit", &code.to_string())?)
}
fn agent(dir: &Path) -> Result<i32> {
    let spec: Value = serde_json::from_slice(&fs::read(dir.join("spec.json"))?)?;
    let get = |key: &str| spec[key].as_str().unwrap_or("");
    let write = spec["write"] == true;
    let trees: Option<Trees> = serde_json::from_value(spec["trees"].clone())?;
    let kind = get("kind");
    let mut prompt = get("prompt").to_owned();
    // On another machine every run has its own worktree, from the branch of the goal or of the
    // work under review.
    let from = get("from");
    let seen = if from.is_empty() { get("place") } else { from };
    let sees = kind == "review" && trees.as_ref().is_some_and(|t| t.goal != seen);
    if let Some(trees) = &trees {
        let place = get("place");
        let runs = dir.parent().unwrap_or(dir);
        let made = match kind {
            _ if !from.is_empty() => trees.copy(place, from),
            "review" if sees => trees.open(place).and_then(|()| save(runs, trees, place)),
            "work" => trees.prepare().and_then(|()| trees.add(place)),
            _ => trees.prepare(),
        };
        if let Err(e) = made {
            fs::write(dir.join("err.txt"), e)?;
            return Ok(-1);
        }
        if sees {
            let at = prompt.rfind("\n## Your task (").unwrap_or(prompt.len());
            prompt.insert_str(at, &change(trees, place))
        }
    }
    let mut cmd;
    if get("agent") == "Codex" {
        cmd = agents::command("codex");
        let sandbox = if write {
            "workspace-write"
        } else {
            "read-only"
        };
        cmd.args(["exec", "--json", "--skip-git-repo-check", "-s", sandbox])
            .args(["-C", get("cwd"), "-o"])
            .arg(dir.join("last.txt"));
        if !get("model").is_empty() {
            cmd.args(["-m", get("model")]);
        }
        cmd.arg("-");
    } else {
        cmd = agents::command("claude");
        connect::claude_env(&mut cmd, get("profile"));
        let mode = if write { "acceptEdits" } else { "plan" };
        cmd.args(["-p", "--output-format", "stream-json", "--verbose"])
            .args(["--permission-mode", mode, "--permission-prompts", "none"])
            .args([if kind == "follow-up" {
                "--resume"
            } else {
                "--session-id"
            }])
            .arg(get("session"));
        if !get("model").is_empty() {
            cmd.args(["--model", get("model")]);
        }
        // What other agents wrote is never trusted, and a reviewer trusts nothing.
        let trust = spec["trust"] == true && !matches!(kind, "review" | "judge");
        if !trust || trees.as_ref().is_some_and(|t| !t.plain(get("place"))) {
            cmd.args(OWN_SETTINGS);
        }
        if !matches!(kind, "turn" | "follow-up") {
            cmd.args(["--settings", PLUGINS]);
        }
        let look = if sees || kind == "judge" {
            &LOOK[..]
        } else {
            &[]
        };
        let own = spec["commands"].as_array().into_iter().flatten();
        let allowed: Vec<_> = look
            .iter()
            .copied()
            .chain(own.filter_map(Value::as_str))
            .map(crate::permit::rule)
            // To go on from the work of an earlier attempt, in its own copy. Nothing may follow it.
            .chain((kind == "work" && write && trees.is_some()).then(|| "Bash(git apply)".into()))
            .collect();
        if !allowed.is_empty() {
            cmd.arg("--allowedTools").args(allowed);
        }
    }
    for key in GIT_ENV {
        cmd.env_remove(key);
    }
    let stop = || dir.join("stop").exists();
    if stop() {
        return Ok(-1);
    }
    let program = cmd.get_program().to_string_lossy().into_owned();
    if !matches!(kind, "turn" | "follow-up") {
        // `tyrant goal` tells its callers apart by this.
        cmd.env("TYRANT_RUN", dir.file_name().unwrap_or_default());
    }
    let child = cmd
        .current_dir(get("cwd"))
        .stdout(File::create(dir.join("out.jsonl"))?)
        .stderr(File::create(dir.join("err.txt"))?)
        // It can be stopped with everything it started, and this process is left to tell.
        .process_group(0)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        // The same error as for a program that is missing, but it is about this task.
        Err(_) if !Path::new(get("cwd")).is_dir() => {
            fs::write(
                dir.join("err.txt"),
                format!("There is no folder {}", get("cwd")),
            )?;
            return Ok(-1);
        }
        Err(e) => {
            let why = match e.kind() {
                io::ErrorKind::NotFound => format!("{program} was not found"),
                _ => format!("{program} could not be started: {e}"),
            };
            publish(dir, "absent", &why)?;
            return Ok(-1);
        }
    };
    let saved = publish(dir, "pid", &child.id().to_string());
    // An agent that exits early closes the pipe. Its exit code tells the rest. One that does not
    // read must not hold up its end.
    let mut input = child.stdin.take().unwrap();
    thread::spawn(move || input.write_all(prompt.as_bytes()));
    let hours = spec["hours"].as_f64().unwrap_or(6.);
    let (status, stopped) = guard(
        &mut child,
        Duration::from_secs_f64(hours * 3600.),
        GRACE,
        stop,
    )?;
    if stopped && !stop() {
        let s = if hours == 1. { "" } else { "s" };
        let text = format!("The agent ran for more than {hours} hour{s}.");
        publish(dir, "late", &text)?
    }
    saved?;
    let code = status.code().unwrap_or(-1);
    if kind == "work" && write {
        // From here on the agent's process id may belong to someone else.
        let _ = fs::remove_file(dir.join("pid"));
        if let Err(e) = conclude(dir, &spec, trees.as_ref(), code) {
            let mut log = File::options().append(true).open(dir.join("err.txt"))?;
            write!(log, "\n{e}")?
        }
    }
    Ok(code)
}
/// Commit what an agent did, then run the check. In this order, so files of the check stay out.
fn conclude(dir: &Path, spec: &Value, trees: Option<&Trees>, code: i32) -> Result<()> {
    let end = outcome(dir, code);
    let sound = end.limited.is_none() && end.fault.is_none();
    let done = sound && parse_report(&end.text, end.ok).status == Status::Done;
    if let Some(trees) = trees {
        commit(dir, spec, trees, done)?
    }
    let check = spec["check"].as_str().unwrap_or("");
    let stop = dir.join("stop");
    if done && !check.is_empty() && !stop.exists() && !dir.join("fault").exists() {
        let cwd = Path::new(spec["cwd"].as_str().unwrap_or(""));
        let log = dir.join("check.txt");
        let code = run_check(cwd, check, &log, None, CHECK_TIME, || stop.exists())?;
        publish(dir, "check", &code.to_string())?
    }
    Ok(())
}
/// Commit the work of a run to its branch, once. Unfinished work is kept there for the next attempt.
fn commit(dir: &Path, spec: &Value, trees: &Trees, done: bool) -> Result<()> {
    let run = spec["place"].as_str().unwrap_or("");
    let mut message = spec["commit"].as_str().unwrap_or("Work").to_owned();
    if !done {
        let at = message.find("\n\n").unwrap_or(message.len());
        message.insert_str(at, " (unfinished)")
    }
    let nested = trees.save(run, &message)?.join(", ");
    if !nested.is_empty() {
        let place = trees.root(run);
        let text = format!(
            "Your work contains its own Git repository in {nested}. Remove its .git folder. The files of that attempt are still in {}.",
            place.display()
        );
        publish(dir, "fault", &text)?
    }
    Ok(publish(dir, "commit", "")?)
}
/// The same for a run whose wrapper did not get to it. False if there was nothing to do.
pub fn rescue(runs: &Path, trees: &Trees, run: &str) -> Result<bool> {
    let dir = runs.join(run);
    if dir.join("commit").exists() || !trees.root(run).join(".git").exists() {
        return Ok(false);
    }
    let spec = serde_json::from_slice(&fs::read(dir.join("spec.json"))?)?;
    commit(&dir, &spec, trees, false)?;
    Ok(true)
}
/// The same for what the human did since in a copy that they took over.
pub fn keep_up(runs: &Path, trees: &Trees, run: &str) -> Result<()> {
    let done = runs.join(run).join("commit");
    let _ = fs::remove_file(&done);
    rescue(runs, trees, run)?;
    // There may be more.
    let _ = fs::remove_file(&done);
    Ok(())
}
/// Stop a run and wait for its end, as someone else goes on with it. Returns its conversation.
pub fn hand_over(dir: &Path) -> Result<String> {
    insist(dir, GRACE + Duration::from_secs(5));
    let begin = Instant::now();
    while going(dir, 0) {
        if begin.elapsed() > Duration::from_secs(10) {
            return Err("The agent does not stop. Try again.".into());
        }
        thread::sleep(Duration::from_millis(50))
    }
    Ok(session(dir))
}
/// The conversation of a run, also while it goes on.
pub fn session(dir: &Path) -> String {
    outcome(dir, -1).session
}
/// The same before anybody looks at the work.
fn save(runs: &Path, trees: &Trees, run: &str) -> std::result::Result<(), String> {
    let saved = rescue(runs, trees, run).map(drop);
    saved.map_err(|e| format!("The work could not be saved. {e}"))
}
/// What a reviewer reads about the work in its worktree.
fn change(trees: &Trees, run: &str) -> String {
    let base = trees.branch(&trees.goal);
    let diff = trees.run_diff(run, 20_000);
    if diff
        .as_ref()
        .is_ok_and(|d| d.stat.is_empty() && d.text.is_empty())
    {
        return "\n## The change\n\nThe agent changed no files.\n".into();
    }
    let mut out = format!(
        "\n## The change\n\nThe change is on this branch. See it with: git diff {base}...HEAD\nTyrant committed it for the agent. Work of other tasks may be missing here: it is merged and checked again when this lands. Judge only this change.\n"
    );
    if let Ok(d) = diff {
        let end = if d.clipped { "\n…" } else { "" };
        out += &format!("\n````diff\n{}\n\n{}{end}\n````\n", d.stat, d.text)
    }
    out
}

/// When this process started, which tells it from a later one with the same id.
fn since(pid: i32) -> Option<String> {
    let out = Command::new("/bin/ps")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}
/// False if there is no such process, or group for a negative number.
fn signal(name: &str, pid: i32) -> bool {
    let kill = Command::new("/bin/kill")
        .args([name, "--", &pid.to_string()])
        .stderr(Stdio::null())
        .status();
    kill.is_ok_and(|s| s.success())
}
/// Wait for a child that leads its own process group. At the time limit, or once `stop` says so, the
/// group is told to end, and whatever is left of it after `grace` is killed. The answer says whether
/// that was necessary.
fn guard(
    child: &mut Child,
    limit: Duration,
    grace: Duration,
    stop: impl Fn() -> bool,
) -> io::Result<(ExitStatus, bool)> {
    let group = -(child.id() as i32);
    let begin = Instant::now();
    let mut told: Option<Instant> = None;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        match told {
            None if begin.elapsed() > limit || stop() => {
                signal("-TERM", group);
                told = Some(Instant::now())
            }
            Some(at) if at.elapsed() > grace => {
                signal("-KILL", group);
            }
            _ => (),
        }
        thread::sleep(Duration::from_millis(50))
    };
    let Some(told) = told else {
        return Ok((status, false));
    };
    while told.elapsed() < grace && signal("-0", group) {
        thread::sleep(Duration::from_millis(50))
    }
    signal("-KILL", group);
    Ok((status, true))
}
/// Run a shell command in its own process group and return its exit code. The group is stopped at
/// the time limit, or once `stop` says so. `mark` remembers the process beyond this one's end.
fn run_check(
    cwd: &Path,
    command: &str,
    log: &Path,
    mark: Option<&Path>,
    limit: Duration,
    stop: impl Fn() -> bool,
) -> Result<i32> {
    let mut out = File::create(log)?;
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", command])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out.try_clone()?)
        .process_group(0);
    for key in GIT_ENV {
        cmd.env_remove(key);
    }
    let mut child = cmd.spawn()?;
    let pid = child.id() as i32;
    if let Some(path) = mark {
        fs::write(path, format!("{pid}\n{}", since(pid).unwrap_or_default()))?
    }
    let begin = Instant::now();
    let (status, stopped) = guard(&mut child, limit, Duration::from_secs(2), stop)?;
    if let Some(path) = mark {
        let _ = fs::remove_file(path);
    }
    if !stopped {
        return Ok(status.code().unwrap_or(-1));
    }
    writeln!(
        out,
        "\nStopped after {} seconds.",
        begin.elapsed().as_secs()
    )?;
    Ok(-1)
}
/// Stop the check that a server left behind when it ended during a landing.
fn stop_orphan(mark: &Path) {
    let Ok(text) = fs::read_to_string(mark) else {
        return;
    };
    if let Some((pid, begin)) = text.split_once('\n')
        && let Some(pid) = pid.parse().ok().filter(|p| *p > 1)
        && since(pid).is_some_and(|now| now == begin)
    {
        signal("-KILL", -pid);
    }
    let _ = fs::remove_file(mark);
}
/// The last `max` characters of a log.
fn tail(path: &Path, max: usize) -> String {
    let log = part(path, true, 4 * max as u64);
    let log = log.trim();
    let skip = log.chars().count().saturating_sub(max);
    log.chars().skip(skip).collect()
}

/// The command line of each of these processes that exists. None when `ps` gave no answer.
/// Paths are absolute, because the PATH is set up for agents and not for system tools.
fn commands(pids: &[i32]) -> Option<HashMap<i32, String>> {
    let list: Vec<_> = pids
        .iter()
        .filter(|p| **p > 0)
        .map(i32::to_string)
        .collect();
    if list.is_empty() {
        return Some(HashMap::new());
    }
    let out = Command::new("/bin/ps")
        .args(["-ww", "-o", "pid=,command=", "-p", &list.join(",")])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    // One id that `ps` refuses hides all the others. A process that is just gone prints nothing.
    if !out.stderr.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let rows = text.lines().filter_map(|l| {
        let (pid, command) = l.trim_start().split_once(' ')?;
        Some((pid.parse().ok()?, command.trim().to_owned()))
    });
    Some(rows.collect())
}
/// Process ids are reused. Only a worker for exactly this run directory counts as this run.
fn is_worker(command: &str, run: &str) -> bool {
    command
        .strip_suffix(run)
        .is_some_and(|c| c.ends_with('/') && c.contains(" worker --run "))
}
/// Ask a cancelled run to stop. Its wrapper looks for the file all the time and ends the agent.
pub fn stop(dir: PathBuf) {
    thread::spawn(move || insist(&dir, GRACE + Duration::from_secs(5)));
}
/// The same, and kill the agent if its wrapper did not do so in time.
fn insist(dir: &Path, limit: Duration) {
    let run = dir.file_name().unwrap_or_default().to_string_lossy();
    let stop = dir.join("stop");
    let begin = Instant::now();
    loop {
        // The directory may be a moment away.
        if !stop.exists() {
            let _ = fs::write(&stop, "");
        }
        if dir.join("exit").exists() {
            return;
        }
        if begin.elapsed() > limit {
            break;
        }
        thread::sleep(Duration::from_millis(100))
    }
    // The agent has this process id only as long as its wrapper is there to wait for it.
    let known = |wrapper: &i32| {
        commands(&[*wrapper])
            .and_then(|found| Some(is_worker(found.get(wrapper)?, &run)))
            .unwrap_or(false)
    };
    if number(dir, "wpid").filter(known).is_some()
        && let Some(pid) = number(dir, "pid").filter(|p| *p > 1)
        && !signal("-KILL", -pid)
    {
        signal("-KILL", pid);
    }
}
/// For how many minutes a run has said nothing. 0 while that means nothing.
pub fn quiet(dir: &Path) -> u64 {
    let age = |name| {
        let changed = dir.join(name).metadata().and_then(|m| m.modified());
        changed.ok()?.elapsed().ok()
    };
    let all = ["out.jsonl", "err.txt", "check.txt"].into_iter();
    let least = all.filter_map(age).min().unwrap_or_default();
    Some(least.as_secs() / 60)
        .filter(|m| *m >= QUIET)
        .unwrap_or(0)
}

/// What has become of a run.
#[derive(Debug, PartialEq)]
pub enum Life {
    /// There is no such run.
    Unknown,
    Running,
    /// It ended without a word.
    Gone,
    Over(Box<Outcome>),
}
/// Look at these runs, which another process may have started.
pub fn look(runs: &Path, names: &[String]) -> Vec<Life> {
    let dirs: Vec<_> = names.iter().map(|n| runs.join(n)).collect();
    let over = |dir: &Path| {
        let code = || number(dir, "exit").unwrap_or(-1);
        dir.join("exit")
            .exists()
            .then(|| Life::Over(Box::new(outcome(dir, code()))))
    };
    let wrapper = |dir: &PathBuf| number(dir, "wpid");
    let going = dirs.iter().filter(|d| !d.join("exit").exists());
    let found = commands(&going.filter_map(wrapper).collect::<Vec<_>>());
    let life = |(dir, name): (&PathBuf, &String)| {
        if !dir.exists() {
            return Life::Unknown;
        }
        let alive = match (wrapper(dir), &found) {
            (Some(pid), Some(all)) => all.get(&pid).is_some_and(|c| is_worker(c, name)),
            (Some(_), None) => true,
            // Its wrapper may be about to start.
            (None, _) => dir
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|t| t < LATE)),
        };
        // The exit code is written before the wrapper ends, so now it is there or never will be.
        over(dir).unwrap_or(if alive { Life::Running } else { Life::Gone })
    };
    dirs.iter().zip(names).map(life).collect()
}

/// Why a run does not count, whatever its agent says.
pub fn fault(dir: &Path) -> Option<String> {
    let files = ["late", "fault"].map(|name| fs::read_to_string(dir.join(name)).ok());
    let all: Vec<_> = files.into_iter().flatten().collect();
    (!all.is_empty()).then(|| all.join("\n"))
}
/// Read what a finished run left behind.
fn outcome(dir: &Path, code: i32) -> Outcome {
    let spec: Value = fs::read(dir.join("spec.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let out = dir.join("out.jsonl");
    // Threads and limits are announced first, so a long log has them outside the tail.
    let first = part(&out, false, 64 * 1024);
    let last = part(&out, true, 2 * 1024 * 1024);
    let mut end = Outcome {
        ok: code == 0,
        ..Default::default()
    };
    if spec["agent"] == "Codex" {
        end.session = values(&first)
            .chain(values(&last))
            .filter_map(|v| v["thread_id"].as_str().map(str::to_owned))
            .find(|s| agents::safe_id(s))
            .unwrap_or_default();
        end.text = part(&dir.join("last.txt"), true, 2 * 1024 * 1024);
        let mut other = String::new();
        for v in values(&last) {
            let (slot, message) = match v["type"].as_str() {
                Some("turn.failed") => (&mut end.error, &v["error"]["message"]),
                Some("error") => (&mut other, &v["message"]),
                _ => continue,
            };
            if let Some(m) = message.as_str() {
                *slot = m.trim().into()
            }
        }
        if end.error.is_empty() {
            end.error = other
        }
        let error = end.error.to_lowercase();
        let limited = error.contains("usage limit") || error.contains("rate limit");
        end.limited = limited.then_some(0);
    } else {
        let (mut result, mut said) = (None, String::new());
        let mut history = History::default();
        for v in values(&first).chain(values(&last)) {
            if v["type"] == "system" && v["subtype"] == "init" {
                end.model = v["model"].as_str().unwrap_or("").into()
            }
            if v["type"] == "rate_limit_event" {
                history.claude_event(&v);
                let rate = &v["rate_limit_info"];
                end.limited = (rate["status"] == "rejected")
                    .then(|| rate["resetsAt"].as_i64().unwrap_or(0).saturating_mul(1000))
            }
        }
        end.windows = history.windows;
        for v in values(&last) {
            if v["type"] == "result" {
                result = v["result"].as_str().map(str::to_owned);
                end.ok = code == 0 && v["is_error"] != true;
                end.error = match &result {
                    Some(s) if v["is_error"] == true => s.trim().into(),
                    _ => String::new(),
                };
                let allowed: Vec<String> =
                    serde_json::from_value(spec["commands"].clone()).unwrap_or_default();
                end.denied = crate::permit::asks(&v["permission_denials"], &allowed);
                if v["api_error_status"] == 429 {
                    end.limited = end.limited.or(Some(0))
                }
            }
            if v["type"] == "assistant" {
                let parts = v["message"]["content"].as_array().into_iter().flatten();
                let text = parts
                    .filter(|x| x["type"] == "text")
                    .filter_map(|x| x["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    said = text
                }
            }
        }
        end.session = spec["session"].as_str().unwrap_or("").into();
        end.text = result.unwrap_or(said)
    }
    end.absent = fs::read_to_string(dir.join("absent")).ok();
    if end.ok || !parse_report(&end.text, false).unreported {
        end.limited = None
    }
    if end.error.is_empty() {
        end.error = tail(&dir.join("err.txt"), 300)
    }
    end.fault = fault(dir);
    if dir.join("late").exists() {
        end.limited = None
    }
    let place = serde_json::from_value::<Option<Trees>>(spec["trees"].clone());
    if let (Ok(Some(trees)), "work") = (place, spec["kind"].as_str().unwrap_or("")) {
        end.kept = trees.kept(spec["place"].as_str().unwrap_or(""))
    }
    let checked = spec["check"].as_str().is_some_and(|c| !c.is_empty());
    if checked && end.fault.is_none() && parse_report(&end.text, end.ok).status == Status::Done {
        end.check = match number(dir, "check") {
            Some(0) => None,
            Some(n) => Some(format!(
                "The check failed (exit {n}): {}",
                tail(&dir.join("check.txt"), 1500)
            )),
            None => Some(format!("The check did not run. {}", end.error)),
        }
    }
    end
}
fn values(text: &str) -> impl Iterator<Item = Value> {
    text.lines().filter_map(|l| serde_json::from_str(l).ok())
}
/// Up to `max` bytes from the start or the end of a file. Empty if it cannot be read.
fn part(path: &Path, end: bool, max: u64) -> String {
    let read = || -> io::Result<Vec<u8>> {
        let mut file = File::open(path)?;
        if end {
            let start = file.metadata()?.len().saturating_sub(max);
            file.seek(SeekFrom::Start(start))?;
        }
        let mut bytes = vec![];
        file.take(max).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    String::from_utf8_lossy(&read().unwrap_or_default()).into()
}

/// Codex names no limits while it works, so ask for those on this computer: when an active goal uses it, and at once
/// after a run hit one. The answer takes seconds, so this has its own thread.
pub fn watch_codex(store: &Store, hits: &Receiver<()>) {
    let mut asked: Option<Instant> = None;
    loop {
        match hits.recv_timeout(Duration::from_secs(2)) {
            // One answer covers every run that hit the limit by now.
            Ok(()) => while hits.try_recv().is_ok() {},
            Err(RecvTimeoutError::Disconnected) => return,
            // An account that does not answer is asked as rarely as one that does.
            Err(RecvTimeoutError::Timeout)
                if asked.is_some_and(|t| t.elapsed() < Duration::from_secs(300))
                    || !store.codex_due("").unwrap_or(false) =>
            {
                continue;
            }
            Err(RecvTimeoutError::Timeout) => (),
        }
        asked = Some(Instant::now());
        if let Err(e) = store.learn("", "Codex", "", &usage::codex_limits()) {
            eprintln!("Codex limits: {e}")
        }
    }
}

/// Keep track of the accounts on this computer, once there are other machines to compare them with.
pub fn watch_sign_ins(store: &Store, profiles: &[String]) {
    let mut last: Option<Instant> = None;
    loop {
        if last.is_none_or(|at| at.elapsed() > SIGN_INS)
            && store.contacts().is_ok_and(|all| !all.is_empty())
        {
            let claude = if host::on_path("claude") {
                profiles
            } else {
                &[]
            };
            store.sign(host::identities(host::on_path("codex"), claude));
            last = Some(Instant::now())
        }
        thread::sleep(Duration::from_secs(1))
    }
}
/// Learn Claude's limits from the interactive sessions of the human, whose status lines store them.
pub fn watch_claude(store: &Store, dir: &Path, lib: &RwLock<Library>) {
    let mut seen = HashMap::new();
    loop {
        if lib.read().unwrap().scanning {
            thread::sleep(Duration::from_secs(1));
            continue;
        }
        if let Err(e) = learn_claude(store, dir, lib, &mut seen) {
            eprintln!("Claude limits: {e}")
        }
        thread::sleep(Duration::from_secs(30))
    }
}
fn learn_claude(
    store: &Store,
    dir: &Path,
    lib: &RwLock<Library>,
    seen: &mut HashMap<String, SystemTime>,
) -> Result<()> {
    let profile = |id: &str| {
        let lib = lib.read().unwrap();
        let s = lib.sessions.get(&format!("Local:Claude Code:{id}"))?;
        Some(s.profile.clone())
    };
    for (at, profile, windows) in usage::captured(dir, seen, profile) {
        store.learn_from("", "Claude Code", &profile, &windows, at)?
    }
    Ok(())
}

/// Land the finished work of one goal, one task after the other, and tidy its worktrees. A check
/// may take long, so each goal has its own thread. All of it can be interrupted and done again.
fn keep(store: &Store, runs: &Path, id: &str) -> Result<()> {
    loop {
        let next = store.landing(id)?;
        if let Some(l) = &next {
            land(store, runs, l)?
        }
        if let Some(s) = store.sweep(id)? {
            tidy(store, runs, &s)?
        }
        if next.is_none() {
            return match store.look(id)? {
                Some(l) => look_at(store, &l),
                None => Ok(()),
            };
        }
    }
}
/// Look at a goal that is kept alive.
fn look_at(store: &Store, l: &Look) -> Result<()> {
    let found = examine(store, l).unwrap_or_else(|e| Found::Error(e.to_string()));
    store.looked(l, &found)
}
fn examine(store: &Store, l: &Look) -> Result<Found> {
    let mut trees = l.trees.clone();
    let mut cwd = trees.repo.clone();
    // Its work is not merged yet.
    let mut ahead = false;
    if l.isolate {
        // What the human has now is what has to hold, and where new work begins.
        let head = trees.renew(&l.base, l.empty)?;
        ahead = head.is_none();
        if ahead && (l.tested || l.watch.aims.is_empty()) {
            return Ok(Found::Unmerged);
        }
        if let Some(head) = head {
            if head != trees.base || !l.empty {
                store.renewed(&trees.goal, &head)?
            }
            trees.base = head
        }
        cwd = trees.work(&trees.goal)
    }
    // What only changes after the merge says nothing before it.
    let aims = l.watch.aims.iter().enumerate();
    let commands: Vec<_> = aims
        .filter(|(_, a)| !a.command.is_empty() && !(ahead && a.live))
        .collect();
    if commands.is_empty() {
        return Ok(Found::Tested(vec![]));
    }
    fs::create_dir_all(&trees.dir)?;
    let mark = trees.dir.join(format!("{}.check", trees.goal));
    stop_orphan(&mark);
    if l.isolate {
        trees.prepare()?
    }
    let log = trees.dir.join(format!("{}.look", trees.goal));
    let stop = || !store.looks(l);
    let mut all = vec![];
    for (aim, a) in commands {
        let code = run_check(&cwd, &a.command, &log, Some(&mark), CHECK_TIME, stop);
        let text = tail(&log, 1500);
        let _ = fs::remove_file(&log);
        if l.isolate {
            trees.settle()?
        }
        let text = match code? {
            0 => String::new(),
            code => format!("Exit {code}. {}", text.trim()),
        };
        all.push(Seen {
            aim,
            met: text.is_empty(),
            text,
        });
        if stop() {
            break;
        }
    }
    Ok(Found::Tested(all))
}
fn land(store: &Store, runs: &Path, l: &Landing) -> Result<()> {
    let result = try_land(store, runs, l);
    if let Err(e) = result {
        store.returned(
            l,
            "failed",
            &format!("The work could not be landed. {e}"),
            true,
        )?
    }
    Ok(())
}
fn try_land(store: &Store, runs: &Path, l: &Landing) -> Result<()> {
    let trees = &l.trees;
    let mark = trees.dir.join(format!("{}.check", trees.goal));
    stop_orphan(&mark);
    rescue(runs, trees, &l.run)?;
    if !l.accepted()
        && let Some(why) = fault(&runs.join(&l.run))
    {
        return store.returned(l, "failed", &why, false);
    }
    // The human accepts whatever there is, also from an attempt before the last one.
    let run = match l.accepted() {
        true => trees.unlanded(l.n, l.starts),
        false => None,
    };
    let run = run.as_ref().unwrap_or(&l.run);
    if trees.tip(run).is_none() && !l.made.is_empty() && !trees.holds(&l.made) {
        return store.returned(l, "failed", GONE, true);
    }
    match trees.merge(run, &format!("{} (#{})", l.title, l.n))? {
        Merge::Landed(commit) => {
            let tip = trees.tip(&trees.goal).filter(|_| !commit.is_empty());
            store.landed(l, &commit, &tip.unwrap_or_default(), || Ok(()))?;
        }
        Merge::Conflict(files) => {
            let (files, branch) = (files.join(", "), trees.branch(run));
            let text = format!(
                "Your work conflicts with work that landed meanwhile, in: {files}. The earlier attempt is on branch {branch}; bring it over to the current state and resolve the conflict."
            );
            store.returned(l, "conflict", &text, false)?
        }
        Merge::Made {
            before,
            after,
            moved,
        } => {
            if (moved || l.check != l.checked) && !l.check.is_empty() {
                let dir = runs.join(&l.run);
                fs::create_dir_all(&dir)?;
                let log = dir.join("landing.txt");
                let cwd = trees.work(&trees.goal);
                let stop = || !store.lands(l);
                let code = run_check(&cwd, &l.check, &log, Some(&mark), CHECK_TIME, stop)?;
                if code != 0 {
                    trees.settle()?;
                    let place = if moved {
                        " on top of work that landed meanwhile"
                    } else {
                        ""
                    };
                    let text = format!(
                        "The check failed{place} (exit {code}): {}",
                        tail(&log, 1500)
                    );
                    return store.returned(l, "check", &text, false);
                }
            }
            let commit = trees.short(&after)?;
            let landed = store.landed(l, &commit, &after, || trees.advance(&before, &after));
            trees.settle()?;
            landed?;
        }
    }
    Ok(())
}
/// Remove the worktrees and branches that no task needs any more. A run that is still ending keeps
/// its own for now, and the goal is looked at again.
fn tidy(store: &Store, runs: &Path, s: &Sweep) -> Result<()> {
    let trees = &s.trees;
    let (places, branches) = match trees.list() {
        Ok(lists) => lists,
        Err(e) => {
            eprintln!("Worktrees of {}: {e}", trees.goal);
            return store.swept(s);
        }
    };
    let tasks: HashMap<i64, _> = s.tasks.iter().map(|t| (t.n, t)).collect();
    let busy = |state: &str| matches!(state, "running" | "checking");
    // Work under review stays, unless the goal is put away and nobody reads it any more.
    let reads = |n| {
        let mut all = s.tasks.iter().filter(|t| t.state == "running");
        all.any(|t| t.target == n)
    };
    let needed = |t: &Task| {
        t.yours() && !s.done
            || busy(&t.state) && (t.state == "running" || t.lands() || !s.discard || reads(t.n))
    };
    // A cancelled run may not have made its worktree yet.
    let here = |t: &&Task| t.runner.as_ref().is_none_or(|r| r.machine.is_empty());
    let stopped = s.tasks.iter().filter(|t| t.untidy());
    let stopped = stopped.filter(here);
    let names: BTreeSet<&String> = places
        .iter()
        .chain(&branches)
        .chain(stopped.map(|t| &t.run).filter(|run| !run.is_empty()))
        .filter(|name| **name != trees.goal)
        .collect();
    let mut wait = false;
    let of = |name: &str| {
        let n: i64 = name.split('-').nth(1)?.parse().ok()?;
        tasks.get(&n)
    };
    let open = |t: &Task| matches!(t.state.as_str(), "todo" | "asking" | "failed");
    // Work that nobody took note of: found here, or from before Tyrant did.
    let mut found = branches
        .iter()
        .any(|name| of(name).is_some_and(|t| open(t) && t.made.is_empty()));
    let mut gone = vec![];
    for name in names {
        let t = of(name);
        let place = t.is_some_and(|t| t.run == **name && needed(t));
        // Work that did not land goes when the task lands or is cancelled, or with the goal if the
        // human said so.
        let branch = t.is_some_and(|t| needed(t) || open(t) && !s.discard);
        if place || branch && !places.contains(name) && !s.done {
            continue;
        }
        if going(&runs.join(name), t.map_or(0, |t| t.updated)) {
            wait = true;
            continue;
        }
        let tidied = (|| {
            if branch {
                found |= rescue(runs, trees, name)?;
                if trees.kept(name) {
                    return Ok(());
                }
            }
            let last = t.filter(|t| t.run == **name && t.state == "done" && places.contains(name));
            let lost = last.map(|_| trees.lost(name)).unwrap_or_default();
            trees.drop_tree(name)?;
            if let Some(t) = last.filter(|_| !lost.is_empty()) {
                store.ignored(&trees.goal, t.n, &lost)?
            }
            // It may hold a task of a goal that is done, or one that says so but never landed.
            let ahead = || trees.tip(name).is_some_and(|tip| !trees.holds(&tip));
            let own = !s.discard && t.is_some_and(|t| t.state == "done" && t.run == **name);
            if !(branch && (!s.done || ahead()) || own && ahead()) {
                trees.drop_branch(name)?
            }
            if let Some(t) = t.filter(|t| t.state == "cancelled" && t.run == **name) {
                gone.push(t.n)
            }
            Result::Ok(())
        })();
        if let Err(e) = tidied {
            eprintln!("Worktree {name}: {e}")
        }
    }
    store.gone(&trees.goal, &gone)?;
    if found {
        store.remember(trees)?
    }
    if s.done || s.delivered {
        // A task may have started since. Its worker waits for the lock, then makes a new worktree.
        let _lock = trees.lock()?;
        let idle = store
            .sweep(&trees.goal)?
            .is_some_and(|s| (s.done || s.delivered) && s.tasks.iter().all(|t| !busy(&t.state)));
        if idle && let Err(e) = trees.drop_tree(&trees.goal) {
            eprintln!("Worktree {}: {e}", trees.goal)
        }
        // This branch was only the snapshot for other machines.
        if idle && s.done && !s.isolate {
            trees.drop_branch(&trees.goal)?
        }
    }
    if wait { Ok(()) } else { store.swept(s) }
}
/// Whether the wrapper of a run is still there, or about to appear.
pub fn going(dir: &Path, updated: i64) -> bool {
    if dir.join("exit").exists() {
        return false;
    }
    let Some(wrapper) = number(dir, "wpid") else {
        return now() - updated < LATE.as_millis() as i64;
    };
    let run = dir.file_name().unwrap_or_default().to_string_lossy();
    commands(&[wrapper]).is_none_or(|f| f.get(&wrapper).is_some_and(|c| is_worker(c, &run)))
}

/// Start the wrapper of a new run. The directory is made here and nowhere else, so a run of this
/// name starts once.
pub fn launch(runs: &Path, run: &str, spec: &Value) -> Result<Child> {
    let dir = runs.join(run);
    private(runs)?;
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let start = || -> Result<Child> {
        fs::write(dir.join("spec.json"), spec.to_string())?;
        Ok(Command::new(std::env::current_exe()?)
            .args(["worker", "--run"])
            .arg(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?)
    };
    let child = start();
    if child.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    child
}

/// Remove the run directories of goals that are done for long. What they led to stays in the database.
fn clear(store: &Store, runs: &Path) -> Result<()> {
    let old = store.old(KEEP_DAYS)?;
    // Goals that are kept alive are never done, but most of their tasks are.
    let bygone = store.bygone(KEEP_DAYS)?;
    for e in fs::read_dir(runs).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let mut parts = name.split('-');
        let id = parts.next().unwrap_or("");
        let n: i64 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let alive = || bygone.get(id).filter(|(_, ns)| ns.contains(&n));
        let Some(trees) = old.get(id).or_else(|| alive().map(|(trees, _)| trees)) else {
            continue;
        };
        // A worktree that is left still needs its run.
        if trees.check(&name).is_err() || trees.root(&name).exists() || going(&e.path(), 0) {
            continue;
        }
        if let Err(e) = fs::remove_dir_all(e.path()) {
            eprintln!("Run {name}: {e}")
        }
    }
    Ok(())
}

/// The only coordinator: finishes runs that ended and starts tasks that are ready.
pub struct Dispatcher {
    store: Arc<Store>,
    runs: PathBuf,
    capacity: usize,
    children: Vec<Child>,
    /// When a run's process was first seen gone without an exit file.
    gone: HashMap<String, Instant>,
    /// The goal served last. The next free slot goes to the one after it.
    served: String,
    /// Told when a Codex run hit a limit.
    hits: Sender<()>,
    /// The thread of each goal that lands work or tidies up.
    keepers: HashMap<String, thread::JoinHandle<()>>,
    /// The thread of each other machine.
    machines: HashMap<String, thread::JoinHandle<()>>,
    /// Whether to ask the agents there about their limits.
    live: bool,
    /// How long nothing starts here if the next agent cannot start either.
    rest: Duration,
    /// When old run directories were last removed.
    cleared: Option<Instant>,
}
impl Dispatcher {
    pub fn new(
        store: Arc<Store>,
        data_dir: &Path,
        capacity: usize,
        hits: Sender<()>,
        live: bool,
    ) -> Self {
        Self {
            store,
            runs: data_dir.join("runs"),
            capacity,
            children: vec![],
            gone: HashMap::new(),
            served: String::new(),
            hits,
            keepers: HashMap::new(),
            machines: HashMap::new(),
            live,
            rest: REST,
            cleared: None,
        }
    }
    pub fn work(mut self) {
        if let Err(e) = self.recover() {
            eprintln!("Goals: {e}")
        }
        loop {
            if let Err(e) = self.tick() {
                eprintln!("Goals: {e}")
            }
            thread::sleep(Duration::from_millis(500))
        }
    }
    /// Return tasks to the queue whose runs never began, because Tyrant ended just before. Only this
    /// process starts any here, so without a directory there is none.
    fn recover(&self) -> Result<()> {
        for r in self.store.running()? {
            if r.machine.is_empty() && !self.runs.join(&r.run).exists() {
                self.store.unstarted(&r)?
            }
        }
        Ok(())
    }
    /// What a run left behind, with the work that its wrapper did not get to save.
    fn end(&self, run: &str, code: i32) -> Outcome {
        let dir = self.runs.join(run);
        let mut end = outcome(&dir, code);
        let spec = fs::read(dir.join("spec.json")).unwrap_or_default();
        let spec: Value = serde_json::from_slice(&spec).unwrap_or_default();
        let trees = serde_json::from_value::<Option<Trees>>(spec["trees"].clone());
        let works = spec["kind"] == "work" && spec["write"] == true && end.absent.is_none();
        if let Some(trees) = trees.ok().flatten().filter(|_| works) {
            match rescue(&self.runs, &trees, run) {
                Ok(false) => (),
                Ok(true) => {
                    end.fault = fault(&dir);
                    end.kept = trees.kept(run)
                }
                Err(e) => end.check = Some(format!("The work could not be saved. {e}")),
            }
        }
        end
    }
    fn tick(&mut self) -> Result<()> {
        self.children
            .retain_mut(|c| matches!(c.try_wait(), Ok(None)));
        self.connect()?;
        if self.cleared.is_none_or(|t| t.elapsed() > DAY) {
            self.cleared = Some(Instant::now());
            let (store, runs) = (self.store.clone(), self.runs.clone());
            thread::spawn(move || {
                if let Err(e) = clear(&store, &runs) {
                    eprintln!("Old runs: {e}")
                }
            });
        }
        let mut running = self.store.running()?;
        // Runs elsewhere are followed by the thread of their machine. They only count here.
        let all = running.len();
        running.retain(|r| r.machine.is_empty());
        let mut left = all - running.len();
        self.gone.retain(|k, _| running.iter().any(|r| r.run == *k));
        let pids: Vec<i32> = running
            .iter()
            .map(|r| self.runs.join(&r.run))
            .filter(|dir| !dir.join("exit").exists())
            .filter_map(|dir| number(&dir, "wpid"))
            .collect();
        let found = commands(&pids);
        for r in running.drain(..) {
            match self.ended(&r, found.as_ref()) {
                Some(code) => {
                    let end = self.end(&r.run, code);
                    self.store.finalize(&r.goal, r.n, &end)?;
                    if r.codex && end.limited.is_some() {
                        // Nobody listens when live checks are off.
                        let _ = self.hits.send(());
                    }
                }
                None => left += 1,
            }
        }
        self.keep()?;
        self.fill(left)
    }
    fn connect(&mut self) -> Result<()> {
        self.machines.retain(|_, m| !m.is_finished());
        for name in self.store.contacts()? {
            if self.machines.contains_key(&name) {
                continue;
            }
            let (store, runs, live) = (self.store.clone(), self.runs.clone(), self.live);
            let alias = name.clone();
            let work = move || machine::watch(&store, &runs, &alias, live);
            self.machines.insert(name, thread::spawn(work));
        }
        Ok(())
    }
    fn keep(&mut self) -> Result<()> {
        self.keepers.retain(|_, k| !k.is_finished());
        for id in self.store.chores()? {
            if self.keepers.contains_key(&id) {
                continue;
            }
            let (store, runs, goal) = (self.store.clone(), self.runs.clone(), id.clone());
            let work = move || {
                if let Err(e) = keep(&store, &runs, &goal) {
                    eprintln!("Goal {goal}: {e}")
                }
            };
            self.keepers.insert(id, thread::spawn(work));
        }
        Ok(())
    }
    /// The exit code of a run that is over, however it ended.
    fn ended(&mut self, r: &Running, found: Option<&HashMap<i32, String>>) -> Option<i32> {
        let dir = self.runs.join(&r.run);
        if dir.join("exit").exists() {
            return Some(number(&dir, "exit").unwrap_or(-1));
        }
        let wrapper = number(&dir, "wpid").or_else(|| {
            if now() - r.updated > LATE.as_millis() as i64 {
                // One that is only late sees this before it starts the agent.
                let _ = fs::write(dir.join("stop"), "");
                // It may have come just before that.
                return Some(number(&dir, "wpid").unwrap_or(0));
            }
            None
        })?;
        if wrapper == 0 {
            return Some(-1);
        }
        // Without an answer from `ps`, nothing is known to be gone. A new `wpid` waits for the next tick.
        let alive = found.is_none_or(|f| f.get(&wrapper).is_some_and(|c| is_worker(c, &r.run)));
        if alive {
            self.gone.remove(&r.run);
            return None;
        }
        let since = self.gone.entry(r.run.clone()).or_insert_with(Instant::now);
        (since.elapsed() > Duration::from_secs(3)).then_some(-1)
    }
    /// An agent could not start, which says nothing about its task.
    fn pause(&mut self, start: &Start, why: &str) -> Result<()> {
        let why = format!("Agents cannot start: {why}");
        self.store.trouble(&why, self.rest);
        self.rest = (self.rest * 2).min(LONGEST_REST);
        self.store.unlaunch(start, &why)
    }
    fn fill(&mut self, mut running: usize) -> Result<()> {
        let mut goals = self.store.queue()?;
        if let Some(i) = goals.iter().position(|g| *g == self.served) {
            goals.rotate_left(i + 1)
        }
        while !goals.is_empty() {
            let mut open = vec![];
            for id in goals {
                if running >= self.capacity {
                    return Ok(());
                }
                let Some(start) = self.store.start(&id)? else {
                    continue;
                };
                if start.away {
                    running += 1
                } else {
                    match launch(&self.runs, &start.run, &start.spec) {
                        Ok(child) => {
                            self.children.push(child);
                            self.rest = REST;
                            self.store.trouble("", Duration::ZERO);
                            running += 1
                        }
                        Err(e) => {
                            self.pause(&start, &e.to_string())?;
                            continue;
                        }
                    }
                }
                self.served.clone_from(&id);
                open.push(id)
            }
            goals = open
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        goals::{Edit, Goal, NewTask, Runner, Which},
        tree::tests::Lab,
    };
    use serde_json::json;
    #[test]
    fn interactive_sessions_tell_about_limits() {
        let ids: Vec<_> = (0..3).map(|_| agents::random_id().unwrap()).collect();
        let dir = std::env::temp_dir().join(format!("tyrant-captured-{}", ids[0]));
        let store = |dir: &Path| {
            fs::create_dir_all(dir).unwrap();
            Store::open(dir, 10).unwrap()
        };
        let store = store(&dir);
        let capture = |id: &str, used: f64, ago: u64| {
            let rate = json!({"seven_day":{"used_percentage":used,"resets_at":now()/1000+600}});
            let event = json!({"session_id":id,"rate_limits":rate}).to_string();
            usage::capture_claude(&dir, event.as_bytes()).unwrap();
            let file = File::open(dir.join("claude-usage").join(format!("{id}.json"))).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(ago))
                .unwrap()
        };
        let lib = RwLock::new(Library::default());
        let know = |id: &str, agent: &str, profile: &str| {
            let mut s = crate::library::Session::new(agent, id);
            s.profile = profile.into();
            s.finish();
            let mut lib = lib.write().unwrap();
            lib.sessions.insert(s.id.clone(), Arc::new(s));
        };
        let mut seen = HashMap::new();
        let mut look = || learn_claude(&store, &dir, &lib, &mut seen).unwrap();
        let known = || {
            let v = store.overview(1, None).unwrap();
            let all = v["accounts"].as_array().unwrap().iter();
            all.map(|a| (a["profile"].clone(), a["windows"][0]["left"].clone()))
                .collect::<Vec<_>>()
        };
        // A session of another agent has the same id, and nobody knows the other two.
        for (id, used, ago) in [(&ids[0], 10., 50), (&ids[1], 20., 90), (&ids[2], 30., 70)] {
            capture(id, used, ago)
        }
        know(&ids[0], "Codex", "");
        look();
        assert!(known().is_empty());
        // Found now. The newest file of a profile counts, whatever its name.
        know(&ids[0], "Claude Code", "/work");
        know(&ids[1], "Claude Code", "");
        know(&ids[2], "Claude Code", "");
        look();
        assert_eq!(
            known(),
            [(json!(""), json!(70.)), (json!("/work"), json!(90.))]
        );
        // Only a file that changed is read again, and only newer data counts.
        capture(&ids[1], 40., 80);
        look();
        assert_eq!(known()[0].1, 70.);
        capture(&ids[1], 50., 60);
        look();
        assert_eq!(known()[0].1, 50.);
        fs::remove_dir_all(dir).unwrap()
    }
    #[test]
    fn outcome_reads_both_agents() {
        let id = agents::random_id().unwrap();
        let dir = std::env::temp_dir().join(format!("tyrant-run-{id}"));
        fs::create_dir(&dir).unwrap();
        let put = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        let check = |code, text: &str, ok, error: &str| {
            let want = Outcome {
                text: text.into(),
                ok,
                session: id.clone(),
                error: error.into(),
                ..Default::default()
            };
            assert_eq!(outcome(&dir, code), want)
        };
        put(
            "spec.json",
            &json!({"agent":"Claude Code","session":id}).to_string(),
        );
        let said = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"said"}]}}"#;
        put("out.jsonl", &format!("noise\n{said}\n"));
        check(0, "said", true, "");
        put("err.txt", &format!("{}é\n", "e".repeat(400)));
        check(1, "said", false, &format!("{}é", "e".repeat(299)));
        assert_eq!(outcome(&dir, 0).model, "");
        let init = r#"{"type":"system","subtype":"init","model":"claude-x-1"}"#;
        put("out.jsonl", &format!("{init}\n{said}\n"));
        assert_eq!(outcome(&dir, 0).model, "claude-x-1");
        let failed = json!({"type":"result","result":"Login expired","is_error":true});
        put("out.jsonl", &format!("{said}\n{failed}\n"));
        check(0, "Login expired", false, "Login expired");
        put("err.txt", "");
        put(
            "spec.json",
            &json!({"agent":"Codex","session":"unused"}).to_string(),
        );
        let first = format!("{{\"thread_id\":\"--bad\"}}\n{{\"thread_id\":\"{id}\"}}\n");
        put("out.jsonl", &first);
        check(1, "", false, "");
        let error = json!({"type":"error","message":"Reconnecting"});
        // Longer than the tail, so the thread is only in the head.
        let long = format!("{first}{}\n{error}\n", " ".repeat(3 * 1024 * 1024));
        put("out.jsonl", &long);
        check(1, "", false, "Reconnecting");
        let failed =
            json!({"type":"turn.failed","error":{"message":"The 'x' model is not supported"}});
        put("out.jsonl", &format!("{long}{failed}\n{error}\n"));
        check(1, "", false, "The 'x' model is not supported");
        put("out.jsonl", &first);
        put("last.txt", "final");
        check(0, "final", true, "");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn outcome_finds_a_limit() {
        let dir = std::env::temp_dir().join(format!("tyrant-run-{}", agents::random_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        let run = |agent: &str, code, lines: &[Value]| {
            fs::write(dir.join("spec.json"), json!({"agent":agent}).to_string()).unwrap();
            let log: String = lines.iter().map(|l| format!("{l}\n")).collect();
            fs::write(dir.join("out.jsonl"), log).unwrap();
            outcome(&dir, code)
        };
        let event = |status: &str| {
            json!({"type":"rate_limit_event","rate_limit_info":{"status":status,"resetsAt":50,
            "rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"utilization":1,"resetsAt":50}}}})
        };
        let failed = |status: Value| json!({"type":"result","is_error":true,"api_error_status":status,"result":"Limit reached"});
        let end = run("Claude Code", 1, &[event("rejected"), failed(json!(429))]);
        assert_eq!(
            (end.limited, end.error.as_str()),
            (Some(50_000), "Limit reached")
        );
        assert_eq!((end.windows[0].left, end.windows.len()), (Some(0.), 1));
        let limit = |code, lines: &[Value]| run("Claude Code", code, lines).limited;
        assert_eq!(limit(1, &[event("rejected")]), Some(50_000));
        assert_eq!(limit(1, &[event("allowed"), failed(json!(429))]), Some(0));
        assert_eq!(
            limit(
                1,
                &[event("rejected"), event("allowed"), failed(json!(500))]
            ),
            None
        );
        // A run that ended well or gave its own report did not end at the limit.
        assert_eq!(
            limit(
                0,
                &[event("rejected"), json!({"type":"result","result":"x"})]
            ),
            None
        );
        let report = "```tyrant\n{\"status\":\"failed\"}\n```";
        let told = json!({"type":"result","is_error":true,"result":report});
        assert_eq!(limit(1, &[event("rejected"), told]), None);
        let turn = |m: &str| json!({"type":"turn.failed","error":{"message":m}});
        let error = |m: &str| json!({"type":"error","message":m});
        let limit = |code, lines: &[Value]| run("Codex", code, lines).limited;
        assert_eq!(limit(1, &[turn("You've hit your Usage Limit.")]), Some(0));
        assert_eq!(limit(1, &[error("Rate limit reached")]), Some(0));
        // A limit that was waited out is not what ended the run.
        let other = [error("Rate limit, retrying"), turn("No such model")];
        assert_eq!(limit(1, &other), None);
        assert_eq!(limit(0, &[error("rate limit, retrying")]), None);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_run_is_unknown_running_gone_or_over() {
        let runs =
            std::env::temp_dir().join(format!("tyrant-runs-{}", agents::random_id().unwrap()));
        let me = std::process::id().to_string();
        let names = ["none", "new", "old", "gone", "over"].map(String::from);
        for name in &names[1..] {
            fs::create_dir_all(runs.join(name)).unwrap();
        }
        // This process is alive, but it is not the worker of that run.
        fs::write(runs.join("gone/wpid"), &me).unwrap();
        fs::write(runs.join("over/wpid"), &me).unwrap();
        fs::write(runs.join("over/exit"), "-1").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(60);
        let dir = File::open(runs.join("old")).unwrap();
        dir.set_times(fs::FileTimes::new().set_modified(old))
            .unwrap();
        let end = Outcome::default();
        let want = [
            Life::Unknown,
            Life::Running,
            Life::Gone,
            Life::Gone,
            Life::Over(Box::new(end)),
        ];
        assert_eq!(look(&runs, &names), want);
        fs::remove_dir_all(runs).unwrap();
    }
    #[test]
    fn checks_end_in_time() {
        let dir = std::env::temp_dir().join(format!("tyrant-run-{}", agents::random_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        let (log, mark) = (dir.join("check.txt"), dir.join("mark"));
        let long = Duration::from_secs(60);
        let run = |command: &str, limit, stop: bool| {
            run_check(&dir, command, &log, Some(&mark), limit, || stop).unwrap()
        };
        assert_eq!(run("echo out; echo err >&2; exit 3", long, false), 3);
        assert_eq!(tail(&log, 100), "out\nerr");
        assert_eq!(tail(&log, 3), "err");
        // The whole group ends, not just the shell.
        let sleep = "/bin/sleep 60 & echo $! >pid; wait";
        for (limit, stop) in [(Duration::from_millis(300), false), (long, true)] {
            let _ = fs::remove_file(dir.join("pid"));
            assert_eq!(run(sleep, limit, stop), -1);
            assert!(tail(&log, 100).contains("Stopped after "));
            if let Some(pid) = number(&dir, "pid") {
                assert_eq!(since(pid), None)
            }
        }
        assert!(!mark.exists());
        // An orphan is recognized by its start time.
        let mut child = Command::new("/bin/sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        fs::write(&mark, format!("{pid}\nsome other time")).unwrap();
        stop_orphan(&mark);
        assert!(!mark.exists() && child.try_wait().unwrap().is_none());
        fs::write(&mark, format!("{pid}\n{}", since(pid).unwrap())).unwrap();
        stop_orphan(&mark);
        assert!(!child.wait().unwrap().success());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn work_without_its_check_does_not_count() {
        let dir = std::env::temp_dir().join(format!("tyrant-run-{}", agents::random_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        let put = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        put(
            "spec.json",
            &json!({"agent":"Codex","check":"make"}).to_string(),
        );
        put("last.txt", "```tyrant\n{\"status\":\"done\"}\n```");
        let check = || outcome(&dir, 0).check;
        assert!(check().unwrap().starts_with("The check did not run."));
        put("check.txt", &format!("{}end\n", "x".repeat(2000)));
        put("check", "2");
        let text = check().unwrap();
        assert!(text.starts_with("The check failed (exit 2): xxx") && text.ends_with("xend"));
        assert_eq!(text.len(), "The check failed (exit 2): ".len() + 1500);
        put("check", "0");
        assert_eq!(check(), None);
        // There is nothing to check when the agent failed.
        put("last.txt", "```tyrant\n{\"status\":\"failed\"}\n```");
        fs::remove_file(dir.join("check")).unwrap();
        assert_eq!(check(), None);
        fs::remove_dir_all(dir).unwrap();
    }
    /// A goal in a real repository, whose agents are played by the test.
    struct Site {
        lab: Lab,
        store: Arc<Store>,
        runs: PathBuf,
        id: String,
        trees: Trees,
    }
    impl Site {
        fn new(tasks: usize, check: &str) -> Self {
            let lab = Lab::new();
            let data = lab.root.join("data");
            private(&data).unwrap();
            let store = Arc::new(Store::open(&data, 10).unwrap());
            let g = Goal {
                title: "Site".into(),
                cwd: lab.trees.repo.to_string_lossy().into(),
                write: true,
                max_agents: 9,
                runners: vec![Runner {
                    agent: "Codex".into(),
                    ..Default::default()
                }],
                check: check.into(),
                ..Default::default()
            };
            let task = |i| NewTask {
                title: format!("t{i}"),
                ..Default::default()
            };
            let tasks: Vec<_> = (1..=tasks).map(task).collect();
            let id = store.create(&g, None, false, &tasks).unwrap();
            let trees = store.place(&id).unwrap().unwrap().0;
            trees.prepare().unwrap();
            let runs = data.join("runs");
            Self {
                lab,
                store,
                runs,
                id,
                trees,
            }
        }
        /// One attempt that writes this file, up to its report. Returns the name of the run.
        fn attempt(&self, file: &str, report: Value) -> String {
            let start = self.store.start(&self.id).unwrap().unwrap();
            let dir = self.runs.join(&start.run);
            private(&dir).unwrap();
            fs::write(dir.join("spec.json"), start.spec.to_string()).unwrap();
            self.trees.add(&start.run).unwrap();
            if !file.is_empty() {
                fs::write(self.trees.work(&start.run).join(file), "x\n").unwrap()
            }
            commit(&dir, &start.spec, &self.trees, true).unwrap();
            fs::write(dir.join("last.txt"), format!("```tyrant\n{report}\n```")).unwrap();
            fs::write(dir.join("check"), "0").unwrap();
            fs::write(dir.join("exit"), "0").unwrap();
            let end = outcome(&dir, 0);
            self.store.finalize(&self.id, start.n, &end).unwrap();
            start.run
        }
        fn keep(&self) {
            keep(&self.store, &self.runs, &self.id).unwrap()
        }
        fn task(&self, n: i64) -> Value {
            self.store.task(&self.id, n).unwrap()["task"].clone()
        }
        fn decide(&self, n: i64, action: &str) -> Result<()> {
            let out = self.store.decide(&self.id, Which::One(n), action, "");
            out.map(drop)
        }
        fn state(&self, state: &str, discard: bool) -> std::result::Result<(), String> {
            let set = self.store.set_state(&self.id, state, discard);
            set.map_err(|e| e.to_string())
        }
        fn events(&self, kind: &str) -> Vec<Value> {
            let v = self.store.detail(&self.id).unwrap();
            let all = v["events"].as_array().unwrap().iter();
            let own = all.filter(|e| e["kind"] == kind);
            own.map(|e| e["text"].clone()).collect()
        }
        fn dispatcher(&self) -> Dispatcher {
            let (hits, _) = std::sync::mpsc::channel();
            Dispatcher::new(
                self.store.clone(),
                self.runs.parent().unwrap(),
                9,
                hits,
                false,
            )
        }
    }
    #[test]
    fn work_that_did_not_land_stays_with_a_goal_that_is_done() {
        let s = Site::new(4, "");
        let failed = s.attempt("a.txt", json!({"status":"failed"}));
        for _ in 0..2 {
            s.attempt("", json!({"status":"failed"}));
        }
        let asks = s.attempt("b.txt", json!({"status":"blocked","ask":"Why?"}));
        // A third one changed nothing, and the last one landed.
        for _ in 0..3 {
            s.attempt("", json!({"status":"failed"}));
        }
        s.attempt("c.txt", json!({"status":"done"}));
        s.keep();
        let unlanded: Vec<_> = (1..5).map(|n| s.task(n)["unlanded"].clone()).collect();
        assert_eq!(unlanded, [true, true, false, false]);
        assert_eq!(
            s.state("done", false).unwrap_err(),
            "2 tasks have work that did not land."
        );
        s.decide(2, "cancel").unwrap();
        s.keep();
        assert!(s.trees.tip(&asks).is_none() && s.trees.tip(&failed).is_some());
        assert_eq!(
            s.state("done", false).unwrap_err(),
            "1 task has work that did not land."
        );
        assert_eq!(s.store.detail(&s.id).unwrap()["goal"]["state"], "active");
        s.state("done", true).unwrap();
        s.keep();
        assert!(s.trees.tip(&failed).is_none());
        // It is open again, and nothing is left to accept.
        s.state("active", false).unwrap();
        let error = s.decide(1, "accept").unwrap_err().to_string();
        assert_eq!(error, "The work of this task is gone. Retry it instead.");
        assert_eq!(s.task(1)["state"], "failed");
        // A task that changed nothing may still be accepted.
        s.decide(3, "accept").unwrap();
        s.keep();
        assert_eq!(s.task(3)["state"], "done");
    }
    #[test]
    fn work_that_nobody_noted_is_found() {
        let s = Site::new(1, "");
        for _ in 0..3 {
            s.attempt("a.txt", json!({"status":"failed"}));
        }
        s.keep();
        let data = s.runs.parent().unwrap();
        let db = rusqlite::Connection::open(data.join("tyrant.db")).unwrap();
        db.execute_batch("UPDATE tasks SET made='',kept=0; UPDATE goals SET sweep=1")
            .unwrap();
        let store = Store::open(data, 10).unwrap();
        keep(&store, &s.runs, &s.id).unwrap();
        let v = store.task(&s.id, 1).unwrap();
        assert_eq!(v["task"]["unlanded"], true);
        let accepted = store.decide(&s.id, Which::One(1), "accept", "");
        assert_eq!(accepted.unwrap().done, 1);
    }
    #[test]
    fn a_goal_that_is_done_loses_nothing_that_comes_later() {
        let s = Site::new(1, "");
        let start = s.store.start(&s.id).unwrap().unwrap();
        let dir = s.runs.join(&start.run);
        private(&dir).unwrap();
        fs::write(dir.join("spec.json"), start.spec.to_string()).unwrap();
        s.trees.add(&start.run).unwrap();
        s.state("done", false).unwrap();
        fs::write(s.trees.work(&start.run).join("late.txt"), "x").unwrap();
        fs::write(dir.join("exit"), "-1").unwrap();
        // The wrapper died before it saved anything.
        s.store.finalize(&s.id, 1, &Outcome::default()).unwrap();
        assert_eq!(s.task(1)["unlanded"], false);
        s.keep();
        let work = s.trees.unmerged().unwrap();
        assert_eq!(work.len(), 1);
        assert!(s.task(1)["unlanded"] == true && !s.trees.root(&start.run).exists());
    }
    #[test]
    fn finished_goals_with_work_that_did_not_land_stay_open() {
        let s = Site::new(1, "");
        let run = s.attempt("a.txt", json!({"status":"done"}));
        s.keep();
        assert_eq!(s.task(1)["state"], "done");
        let ids = [s.id.clone()];
        // As if the landing had been lost.
        s.trees.add(&run).unwrap();
        fs::write(s.trees.work(&run).join("b.txt"), "x").unwrap();
        s.trees.save(&run, "Work").unwrap();
        let error = s.store.close(&ids).unwrap_err().to_string();
        assert_eq!(error, "1 goal has work that did not land.");
        s.state("active", false).unwrap();
        s.keep();
        assert!(s.trees.tip(&run).is_some());
        let g = Goal {
            max_agents: 1,
            runners: vec![Runner::default()],
            ..Default::default()
        };
        let other = s
            .store
            .create(&g, None, false, &[NewTask::default()])
            .unwrap();
        s.store.start(&other).unwrap();
        let done = Outcome {
            text: "```tyrant\n{\"status\":\"done\"}\n```".into(),
            ..Default::default()
        };
        s.store.finalize(&other, 1, &done).unwrap();
        let (out, held) = s.store.close(&[s.id.clone(), other]).unwrap();
        assert_eq!((out.done, out.skipped, held), (1, 1, 1));
        s.state("done", true).unwrap();
        s.keep();
        assert!(s.trees.tip(&run).is_none());
    }
    #[test]
    fn a_landing_without_its_branch_is_no_landing() {
        let s = Site::new(1, "");
        let run = s.attempt("a.txt", json!({"status":"done"}));
        s.trees.drop_tree(&run).unwrap();
        s.trees.drop_branch(&run).unwrap();
        s.keep();
        let t = s.task(1);
        assert_eq!(
            (&t["state"], &t["feedback"]),
            (&json!("failed"), &json!(GONE))
        );
    }
    #[test]
    fn a_landing_runs_the_check_of_today() {
        let log = std::env::temp_dir().join(format!("tyrant-log-{}", agents::random_id().unwrap()));
        let check = |name: &str| format!("echo {name} >>{}; test ! -f app/bad.txt", log.display());
        let s = Site::new(2, &check("old"));
        let change = |name: &str| {
            let e = Edit {
                check: Some(check(name)),
                ..Default::default()
            };
            s.store.update(&s.id, &e).unwrap()
        };
        let ran = || fs::read_to_string(&log).unwrap_or_default();
        // It passed this one, and nothing else landed meanwhile.
        s.attempt("a.txt", json!({"status":"done"}));
        s.keep();
        assert_eq!(
            (s.task(1)["state"].clone(), ran()),
            (json!("done"), String::new())
        );
        s.attempt("bad.txt", json!({"status":"done"}));
        let text = check("new").replace("app/bad", "bad");
        let e = Edit {
            check: Some(text),
            ..Default::default()
        };
        s.store.update(&s.id, &e).unwrap();
        s.keep();
        let t = s.task(2);
        assert_eq!((t["state"].clone(), ran()), (json!("todo"), "new\n".into()));
        assert_eq!(t["feedback"], "The check failed (exit 1): ");
        change("newer");
        s.attempt("good.txt", json!({"status":"done"}));
        s.keep();
        assert_eq!(s.task(2)["state"], "done");
        fs::remove_file(log).unwrap();
    }
    #[test]
    fn a_landing_is_checked_also_once_nobody_may_edit() {
        let s = Site::new(2, "test ! -f bad.txt");
        s.attempt("a.txt", json!({"status":"done"}));
        s.attempt("bad.txt", json!({"status":"done"}));
        let e = Edit {
            write: Some(false),
            ..Default::default()
        };
        s.store.update(&s.id, &e).unwrap();
        s.keep();
        // The first one landed as it was checked. The branch had moved for the second.
        assert_eq!(
            (&s.task(1)["state"], &s.task(2)["state"]),
            (&json!("done"), &json!("todo"))
        );
        let why = s.task(2)["feedback"].clone();
        assert!(
            why.as_str()
                .unwrap()
                .starts_with("The check failed on top of"),
            "{why}"
        );
    }
    #[test]
    fn a_check_that_was_replaced_while_it_ran_fails_nothing() {
        let s = Site::new(1, "true");
        s.attempt("a.txt", json!({"status":"done"}));
        let change = |check: String| {
            let e = Edit {
                check: Some(check),
                ..Default::default()
            };
            s.store.update(&s.id, &e).unwrap()
        };
        let mark = s.lab.root.join("ran");
        change(format!("touch {}; /bin/sleep 60; false", mark.display()));
        thread::scope(|scope| {
            let begin = Instant::now();
            let landing = scope.spawn(|| s.keep());
            while !mark.exists() && begin.elapsed() < Duration::from_secs(20) {
                thread::sleep(Duration::from_millis(10))
            }
            change("test -f a.txt".into());
            landing.join().unwrap();
            assert!(begin.elapsed() < Duration::from_secs(40));
        });
        let t = s.task(1);
        assert_eq!((&t["state"], &t["attempts"]), (&json!("done"), &json!(0)));
        assert!(s.events("task.returned").is_empty());
        // The same if it ended by itself just before.
        let s = Site::new(1, "true");
        s.attempt("a.txt", json!({"status":"done"}));
        let old = s.store.landing(&s.id).unwrap().unwrap();
        let e = Edit {
            check: Some("false".into()),
            ..Default::default()
        };
        s.store.update(&s.id, &e).unwrap();
        s.store
            .returned(&old, "check", "The check failed", false)
            .unwrap();
        assert_eq!(s.task(1)["state"], "checking");
    }
    /// A run whose wrapper died before it saved this file.
    fn die(s: &Site, file: &str) -> (i64, String) {
        let start = s.store.start(&s.id).unwrap().unwrap();
        let dir = s.runs.join(&start.run);
        private(&dir).unwrap();
        fs::write(dir.join("spec.json"), start.spec.to_string()).unwrap();
        s.trees.add(&start.run).unwrap();
        if !file.is_empty() {
            fs::write(s.trees.work(&start.run).join(file), "x\n").unwrap()
        }
        let report = json!({"status":"done"});
        fs::write(dir.join("last.txt"), format!("```tyrant\n{report}\n```")).unwrap();
        (start.n, start.run)
    }
    #[test]
    fn a_review_sees_what_a_dead_run_left() {
        let s = Site::new(3, "");
        let (_, run) = die(&s, "a.txt");
        assert_eq!(
            change(&s.trees, &run),
            "\n## The change\n\nThe agent changed no files.\n"
        );
        save(&s.runs, &s.trees, &run).unwrap();
        assert!(change(&s.trees, &run).contains("+x"));
        // The dispatcher saves it as soon as it finds the run dead.
        let (_, run) = die(&s, "b.txt");
        let end = s.dispatcher().end(&run, -1);
        assert!(change(&s.trees, &run).contains("+x") && end.fault.is_none());
        // A change that is empty is called so.
        let (_, run) = die(&s, "");
        s.dispatcher().end(&run, -1);
        assert!(change(&s.trees, &run).contains("The agent changed no files."));
    }
    #[test]
    fn a_run_that_never_began_goes_back() {
        let s = Site::new(2, "");
        let d = s.dispatcher();
        let lost = s.store.start(&s.id).unwrap().unwrap();
        let there = s.store.start(&s.id).unwrap().unwrap();
        private(&s.runs.join(&there.run)).unwrap();
        d.recover().unwrap();
        let (a, b) = (s.task(lost.n), s.task(there.n));
        assert_eq!(
            (&a["state"], &a["attempts"], &b["state"]),
            (&json!("todo"), &json!(0), &json!("running"))
        );
    }
    #[test]
    fn files_kept_aside_go_only_when_the_human_says_so() {
        let s = Site::new(3, "");
        let nest = |report: Value| {
            let start = s.store.start(&s.id).unwrap().unwrap();
            let dir = s.runs.join(&start.run);
            private(&dir).unwrap();
            fs::write(dir.join("spec.json"), start.spec.to_string()).unwrap();
            s.trees.add(&start.run).unwrap();
            let inner = s.trees.work(&start.run).join("lib");
            fs::create_dir(&inner).unwrap();
            let init = Command::new("git")
                .arg("init")
                .arg("-q")
                .arg(&inner)
                .status();
            assert!(init.unwrap().success());
            fs::write(inner.join("x"), "x").unwrap();
            fs::write(dir.join("last.txt"), format!("```tyrant\n{report}\n```")).unwrap();
            conclude(&dir, &start.spec, Some(&s.trees), 0).unwrap();
            fs::write(dir.join("exit"), "0").unwrap();
            s.store.finalize(&s.id, start.n, &outcome(&dir, 0)).unwrap();
            s.trees.root(&start.run)
        };
        let decide = |n, action, discard| {
            let out = s
                .store
                .settle(&s.id, Which::One(n), action, "", None, discard);
            out.map(drop).map_err(|e| e.to_string())
        };
        // The first attempt leaves a repository, and the last one work that can be accepted.
        let first = nest(json!({"status":"failed"}));
        for _ in 0..2 {
            s.attempt("a.txt", json!({"status":"failed"}));
        }
        let second = nest(json!({"status":"blocked","ask":"Why?"}));
        s.keep();
        let error = |root: &Path| {
            let root = root.display();
            format!("These files are in no branch: {root}. They will be deleted.")
        };
        assert_eq!(decide(1, "accept", false).unwrap_err(), error(&first));
        assert_eq!(decide(2, "cancel", false).unwrap_err(), error(&second));
        let done = s.state("done", false).unwrap_err();
        assert!(
            done.contains(&first.display().to_string()) && done.ends_with("They will be deleted.")
        );
        s.keep();
        assert!(first.exists() && second.exists());
        assert_eq!(
            (&s.task(1)["state"], &s.task(2)["state"]),
            (&json!("failed"), &json!("asking"))
        );
        decide(1, "accept", true).unwrap();
        decide(2, "cancel", true).unwrap();
        // Nothing is asked where nothing is lost.
        decide(3, "cancel", false).unwrap();
        s.keep();
        assert!(!first.exists() && !second.exists() && s.task(1)["state"] == "done");
    }
    #[test]
    fn a_repository_in_the_work_waits_for_the_next_attempt() {
        let s = Site::new(1, "");
        let start = s.store.start(&s.id).unwrap().unwrap();
        let dir = s.runs.join(&start.run);
        private(&dir).unwrap();
        fs::write(dir.join("spec.json"), start.spec.to_string()).unwrap();
        s.trees.add(&start.run).unwrap();
        let inner = s.trees.work(&start.run).join("lib");
        fs::create_dir(&inner).unwrap();
        let init = Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(&inner)
            .status();
        assert!(init.unwrap().success());
        fs::write(inner.join("x"), "x").unwrap();
        fs::write(
            dir.join("last.txt"),
            "```tyrant\n{\"status\":\"done\"}\n```",
        )
        .unwrap();
        conclude(&dir, &start.spec, Some(&s.trees), 0).unwrap();
        fs::write(dir.join("exit"), "0").unwrap();
        s.store.finalize(&s.id, 1, &outcome(&dir, 0)).unwrap();
        s.keep();
        let t = s.task(1);
        let root = s.trees.root(&start.run);
        let text = format!(
            "Your work contains its own Git repository in app/lib. Remove its .git folder. The files of that attempt are still in {}.",
            root.display()
        );
        assert_eq!(
            (&t["state"], &t["attempts"], &t["feedback"]),
            (&json!("todo"), &json!(1), &json!(text))
        );
        assert!(inner.join("x").exists() && t["unlanded"] == true);
        let error = s.state("done", false).unwrap_err();
        assert!(
            error.starts_with("1 task has work that did not land. These files are in no branch: "),
            "{error}"
        );
        let run = s.attempt("x.txt", json!({"status":"done"}));
        s.keep();
        assert!(s.task(1)["state"] == "done" && !root.exists() && !s.trees.root(&run).exists());
        assert!(!s.trees.kept(&start.run) && s.events("task.ignored").is_empty());
    }
    #[test]
    fn ignored_files_of_landed_work_are_reported() {
        let s = Site::new(1, "");
        let start = s.store.start(&s.id).unwrap().unwrap();
        let dir = s.runs.join(&start.run);
        private(&dir).unwrap();
        fs::write(dir.join("spec.json"), start.spec.to_string()).unwrap();
        s.trees.add(&start.run).unwrap();
        let work = s.trees.work(&start.run);
        fs::write(work.join(".gitignore"), "*.env\n").unwrap();
        fs::write(work.join("key.env"), "x").unwrap();
        commit(&dir, &start.spec, &s.trees, true).unwrap();
        fs::write(dir.join("exit"), "0").unwrap();
        fs::write(
            dir.join("last.txt"),
            "```tyrant\n{\"status\":\"done\"}\n```",
        )
        .unwrap();
        s.store.finalize(&s.id, 1, &outcome(&dir, 0)).unwrap();
        s.keep();
        assert_eq!(
            s.events("task.ignored"),
            ["1 ignored file was not kept: app/key.env"]
        );
        assert_eq!(s.task(1)["state"], "done");
    }
    #[test]
    fn a_cancelled_task_is_tidied_once() {
        let s = Site::new(2, "");
        let run = s.attempt("a.txt", json!({"status":"failed"}));
        s.decide(1, "cancel").unwrap();
        s.keep();
        assert!(s.trees.tip(&run).is_none());
        let gone = || {
            s.decide(2, "cancel").ok();
            let all = s.store.sweep(&s.id).unwrap().unwrap().tasks;
            all.iter()
                .map(|t| t.state == "cancelled" && !t.untidy())
                .collect::<Vec<_>>()
        };
        assert_eq!(gone(), [true, false]);
        // It may leave something again after a retry.
        s.decide(1, "retry").unwrap();
        s.attempt("a.txt", json!({"status":"failed"}));
        assert_eq!(s.store.sweep(&s.id).unwrap().unwrap().tasks[0].phase, "");
    }
    #[test]
    fn an_agent_that_cannot_start_costs_no_attempt() {
        let s = Site::new(2, "");
        let mut d = s.dispatcher();
        let trouble = || s.store.overview(9, None).unwrap()["trouble"].clone();
        assert_eq!(trouble(), "");
        // Nothing can be made in a file.
        fs::write(&s.runs, "").unwrap();
        d.fill(0).unwrap();
        for n in [1, 2] {
            let t = s.task(n);
            assert_eq!(
                (&t["state"], &t["attempts"], &t["run"]),
                (&json!("todo"), &json!(0), &json!(""))
            );
        }
        let text = trouble();
        assert!(
            text.as_str().unwrap().starts_with("Agents cannot start: "),
            "{text}"
        );
        assert_eq!(
            (
                s.events("task.started").len(),
                s.events("task.returned").len()
            ),
            (1, 1)
        );
        // Nothing is tried before the pause is over, and the next pause is longer.
        d.fill(0).unwrap();
        assert_eq!((s.events("task.started").len(), d.rest), (1, 2 * REST));
        for _ in 0..6 {
            s.store.trouble("x", Duration::ZERO);
            d.fill(0).unwrap();
        }
        assert_eq!((d.rest, s.events("task.started").len()), (LONGEST_REST, 7));
        assert_eq!(
            (&s.task(1)["attempts"], &s.task(1)["state"]),
            (&json!(0), &json!("todo"))
        );
        // This starts the test program, which does not know what a worker is and ends.
        fs::remove_file(&s.runs).unwrap();
        s.store.trouble("x", Duration::ZERO);
        d.fill(0).unwrap();
        assert_eq!((trouble(), d.rest), (json!(""), REST));
        assert_eq!(d.children.len(), 2);
        for mut child in d.children {
            child.wait().unwrap();
        }
    }
    #[test]
    fn a_wrapper_that_is_late_finds_that_it_is_too_late() {
        let s = Site::new(0, "");
        let mut d = s.dispatcher();
        let dir = s.runs.join("ab12cd34-1-1");
        private(&dir).unwrap();
        let run = |ago| Running {
            goal: "ab12cd34".into(),
            n: 1,
            run: "ab12cd34-1-1".into(),
            updated: now() - ago,
            codex: true,
            machine: String::new(),
        };
        assert_eq!(d.ended(&run(29_000), None), None);
        assert!(!dir.join("stop").exists());
        assert_eq!(d.ended(&run(31_000), None), Some(-1));
        assert!(dir.join("stop").exists());
        // The wrapper sees it before it starts anything.
        let spec = json!({"agent":"Codex","cwd":dir,"kind":"work"});
        fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
        super::run(&dir).unwrap();
        assert_eq!(number(&dir, "exit"), Some(-1));
        assert!(!dir.join("out.jsonl").exists() && !dir.join("err.txt").exists());
    }
    #[test]
    fn a_group_that_does_not_listen_is_killed() {
        let dir = std::env::temp_dir().join(format!("tyrant-run-{}", agents::random_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        let long = Duration::from_secs(60);
        let start = |script: &str| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", script]).current_dir(&dir).process_group(0);
            let child = cmd.spawn().unwrap();
            while !dir.join("pid").exists() {
                thread::sleep(Duration::from_millis(5))
            }
            child
        };
        let grace = Duration::from_millis(400);
        // The leader ends when it is told to, its child does not.
        let deaf = "(trap '' TERM; echo >pid; while :; do /bin/sleep 1; done)";
        for script in [format!("{deaf} & wait"), format!("trap '' TERM; {deaf}")] {
            let _ = fs::remove_file(dir.join("pid"));
            let mut child = start(&script);
            let group = -(child.id() as i32);
            let begin = Instant::now();
            let (_, stopped) = guard(&mut child, Duration::ZERO, grace, || false).unwrap();
            assert!(stopped && begin.elapsed() >= grace, "{script}");
            thread::sleep(Duration::from_millis(50));
            assert!(!signal("-0", group), "{script}");
        }
        // One that listens is not waited for.
        let _ = fs::remove_file(dir.join("pid"));
        let mut child = start("echo >pid; /bin/sleep 60");
        let begin = Instant::now();
        let (_, stopped) = guard(&mut child, long, long, || true).unwrap();
        assert!(stopped && begin.elapsed() < Duration::from_secs(20));
        let mut child = start("exit 3");
        let (status, stopped) = guard(&mut child, long, long, || false).unwrap();
        assert_eq!((status.code(), stopped), (Some(3), false));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_run_that_took_too_long_failed() {
        let dir = std::env::temp_dir().join(format!("tyrant-run-{}", agents::random_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("spec.json"), json!({"agent":"Codex"}).to_string()).unwrap();
        fs::write(
            dir.join("last.txt"),
            "```tyrant\n{\"status\":\"done\"}\n```",
        )
        .unwrap();
        fs::write(dir.join("late"), "The agent ran for more than 6 hours.").unwrap();
        let end = outcome(&dir, -1);
        assert_eq!(
            end.fault.as_deref(),
            Some("The agent ran for more than 6 hours.")
        );
        let s = Site::new(1, "");
        s.store.start(&s.id).unwrap();
        s.store.finalize(&s.id, 1, &end).unwrap();
        let t = s.task(1);
        assert_eq!((&t["state"], &t["attempts"]), (&json!("todo"), &json!(1)));
        assert_eq!(t["feedback"], "The agent ran for more than 6 hours.");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn silence_counts_from_the_last_output() {
        let dir = std::env::temp_dir().join(format!("tyrant-run-{}", agents::random_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        assert_eq!(quiet(&dir), 0);
        let touch = |name: &str, minutes: u64| {
            let file = File::create(dir.join(name)).unwrap();
            let at = SystemTime::now() - Duration::from_secs(60 * minutes + 5);
            file.set_modified(at).unwrap()
        };
        touch("out.jsonl", 9);
        assert_eq!(quiet(&dir), 0);
        touch("out.jsonl", 25);
        assert_eq!(quiet(&dir), 25);
        // A check that runs is no silence of the agent.
        touch("check.txt", 1);
        assert_eq!(quiet(&dir), 0);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn old_runs_go_after_thirty_days() {
        let s = Site::new(2, "");
        let run = s.attempt("", json!({"status":"done"}));
        let next = s.attempt("", json!({"status":"done"}));
        s.keep();
        for name in ["ab12cd34-1-1", "notes"] {
            private(&s.runs.join(name)).unwrap()
        }
        let there = || {
            clear(&s.store, &s.runs).unwrap();
            [&run, &next, "ab12cd34-1-1", "notes"].map(|name| s.runs.join(name).exists())
        };
        assert_eq!(there(), [true; 4]);
        s.state("done", false).unwrap();
        s.keep();
        assert_eq!(there(), [true; 4]);
        assert_eq!(s.store.old(KEEP_DAYS).unwrap().len(), 0);
        s.store.age(&s.id, 31);
        // One may still be ending.
        fs::remove_file(s.runs.join(&next).join("exit")).unwrap();
        let mut child = Command::new("/bin/sh")
            .args(["-c", "/bin/sleep 60; :", "x", "worker", "--run"])
            .arg(s.runs.join(&next))
            .process_group(0)
            .spawn()
            .unwrap();
        fs::write(s.runs.join(&next).join("wpid"), child.id().to_string()).unwrap();
        assert_eq!(there(), [false, true, true, true]);
        signal("-KILL", -(child.id() as i32));
        child.wait().unwrap();
        assert_eq!(there(), [false, false, true, true]);
        assert_eq!(s.task(1)["state"], "done");
        s.lab.root.join("repo").metadata().unwrap();
    }
    #[test]
    fn a_reused_process_id_is_not_a_worker() {
        assert!(is_worker("/x/tyrant worker --run /d/runs/ab-1-1", "ab-1-1"));
        assert!(!is_worker(
            "/x/tyrant worker --run /d/runs/ab-1-11",
            "ab-1-1"
        ));
        assert!(!is_worker("/x/tyrant worker --run /d/runs/ab-1-1", "b-1-1"));
        assert!(!is_worker("vim /d/runs/ab-1-1", "ab-1-1"));
        let me = std::process::id() as i32;
        let mut child = Command::new("/bin/ps")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let gone = child.id() as i32;
        child.wait().unwrap();
        let found = commands(&[me, gone]).unwrap();
        assert!(found.contains_key(&me) && !found.contains_key(&gone));
        assert!(!is_worker(&found[&me], "ab-1-1"));
        assert_eq!(commands(&[gone]), Some(HashMap::new()));
        assert_eq!(commands(&[me, 0, -5]).unwrap().len(), 1);
        if cfg!(target_os = "macos") {
            assert_eq!(commands(&[me, i32::MAX]), None)
        }
    }
}
