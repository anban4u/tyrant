use crate::{
    goals::{self, Managed, Store},
    library::{Library, Session, clip},
    worker,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

/// For how many ms after its last change a session is managed again after a restart.
const KEEP: i64 = 14 * 24 * 3600 * 1000;
const RESTARTED: &str =
    "Tyrant was restarted while this agent was working. Send a message to go on.";
const ELSEWHERE: &str = "This session may be open in another program. Close it there first.";

pub type Jobs = Arc<Mutex<HashMap<String, Job>>>;
pub struct Job {
    pub info: Session,
    pub state: String,
    pub turn: String,
    pub output: String,
    pub approval: Option<Value>,
    pub version: u64,
    pub error: String,
    pub input: Option<ChildStdin>,
    pub busy: bool,
    /// Whether Codex may edit files.
    pub write: bool,
    store: Option<Arc<Store>>,
    /// The state and error once nobody else works in it. None unless it waits to be used again after
    /// a restart.
    back: Option<(String, String)>,
    next: u64,
    pending: HashMap<u64, String>,
}
fn now() -> String {
    goals::now().to_string()
}
pub fn safe_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
pub(crate) fn command(name: &str) -> Command {
    let mut c = Command::new(name);
    c.env_remove("REX_BLOCK")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    c
}
fn send(input: &mut ChildStdin, v: Value) -> Result<(), String> {
    writeln!(input, "{v}")
        .map_err(|_| "Agent connection closed. Check its history before trying again.".to_owned())
}
impl Job {
    fn new(mut info: Session, prompt: &str, write: bool, store: Option<Arc<Store>>) -> Self {
        info.push("user", prompt, &now());
        info.finish();
        Self {
            info,
            write,
            store,
            back: None,
            state: "Starting".into(),
            turn: String::new(),
            output: String::new(),
            approval: None,
            version: 1,
            error: String::new(),
            input: None,
            busy: true,
            next: 10,
            pending: HashMap::new(),
        }
    }
    fn call(&mut self, method: &str, params: Value) -> Result<(), String> {
        let id = self.next;
        self.next += 1;
        let input = self.input.as_mut().ok_or("Session disconnected")?;
        send(input, json!({"id":id,"method":method,"params":params}))?;
        self.pending.insert(id, method.into());
        Ok(())
    }
    fn change(&mut self, state: &str) {
        self.state = state.into();
        self.info.updated = now();
        self.version += 1;
        self.save()
    }
    /// Remember it for the next start. One whose agent ended keeps the state from before that.
    fn save(&self) {
        let Some(store) = self.store.as_ref().filter(|_| self.state != "Disconnected") else {
            return;
        };
        let info = self.info.clone();
        let saved = store.manage(&Managed {
            id: info.id,
            agent: info.agent,
            native: info.native,
            profile: info.profile,
            cwd: info.cwd,
            model: info.model,
            write: self.write,
            updated: goals::now(),
            state: self.state.clone(),
            error: self.error.clone(),
        });
        if let Err(e) = saved {
            eprintln!("Sessions: {e}")
        }
    }
    fn idle(&self, version: u64) -> bool {
        self.version == version && !self.busy && matches!(&*self.state, "Ready" | "Interrupted")
    }
    /// Whether a message needs a new process for this thread.
    pub fn apart(&self) -> bool {
        self.input.is_none() && self.info.agent == "Codex"
    }
    /// Keep others from sending while the thread is resumed.
    pub fn claim(&mut self, version: u64) -> Result<(), String> {
        if !self.idle(version) {
            return Err("Session changed. Check its latest status first.".into());
        }
        self.busy = true;
        self.back = None;
        self.version += 1;
        Ok(())
    }
    pub fn release(&mut self, error: &str) {
        self.busy = false;
        self.error = error.into();
        self.version += 1
    }
    /// Whether somebody else works in this session, unless it was used here since the restart.
    pub fn look_around(&mut self, lib: &Library) {
        let Some((state, error)) = &self.back else {
            return;
        };
        let id = &self.info.id;
        let changed = lib.sessions.get(id).map_or(0, |s| s.changed);
        let away = elsewhere(lib.live.contains_key(id), changed, goals::now());
        let (state, error) = if away {
            ("Open elsewhere", ELSEWHERE)
        } else {
            (&**state, &**error)
        };
        if self.state != state {
            (self.state, self.error) = (state.into(), error.into());
            self.version += 1
        }
    }
    pub fn control(&mut self, action: &str, prompt: &str, version: u64) -> Result<(), String> {
        if version != self.version || self.busy {
            return Err("Session changed. Check its latest status first.".into());
        }
        let tid = self.info.native.clone();
        match action {
            "send" if self.state == "Ready" => {
                self.call(
                    "turn/start",
                    json!({"threadId":tid,"input":[{"type":"text","text":prompt}]}),
                )?;
                self.output.clear();
                self.error.clear();
                self.busy = true;
                self.change("Starting");
            }
            "steer" if self.state == "Running" && !self.turn.is_empty() => {
                self.call("turn/steer",json!({"threadId":tid,"expectedTurnId":self.turn,"input":[{"type":"text","text":prompt}]}))?;
                self.busy = true;
                self.version += 1;
            }
            "interrupt" if self.state == "Running" && !self.turn.is_empty() => {
                self.call("turn/interrupt", json!({"threadId":tid,"turnId":self.turn}))?;
                self.busy = true;
                self.version += 1;
            }
            "take" if self.state == "Open elsewhere" => {
                (self.state, self.error) = self.back.take().unwrap_or_default();
                self.version += 1;
            }
            // The agent goes with its input. Its history stays.
            "forget" if !matches!(&*self.state, "Starting" | "Running" | "Needs you") => {
                if let Some(store) = &self.store {
                    store.unmanage(&self.info.id).map_err(|e| e.to_string())?
                }
            }
            "accept" | "decline" if self.approval.is_some() => {
                let approval = self.approval.as_ref().unwrap();
                let input = self.input.as_mut().ok_or("Session disconnected")?;
                send(
                    input,
                    json!({"id":approval["id"],"result":{"decision":action}}),
                )?;
                self.approval = None;
                self.change("Running");
            }
            _ => return Err("This action is unavailable for this session".into()),
        }
        Ok(())
    }
    /// An event of a turn of Claude Code.
    fn hear(&mut self, v: &Value) {
        if v["type"] == "rate_limit_event" {
            self.info.history.claude_event(v)
        }
        if v["type"] == "assistant"
            && let Some(content) = v["message"]["content"].as_array()
        {
            let answer = content
                .iter()
                .filter(|x| x["type"] == "text")
                .filter_map(|x| x["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if !answer.is_empty() {
                self.output = clip(&answer, 64000)
            }
        }
    }
    fn receive(&mut self, v: Value) {
        let method = v["method"].as_str().unwrap_or("");
        if method.is_empty() {
            if let Some(id) = v["id"].as_u64()
                && let Some(sent) = self.pending.remove(&id)
            {
                self.busy = false;
                if !v["error"].is_null() {
                    self.error = clip(
                        v["error"]["message"].as_str().unwrap_or("Request failed"),
                        300,
                    );
                    if sent == "turn/start" {
                        self.change("Ready")
                    } else {
                        self.version += 1
                    }
                } else if sent == "turn/start" && self.state == "Starting" {
                    self.turn = v["result"]["turn"]["id"].as_str().unwrap_or("").into();
                    self.change("Running");
                }
            }
            return;
        }
        let p = &v["params"];
        let same = p["threadId"].as_str() == Some(self.info.native.as_str());
        let turn = p["turnId"]
            .as_str()
            .or_else(|| p["turn"]["id"].as_str())
            .unwrap_or("");
        let matching = !turn.is_empty() && turn == self.turn;
        if !v["id"].is_null() {
            if same
                && matching
                && self.approval.is_none()
                && matches!(
                    method,
                    "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
                )
            {
                let detail = p["command"].as_str().or(p["grantRoot"].as_str());
                if let Some(detail) = detail.filter(|s| !s.is_empty() && s.len() <= 8192) {
                    self.approval = Some(
                        json!({"id":v["id"],"detail":detail,"reason":p["reason"],"cwd":p["cwd"]}),
                    );
                    self.change("Needs you");
                    return;
                }
            }
            if let Some(input) = &mut self.input {
                let _ = send(
                    input,
                    json!({"id":v["id"],"error":{"code":-32601,"message":"Unsupported request. No permission granted."}}),
                );
            }
            self.error = "An unsupported agent request was declined. Check the session.".into();
            return;
        }
        if !same {
            return;
        }
        match method {
            "turn/started" if !turn.is_empty() && (self.state == "Starting" || matching) => {
                self.turn = turn.into();
                self.busy = false;
                self.change("Running")
            }
            "item/agentMessage/delta" if matching => {
                if self.output.len() < 64000 {
                    self.output.push_str(&clip(
                        p["delta"].as_str().unwrap_or(""),
                        64000 - self.output.len(),
                    ))
                }
            }
            "item/completed" if matching && p["item"]["type"] == "agentMessage" => {
                self.output = clip(p["item"]["text"].as_str().unwrap_or(""), 64000);
            }
            "turn/completed" if matching => {
                self.turn.clear();
                self.busy = false;
                self.approval = None;
                if let Some(err) = p["turn"]["error"]["message"].as_str() {
                    self.error = clip(err, 300)
                }
                self.change("Ready");
            }
            "serverRequest/resolved"
                if self
                    .approval
                    .as_ref()
                    .is_some_and(|a| a["id"] == p["requestId"]) =>
            {
                self.approval = None;
                self.change("Running");
            }
            _ => (),
        }
    }
}
/// What becomes of a session after a restart, as state and error. None if it is not managed again.
fn after(m: &Managed, transcript: bool, now: i64) -> Option<(String, String)> {
    if !transcript || now - m.updated > KEEP {
        return None;
    }
    Some(match &*m.state {
        "Starting" | "Running" | "Needs you" => ("Interrupted".into(), RESTARTED.into()),
        _ => ("Ready".into(), m.error.clone()),
    })
}
/// Whether another program may work in a session: one has it `open`, or its transcript just changed.
fn elsewhere(open: bool, changed: i64, now: i64) -> bool {
    open || now - changed < 60_000
}
/// Manage the sessions again that an earlier Tyrant started. No agent starts here.
pub fn restore(jobs: &Jobs, store: &Arc<Store>, turns: &Path, lib: &Library) {
    let rows = store.managed().unwrap_or_else(|e| {
        eprintln!("Sessions: {e}");
        vec![]
    });
    let mut all = jobs.lock().unwrap();
    for m in rows {
        // One that was used before this got to it.
        if all.contains_key(&m.id) {
            continue;
        }
        let dir = turns.join(&m.native);
        let transcript = lib.sessions.get(&m.id);
        let turn = dir.exists();
        let back = after(&m, transcript.is_some(), goals::now());
        if !turn && back.is_none() {
            if goals::now() - m.updated > KEEP {
                let _ = store.unmanage(&m.id);
            }
            continue;
        }
        let mut info = Session::new(&m.agent, &m.native);
        (info.cwd, info.model, info.profile) = (m.cwd, m.model, m.profile);
        info.title = transcript.map(|s| s.title.clone()).unwrap_or_default();
        let mut job = Job::new(info, "", m.write, Some(store.clone()));
        job.info.updated = transcript.map_or(m.updated.to_string(), |s| s.updated.clone());
        if turn {
            job.state = "Running".into();
            let over = !worker::going(&dir, 0);
            follow(jobs.clone(), dir, m.id.clone(), None, over)
        } else {
            job.busy = false;
            job.back = back;
            job.look_around(lib)
        }
        all.insert(m.id, job);
    }
}
/// The thread in an answer from Codex, which has to be the one that was asked for.
fn thread(result: &Value, wanted: Option<&str>) -> Result<String, String> {
    let id = result["thread"]["id"].as_str().filter(|s| safe_id(s));
    let id = id.ok_or("Codex did not return a valid thread")?;
    if wanted.is_some_and(|w| w != id) {
        return Err("Codex opened another thread. Your message was not sent.".into());
    }
    Ok(id.into())
}
/// Start a new thread, or go on with the one that `info` names if `resume` says so.
pub fn launch_codex(
    jobs: Jobs,
    store: &Arc<Store>,
    mut info: Session,
    prompt: &str,
    write: bool,
    resume: bool,
) -> Result<String, String> {
    let mut child = command("codex")
        .args(["app-server", "--stdio"])
        .current_dir(&info.cwd)
        .spawn()
        .map_err(|_| "Could not launch codex")?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(128);
    thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && tx.send(v).is_err()
            {
                break;
            }
        }
    });
    let setup = || -> Result<Job, String> {
        let handshake = |id: u64| -> Result<Value, String> {
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                let v = rx
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .map_err(|_| "Codex did not finish connecting. Check its CLI configuration.")?;
                if v["id"] == id && v["method"].is_null() {
                    if !v["error"].is_null() {
                        return Err(clip(
                            v["error"]["message"]
                                .as_str()
                                .unwrap_or("Codex connection failed"),
                            300,
                        ));
                    }
                    return Ok(v["result"].clone());
                }
            }
        };
        send(
            &mut input,
            json!({"method":"initialize","id":1,"params":{"clientInfo":{"name":"tyrant","title":"Tyrant","version":"0.1.0"}}}),
        )?;
        handshake(1)?;
        send(&mut input, json!({"method":"initialized","params":{}}))?;
        let mut params = json!({"cwd":info.cwd,"sandbox":if write{"workspace-write"}else{"read-only"},"approvalPolicy":"on-request"});
        // The sandbox is said again, because it would come from the settings. The model would not.
        if resume {
            params["threadId"] = json!(info.native);
            params["excludeTurns"] = json!(true)
        } else if !info.model.is_empty() {
            params["model"] = json!(info.model)
        }
        let method = if resume {
            "thread/resume"
        } else {
            "thread/start"
        };
        send(&mut input, json!({"method":method,"id":2,"params":params}))?;
        let result = handshake(2)?;
        info.native = thread(&result, resume.then_some(&*info.native))?;
        if let Some(model) = result["model"].as_str() {
            info.model = model.into()
        }
        let mut job = Job::new(info, prompt, write, Some(store.clone()));
        job.input = Some(input);
        job.call(
            "turn/start",
            json!({"threadId":job.info.native,"input":[{"type":"text","text":prompt}]}),
        )?;
        Ok(job)
    };
    let mut job = match setup() {
        Ok(j) => j,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let id = job.info.id.clone();
    let mut all = jobs.lock().unwrap();
    if let Some(previous) = all.get(&id) {
        job.version = previous.version + 1
    }
    job.save();
    all.insert(id.clone(), job);
    drop(all);
    let key = id.clone();
    thread::spawn(move || {
        for value in rx {
            if let Some(j) = jobs.lock().unwrap().get_mut(&key) {
                j.receive(value)
            } else {
                break;
            }
        }
        let _ = child.wait();
        if let Some(j) = jobs.lock().unwrap().get_mut(&key) {
            j.input = None;
            j.approval = None;
            j.busy = false;
            j.change("Disconnected")
        }
    });
    Ok(id)
}

pub fn random_id() -> std::io::Result<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let raw = format!("{:032x}", u128::from_be_bytes(b));
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &raw[..8],
        &raw[8..12],
        &raw[12..16],
        &raw[16..20],
        &raw[20..]
    ))
}
/// Start a turn that outlives this process. A `version` goes on with the session as it was then.
pub fn launch_claude(
    jobs: Jobs,
    store: &Arc<Store>,
    turns: &Path,
    mut info: Session,
    prompt: &str,
    version: Option<u64>,
) -> Result<String, String> {
    if version.is_none() {
        info.native = random_id().map_err(|_| "Unable to allocate a session")?;
        info.finish()
    }
    let key = info.id.clone();
    let mut all = jobs.lock().unwrap();
    if let Some(version) = version
        && !all.get(&key).is_some_and(|j| j.idle(version))
    {
        return Err("Claude session is no longer ready".into());
    }
    let native = info.native.clone();
    let kind = if version.is_some() {
        "follow-up"
    } else {
        "turn"
    };
    // The human trusts the project here, and watches the time.
    let spec = json!({"agent":"Claude Code","kind":kind,"session":native,"cwd":info.cwd,
        "model":info.model,"profile":info.profile,"prompt":prompt,"trust":true,"hours":1e6});
    let child = worker::launch(turns, &native, &spec).map_err(|_| "Could not start Claude Code")?;
    let mut job = Job::new(info, prompt, false, Some(store.clone()));
    if let Some(previous) = all.get(&key) {
        job.version = previous.version + 1
    }
    job.change("Running");
    all.insert(key.clone(), job);
    drop(all);
    follow(jobs, turns.join(native), key.clone(), Some(child), false);
    Ok(key)
}
/// Read a turn of Claude Code to its end. An earlier Tyrant may have started it. If it was `over`
/// before this one came, somebody else may have gone on with the session.
fn follow(jobs: Jobs, dir: PathBuf, id: String, child: Option<Child>, over: bool) {
    let begin = goals::now();
    thread::spawn(move || {
        let (mut input, mut line, mut error) = (None, vec![], false);
        for i in 0u64.. {
            // Whoever is gone wrote its last word before that.
            let ended = dir.join("exit").exists() || (i % 10 == 0 && !worker::going(&dir, begin));
            if input.is_none() {
                input = File::open(dir.join("out.jsonl")).ok().map(BufReader::new)
            }
            while let Some(input) = &mut input
                && input.read_until(b'\n', &mut line).is_ok_and(|n| n > 0)
                && line.ends_with(b"\n")
            {
                let v: Value = serde_json::from_slice(&line).unwrap_or_default();
                line.clear();
                if v["type"] == "result" {
                    error = v["is_error"] == true
                }
                if let Some(j) = jobs.lock().unwrap().get_mut(&id) {
                    j.hear(&v)
                }
            }
            if ended {
                break;
            }
            thread::sleep(Duration::from_millis(100))
        }
        if let Some(mut child) = child {
            let _ = child.wait();
        }
        let mut all = jobs.lock().unwrap();
        if let Some(j) = all.get_mut(&id) {
            j.busy = false;
            if worker::number(&dir, "exit") == Some(0) && !error {
                j.change("Ready")
            } else {
                j.error = fs::read_to_string(dir.join("absent")).unwrap_or("Claude Code could not complete the turn. Check the CLI login and project settings.".into());
                j.change("Failed")
            }
            if over {
                j.back = Some((j.state.clone(), j.error.clone()))
            }
        }
        // The next turn takes this place.
        let _ = fs::remove_dir_all(dir);
    });
}
pub fn queue(id: &str, prompt: &str) -> Result<(), String> {
    if !safe_id(id) {
        return Err("Invalid thread ID".into());
    }
    let status = command("codex")
        .args(["queue", "--thread", id, "--message", prompt])
        .stdin(Stdio::null())
        .status()
        .map_err(|_| "Cannot reach the Codex CLI")?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not confirm queueing. Check the thread before retrying.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignore_other_thread_or_old_turn() {
        let mut j = Job::new(Session::new("Codex", "alpha"), "hello", false, None);
        j.receive(
            json!({"method":"turn/started","params":{"threadId":"alpha","turn":{"id":"one"}}}),
        );
        let v = j.version;
        j.receive(
            json!({"method":"turn/completed","params":{"threadId":"other","turn":{"id":"one"}}}),
        );
        j.receive(
            json!({"method":"turn/completed","params":{"threadId":"alpha","turn":{"id":"old"}}}),
        );
        assert_eq!(v, j.version);
        assert_eq!(j.state, "Running");
        j.receive(json!({"id":7,"method":"item/commandExecution/requestApproval","params":{"threadId":"alpha","turnId":"one","command":"echo ok"}}));
        assert_eq!(j.state, "Needs you");
        assert!(j.control("accept", "", v).is_err());
        j.receive(
            json!({"method":"turn/completed","params":{"threadId":"alpha","turn":{"id":"one"}}}),
        );
        assert_eq!(j.state, "Ready");
        assert!(j.approval.is_none());
    }
    #[test]
    fn a_restart_keeps_what_is_still_there() {
        let day = 24 * 3600 * 1000;
        let saved = |state: &str, error: &str| Managed {
            state: state.into(),
            error: error.into(),
            updated: 100 * day,
            ..Default::default()
        };
        let state = |s: &str| after(&saved(s, "why"), true, 101 * day).unwrap();
        for s in ["Ready", "Failed"] {
            assert_eq!(state(s), ("Ready".into(), "why".into()))
        }
        for s in ["Starting", "Running", "Needs you"] {
            assert_eq!(state(s), ("Interrupted".into(), RESTARTED.into()))
        }
        let ready = saved("Ready", "");
        assert!(after(&ready, false, 101 * day).is_none());
        assert!(after(&ready, true, 114 * day).is_some());
        assert!(after(&ready, true, 114 * day + 1).is_none());
    }
    #[test]
    fn a_session_open_elsewhere_waits() {
        assert!(elsewhere(true, 0, 90_000) && elsewhere(false, 30_001, 90_000));
        assert!(!elsewhere(false, 30_000, 90_000));
        let mut j = Job::new(Session::new("Codex", "alpha"), "", false, None);
        (j.busy, j.back) = (false, Some(("Interrupted".into(), RESTARTED.into())));
        let mut lib = Library::default();
        lib.live.insert(j.info.id.clone(), "Open".into());
        j.look_around(&lib);
        assert_eq!((&*j.state, &*j.error), ("Open elsewhere", ELSEWHERE));
        assert!(j.claim(j.version).is_err() && j.control("send", "x", j.version).is_err());
        lib.live.clear();
        j.look_around(&lib);
        assert_eq!((&*j.state, &*j.error), ("Interrupted", RESTARTED));
        // The human knows better.
        lib.live.insert(j.info.id.clone(), "Open".into());
        j.look_around(&lib);
        assert!(j.control("take", "", j.version - 1).is_err());
        j.control("take", "", j.version).unwrap();
        j.look_around(&lib);
        assert_eq!(j.state, "Interrupted");
        j.claim(j.version).unwrap();
        assert!(j.claim(j.version).is_err());
    }
    #[test]
    fn only_the_thread_that_was_asked_for() {
        let [a, b] = [random_id().unwrap(), random_id().unwrap()];
        let answer = json!({"thread":{"id":a}});
        assert_eq!(thread(&answer, None), Ok(a.clone()));
        assert_eq!(thread(&answer, Some(&a)), Ok(a));
        assert!(
            thread(&answer, Some(&b))
                .unwrap_err()
                .contains("another thread")
        );
        assert!(thread(&json!({}), Some(&b)).is_err());
    }
    #[test]
    fn accepts_only_native_ids() {
        assert!(safe_id(&random_id().unwrap()));
        assert!(!safe_id("--last"));
        assert!(!safe_id("my project"));
    }
}
