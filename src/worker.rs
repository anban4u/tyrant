use crate::{
    agents, connect,
    goals::{Landing, Outcome, Running, Status, Store, Sweep, Task, now, parse_report},
    library::Library,
    machine,
    tree::{GIT_ENV, Merge, Trees},
    usage::{self, History},
};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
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
/// What a reviewer in Claude Code may run to see the change.
const LOOK: [&str; 3] = ["git diff", "git log", "git show"];

/// Rename into place, so a reader never sees half a file.
fn publish(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    fs::write(&tmp, text)?;
    fs::rename(tmp, dir.join(name))
}
fn number(dir: &Path, name: &str) -> Option<i32> {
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
    let sees = kind == "review" && trees.as_ref().is_some_and(|t| t.goal != from);
    if let Some(trees) = &trees {
        let place = get("place");
        let made = match kind {
            _ if !from.is_empty() => trees.copy(place, from),
            "review" => trees.open(place),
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
    if dir.join("stop").exists() {
        return Ok(-1);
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
            .args(["--session-id", get("session")]);
        if !get("model").is_empty() {
            cmd.args(["--model", get("model")]);
        }
        let look = if sees { &LOOK[..] } else { &[] };
        let own = spec["commands"].as_array().into_iter().flatten();
        let allowed: Vec<_> = look
            .iter()
            .copied()
            .chain(own.filter_map(Value::as_str))
            .map(|c| format!("Bash({c}:*)"))
            .collect();
        if !allowed.is_empty() {
            cmd.arg("--allowedTools").args(allowed);
        }
    }
    for key in GIT_ENV {
        cmd.env_remove(key);
    }
    let mut child = cmd
        // `tyrant goal` tells its callers apart by this.
        .env("TYRANT_RUN", dir.file_name().unwrap_or_default())
        .current_dir(get("cwd"))
        .stdout(File::create(dir.join("out.jsonl"))?)
        .stderr(File::create(dir.join("err.txt"))?)
        .spawn()?;
    let saved = publish(dir, "pid", &child.id().to_string());
    // An agent that exits early closes the pipe. Its exit code tells the rest.
    let _ = child.stdin.take().unwrap().write_all(prompt.as_bytes());
    let status = child.wait()?;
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
    let done = end.limited.is_none() && parse_report(&end.text, end.ok).status == Status::Done;
    if let Some(trees) = trees {
        commit(dir, spec, trees, done)?
    }
    let check = spec["check"].as_str().unwrap_or("");
    let stop = dir.join("stop");
    if done && !check.is_empty() && !stop.exists() {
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
    trees.save(run, &message)?;
    Ok(publish(dir, "commit", "")?)
}
/// The same for a run whose wrapper did not get to it.
pub fn rescue(runs: &Path, trees: &Trees, run: &str) -> Result<()> {
    let dir = runs.join(run);
    if dir.join("commit").exists() || !trees.root(run).join(".git").exists() {
        return Ok(());
    }
    let spec = serde_json::from_slice(&fs::read(dir.join("spec.json"))?)?;
    commit(&dir, &spec, trees, false)
}
/// What a reviewer reads about the work in its worktree.
fn change(trees: &Trees, run: &str) -> String {
    let base = trees.branch(&trees.goal);
    let mut out = format!(
        "\n## The change\n\nThe change is on this branch. See it with: git diff {base}...HEAD\nTyrant committed it for the agent. Work of other tasks may be missing here: it is merged and checked again when this lands. Judge only this change.\n"
    );
    if let Ok(d) = trees.run_diff(run, 20_000) {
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
fn signal(name: &str, pid: i32) {
    let _ = Command::new("/bin/kill")
        .args([name, "--", &pid.to_string()])
        .stderr(Stdio::null())
        .status();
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
    let mut stopped = None;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        match stopped {
            None if begin.elapsed() > limit || stop() => {
                signal("-TERM", -pid);
                stopped = Some(Instant::now())
            }
            Some(at) if at.elapsed() > Duration::from_secs(2) => signal("-KILL", -pid),
            _ => (),
        }
        thread::sleep(Duration::from_millis(50))
    };
    if let Some(path) = mark {
        let _ = fs::remove_file(path);
    }
    if stopped.is_none() {
        return Ok(status.code().unwrap_or(-1));
    }
    // Whatever did not listen.
    signal("-KILL", -pid);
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
        signal("-KILL", -pid)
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
/// Ask a cancelled run to stop. It may have been launched a moment ago, so wait for its files.
pub fn stop(dir: PathBuf) {
    thread::spawn(move || {
        let run = dir.file_name().unwrap_or_default().to_string_lossy();
        let stop = dir.join("stop");
        for _ in 0..100 {
            // The wrapper looks for this before it starts the agent, and while a check runs.
            if !stop.exists() {
                let _ = fs::write(&stop, "");
            }
            if dir.join("exit").exists() {
                return;
            }
            if let Some(wrapper) = number(&dir, "wpid")
                && let Some(found) = commands(&[wrapper])
            {
                if !found.get(&wrapper).is_some_and(|c| is_worker(c, &run)) {
                    return;
                }
                if let Some(pid) = number(&dir, "pid").filter(|p| *p > 1) {
                    signal("-TERM", pid);
                    return;
                }
            }
            thread::sleep(Duration::from_millis(100))
        }
    });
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
                .is_ok_and(|t| t.elapsed().is_ok_and(|t| t < Duration::from_secs(30))),
        };
        // The exit code is written before the wrapper ends, so now it is there or never will be.
        over(dir).unwrap_or(if alive { Life::Running } else { Life::Gone })
    };
    dirs.iter().zip(names).map(life).collect()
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
    if end.ok || !parse_report(&end.text, false).unreported {
        end.limited = None
    }
    if end.error.is_empty() {
        end.error = tail(&dir.join("err.txt"), 300)
    }
    let checked = spec["check"].as_str().is_some_and(|c| !c.is_empty());
    if checked && parse_report(&end.text, end.ok).status == Status::Done {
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
            return Ok(());
        }
    }
}
fn land(store: &Store, runs: &Path, l: &Landing) -> Result<()> {
    let result = try_land(store, runs, l);
    if let Err(e) = result {
        store.returned(l, &format!("The work could not be landed. {e}"), true)?
    }
    Ok(())
}
fn try_land(store: &Store, runs: &Path, l: &Landing) -> Result<()> {
    let trees = &l.trees;
    let mark = trees.dir.join(format!("{}.check", trees.goal));
    stop_orphan(&mark);
    rescue(runs, trees, &l.run)?;
    // The human accepts whatever there is, also from an attempt before the last one.
    let run = match l.accepted() {
        true => trees.unlanded(l.n, l.starts),
        false => None,
    };
    let run = run.as_ref().unwrap_or(&l.run);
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
            store.returned(l, &text, false)?
        }
        Merge::Made {
            before,
            after,
            moved,
        } => {
            if moved && !l.check.is_empty() {
                let dir = runs.join(&l.run);
                fs::create_dir_all(&dir)?;
                let log = dir.join("landing.txt");
                let cwd = trees.work(&trees.goal);
                let stop = || !store.lands(l);
                let code = run_check(&cwd, &l.check, &log, Some(&mark), CHECK_TIME, stop)?;
                if code != 0 {
                    trees.settle()?;
                    let text = format!(
                        "The check failed on top of work that landed meanwhile (exit {code}): {}",
                        tail(&log, 1500)
                    );
                    return store.returned(l, &text, false);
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
    // A cancelled run may not have made its worktree yet.
    let here = |t: &&Task| t.runner.as_ref().is_none_or(|r| r.machine.is_empty());
    let stopped = s.tasks.iter().filter(|t| t.state == "cancelled");
    let stopped = stopped.filter(here);
    let names: BTreeSet<&String> = places
        .iter()
        .chain(&branches)
        .chain(stopped.map(|t| &t.run).filter(|run| !run.is_empty()))
        .filter(|name| **name != trees.goal)
        .collect();
    let mut wait = false;
    for name in names {
        let n = name.split('-').nth(1).and_then(|n| n.parse().ok());
        let t = n.and_then(|n: i64| tasks.get(&n));
        let place = t.is_some_and(|t| t.run == **name && busy(&t.state));
        let branch = t.is_some_and(|t| {
            busy(&t.state) || !s.done && matches!(t.state.as_str(), "todo" | "asking" | "failed")
        });
        if place || branch && !places.contains(name) {
            continue;
        }
        if going(&runs.join(name), t.map_or(0, |t| t.updated)) {
            wait = true;
            continue;
        }
        let tidied = (|| {
            if branch {
                rescue(runs, trees, name)?
            }
            trees.drop_tree(name)?;
            if !branch {
                trees.drop_branch(name)?
            }
            Result::Ok(())
        })();
        if let Err(e) = tidied {
            eprintln!("Worktree {name}: {e}")
        }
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
/// Whether the wrapper of a run that was given up is still there, or about to appear.
fn going(dir: &Path, updated: i64) -> bool {
    if dir.join("exit").exists() {
        return false;
    }
    let Some(wrapper) = number(dir, "wpid") else {
        return now() - updated < 30_000;
    };
    let run = dir.file_name().unwrap_or_default().to_string_lossy();
    commands(&[wrapper]).is_none_or(|f| f.get(&wrapper).is_some_and(|c| is_worker(c, &run)))
}

/// Start the wrapper of a new run. The directory is made here and nowhere else, so a run of this
/// name starts once.
pub fn launch(runs: &Path, run: &str, spec: &Value) -> Result<Child> {
    let dir = runs.join(run);
    fs::create_dir_all(runs)?;
    fs::create_dir(&dir)?;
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
        }
    }
    pub fn work(mut self) {
        loop {
            if let Err(e) = self.tick() {
                eprintln!("Goals: {e}")
            }
            thread::sleep(Duration::from_millis(500))
        }
    }
    fn tick(&mut self) -> Result<()> {
        self.children
            .retain_mut(|c| matches!(c.try_wait(), Ok(None)));
        self.connect()?;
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
                    let end = outcome(&self.runs.join(&r.run), code);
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
        let Some(wrapper) = number(&dir, "wpid") else {
            return (now() - r.updated > 30_000).then_some(-1);
        };
        // Without an answer from `ps`, nothing is known to be gone. A new `wpid` waits for the next tick.
        let alive = found.is_none_or(|f| f.get(&wrapper).is_some_and(|c| is_worker(c, &r.run)));
        if alive {
            self.gone.remove(&r.run);
            return None;
        }
        let since = self.gone.entry(r.run.clone()).or_insert_with(Instant::now);
        (since.elapsed() > Duration::from_secs(3)).then_some(-1)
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
                            running += 1
                        }
                        Err(_) => {
                            let end = Outcome::default();
                            self.store.finalize(&start.goal, start.n, &end)?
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
