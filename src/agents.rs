use crate::{
    connect,
    library::{Session, clip},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, SystemTime},
};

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
    next: u64,
    pending: HashMap<u64, String>,
}
fn now() -> String {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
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
    fn new(agent: &str, id: &str, cwd: &Path, model: &str, prompt: &str) -> Self {
        let mut info = Session::new(agent, id);
        info.cwd = cwd.to_string_lossy().into_owned();
        info.model = model.into();
        info.push("user", prompt, &now());
        info.finish();
        Self {
            info,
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
        self.version += 1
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
pub fn launch_codex(
    jobs: Jobs,
    cwd: &Path,
    model: &str,
    prompt: &str,
    write: bool,
) -> Result<String, String> {
    let mut child = command("codex")
        .args(["app-server", "--stdio"])
        .current_dir(cwd)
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
        let mut params = json!({"cwd":cwd,"sandbox":if write{"workspace-write"}else{"read-only"},"approvalPolicy":"on-request"});
        if !model.is_empty() {
            params["model"] = json!(model)
        }
        send(
            &mut input,
            json!({"method":"thread/start","id":2,"params":params}),
        )?;
        let result = handshake(2)?;
        let id = result["thread"]["id"]
            .as_str()
            .filter(|s| safe_id(s))
            .ok_or("Codex did not return a valid thread")?;
        let mut job = Job::new(
            "Codex",
            id,
            cwd,
            result["model"].as_str().unwrap_or(model),
            prompt,
        );
        job.input = Some(input);
        job.call(
            "turn/start",
            json!({"threadId":id,"input":[{"type":"text","text":prompt}]}),
        )?;
        Ok(job)
    };
    let job = match setup() {
        Ok(j) => j,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let id = job.info.id.clone();
    jobs.lock().unwrap().insert(id.clone(), job);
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
pub fn launch_claude(
    jobs: Jobs,
    cwd: &Path,
    model: &str,
    prompt: &str,
    profile: &str,
    resume: Option<(&str, u64)>,
) -> Result<String, String> {
    let native = if let Some((id, _)) = resume {
        id.to_owned()
    } else {
        random_id().map_err(|_| "Unable to allocate a session")?
    };
    let key = format!("Local:Claude Code:{native}");
    let mut all = jobs.lock().unwrap();
    if let Some((_, version)) = resume
        && !all
            .get(&key)
            .is_some_and(|j| j.version == version && j.state == "Ready" && !j.busy)
    {
        return Err("Claude session is no longer ready".into());
    }
    let mut cmd = command("claude");
    connect::claude_env(&mut cmd, profile);
    cmd.current_dir(cwd).args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-mode",
        "plan",
        "--permission-prompts",
        "none",
        if resume.is_some() {
            "--resume"
        } else {
            "--session-id"
        },
        &native,
    ]);
    if !model.is_empty() {
        cmd.args(["--model", model]);
    }
    let mut child = cmd.spawn().map_err(|_| "Could not start Claude Code")?;
    let input = child.stdin.take().unwrap();
    let mut job = Job::new("Claude Code", &native, cwd, model, prompt);
    job.info.profile = profile.into();
    job.info.finish();
    if let Some(previous) = all.get(&key) {
        job.version = previous.version + 1
    }
    job.change("Running");
    all.insert(key.clone(), job);
    drop(all);
    let text = prompt.to_owned();
    let id = key.clone();
    thread::spawn(move || {
        let mut stdin = input;
        let accepted = stdin.write_all(text.as_bytes()).is_ok();
        drop(stdin);
        let mut error = false;
        for line in BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
        {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if v["type"] == "rate_limit_event"
                && let Some(j) = jobs.lock().unwrap().get_mut(&id)
            {
                j.info.history.claude_event(&v)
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
                if !answer.is_empty()
                    && let Some(j) = jobs.lock().unwrap().get_mut(&id)
                {
                    j.output = clip(&answer, 64000)
                }
            }
            if v["type"] == "result" {
                error = v["is_error"] == true
            }
        }
        let success = child.wait().is_ok_and(|s| s.success());
        if let Some(j) = jobs.lock().unwrap().get_mut(&id) {
            j.busy = false;
            if success && accepted && !error {
                j.change("Ready")
            } else {
                j.change("Failed");
                j.error="Claude Code could not complete the turn. Check the CLI login and project settings.".into()
            }
        }
    });
    Ok(key)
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
        let mut j = Job::new("Codex", "alpha", Path::new("/tmp"), "test", "hello");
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
    fn accepts_only_native_ids() {
        assert!(safe_id(&random_id().unwrap()));
        assert!(!safe_id("--last"));
        assert!(!safe_id("my project"));
    }
}
