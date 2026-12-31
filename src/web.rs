use crate::{
    agents::{self, Jobs},
    connect,
    library::{Library, Organization, Session},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};
use tiny_http::{Header, Method, Request, Response};

pub struct App {
    pub host: String,
    pub root: PathBuf,
    pub profiles: Vec<String>,
    pub data_dir: PathBuf,
    pub read_only: bool,
    pub rex: bool,
    pub lib: Arc<RwLock<Library>>,
    pub jobs: Jobs,
    pub nonce: String,
    pub usage: crate::usage::Cache,
    pub live: bool,
    pub recent: Mutex<VecDeque<String>>,
}

fn respond(req: Request, status: u16, mime: &str, data: impl Into<Vec<u8>>) {
    let mut response = Response::from_data(data).with_status_code(status);
    for (k, v) in [
        ("Content-Type", mime),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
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
    pub fn handle(&self, mut req: Request) {
        if field(&req, "Host") != Some(&self.host)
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
                "/app.js" => respond(
                    req,
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../web/app.js"),
                ),
                "/style.css" => respond(
                    req,
                    200,
                    "text/css; charset=utf-8",
                    include_str!("../web/style.css"),
                ),
                "/logo.svg" | "/favicon.ico" => {
                    respond(req, 200, "image/svg+xml", include_str!("../web/logo.svg"))
                }
                _ => respond(req, 404, "text/plain", "Not found"),
            };
        }
        if req.method() != &Method::Post
            || field(&req, "Origin") != Some(format!("http://{}", self.host).as_str())
            || field(&req, "X-Tyrant") != Some(&self.nonce)
            || field(&req, "Content-Type") != Some("application/json")
        {
            return respond(req, 403, "text/plain", "Access denied");
        }
        let mut buf = vec![];
        if req.as_reader().take(65537).read_to_end(&mut buf).is_err() || buf.len() > 65536 {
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
            "/api/action" if !self.read_only => self.action(&b),
            _ => Err("Action unavailable".into()),
        }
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
        let request = string(b, "request");
        if !agents::safe_id(request) {
            return Err("Missing request ID".into());
        }
        {
            let mut seen = self.recent.lock().unwrap();
            if seen.iter().any(|s| s == request) {
                return Err("This request was already submitted. Check the session.".into());
            }
            if seen.len() >= 4096 {
                seen.pop_front();
            }
            seen.push_back(request.into());
        }
        if action == "start" {
            let model = string(b, "model").trim();
            if model.len() > 120
                || model.starts_with('-')
                || model.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err("Invalid model".into());
            }
            let cwd = self
                .root
                .join(string(b, "cwd"))
                .canonicalize()
                .map_err(|_| "Working directory does not exist")?;
            if !cwd.is_dir() || !cwd.starts_with(&self.root) {
                return Err("Choose a folder within the configured workspace".into());
            }
            let id = match string(b, "agent") {
                "Codex" => agents::launch_codex(
                    self.jobs.clone(),
                    &cwd,
                    model,
                    prompt,
                    b["write"] == true,
                )?,
                "Claude Code" => {
                    let profile = string(b, "profile");
                    if !self.profiles.iter().any(|p| p == profile) {
                        return Err("Unknown Claude profile".into());
                    }
                    agents::launch_claude(self.jobs.clone(), &cwd, model, prompt, profile, None)?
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
        let mut jobs = self.jobs.lock().unwrap();
        let job = jobs.get_mut(id).ok_or("Session is not managed here")?;
        if job.info.agent == "Claude Code" && action == "send" {
            let info = job.info.clone();
            drop(jobs);
            agents::launch_claude(
                self.jobs.clone(),
                std::path::Path::new(&info.cwd),
                &info.model,
                prompt,
                &info.profile,
                Some((&info.native, version)),
            )?;
        } else {
            job.control(action, prompt, version)?
        }
        Ok(json!({"id":id}))
    }
}
