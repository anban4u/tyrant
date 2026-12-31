use crate::{
    agents, connect,
    goals::{Outcome, Running, Start, Store, now, parse_report},
    usage::{self, History},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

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
    }
    let mut child = cmd
        .current_dir(get("cwd"))
        .stdout(File::create(dir.join("out.jsonl"))?)
        .stderr(File::create(dir.join("err.txt"))?)
        .spawn()?;
    let saved = publish(dir, "pid", &child.id().to_string());
    // An agent that exits early closes the pipe. Its exit code tells the rest.
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(get("prompt").as_bytes());
    let status = child.wait()?;
    saved?;
    Ok(status.code().unwrap_or(-1))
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
        for _ in 0..100 {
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
                    let _ = Command::new("/bin/kill")
                        .args(["-TERM", &pid.to_string()])
                        .stderr(Stdio::null())
                        .status();
                    return;
                }
            }
            thread::sleep(Duration::from_millis(100))
        }
    });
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
        let log = part(&dir.join("err.txt"), true, 4096);
        let log = log.trim();
        let skip = log.chars().count().saturating_sub(300);
        end.error = log.chars().skip(skip).collect()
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

/// Codex names no limits while it works, so ask for them: when an active goal uses it, and at once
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
                    || !store.codex_due().unwrap_or(false) =>
            {
                continue;
            }
            Err(RecvTimeoutError::Timeout) => (),
        }
        asked = Some(Instant::now());
        if let Err(e) = store.learn("Codex", "", &usage::codex_limits()) {
            eprintln!("Codex limits: {e}")
        }
    }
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
}
impl Dispatcher {
    pub fn new(store: Arc<Store>, data_dir: &Path, capacity: usize, hits: Sender<()>) -> Self {
        Self {
            store,
            runs: data_dir.join("runs"),
            capacity,
            children: vec![],
            gone: HashMap::new(),
            served: String::new(),
            hits,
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
        let mut running = self.store.running()?;
        self.gone.retain(|k, _| running.iter().any(|r| r.run == *k));
        let pids: Vec<i32> = running
            .iter()
            .map(|r| self.runs.join(&r.run))
            .filter(|dir| !dir.join("exit").exists())
            .filter_map(|dir| number(&dir, "wpid"))
            .collect();
        let found = commands(&pids);
        let mut left = 0;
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
        self.fill(left)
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
                match self.launch(&start) {
                    Ok(child) => {
                        self.children.push(child);
                        running += 1
                    }
                    Err(_) => self
                        .store
                        .finalize(&start.goal, start.n, &Outcome::default())?,
                }
                self.served.clone_from(&id);
                open.push(id)
            }
            goals = open
        }
        Ok(())
    }
    fn launch(&self, start: &Start) -> Result<Child> {
        let dir = self.runs.join(&start.run);
        fs::create_dir_all(&self.runs)?;
        fs::create_dir(&dir)?;
        fs::write(dir.join("spec.json"), start.spec.to_string())?;
        Ok(Command::new(std::env::current_exe()?)
            .args(["worker", "--run"])
            .arg(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
