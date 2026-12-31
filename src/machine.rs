//! Other machines that run agents for goals. Each one has a thread here with a single SSH
//! connection to `tyrant host` there. All decisions stay in the store: a thread only carries out
//! what `goals::Away` says, and brings results home.
use crate::{
    connect::SSH,
    goals::{Away, Hello, Outcome, Store},
    host::{PROTOCOL, TAKEN},
    library::{clip, private},
    usage::Window,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

/// Its login shell knows where the agents are. An installed Tyrant is found first.
const HOST: &str = r#"exec sh -lc 'PATH="$HOME/.tyrant/bin:$PATH"; exec tyrant host'"#;
const PAUSE: Duration = Duration::from_millis(200);
const POLL: Duration = Duration::from_secs(2);
const ANSWER: Duration = Duration::from_secs(30);
/// Codex may take that long to name its limits.
const LIMITS: Duration = Duration::from_secs(60);
const FIRST_WAIT: Duration = Duration::from_secs(2);
const LAST_WAIT: Duration = Duration::from_secs(60);
/// How long a machine that could not start a run gets no other, in ms.
const HOLD: i64 = 60_000;
/// A longer line is no answer.
const MAX_LINE: u64 = 256 * 1024 * 1024;

/// Why a connection ended.
#[derive(Debug, PartialEq)]
struct Trouble {
    state: &'static str,
    text: String,
}
fn offline(text: impl Into<String>) -> Trouble {
    Trouble {
        state: "offline",
        text: text.into(),
    }
}
fn error(text: impl Into<String>) -> Trouble {
    Trouble {
        state: "error",
        text: text.into(),
    }
}
impl From<Box<dyn std::error::Error + Send + Sync>> for Trouble {
    fn from(e: Box<dyn std::error::Error + Send + Sync>) -> Self {
        error(e.to_string())
    }
}
type Result<T> = std::result::Result<T, Trouble>;
/// The other machine answers with an error, which does not end the connection.
type Answer<T> = std::result::Result<T, String>;

/// Read the first line of the other side. None for anything a login shell may print before it.
fn greeting(line: &str) -> Option<Result<Hello>> {
    let mut v: Value = serde_json::from_str(line).ok()?;
    let hello = v.get_mut("hello")?.take();
    // Its number comes first, since everything else may change with it.
    let protocol = hello["protocol"].as_i64().unwrap_or(0);
    Some(if protocol < PROTOCOL {
        Err(error("Update Tyrant there: it speaks an older protocol"))
    } else if protocol > PROTOCOL {
        Err(error(
            "Update Tyrant here: the other one speaks a newer protocol",
        ))
    } else {
        match serde_json::from_value::<Hello>(hello) {
            Ok(h) if h.git => Ok(h),
            Ok(_) => Err(error("Git is not installed there")),
            Err(_) => Err(error("Unexpected answer")),
        }
    })
}
/// Why there was no greeting, from how `ssh` ended and what it said.
fn refusal(code: Option<i32>, said: &str) -> Trouble {
    let last = said.lines().map(str::trim).rfind(|l| !l.is_empty());
    let last = clip(last.unwrap_or("no answer"), 200);
    match code {
        Some(127) => error("Tyrant is not installed there"),
        _ if said.contains("Unknown argument") => {
            error("Update Tyrant there: it speaks an older protocol")
        }
        None | Some(255) => offline(format!("Cannot connect: {last}")),
        _ => error(format!("Tyrant did not start there: {last}")),
    }
}

struct Link {
    child: Child,
    input: ChildStdin,
    lines: mpsc::Receiver<String>,
    said: Arc<Mutex<String>>,
    next: u64,
    /// A question about limits that is not answered yet, and when it was asked.
    asked: Option<(u64, Instant)>,
    limits: Option<Vec<Window>>,
}
impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Link {
    fn open(name: &str) -> Result<(Self, Hello)> {
        let mut child = Command::new("ssh")
            .args(SSH)
            .args(["--", name, HOST])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| error(format!("ssh did not start: {e}")))?;
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let errors = child.stderr.take().unwrap();
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let mut line = String::new();
                let read = (&mut output).take(MAX_LINE).read_line(&mut line);
                if !matches!(read, Ok(n) if n > 0) || tx.send(line).is_err() {
                    return;
                }
            }
        });
        let said = Arc::new(Mutex::new(String::new()));
        let log = said.clone();
        thread::spawn(move || {
            for line in BufReader::new(errors).lines().map_while(|l| l.ok()) {
                let mut log = log.lock().unwrap();
                if log.len() > 8192 {
                    log.clear()
                }
                *log += &(line + "\n")
            }
        });
        let mut link = Self {
            child,
            input,
            lines,
            said,
            next: 0,
            asked: None,
            limits: None,
        };
        let end = Instant::now() + ANSWER;
        loop {
            match link
                .lines
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    if let Some(hello) = greeting(&line) {
                        return Ok((link, hello?));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(offline("Tyrant did not answer there"));
                }
                Err(_) => {
                    let code = link.code();
                    return Err(refusal(code, &link.said.lock().unwrap()));
                }
            }
        }
    }
    /// The exit code of a connection that closed.
    fn code(&mut self) -> Option<i32> {
        for _ in 0..100 {
            if let Ok(Some(status)) = self.child.try_wait() {
                // Whatever it said last is on its way.
                thread::sleep(Duration::from_millis(20));
                return status.code();
            }
            thread::sleep(Duration::from_millis(10))
        }
        None
    }
    fn send(&mut self, mut request: Value) -> Result<u64> {
        self.next += 1;
        request["id"] = json!(self.next);
        writeln!(self.input, "{request}").map_err(|_| offline("The connection was lost"))?;
        Ok(self.next)
    }
    /// The next answer, unless it is the one about limits.
    fn receive(&mut self, limit: Duration) -> Result<Option<Value>> {
        let line = match self.lines.recv_timeout(limit) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => return Ok(None),
            Err(_) => return Err(offline("The connection was lost")),
        };
        let v: Value = serde_json::from_str(&line).map_err(|_| error("Unexpected answer"))?;
        if let Some((id, _)) = self.asked
            && v["id"] == id
        {
            self.asked = None;
            self.limits = serde_json::from_value(v["ok"].clone()).ok();
            return Ok(None);
        }
        Ok(Some(v))
    }
    fn call(&mut self, request: Value) -> Result<Answer<Value>> {
        let id = self.send(request)?;
        let end = Instant::now() + ANSWER;
        while Instant::now() < end {
            let left = end.saturating_duration_since(Instant::now());
            let Some(mut v) = self.receive(left)? else {
                continue;
            };
            if v["id"] != id {
                return Err(error("Unexpected answer"));
            }
            return Ok(match v["error"].as_str() {
                Some(e) => Err(e.into()),
                None => Ok(v["ok"].take()),
            });
        }
        Err(offline("The connection stopped answering"))
    }
    /// Let some time pass. Fails as soon as the connection is gone.
    fn rest(&mut self) -> Result<()> {
        if self.asked.is_some_and(|(_, at)| at.elapsed() > LIMITS) {
            return Err(offline("The connection stopped answering"));
        }
        match self.receive(PAUSE)? {
            Some(_) => Err(error("Unexpected answer")),
            None => Ok(()),
        }
    }
}

/// Keep the connection to one machine, for as long as it is needed. `live` allows questions about
/// limits. Runs there go on without a connection, and are picked up again with the next one.
pub fn watch(store: &Store, runs: &Path, name: &str, live: bool) {
    let mut wait = FIRST_WAIT;
    let needed = || {
        store
            .contacts()
            .is_ok_and(|all| all.iter().any(|n| n == name))
    };
    store.contact(name, "connecting", "Connecting…");
    while needed() {
        let trouble = match Link::open(name) {
            Ok((link, hello)) => {
                wait = FIRST_WAIT;
                let mut post = Post {
                    store,
                    runs,
                    name,
                    link,
                    tips: HashMap::new(),
                    urls: HashMap::new(),
                    stopped: HashMap::new(),
                    polled: None,
                    asked: None,
                    hit: false,
                    live,
                };
                match store.greeted(name, &hello) {
                    Ok(()) => {
                        store.contact(name, "connected", "Connected");
                        match post.work() {
                            Ok(()) => break,
                            Err(trouble) => trouble,
                        }
                    }
                    Err(e) => e.into(),
                }
            }
            Err(trouble) => trouble,
        };
        store.contact(name, trouble.state, &trouble.text);
        let begin = Instant::now();
        while begin.elapsed() < wait && needed() {
            // Nothing that is still here ever got there, so others may take it.
            if let Err(e) = store.unsent(name, &format!("{name} cannot be reached")) {
                eprintln!("Machine {name}: {e}")
            }
            thread::sleep(PAUSE)
        }
        wait = (wait * 2).min(LAST_WAIT)
    }
    store.forget(name)
}

/// The work on one connection.
struct Post<'a> {
    store: &'a Store,
    runs: &'a Path,
    name: &'a str,
    link: Link,
    /// Where each branch of a goal is there, as far as this connection pushed it.
    tips: HashMap<String, String>,
    /// The Git address of each goal's repository there.
    urls: HashMap<String, String>,
    /// When a cancelled run was last asked to stop.
    stopped: HashMap<String, Instant>,
    polled: Option<Instant>,
    asked: Option<Instant>,
    /// A Codex run ended at a limit since then.
    hit: bool,
    live: bool,
}
impl Post<'_> {
    /// Returns once nothing needs this connection any more.
    fn work(&mut self) -> Result<()> {
        loop {
            if !self.store.contacts()?.iter().any(|n| n == self.name) {
                return Ok(());
            }
            let all = self.store.away(self.name)?;
            self.clean(&all)?;
            for a in &all {
                match a.state.as_str() {
                    "new" => self.start(a)?,
                    // It may have arrived before the last connection ended. Asking twice is safe.
                    "sent" => match self.address(&a.goal)? {
                        Ok(_) => self.send(a, &self.store.spec(&a.run)?)?,
                        Err(e) => self.store.hold(self.name, &e, HOLD),
                    },
                    _ => (),
                }
            }
            if self.polled.is_none_or(|t| t.elapsed() >= POLL) {
                self.poll(&all)?;
                self.polled = Some(Instant::now())
            }
            self.limits()?;
            self.link.rest()?
        }
    }
    /// Bring everything there that a run needs, then start it.
    fn start(&mut self, a: &Away) -> Result<()> {
        let Ok(spec) = self.store.spec(&a.run) else {
            // Cancelled a moment ago.
            return Ok(());
        };
        let sent = self.supply(a, &spec)?;
        match sent {
            // From here on it may run, whatever happens.
            Ok(()) if self.store.step(&a.run, "new", "sent")? => self.send(a, &spec),
            Ok(()) => Ok(()),
            Err(e) => {
                // Git fails first when the connection breaks, which is no reason for a pause.
                self.link.rest()?;
                self.refuse(a, &e)
            }
        }
    }
    fn send(&mut self, a: &Away, spec: &Value) -> Result<()> {
        let request = json!({"op":"start","run":a.run,"spec":spec});
        match self.link.call(request)? {
            Ok(_) => {
                self.store.step(&a.run, "sent", "going")?;
                Ok(())
            }
            // A connection that was given up still had requests on their way, maybe also for this
            // run. It stays `sent`, and is sent again after the repository is claimed again.
            Err(e) if e == TAKEN => {
                self.urls.remove(&a.goal);
                Ok(())
            }
            Err(e) => self.refuse(a, &e),
        }
    }
    /// This run did not start. Nothing else starts there for a while.
    fn refuse(&mut self, a: &Away, why: &str) -> Result<()> {
        self.store.hold(self.name, why, HOLD);
        self.store.unstart(&a.run, why)?;
        Ok(self.store.unsent(self.name, why)?)
    }
    /// Make the goal's repository there and push the branches that this run needs, unless they
    /// are there.
    fn supply(&mut self, a: &Away, spec: &Value) -> Result<Answer<()>> {
        let trees = self.store.home(&a.goal, self.name)?;
        let tip = match trees.found() {
            Ok(tip) => tip,
            Err(e) => return Ok(Err(e)),
        };
        let url = match self.address(&a.goal)? {
            Ok(url) => url,
            Err(e) => return Ok(Err(e)),
        };
        let names = spec["branches"].as_array().into_iter().flatten();
        let mut tips = vec![(a.goal.clone(), tip)];
        for name in names.filter_map(Value::as_str).filter(|n| *n != a.goal) {
            // An earlier attempt may have left no branch.
            if let Some(tip) = trees.tip(name) {
                tips.push((name.into(), tip))
            }
        }
        tips.retain(|(name, tip)| self.tips.get(name) != Some(tip));
        if tips.is_empty() {
            return Ok(Ok(()));
        }
        if let Err(e) = trees.push(&url, &tips) {
            return Ok(Err(e));
        }
        self.tips.extend(tips);
        Ok(Ok(()))
    }
    /// The Git address of a goal's repository there. Asking for it also makes the repository, and
    /// ends the say of every earlier connection about this goal.
    fn address(&mut self, goal: &str) -> Result<Answer<String>> {
        if let Some(url) = self.urls.get(goal) {
            return Ok(Ok(url.clone()));
        }
        let path = match self.link.call(json!({"op":"repo","goal":goal}))? {
            Ok(path) => path,
            Err(e) => return Ok(Err(e)),
        };
        let path = path.as_str().filter(|p| p.starts_with('/'));
        let url = format!(
            "{}:{}",
            self.name,
            path.ok_or_else(|| error("Unexpected answer"))?
        );
        self.urls.insert(goal.into(), url.clone());
        Ok(Ok(url))
    }
    fn poll(&mut self, all: &[Away]) -> Result<()> {
        for a in all.iter().filter(|a| a.state == "stop") {
            if let Err(e) = self.address(&a.goal)? {
                eprintln!("Machine {}: {e}", self.name)
            }
            let asked = self.stopped.get(&a.run);
            if asked.is_none_or(|t| t.elapsed() > 5 * POLL) {
                if let Err(e) = self.link.call(json!({"op":"stop","run":a.run}))? {
                    eprintln!("Machine {}: {e}", self.name)
                }
                self.stopped.insert(a.run.clone(), Instant::now());
            }
        }
        // The list is from before the steps above, so a run that just started waits for the next one.
        let open: Vec<_> = all
            .iter()
            .filter(|a| matches!(a.state.as_str(), "going" | "stop"))
            .collect();
        if open.is_empty() {
            return Ok(());
        }
        let runs: Vec<_> = open.iter().map(|a| &a.run).collect();
        let states = self.link.call(json!({"op":"poll","runs":runs}))?;
        let states = states.map_err(error)?;
        for a in open {
            let v = &states[&a.run];
            let state = v["state"].as_str();
            self.store.hush(&a.run, v["quiet"].as_u64().unwrap_or(0));
            if state == Some("running") {
                continue;
            }
            if a.state == "stop" {
                self.stopped.remove(&a.run);
                self.store.step(&a.run, "stop", "over")?;
                continue;
            }
            let end = match state {
                Some("done" | "gone") => serde_json::from_value(v["outcome"].clone())
                    .map_err(|_| error("Unexpected answer"))?,
                Some("unknown") => Outcome {
                    error: format!("{} does not know this run any more.", self.name),
                    ..Default::default()
                },
                _ => return Err(error("Unexpected answer")),
            };
            self.finish(a, &end, !v["branch"].is_null())?
        }
        Ok(())
    }
    /// Bring the work of a run home, and only then count it.
    fn finish(&mut self, a: &Away, end: &Outcome, work: bool) -> Result<()> {
        if work {
            let trees = self.store.home(&a.goal, self.name)?;
            let fetched = self
                .address(&a.goal)?
                .and_then(|url| trees.fetch(&url, &a.run));
            if let Err(e) = fetched {
                // The work stays there, and the task keeps running until it is here.
                self.link.rest()?;
                let text = format!("The work of task {} cannot be fetched. {e}", a.n);
                self.store.hold(self.name, &text, 10_000);
                return Ok(());
            }
        }
        // For everyone who looks at the run here, it is over and its work is committed.
        let dir = self.runs.join(&a.run);
        let mark = || {
            private(self.runs)?;
            private(&dir)?;
            fs::write(dir.join("commit"), "")?;
            fs::write(dir.join("exit"), if end.ok { "0" } else { "-1" })
        };
        mark().map_err(|e| error(format!("{}: {e}", dir.display())))?;
        self.store.arrived(a, end)?;
        self.hit |= a.agent == "Codex" && end.limited.is_some();
        Ok(())
    }
    fn clean(&mut self, all: &[Away]) -> Result<()> {
        let mut over: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for a in all.iter().filter(|a| a.state == "over") {
            over.entry(&a.goal).or_default().push(a.run.clone())
        }
        for goal in self.store.leavings(self.name)? {
            over.remove(goal.as_str());
            self.sweep(&goal, None)?;
            self.urls.remove(&goal);
            self.tips.retain(|name, _| !name.starts_with(&goal))
        }
        for (goal, runs) in over {
            for run in &runs {
                self.tips.remove(run);
            }
            self.sweep(goal, Some(&runs))?
        }
        Ok(())
    }
    fn sweep(&mut self, goal: &str, runs: Option<&[String]>) -> Result<()> {
        let request = json!({"op":"clean","goal":goal,"runs":runs});
        if let Err(e) = self.link.call(request)? {
            // Asked again with every pass, so the pause is here.
            eprintln!("Machine {}: {e}", self.name);
            thread::sleep(POLL);
            return Ok(());
        }
        Ok(self.store.cleaned(self.name, goal, runs)?)
    }
    fn limits(&mut self) -> Result<()> {
        if let Some(windows) = self.link.limits.take() {
            self.store.learn(self.name, "Codex", "", &windows)?
        }
        if !self.live || self.link.asked.is_some() {
            return Ok(());
        }
        let rested = self
            .asked
            .is_none_or(|t| t.elapsed() > Duration::from_secs(300));
        if self.hit || rested && self.store.codex_due(self.name)? {
            self.hit = false;
            let id = self.link.send(json!({"op":"limits"}))?;
            self.link.asked = Some((id, Instant::now()));
            self.asked = Some(Instant::now())
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_first_line_decides() {
        for noise in ["Welcome to studio", "", "[1]", "{}", "{\"id\":1}"] {
            assert!(greeting(noise).is_none(), "{noise}")
        }
        let line = |protocol: i64, git: bool| {
            json!({"hello":{"protocol":protocol,"version":"1.2.3","agents":["Codex"],
                "profiles":[{"path":"","name":"default"}],"git":git,"later":1}})
            .to_string()
        };
        let text = |line: &str| greeting(line).unwrap().unwrap_err().text;
        let hello = greeting(&line(PROTOCOL, true)).unwrap().unwrap();
        assert_eq!((hello.version.as_str(), hello.agents.len()), ("1.2.3", 1));
        assert_eq!(hello.profiles[0].name, "default");
        assert_eq!(text(&line(PROTOCOL, false)), "Git is not installed there");
        let old = "Update Tyrant there: it speaks an older protocol";
        assert_eq!(text(&line(PROTOCOL - 1, true)), old);
        assert_eq!(text("{\"hello\":{}}"), old);
        assert!(text(&line(PROTOCOL + 1, true)).starts_with("Update Tyrant here"));
        assert_eq!(
            text(&format!(
                "{{\"hello\":{{\"protocol\":{PROTOCOL},\"agents\":3}}}}"
            )),
            "Unexpected answer"
        );
    }
    #[test]
    fn a_refusal_has_a_reason() {
        let missing = refusal(Some(127), "sh: tyrant: command not found\n");
        assert_eq!(missing, error("Tyrant is not installed there"));
        let old = refusal(Some(1), "Error: \"Unknown argument host\\nTyrant ...");
        assert!(old.state == "error" && old.text.starts_with("Update Tyrant there"));
        let lost = refusal(
            Some(255),
            "banner\nssh: connect to host x: No route to host\n\n",
        );
        let text = "Cannot connect: ssh: connect to host x: No route to host";
        assert_eq!(lost, offline(text));
        assert_eq!(refusal(None, "").state, "offline");
        assert_eq!(
            refusal(Some(1), "").text,
            "Tyrant did not start there: no answer"
        );
    }
}
