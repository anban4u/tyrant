use crate::{
    agents::{self, Jobs},
    connect, files,
    goals::{
        self, Aim, Decided, Each, Edit, Goal, Mode, NewTask, RuleEdit, Runner, Saved, Seen, View,
        Watch, Which, labels,
    },
    library::{self, Library, Organization, Session},
    tree::Stat,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Request, Response};

pub struct App {
    pub host: String,
    pub root: PathBuf,
    pub profiles: Vec<String>,
    pub data_dir: PathBuf,
    pub read_only: bool,
    pub rex: bool,
    pub terminals: crate::follow::Open,
    pub lib: Arc<RwLock<Library>>,
    pub jobs: Jobs,
    pub nonce: String,
    pub usage: crate::usage::Cache,
    pub live: bool,
    pub recent: Mutex<VecDeque<String>>,
    pub goals: Arc<goals::Store>,
    pub capacity: usize,
    pub changes: Mutex<HashMap<String, Changes>>,
    /// Where others may read goals, if anywhere.
    pub share: Option<u16>,
    pub sharing: crate::share::Status,
    /// Where Serve finds the page for the human's own devices, if anywhere.
    pub phone: Option<u16>,
    pub phoning: crate::share::Status,
}
/// What a goal branch holds, as of `at`.
pub struct Changes {
    /// The newest work when this was found, and where the goal began.
    landed: (String, String),
    at: Instant,
    tip: String,
    stat: Stat,
}

/// How much one request may say. An action may bring thousands of items.
const LEAST: u64 = 64 * 1024;
const MOST: u64 = 12 * 1024 * 1024;

pub fn respond(req: Request, status: u16, mime: &str, data: impl Into<Vec<u8>>) {
    let mut response = Response::from_data(data).with_status_code(status);
    for (k, v) in [
        ("Content-Type", mime),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        ("X-Frame-Options", "DENY"),
        ("Cross-Origin-Resource-Policy", "same-origin"),
        (
            "Content-Security-Policy",
            "default-src 'self'; connect-src 'self'; style-src 'self'; script-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
        ),
    ] {
        response.add_header(Header::from_bytes(k, v).unwrap())
    }
    let _ = req.respond(response);
}
fn field<'a>(req: &'a Request, key: &'static str) -> Option<&'a str> {
    let mut iter = req.headers().iter().filter(|h| h.field.equiv(key));
    let value = iter.next()?.value.as_str();
    if iter.next().is_some() {
        None
    } else {
        Some(value)
    }
}
fn string<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
/// Text of `min` to `max` characters, trimmed.
fn text(v: &Value, min: usize, max: usize, error: &str) -> Result<String, String> {
    let s = v.as_str().unwrap_or("").trim();
    if (!v.is_null() && !v.is_string())
        || !(min..=max).contains(&s.chars().count())
        || s.contains('\0')
    {
        return Err(error.into());
    }
    Ok(s.into())
}
fn title(v: &Value) -> Result<String, String> {
    text(v, 1, 160, "Enter a title of 1–160 characters")
}
fn brief(v: &Value) -> Result<String, String> {
    text(v, 0, 16000, "Use a brief of up to 16,000 characters")
}
fn rule(v: &Value) -> Result<String, String> {
    text(v, 1, 500, "Enter a rule of 1–500 characters")
}
/// The instruction for each item.
fn instruction(v: &Value) -> Result<String, String> {
    text(
        v,
        1,
        16000,
        "Enter the task for each item, of up to 16,000 characters",
    )
}
fn aim(v: &Value) -> Result<Aim, String> {
    let words = "Use up to 2,000 characters for an aim";
    let command = "Use a command of up to 2,000 characters";
    Ok(Aim {
        text: text(&v["text"], 0, 2000, words)?,
        command: text(&v["command"], 0, 2000, command)?,
        taste: flag(&v["taste"])?.unwrap_or(false),
        live: flag(&v["live"])?.unwrap_or(false),
    })
}
/// The human says what is missing from an aim, by its place.
fn missing(v: &Value) -> Result<Seen, String> {
    Ok(Seen {
        aim: v["aim"].as_u64().ok_or("Unknown aim")? as usize,
        met: false,
        text: text(
            &v["text"],
            1,
            4000,
            "Say what is missing, in up to 4,000 characters",
        )?,
    })
}
fn watch(v: &Value) -> Result<Watch, String> {
    let aims = v["aims"].as_array().map_or(&[][..], |all| all);
    let watch = Watch {
        minutes: v["minutes"].as_i64().unwrap_or(0),
        aims: aims.iter().map(aim).collect::<Result<_, _>>()?,
        task: text(
            &v["task"],
            0,
            8000,
            "Use up to 8,000 characters for what an agent does",
        )?,
    };
    watch.check().map_err(|e| e.to_string())?;
    Ok(watch)
}
fn each(v: &Value) -> Result<Each, String> {
    let items: Vec<String> =
        serde_json::from_value(v["items"].clone()).map_err(|_| "Invalid items")?;
    let mut each = Each::new(&instruction(&v["task"])?, &items, flag(&v["tryFirst"])?)
        .map_err(|e| e.to_string())?;
    each.who = text(&v["agent"], 0, 60, "Unknown agent")?;
    Ok(each)
}
/// An agent for the library.
fn saved(v: &Value) -> Result<Saved, String> {
    let one = |v: &Value, most, error: &str| -> Result<String, String> {
        let text = text(v, 1, most, error)?;
        let plain = !text.contains(|c: char| c.is_control());
        plain.then_some(text).ok_or_else(|| error.into())
    };
    let agent = string(v, "agent");
    if !matches!(agent, "" | "Codex" | "Claude Code") {
        return Err("Unsupported agent".into());
    }
    Ok(Saved {
        name: one(&v["name"], 60, "Enter a name of 1–60 characters")?,
        good: one(
            &v["good"],
            200,
            "Say what it is good for, in 1–200 characters",
        )?,
        how: text(
            &v["how"],
            1,
            8000,
            "Enter instructions of 1–8,000 characters",
        )?,
        agent: agent.into(),
        model: model(v)?.into(),
        write: flag(&v["write"])?.unwrap_or(false),
    })
}
/// A person as Tailscale names them, which is not always a real address.
fn address(v: &Value) -> Result<String, String> {
    let login = goals::login(v.as_str().unwrap_or(""));
    let sides = login.split_once('@');
    let good = sides.is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('@'));
    if !good || login.len() > 254 || login.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return Err("Enter an email address, for example alice@example.com".into());
    }
    Ok(login)
}
fn flag(v: &Value) -> Result<Option<bool>, String> {
    if v.is_null() || v.is_boolean() {
        Ok(v.as_bool())
    } else {
        Err("Invalid goal settings".into())
    }
}
fn slots(v: &Value) -> Result<Option<i64>, String> {
    let n = v.as_i64().filter(|n| (1..=256).contains(n));
    if n.is_none() && !v.is_null() {
        return Err("Use 1–256 slots".into());
    }
    Ok(n)
}
fn commands(v: &Value) -> Result<Vec<String>, String> {
    let error = "Use up to 30 commands of 1–200 characters, without parentheses or commas";
    let list: Vec<String> = serde_json::from_value(v.clone()).map_err(|_| error)?;
    let list: Vec<_> = list.iter().map(|c| c.trim().to_owned()).collect();
    let bad = |c: char| c.is_control() || "(),".contains(c);
    if list.len() > 30
        || list
            .iter()
            .any(|c| !(1..=200).contains(&c.chars().count()) || c.contains(bad))
    {
        return Err(error.into());
    }
    Ok(list)
}
fn numbers(v: &Value) -> Result<Vec<i64>, String> {
    serde_json::from_value(v.clone()).map_err(|_| "Invalid task numbers".into())
}
fn counted(d: &Decided) -> Value {
    json!({"done":d.done,"skipped":d.skipped})
}
fn model(v: &Value) -> Result<&str, String> {
    let model = string(v, "model").trim();
    if model.len() > 120
        || model.starts_with('-')
        || model.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Invalid model".into());
    }
    Ok(model)
}
fn summary(
    s: &Session,
    org: Option<&Organization>,
    live: Option<&String>,
    job: Option<&agents::Job>,
    readonly: bool,
) -> Value {
    let mut v = json!(s);
    v.as_object_mut().unwrap().remove("history");
    v["org"] = json!(org);
    if let Some(job) = job {
        v["status"] = json!(job.state);
        if job.info.updated.parse::<u64>().is_ok_and(|n| n > 0) {
            v["activity"] = json!(job.info.updated)
        }
        v["managed"] = json!(true);
        v["version"] = json!(job.version);
        v["busy"] = json!(job.busy);
    } else if let Some(live) = live {
        v["status"] = json!(live);
    }
    v["queue"] = json!(
        !readonly
            && job.is_none()
            && s.machine == "Local"
            && s.agent == "Codex"
            && agents::safe_id(&s.native)
    );
    v
}
impl App {
    /// After each scan: manage the sessions of the last run again, once it is known what other
    /// programs do with them, and look whether they still do.
    pub fn reclaim(&self, done: &mut bool) {
        let lib = self.lib.read().unwrap();
        if !*done && lib.looked {
            *done = true;
            agents::restore(&self.jobs, &self.goals, &self.data_dir.join("turns"), &lib)
        }
        for j in self.jobs.lock().unwrap().values_mut() {
            j.look_around(&lib)
        }
    }
    pub fn handle(&self, req: Request) {
        self.serve(req, &self.host, &format!("http://{}", self.host))
    }
    /// Answer a request that has to be for `host`, from a page of `origin`. Who sent it is known.
    pub fn serve(&self, mut req: Request, host: &str, origin: &str) {
        if field(&req, "Host") != Some(host)
            || field(&req, "Sec-Fetch-Site").is_some_and(|v| !matches!(v, "none" | "same-origin"))
        {
            return respond(req, 403, "text/plain", "Access denied");
        }
        if req.method() == &Method::Get {
            return match req.url() {
                "/" => respond(
                    req,
                    200,
                    "text/html; charset=utf-8",
                    include_str!("../web/index.html").replace("__NONCE__", &self.nonce),
                ),
                "/text.js" => respond(
                    req,
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../web/text.js"),
                ),
                "/app.js" => respond(
                    req,
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../web/app.js"),
                ),
                "/goals.js" => respond(
                    req,
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../web/goals.js"),
                ),
                "/style.css" => respond(
                    req,
                    200,
                    "text/css; charset=utf-8",
                    include_str!("../web/style.css"),
                ),
                // For the home screen of a phone.
                "/manifest.json" => respond(
                    req,
                    200,
                    "application/manifest+json",
                    include_str!("../web/manifest.json"),
                ),
                "/logo.svg" | "/favicon.ico" => {
                    respond(req, 200, "image/svg+xml", include_str!("../web/logo.svg"))
                }
                _ => respond(req, 404, "text/plain", "Not found"),
            };
        }
        if req.method() != &Method::Post
            || field(&req, "Origin") != Some(origin)
            || field(&req, "X-Tyrant") != Some(&self.nonce)
            || field(&req, "Content-Type") != Some("application/json")
        {
            return respond(req, 403, "text/plain", "Access denied");
        }
        let mut buf = vec![];
        let most = match req.url() {
            "/api/goal-action" => MOST,
            _ => LEAST,
        };
        let read = req.as_reader().take(most + 1).read_to_end(&mut buf);
        if read.is_err() || buf.len() as u64 > most {
            return respond(req, 413, "text/plain", "Request too large");
        }
        let Ok(body) = serde_json::from_slice::<Value>(&buf) else {
            return respond(req, 400, "text/plain", "Invalid JSON");
        };
        let (status, result) = match self.api(req.url(), body) {
            Ok(v) => (200, v),
            Err(e) => (400, json!({"error":e})),
        };
        respond(req, status, "application/json", result.to_string());
    }
    fn api(&self, url: &str, b: Value) -> Result<Value, String> {
        let id = string(&b, "id");
        match url {
            "/api/sessions" => {
                let query = string(&b, "search").trim().to_lowercase();
                let tasks = self.goals.sessions().map_err(|e| e.to_string())?;
                let lib = self.lib.read().unwrap();
                let jobs = self.jobs.lock().unwrap();
                let mut rows = vec![];
                let mut add = |s: &Session| {
                    let org = lib.org.get(&s.id);
                    let job = jobs.get(&s.id);
                    let mut v = summary(s, org, lib.live.get(&s.id), job, self.read_only);
                    if !query.is_empty()
                        && !s.search.contains(&query)
                        && !org.is_some_and(|o| {
                            [&o.name, &o.group]
                                .into_iter()
                                .chain(&o.labels)
                                .any(|t| t.to_lowercase().contains(&query))
                        })
                        && !string(&v, "status").to_lowercase().contains(&query)
                    {
                        return;
                    }
                    if lib.peers.get(&s.machine) == Some(&false) {
                        v["status"] = json!("Offline")
                    }
                    if let Some((goal, n)) = tasks.get(&s.native) {
                        v["goal"] = json!(goal);
                        v["task"] = json!(n)
                    }
                    rows.push(v)
                };
                for s in lib.sessions.values() {
                    add(s)
                }
                for j in jobs.values() {
                    if !lib.sessions.contains_key(&j.info.id) {
                        add(&j.info)
                    }
                }
                Ok(
                    json!({"sessions":rows,"scanning":lib.scanning,"warnings":lib.warnings,"revision":lib.revision,"root":self.root,"profiles":self.profiles,"rex":self.rex,"readOnly":self.read_only,"peers":lib.peers}),
                )
            }
            "/api/thread" => {
                let lib = self.lib.read().unwrap();
                let jobs = self.jobs.lock().unwrap();
                let job = jobs.get(id);
                let s = lib
                    .sessions
                    .get(id)
                    .map(Arc::as_ref)
                    .or_else(|| job.map(|j| &j.info))
                    .ok_or("Conversation unavailable")?;
                let end = b["before"]
                    .as_u64()
                    .unwrap_or(s.messages.len() as u64)
                    .min(s.messages.len() as u64) as usize;
                let size = b["limit"].as_u64().unwrap_or(60).clamp(1, 500) as usize;
                let start = end.saturating_sub(size);
                Ok(
                    json!({"messages":&s.messages[start..end],"start":start,"count":s.count,"output":job.map(|j|&j.output),"error":job.map(|j|&j.error),"approval":job.and_then(|j|j.approval.as_ref()),"version":job.map(|j|j.version)}),
                )
            }
            "/api/details" => {
                let (agent, profile, local, history) = {
                    let lib = self.lib.read().unwrap();
                    let jobs = self.jobs.lock().unwrap();
                    let job = jobs.get(id);
                    let s = lib
                        .sessions
                        .get(id)
                        .map(Arc::as_ref)
                        .or_else(|| job.map(|j| &j.info))
                        .ok_or("Unknown session")?;
                    let mut hist = job
                        .filter(|j| !j.info.history.windows.is_empty())
                        .map(|j| j.info.history.clone())
                        .unwrap_or_else(|| s.history.clone());
                    if s.machine == "Local" && s.agent == "Claude Code" {
                        crate::usage::attach_capture(&self.data_dir, &s.native, &mut hist);
                    }
                    (
                        s.agent.clone(),
                        s.profile.clone(),
                        s.machine == "Local",
                        hist,
                    )
                };
                Ok(self.usage.details(
                    &agent,
                    &profile,
                    history,
                    local,
                    self.live,
                    b["refresh"] == true,
                ))
            }
            "/api/organize" => {
                let edit: Organization = serde_json::from_value(b["org"].clone())
                    .map_err(|_| "Invalid session details")?;
                let mut lib = self.lib.write().unwrap();
                if !lib.sessions.contains_key(id)
                    && let Some(j) = self.jobs.lock().unwrap().get(id)
                {
                    lib.sessions.insert(id.into(), Arc::new(j.info.clone()));
                }
                Ok(json!(lib.organize(id, edit)?))
            }
            "/api/panes" if self.rex => connect::panes(),
            "/api/preview" if self.rex => connect::pane_action(&b, false),
            "/api/focus" if self.rex && !self.read_only => connect::pane_action(&b, true),
            // The agent of a task, in Rex.
            "/api/terminal" if self.rex && !self.read_only => {
                let n = b["n"].as_i64().ok_or("Unknown task")?;
                let v = self.goals.task(id, n).map_err(|e| e.to_string())?;
                let (task, session) = (&v["task"], string(&b, "session"));
                if !session.is_empty() && session != string(task, "session") {
                    return Err("This was an earlier attempt. Open the task for the latest.".into());
                }
                crate::follow::open(&self.terminals, &self.data_dir.join("runs"), task)
            }
            // What goes on with a conversation in a terminal of the human's choice.
            "/api/resume" => {
                let command = match b["n"].as_i64() {
                    Some(n) => self.resume_task(id, n)?,
                    None => self.resume(id)?,
                };
                // It is seen from the command whether an agent has to stop first.
                let stops = command.contains(" goal take ");
                Ok(json!({"command":command,"stops":stops}))
            }
            "/api/action" if !self.read_only => self.action(&b),
            "/api/overview" => self.overview(b["since"].as_i64()),
            "/api/task" => {
                let n = b["n"].as_i64().ok_or("Unknown task")?;
                let mut v = self.goals.task(id, n).map_err(|e| e.to_string())?;
                self.transcript(&mut v["task"]);
                Ok(v)
            }
            // What the dialog for a new goal can offer.
            "/api/folder" => {
                let found = self.folder(&b).ok().and_then(|f| crate::tree::probe(&f));
                Ok(json!({"repository":found.is_some()}))
            }
            // Items for a goal with a task for each of them.
            "/api/files" => {
                let pattern = text(
                    &b["pattern"],
                    1,
                    500,
                    "Enter a pattern, for example src/**/*.py",
                )?;
                let found = files::find(&self.folder(&b)?, &pattern);
                Ok(json!({"files":found.files,"more":found.more,"text":found.text}))
            }
            "/api/rules" => {
                let rules = self.goals.rules().map_err(|e| e.to_string())?;
                Ok(json!({"rules":rules}))
            }
            "/api/agents" => {
                let agents = self.goals.saved_agents().map_err(|e| e.to_string())?;
                Ok(json!({"agents":agents}))
            }
            "/api/scores" => {
                let days = b["days"].as_i64().unwrap_or(30).clamp(1, 3650);
                let scores = self.goals.scores(days).map_err(|e| e.to_string())?;
                Ok(json!({"scores":scores,"days":days}))
            }
            "/api/folders" => Ok(json!({"folders":self.folders()?})),
            "/api/share-status" => Ok(self.sharing.get(self.share, b["refresh"] == true)),
            "/api/phone-status" => Ok(self.phoning.get(self.phone, b["refresh"] == true)),
            // What `tyrant goal` needs to know before it can ask for anything.
            "/api/settings" => {
                Ok(json!({"root":self.root,"profiles":self.profiles,"readOnly":self.read_only}))
            }
            "/api/goal" => {
                let view = View {
                    filter: string(&b, "filter"),
                    state: string(&b, "state"),
                    offset: b["offset"].as_i64().unwrap_or(0).max(0),
                    n: b["n"].as_i64().unwrap_or(0),
                };
                let mut v = self.goals.board(id, &view).map_err(|e| e.to_string())?;
                for t in v["tasks"].as_array_mut().into_iter().flatten() {
                    self.transcript(t);
                    self.silence(t)
                }
                if view.state.is_empty() {
                    v["goal"]["scope"] = json!(self.around(id));
                    if let Some(changes) = self.changes(id) {
                        v["changes"] = changes
                    }
                }
                Ok(v)
            }
            "/api/goal-diff" => {
                let n = match &b["n"] {
                    Value::Null => None,
                    v => Some(v.as_i64().ok_or("Unknown task")?),
                };
                if let Some(n) = n.filter(|_| !self.read_only) {
                    self.keep_up(id, n)?
                }
                let d = self.goals.diff(id, n, 400_000).map_err(|e| e.to_string())?;
                Ok(json!({"stat":d.stat,"diff":d.text,"clipped":d.clipped}))
            }
            "/api/goal-action" if !self.read_only => {
                self.once(&b, "This request was already submitted. Reload the goal.")?;
                self.goal_action(&b)
            }
            _ => Err("Action unavailable".into()),
        }
    }
    /// The goals, with the approvals of interactive sessions first in the inbox.
    fn overview(&self, since: Option<i64>) -> Result<Value, String> {
        let mut v = self
            .goals
            .overview(self.capacity, since)
            .map_err(|e| e.to_string())?;
        let isolated: HashMap<String, Value> = v["goals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|g| g["isolate"] == true)
            .map(|g| (string(g, "id").into(), g["base"].clone()))
            .collect();
        if self.read_only {
            for m in v["machines"].as_array_mut().into_iter().flatten() {
                m["state"] = json!("off");
                m["text"] = json!("Not connected in read-only mode")
            }
        }
        for i in v["inbox"].as_array_mut().into_iter().flatten() {
            if i["kind"] == "ask" {
                i["scope"] = json!(self.around(string(i, "goal")))
            }
            if (i["kind"] == "finished" || i["kind"] == "taste")
                && let Some(base) = isolated.get(string(i, "goal"))
                && let Some(changes) = self.changes(string(i, "goal"))
                && changes["files"] != 0
            {
                i["changes"] = changes;
                i["base"] = base.clone()
            }
        }
        let mut inbox = vec![];
        for j in self.jobs.lock().unwrap().values() {
            let Some(a) = &j.approval else { continue };
            let cwd = a["cwd"].as_str().unwrap_or(&j.info.cwd);
            let at = j.info.updated.parse::<i64>().unwrap_or(0);
            inbox.push(
                json!({"kind":"approval","session":j.info.id,"title":j.info.title,
                "text":a["detail"],"cwd":cwd,"version":j.version,"at":at}),
            )
        }
        inbox.sort_by_key(|i| i["at"].as_i64());
        for key in ["inboxTotal", "inboxTasks"] {
            v[key] = json!(v[key].as_u64().unwrap_or(0) + inbox.len() as u64)
        }
        inbox.extend(v["inbox"].as_array().into_iter().flatten().cloned());
        inbox.truncate(goals::INBOX_SIZE);
        v["inbox"] = json!(inbox);
        Ok(v)
    }
    /// The folder where an answer in this goal holds if it is remembered.
    fn around(&self, id: &str) -> String {
        self.goals.scope(id, &self.root).unwrap_or_default()
    }
    /// What goes on with a session.
    fn resume(&self, id: &str) -> Result<String, String> {
        let s = self.lib.read().unwrap().sessions.get(id).cloned();
        let s = s
            .filter(|s| s.machine == "Local")
            .ok_or("This session is not on this computer.")?;
        let of = self.goals.sessions().map_err(|e| e.to_string())?;
        let mut home = String::new();
        if let Some((goal, n)) = of.get(&s.native) {
            // Earlier attempts are over.
            let v = self.goals.task(goal, *n).map_err(|e| e.to_string())?;
            if v["task"]["session"] == *id {
                return self.resume_task(goal, *n);
            }
            home = self.goals.folder(goal).unwrap_or_default()
        }
        // Folders of tasks are temporary.
        let own = std::path::Path::new(&s.cwd).starts_with(self.data_dir.join("trees"));
        let cwds = match own {
            true => [home.as_str(), &s.cwd],
            false => [s.cwd.as_str(), &home],
        };
        self.command(&s.agent, &s.profile, &s.native, &cwds, None)
    }
    /// The same for the agent of a task. One that is at work is stopped first.
    fn resume_task(&self, id: &str, n: i64) -> Result<String, String> {
        let v = self.goals.task(id, n).map_err(|e| e.to_string())?;
        let (t, runner) = (&v["task"], &v["task"]["runner"]);
        if !string(runner, "machine").is_empty() {
            return Err("This task ran on another machine.".into());
        }
        let dir = self.data_dir.join("runs").join(string(t, "run"));
        let running = t["state"] == "running";
        let known = string(t, "session")
            .rsplit(':')
            .next()
            .unwrap_or("")
            .to_owned();
        let session = match known.is_empty() && running {
            true => crate::worker::session(&dir),
            false => known,
        };
        if session.is_empty() {
            return Err(
                "The agent has not named its conversation yet. Try again in a moment.".into(),
            );
        }
        let spec = std::fs::read(dir.join("spec.json")).unwrap_or_default();
        let spec: Value = serde_json::from_slice(&spec).unwrap_or_default();
        let home = self.goals.folder(id).map_err(|e| e.to_string())?;
        let stays = running || t["yours"] == true;
        let copy = string(&spec, "cwd");
        let cwds = if stays { [copy, &home] } else { [&home, copy] };
        let (agent, profile) = (string(runner, "agent"), string(runner, "profile"));
        self.command(agent, profile, &session, &cwds, running.then_some((id, n)))
    }
    fn command(
        &self,
        agent: &str,
        profile: &str,
        session: &str,
        cwds: &[&str],
        take: Option<(&str, i64)>,
    ) -> Result<String, String> {
        let take = take.map(|(id, n)| {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
            let usual = home.is_some_and(|h| {
                h.join(".tyrant").canonicalize().ok() == self.data_dir.canonicalize().ok()
            });
            let data = (!usual).then(|| self.data_dir.to_string_lossy().into_owned());
            crate::follow::take(id, n, data.as_deref())
        });
        crate::follow::command(agent, profile, session, cwds, take.as_deref())
            .ok_or_else(|| "This agent cannot continue a session.".into())
    }
    /// Save what the human did in the copy of a task that they took over.
    fn keep_up(&self, id: &str, n: i64) -> Result<(), String> {
        let copy = self.goals.copy(id, n).map_err(|e| e.to_string())?;
        copy.map_or(Ok(()), |(run, trees)| {
            let runs = self.data_dir.join("runs");
            crate::worker::keep_up(&runs, &trees, &run).map_err(|e| e.to_string())
        })
    }
    /// A task that ran elsewhere has a transcript here only if a `--peer` provides it.
    fn transcript(&self, task: &mut Value) {
        let away = task["runner"]["machine"]
            .as_str()
            .is_some_and(|m| !m.is_empty());
        let id = string(task, "session");
        if away && !self.lib.read().unwrap().sessions.contains_key(id) {
            task["session"] = json!("")
        }
    }
    /// Say for how many minutes a running task has been silent, if that is long.
    fn silence(&self, task: &mut Value) {
        if task["state"] != "running" {
            return;
        }
        let run = string(task, "run");
        let quiet = match task["runner"]["machine"].as_str() {
            None | Some("") => crate::worker::quiet(&self.data_dir.join("runs").join(run)),
            Some(_) => self.goals.quiet(run),
        };
        if quiet > 0 {
            task["quiet"] = json!(quiet)
        }
    }
    /// What an isolated goal changed so far. Git is asked at most every five seconds, and compares
    /// files only when the goal branch moved.
    fn changes(&self, id: &str) -> Option<Value> {
        let (trees, merged) = self.goals.place(id).ok()??;
        let landed = (self.goals.newest(id).ok()?, trees.base.clone());
        let fresh = |c: &&Changes| c.at.elapsed() < Duration::from_secs(5) && c.landed == landed;
        let known = self
            .changes
            .lock()
            .unwrap()
            .get(id)
            .filter(fresh)
            .map(|c| (c.tip.clone(), c.stat));
        let (tip, stat) = match known {
            Some(known) => known,
            None => {
                let tip = trees.tip(&trees.goal).unwrap_or_default();
                let same = |c: &&Changes| c.tip == tip && c.landed.1 == landed.1;
                let old = self
                    .changes
                    .lock()
                    .unwrap()
                    .get(id)
                    .filter(same)
                    .map(|c| c.stat);
                let stat = match old {
                    Some(stat) => stat,
                    None if tip.is_empty() => Stat::default(),
                    None => trees.stat().ok()?,
                };
                let at = Instant::now();
                let new = Changes {
                    landed: landed.clone(),
                    at,
                    tip: tip.clone(),
                    stat,
                };
                self.changes.lock().unwrap().insert(id.into(), new);
                (tip, stat)
            }
        };
        let merged = !merged.is_empty() && merged == tip;
        Some(
            json!({"files":stat.files,"added":stat.added,"removed":stat.removed,
            "commits":stat.commits,"merged":merged}),
        )
    }
    /// Every action carries a fresh request ID, so a repeated delivery changes nothing.
    fn once(&self, b: &Value, repeated: &str) -> Result<(), String> {
        let request = string(b, "request");
        if !agents::safe_id(request) {
            return Err("Missing request ID".into());
        }
        let mut seen = self.recent.lock().unwrap();
        if seen.iter().any(|s| s == request) {
            return Err(repeated.into());
        }
        if seen.len() >= 4096 {
            seen.pop_front();
        }
        seen.push_back(request.into());
        Ok(())
    }
    fn folder(&self, b: &Value) -> Result<PathBuf, String> {
        let cwd = self
            .root
            .join(string(b, "cwd"))
            .canonicalize()
            .map_err(|_| "Working directory does not exist")?;
        if !cwd.is_dir() || !cwd.starts_with(&self.root) {
            return Err("Choose a folder within the configured workspace".into());
        }
        Ok(cwd)
    }
    /// Where a rule holds. Empty is everywhere.
    fn scope(&self, v: &Value) -> Result<String, String> {
        match v.as_str().map(str::trim) {
            None | Some("") => Ok(String::new()),
            Some(cwd) => {
                let folder = self.folder(&json!({"cwd":cwd}))?;
                Ok(folder.to_string_lossy().into())
            }
        }
    }
    /// Where the human worked lately inside the workspace, newest first.
    fn folders(&self) -> Result<Vec<PathBuf>, String> {
        let workers = self.goals.sessions().map_err(|e| e.to_string())?;
        let mut seen: HashMap<String, i64> = HashMap::new();
        for s in self.lib.read().unwrap().sessions.values() {
            if s.machine == "Local" && !s.cwd.is_empty() && !workers.contains_key(&s.native) {
                let at = seen.entry(s.cwd.clone()).or_default();
                *at = (*at).max(library::moment(&s.updated))
            }
        }
        let mut all: Vec<_> = seen.into_iter().collect();
        all.sort_by(|(a, x), (b, y)| y.cmp(x).then(a.cmp(b)));
        let own = self.data_dir.canonicalize().map_err(|e| e.to_string())?;
        let mut out: Vec<PathBuf> = vec![];
        for (cwd, _) in all {
            let Ok(path) = PathBuf::from(cwd).canonicalize() else {
                continue;
            };
            if path.is_dir()
                && path.starts_with(&self.root)
                && !path.starts_with(&own)
                && !out.contains(&path)
            {
                out.push(path);
            }
            if out.len() == 30 {
                break;
            }
        }
        Ok(out)
    }
    fn runners(&self, v: &Value) -> Result<Vec<Runner>, String> {
        let list = v.as_array().filter(|a| !a.is_empty());
        list.ok_or("Choose at least one agent")?
            .iter()
            .map(|r| {
                let profile = string(r, "profile");
                let machine = string(r, "machine");
                match string(r, "agent") {
                    "Codex" if !profile.is_empty() => return Err("Codex has no profiles".into()),
                    "Claude Code"
                        if machine.is_empty() && !self.profiles.iter().any(|p| p == profile) =>
                    {
                        return Err("Unknown Claude profile".into());
                    }
                    "Codex" | "Claude Code" => (),
                    _ => return Err("Unsupported agent".into()),
                }
                let runner = Runner {
                    agent: string(r, "agent").into(),
                    profile: profile.into(),
                    model: model(r)?.into(),
                    machine: machine.into(),
                };
                if !machine.is_empty() {
                    self.goals.can_use(&runner).map_err(|e| e.to_string())?
                }
                Ok(runner)
            })
            .collect()
    }
    /// The settings present in `b`, checked.
    fn edit(&self, b: &Value) -> Result<Edit, String> {
        let some = |key: &str| Some(&b[key]).filter(|v| !v.is_null());
        let agents = "Allow 1–64 agents per goal";
        Ok(Edit {
            cwd: None,
            title: some("title").map(title).transpose()?,
            brief: some("brief").map(brief).transpose()?,
            write: flag(&b["write"])?,
            review: flag(&b["review"])?,
            max_agents: some("maxAgents")
                .map(|v| v.as_i64().filter(|n| (1..=64).contains(n)).ok_or(agents))
                .transpose()?,
            runners: some("runners").map(|v| self.runners(v)).transpose()?,
            isolate: flag(&b["isolate"])?,
            check: some("check")
                .map(|v| text(v, 0, 2000, "Use a check of up to 2,000 characters"))
                .transpose()?,
            commands: some("commands").map(commands).transpose()?,
            mode: some("mode")
                .map(|v| {
                    v.as_str()
                        .and_then(Mode::of)
                        .ok_or("Use the mode ask, start or decide")
                })
                .transpose()?,
            trust: flag(&b["trust"])?,
            vision: some("vision")
                .map(|v| text(v, 0, 20, "Unknown vision"))
                .transpose()?,
            labels: some("labels")
                .map(|v| serde_json::from_value::<Vec<String>>(v.clone()))
                .transpose()
                .map_err(|_| "Invalid labels")?
                .map(|all| labels(&all)),
            watch: match &b["watch"] {
                Value::Null => None,
                Value::Bool(false) => Some(None),
                v => Some(Some(watch(v)?)),
            },
            budget: some("budget")
                .map(|v| {
                    let n = v.as_i64().filter(|n| (1..=10_000).contains(n));
                    n.ok_or("Allow 1–10,000 tasks per goal")
                })
                .transpose()?,
        })
    }
    fn goal_action(&self, b: &Value) -> Result<Value, String> {
        let id = string(b, "id");
        let action = string(b, "action");
        let store = &self.goals;
        let number = || b["n"].as_i64().ok_or("Unknown task");
        let task = |v: &Value| -> Result<NewTask, String> {
            Ok(NewTask {
                title: title(&v["title"])?,
                brief: brief(&v["brief"])?,
                after: vec![],
                who: text(&v["agent"], 0, 60, "Unknown agent")?,
            })
        };
        let result = match action {
            "create" => {
                let e = self.edit(b)?;
                let goal = Goal {
                    title: title(&b["title"])?,
                    brief: e.brief.unwrap_or_default(),
                    cwd: self.folder(b)?.to_string_lossy().into_owned(),
                    write: e.write.unwrap_or(false),
                    max_agents: e.max_agents.unwrap_or(4),
                    review: e.review.unwrap_or(false),
                    runners: e.runners.ok_or("Choose at least one agent")?,
                    check: e.check.unwrap_or_default(),
                    commands: e.commands.unwrap_or_default(),
                    mode: e.mode.unwrap_or_default(),
                    budget: e.budget.unwrap_or(200),
                    suggested: flag(&b["suggested"])?.unwrap_or(false),
                    trust: e.trust.unwrap_or(false),
                    watch: e.watch.flatten(),
                    vision: e.vision.unwrap_or_default(),
                    labels: e.labels.unwrap_or_default(),
                    by: text(&b["by"], 0, 80, "Use a name of up to 80 characters")?,
                    ..Default::default()
                };
                let tasks = match &b["tasks"] {
                    Value::Null => vec![],
                    v => v
                        .as_array()
                        .ok_or("Invalid tasks")?
                        .iter()
                        .map(task)
                        .collect::<Result<_, _>>()?,
                };
                let plan = flag(&b["plan"])?.unwrap_or(false);
                let lasts = goal.watch.as_ref().is_some_and(|w| w.minutes > 0);
                if goal.suggested && lasts {
                    return Err("Only the human can keep a goal alive".into());
                }
                let each = Some(&b["each"]).filter(|v| !v.is_null()).map(each);
                let each = each.transpose()?;
                return store
                    .create_with(&goal, e.isolate, plan, &tasks, each.as_ref())
                    .map(|id| json!({"id":id}))
                    .map_err(|e| e.to_string());
            }
            "add-task" => {
                let mut t = task(b)?;
                if !b["after"].is_null() {
                    t.after = numbers(&b["after"])?
                }
                let rule = text(&b["rule"], 0, 500, "Use a rule of up to 500 characters")?;
                return store
                    .add_task(id, &t, &rule, b["suggested"] == true)
                    .map(|n| json!({"n":n}))
                    .map_err(|e| e.to_string());
            }
            "update" => {
                let mut e = self.edit(b)?;
                if !b["cwd"].is_null() {
                    e.cwd = Some(self.folder(b)?.to_string_lossy().into())
                }
                store.update(id, &e)
            }
            "state" => match string(b, "state") {
                s @ ("active" | "paused" | "done") => {
                    store.set_state(id, s, flag(&b["discard"])?.unwrap_or(false))
                }
                _ => return Err("Unknown goal state".into()),
            },
            // The human goes on with it. An agent at work is stopped first.
            "take" => {
                let n = number()?;
                let Some(run) = store.take(id, n).map_err(|e| e.to_string())? else {
                    return Ok(json!({"id":id,"stopped":false}));
                };
                let dir = self.data_dir.join("runs").join(&run);
                let session = crate::worker::hand_over(&dir).map_err(|e| e.to_string())?;
                store
                    .talks(id, n, &run, &session)
                    .map_err(|e| e.to_string())?;
                self.keep_up(id, n)?;
                return Ok(json!({"id":id,"stopped":true}));
            }
            "answer" | "retry" | "cancel" | "accept" => {
                if matches!(action, "answer" | "accept")
                    && let Some(n) = b["n"].as_i64()
                {
                    self.keep_up(id, n)?
                }
                let error = "Enter an answer of 1–8,000 characters";
                let answer = match action {
                    "answer" => text(&b["answer"], 1, 8000, error)?,
                    _ => String::new(),
                };
                let ns;
                let which = if !b["ns"].is_null() {
                    ns = numbers(&b["ns"])?;
                    Which::These(&ns)
                } else if b["all"] == true {
                    Which::Group(number()?, string(b, "key"))
                } else {
                    Which::One(number()?)
                };
                let one = matches!(which, Which::One(_));
                let remember = action == "answer" && b["remember"] == true;
                let root = remember.then_some(self.root.as_path());
                let discard = flag(&b["discard"])?.unwrap_or(false);
                let out = store.settle(id, which, action, &answer, root, discard);
                let mut out = out.map_err(|e| e.to_string())?;
                for run in out.runs.drain(..) {
                    crate::worker::stop(self.data_dir.join("runs").join(run))
                }
                return Ok(if one { json!({"id":id}) } else { counted(&out) });
            }
            // What agents were refused, and then the same again.
            "permit" => {
                let allow = commands(&b["commands"])?;
                if allow.is_empty() {
                    return Err("Choose what it may run.".into());
                }
                let n = number()?;
                let asks = store.task(id, n).map_err(|e| e.to_string())?;
                let asks = asks["task"]["state"] == "asking";
                store
                    .permit(id, &allow, b["vision"] == true)
                    .map_err(|e| e.to_string())?;
                let which = match b["all"] == true {
                    true => Which::Group(n, string(b, "key")),
                    false => Which::One(n),
                };
                let (action, answer) = if asks {
                    let all = allow.join(", ");
                    (
                        "answer",
                        format!("Agents may use these from now on: {all}. Go on."),
                    )
                } else {
                    ("retry", String::new())
                };
                let out = store.settle(id, which, action, &answer, None, false);
                return out.map(|o| counted(&o)).map_err(|e| e.to_string());
            }
            "discard" => store.discard(id),
            "finish" => {
                let ids: Vec<String> =
                    serde_json::from_value(b["ids"].clone()).map_err(|_| "Unknown goal")?;
                let (out, unlanded) = store.close(&ids).map_err(|e| e.to_string())?;
                let mut v = counted(&out);
                v["unlanded"] = json!(unlanded);
                return Ok(v);
            }
            "share" => {
                let flag = |key: &str| flag(&b[key]).map(|on| on.unwrap_or(false));
                store.share(id, &address(&b["login"])?, flag("notes")?, flag("changes")?)
            }
            "unshare" => store.unshare(id, &goals::login(string(b, "login"))),
            "seen-assumptions" => store.seen_assumptions(id),
            "approve-plan" => {
                let ns = match &b["ns"] {
                    Value::Null => None,
                    v => Some(numbers(v)?),
                };
                store.plan(id, ns.as_deref(), true)
            }
            "reject-plan" => store.plan(id, None, false),
            "continue" => {
                let task = Some(&b["task"]).filter(|v| !v.is_null()).map(instruction);
                store.go_on(id, task.transpose()?.as_deref())
            }
            "stop-each" => store.stop_each(id),
            "save-agent" => {
                let agent = saved(b)?;
                return store
                    .save_agent(b["agentId"].as_i64(), &agent)
                    .map(|n| json!({"agentId":n}))
                    .map_err(|e| e.to_string());
            }
            "use-draft" | "keep-agent" => {
                let draft = b["draft"].as_i64().ok_or("Unknown proposal")?;
                store.decide_draft(draft, action == "use-draft")
            }
            "restore-agent" => store.go_back(b["agentId"].as_i64().ok_or("Unknown agent")?),
            "remove-agent" => store.remove_agent(b["agentId"].as_i64().ok_or("Unknown agent")?),
            "add-rule" => {
                return store
                    .add_rule(&rule(&b["text"])?, &self.scope(&b["folder"])?)
                    .map(|n| json!({"rule":n}))
                    .map_err(|e| e.to_string());
            }
            "update-rule" => {
                let some = |key: &str| Some(&b[key]).filter(|v| !v.is_null());
                let error = "Use a question and an answer of 1–2,000 characters each";
                let whole = |v| text(v, 1, 2000, error);
                let edit = RuleEdit {
                    text: some("text").map(rule).transpose()?,
                    question: some("question").map(whole).transpose()?,
                    answer: some("answer").map(whole).transpose()?,
                    folder: some("folder").map(|v| self.scope(v)).transpose()?,
                    enabled: flag(&b["enabled"])?,
                };
                store.update_rule(b["rule"].as_i64().ok_or("Unknown rule")?, &edit)
            }
            "remove-rule" => store.remove_rule(b["rule"].as_i64().ok_or("Unknown rule")?),
            "merge" => store.merge(id),
            "look" => store.look_now(id),
            "confirm" => {
                let all = b["missing"].as_array().map_or(&[][..], |all| all);
                let all: Vec<_> = all.iter().map(missing).collect::<Result<_, _>>()?;
                store.confirm(id, &all)
            }
            "resume-account" => {
                let [machine, agent, profile] =
                    ["machine", "agent", "profile"].map(|k| string(b, k));
                store.resume(machine, agent, profile)
            }
            "add-machine" => {
                let name = string(b, "name").trim();
                if !connect::is_alias(name) {
                    return Err("Use an SSH alias: letters, digits and . _ - @".into());
                }
                store.add_machine(name, slots(&b["slots"])?.unwrap_or(4))
            }
            "update-machine" => {
                store.update_machine(string(b, "name"), slots(&b["slots"])?, flag(&b["enabled"])?)
            }
            "remove-machine" => store.remove_machine(string(b, "name")),
            _ => return Err("Action unavailable".into()),
        };
        result.map(|()| json!({"id":id})).map_err(|e| e.to_string())
    }
    fn action(&self, b: &Value) -> Result<Value, String> {
        let action = string(b, "action");
        let prompt = string(b, "prompt").trim();
        let id = string(b, "id");
        if matches!(action, "start" | "send" | "queue" | "steer")
            && (prompt.is_empty() || prompt.len() > 32000 || prompt.contains('\0'))
        {
            return Err("Enter a prompt of 1–32,000 bytes".into());
        }
        self.once(b, "This request was already submitted. Check the session.")?;
        let (jobs, turns) = (self.jobs.clone(), self.data_dir.join("turns"));
        if action == "start" {
            let model = model(b)?;
            let cwd = self.folder(b)?;
            let mut info = Session::new(string(b, "agent"), "");
            info.cwd = cwd.to_string_lossy().into_owned();
            info.model = model.into();
            let id = match string(b, "agent") {
                "Codex" => {
                    let write = b["write"] == true;
                    agents::launch_codex(jobs, &self.goals, info, prompt, write, false)?
                }
                "Claude Code" => {
                    let profile = string(b, "profile");
                    if !self.profiles.iter().any(|p| p == profile) {
                        return Err("Unknown Claude profile".into());
                    }
                    info.profile = profile.into();
                    agents::launch_claude(jobs, &self.goals, &turns, info, prompt, None)?
                }
                _ => return Err("Unsupported agent".into()),
            };
            return Ok(json!({"id":id}));
        }
        if action == "queue" {
            let s = self
                .lib
                .read()
                .unwrap()
                .sessions
                .get(id)
                .cloned()
                .ok_or("Unknown conversation")?;
            if s.machine != "Local"
                || s.agent != "Codex"
                || self.jobs.lock().unwrap().contains_key(id)
                || b["native"] != s.native
            {
                return Err("Queue target changed".into());
            }
            agents::queue(&s.native, prompt)?;
            return Ok(json!({"queued":true}));
        }
        let version = b["version"].as_u64().ok_or("Missing session version")?;
        let lib = self.lib.read().unwrap();
        let mut all = jobs.lock().unwrap();
        let job = all.get_mut(id).ok_or("Session is not managed here")?;
        job.look_around(&lib);
        drop(lib);
        let info = job.info.clone();
        if action == "send" && info.agent == "Claude Code" {
            drop(all);
            agents::launch_claude(jobs, &self.goals, &turns, info, prompt, Some(version))?;
        } else if action == "send" && job.apart() {
            job.claim(version)?;
            let write = job.write;
            drop(all);
            let sent = agents::launch_codex(jobs, &self.goals, info, prompt, write, true);
            if let Err(e) = sent {
                if let Some(j) = self.jobs.lock().unwrap().get_mut(id) {
                    j.release(&e)
                }
                return Err(e);
            }
        } else {
            job.control(action, prompt, version)?;
            if action == "forget" {
                all.remove(id);
            }
        }
        Ok(json!({"id":id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logins_look_like_addresses() {
        for (given, kept) in [
            (" Alice@Example.COM ", "alice@example.com"),
            ("octocat@github", "octocat@github"),
            ("a.b+c@x", "a.b+c@x"),
        ] {
            assert_eq!(address(&json!(given)).unwrap(), kept)
        }
        let long = "a".repeat(253) + "@x";
        for bad in [
            "",
            "alice",
            "@",
            "a@",
            "@x",
            "a@b@c",
            "a b@x",
            "a@x\n.y",
            "a@\u{0}x",
            "a@x\u{a0}y",
            &long,
        ] {
            assert!(address(&json!(bad)).is_err(), "{bad:?}")
        }
        assert!(address(&json!(7)).is_err() && address(&long[1..].into()).is_ok());
    }
}
