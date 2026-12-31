use crate::library::{Library, Session, clip};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::SystemTime,
};

type Shared = Arc<RwLock<Library>>;
type Error = Box<dyn std::error::Error + Send + Sync>;
fn st(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            matches!(
                st(&c["type"]),
                "text" | "Text" | "input_text" | "output_text"
            )
        })
        .map(|c| st(&c["text"]))
        .collect::<Vec<_>>()
        .join("\n")
}
fn visible_user(s: &str) -> bool {
    ![
        "<environment_context>",
        "<turn_aborted>",
        "<permissions instructions>",
        "<subagent_notification>",
        "<system-reminder>",
        "# AGENTS.md instructions",
        "<INSTRUCTIONS>",
        "<local-command-",
        "<command-name>",
        "<task-notification>",
        "<teammate-message",
        "<user_instructions>",
    ]
    .iter()
    .any(|x| s.trim_start().starts_with(x))
}
fn parse_lines(reader: impl Read, mut visit: impl FnMut(&Value)) -> io::Result<()> {
    let mut reader = BufReader::with_capacity(131072, reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        // Parse only visible message types below. User text may itself mention event names.
        if let Ok(value) = serde_json::from_slice::<Value>(&buf) {
            visit(&value)
        }
    }
    Ok(())
}
fn codex_item(s: &mut Session, p: &Value, at: &str) {
    match st(&p["type"]) {
        "UserMessage" | "userMessage" => {
            let body = text(&p["content"]);
            if visible_user(&body) {
                s.push("user", &body, at)
            }
        }
        "AgentMessage" | "agentMessage" if !matches!(st(&p["phase"]), "analysis" | "reasoning") => {
            let body = text(&p["content"]);
            s.push(
                "assistant",
                if body.is_empty() {
                    st(&p["text"])
                } else {
                    &body
                },
                at,
            )
        }
        "CommandExecution" | "commandExecution" | "FileChange" | "McpToolCall" | "WebSearch" => {
            s.tools += 1;
        }
        _ => (),
    }
}
fn raw_message(s: &mut Session, p: &Value, at: &str) {
    if st(&p["type"]) != "message" {
        return;
    }
    let body = text(&p["content"]);
    match st(&p["role"]) {
        "user" if visible_user(&body) => s.push("user", &body, at),
        "assistant" if !matches!(st(&p["phase"]), "analysis" | "reasoning") => {
            s.push("assistant", &body, at)
        }
        _ => (),
    }
}
fn codex(reader: impl Read, id: &str) -> io::Result<Session> {
    let mut s = Session::new("Codex", id);
    let mut fallback = Session::default();
    let mut raw_tools = 0;
    parse_lines(reader, |v| {
        let p = &v["payload"];
        let at = st(&v["timestamp"]);
        match st(&v["type"]) {
            "session_meta" => {
                if !st(&p["id"]).is_empty() {
                    s.native = st(&p["id"]).into()
                }
                s.cwd = st(&p["cwd"]).into();
                s.history.owner = st(&p["creator_user_id"]).into();
                s.history.workspace = st(&p["creator_account_id"]).into();
                s.parent = st(&p["parent_thread_id"]).into();
                s.child = p["parent_thread_id"].is_string() || p["source"]["subagent"].is_object();
            }
            "turn_context" => {
                if !st(&p["model"]).is_empty() {
                    s.model = st(&p["model"]).into()
                }
            }
            "event_msg" => match st(&p["type"]) {
                "token_count" => s.history.codex_usage(p, at),
                "item_completed" => codex_item(&mut s, &p["item"], at),
                "task_started" => {
                    s.status = "Started".into();
                    s.updated = at.into()
                }
                "task_complete" => {
                    s.status = "Completed".into();
                    s.updated = at.into()
                }
                "turn_aborted" => {
                    s.status = "Interrupted".into();
                    s.updated = at.into()
                }
                "turn_failed" => {
                    s.status = "Failed".into();
                    s.updated = at.into()
                }
                _ => (),
            },
            "response_item" => match st(&p["type"]) {
                "function_call" | "custom_tool_call" => raw_tools += 1,
                "message" => raw_message(&mut fallback, p, at),
                _ => (),
            },
            _ => (),
        }
    })?;
    if !s.messages.iter().any(|m| m.role == "user")
        && fallback.messages.iter().any(|m| m.role == "user")
        || s.messages.is_empty()
    {
        s.messages = fallback.messages;
        s.title = fallback.title;
        if s.updated.is_empty() || fallback.updated > s.updated {
            s.updated = fallback.updated
        }
    }
    s.tools = s.tools.max(raw_tools);
    Ok(s)
}
fn claude(reader: impl Read, id: &str) -> io::Result<Session> {
    let mut s = Session::new("Claude Code", id);
    let mut seen = HashSet::new();
    parse_lines(reader, |v| {
        let kind = st(&v["type"]);
        if kind == "session-owner" || kind == "bridge-session" {
            if let Some(user) = v["accountUuid"].as_str().or(v["ownerAccountUuid"].as_str()) {
                s.history.owner = user.into()
            }
            if let Some(org) = v["organizationUuid"]
                .as_str()
                .or(v["ownerOrganizationUuid"].as_str())
            {
                s.history.workspace = org.into()
            }
        }
        if kind == "custom-title" && !st(&v["customTitle"]).is_empty() {
            s.title = st(&v["customTitle"]).into()
        }
        if !matches!(kind, "user" | "assistant") || v["isMeta"] == true {
            return;
        }
        if !st(&v["uuid"]).is_empty() && !seen.insert(st(&v["uuid"]).to_string()) {
            return;
        }
        if let Some(id) = v["sessionId"].as_str().filter(|s| !s.is_empty()) {
            s.native = id.to_owned()
        }
        if let Some(c) = v["cwd"].as_str() {
            s.cwd = c.into()
        }
        let m = &v["message"];
        if let Some(model) = m["model"].as_str().filter(|s| !s.starts_with('<')) {
            s.model = model.into()
        }
        s.tools += m["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["type"] == "tool_use")
            .count();
        let body = text(&m["content"]);
        if kind != "user" || visible_user(&body) {
            s.push(kind, &body, st(&v["timestamp"]))
        }
    })?;
    Ok(s)
}

fn gemini(data: &Value) -> Vec<Session> {
    let mut out = HashMap::new();
    let messages = data["messages"].as_array().or_else(|| data.as_array());
    for m in messages.into_iter().flatten() {
        let id = m["sessionId"].as_str().unwrap_or(st(&data["sessionId"]));
        if id.is_empty() {
            continue;
        }
        let s = out
            .entry(id)
            .or_insert_with(|| Session::new("Gemini CLI", id));
        s.prompt_log = data.is_array();
        if let Some(model) = m["model"].as_str() {
            s.model = model.into()
        }
        let role = match st(&m["type"]) {
            "user" => "user",
            "gemini" | "assistant" => "assistant",
            _ => continue,
        };
        let body = if m["content"].is_null() {
            st(&m["message"]).into()
        } else {
            text(&m["content"])
        };
        s.push(role, &body, st(&m["timestamp"]));
    }
    out.into_values().collect()
}

fn db(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(std::time::Duration::from_millis(300))?;
    c.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    Ok(c)
}
fn opencode(path: &Path) -> Result<Vec<Session>, Error> {
    let conn = db(path)?;
    let mut q=conn.prepare("SELECT s.id,s.title,s.directory,s.parent_id,m.data,p.data,p.time_created
 FROM session s JOIN message m ON m.session_id=s.id JOIN part p ON p.message_id=m.id AND p.session_id=s.id
 ORDER BY p.time_created,p.id")?;
    let mut rows = q.query([])?;
    let mut out = HashMap::new();
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let s = out
            .entry(id.clone())
            .or_insert_with(|| Session::new("OpenCode", &id));
        s.title = r.get(1)?;
        s.cwd = r.get(2)?;
        let parent: Option<String> = r.get(3)?;
        s.child = parent.is_some();
        s.parent = parent.unwrap_or_default();
        let m: Value = serde_json::from_str(&r.get::<_, String>(4)?)?;
        let p: Value = serde_json::from_str(&r.get::<_, String>(5)?)?;
        if let Some(provider) = m["providerID"]
            .as_str()
            .or(m["model"]["providerID"].as_str())
        {
            s.history.provider = provider.to_owned()
        }
        if let Some(model) = m["modelID"].as_str().or(m["model"]["modelID"].as_str()) {
            s.model = model.into()
        }
        if p["type"] == "tool" {
            s.tools += 1
        }
        if p["type"] == "text" && p["synthetic"] != true {
            s.push(
                st(&m["role"]),
                st(&p["text"]),
                &r.get::<_, i64>(6)?.to_string(),
            )
        }
    }
    Ok(out.into_values().collect())
}
#[derive(Default)]
struct CodexMetadata {
    title: String,
    owner: String,
    workspace: String,
}
fn codex_metadata(root: &Path) -> HashMap<String, CodexMetadata> {
    let mut names = HashMap::new();
    if let Ok(f) = File::open(root.join("session_index.jsonl")) {
        let _ = parse_lines(f, |x| {
            if let Some(n) = x["thread_name"].as_str() {
                names.insert(
                    st(&x["id"]).into(),
                    CodexMetadata {
                        title: n.to_owned(),
                        ..Default::default()
                    },
                );
            }
        });
    }
    if let Ok(conn) = db(&root.join("state_5.sqlite"))
        && let Ok(mut q) =
            conn.prepare("SELECT id, coalesce(name,''), coalesce(creator_user_id,''), coalesce(creator_account_id,'') FROM threads")
        && let Ok(rows) = q.query_map([], |r| Ok((r.get::<_, String>(0)?, CodexMetadata{title:r.get(1)?,owner:r.get(2)?,workspace:r.get(3)?})))
    {
        for (id,mut row) in rows.flatten(){
          if row.title.is_empty() && let Some(old)=names.get(&id){row.title.clone_from(&old.title)}
          names.insert(id,row);
        }
    }
    names
}
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Codex,
    Claude,
    Gemini,
    OpenCode,
}
fn walk(root: &Path, kind: Source, depth: usize, paths: &mut Vec<(PathBuf, Source)>) {
    if depth == 0 {
        return;
    }
    let Ok(list) = fs::read_dir(root) else { return };
    for e in list.flatten() {
        let Ok(t) = e.file_type() else { continue };
        let path = e.path();
        let n = e.file_name();
        let name = n.to_string_lossy();
        if t.is_dir() && name != "node_modules" && !name.starts_with('.') {
            walk(&path, kind, depth - 1, paths)
        }
        if !t.is_file() {
            continue;
        }
        let include = match kind {
            Source::Codex => {
                name.starts_with("rollout-")
                    && (name.ends_with(".jsonl")
                        || name.ends_with(".jsonl.zst")
                        || name.ends_with(".json"))
            }
            Source::Claude => {
                name.ends_with(".jsonl")
                    && (depth == 3 || (depth == 1 && root.ends_with("subagents")))
            }
            Source::Gemini => {
                name == "logs.json" || name.starts_with("session-") && name.ends_with(".json")
            }
            _ => false,
        };
        if include {
            paths.push((path, kind))
        }
    }
}
fn read_path(path: &Path, kind: Source) -> Result<Vec<Session>, Error> {
    let id = path.file_stem().unwrap_or_default().to_string_lossy();
    let f = File::open(path)?;
    match kind {
        Source::OpenCode => opencode(path),
        Source::Claude => {
            let mut s = claude(f, &id)?;
            if path.parent().is_some_and(|dir| dir.ends_with("subagents")) {
                s.child = true;
                s.parent = s.native;
                s.native = format!("{}:{id}", s.parent);
            }
            Ok(vec![s])
        }
        Source::Gemini => Ok(gemini(&serde_json::from_reader(BufReader::new(f))?)),
        Source::Codex => {
            let s = match path.extension().and_then(|p| p.to_str()) {
                Some("zst") => codex(zstd::Decoder::new(f)?, &id)?,
                Some("json") => {
                    let v: Value = serde_json::from_reader(BufReader::new(f))?;
                    let mut s = Session::new("Codex", st(&v["session"]["id"]));
                    for item in v["items"].as_array().into_iter().flatten() {
                        raw_message(&mut s, item, st(&v["session"]["timestamp"]))
                    }
                    s
                }
                _ => codex(f, &id)?,
            };
            Ok(vec![s])
        }
    }
}
fn stamp(p: &Path) -> (SystemTime, u64) {
    fs::metadata(p)
        .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
        .unwrap_or((SystemTime::UNIX_EPOCH, 0))
}
type Stamp = (SystemTime, u64);
struct Cached {
    stamp: (Stamp, Stamp),
    sessions: Vec<Arc<Session>>,
}
// Some Gemini builds keep prompts in logs.json but save only part of a conversation in chats/.
fn combine_gemini(a: &Session, b: &Session) -> Session {
    let (log, chat) = if a.prompt_log { (a, b) } else { (b, a) };
    let mut result = chat.clone();
    let mut unmatched: Vec<_> = chat.messages.iter().filter(|m| m.role == "user").collect();
    for message in &log.messages {
        let matched = unmatched
            .iter()
            .enumerate()
            .filter(|(_, m)| m.text == message.text)
            .min_by_key(|(_, m)| m.at != message.at)
            .map(|(i, _)| i);
        if let Some(i) = matched {
            unmatched.remove(i);
        } else {
            result.messages.push(message.clone())
        }
    }
    result.messages.sort_by(|a, b| a.at.cmp(&b.at));
    if let Some(m) = result.messages.last() {
        result.updated.clone_from(&m.at)
    }
    result.title = log.title.clone();
    result.prompt_log = true;
    result.finish();
    result
}
// The empty profile is the CLI default. Setting CLAUDE_CONFIG_DIR to ~/.claude is not equivalent.
pub fn claude_profiles(home: &Path, extra: Option<PathBuf>) -> Vec<(String, PathBuf)> {
    let mut found: Vec<_> = fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".claude-"))
        .map(|e| e.path())
        .filter(|p| p.join("projects").is_dir())
        .collect();
    found.sort();
    found.extend(extra.filter(|p| p.is_dir()));
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.into());
    let root = home.join(".claude");
    let mut seen = HashSet::from([real(&root)]);
    let mut profiles = vec![(String::new(), root)];
    for path in found {
        if seen.insert(real(&path)) {
            profiles.push((path.to_string_lossy().into_owned(), path))
        }
    }
    profiles
}
pub struct Scanner {
    home: PathBuf,
    codex: PathBuf,
    claude: Vec<(String, PathBuf)>,
    cache: HashMap<PathBuf, Cached>,
}
impl Scanner {
    pub fn new(home: PathBuf, claude: Vec<(String, PathBuf)>) -> Self {
        Self {
            codex: std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".codex")),
            claude,
            home,
            cache: HashMap::new(),
        }
    }
    pub fn scan(&mut self, lib: &Shared) {
        let mut paths = vec![];
        walk(&self.codex.join("sessions"), Source::Codex, 6, &mut paths);
        walk(
            &self.codex.join("archived_sessions"),
            Source::Codex,
            6,
            &mut paths,
        );
        for (_, root) in &self.claude {
            walk(&root.join("projects"), Source::Claude, 4, &mut paths);
        }
        walk(
            &self.home.join(".gemini/tmp"),
            Source::Gemini,
            4,
            &mut paths,
        );
        let oc = self.home.join(".local/share/opencode/opencode.db");
        if oc.is_file() {
            paths.push((oc, Source::OpenCode))
        }
        let metadata = codex_metadata(&self.codex);
        let mut changed = false;
        let mut seen = HashSet::new();
        let mut errors = 0;
        paths.sort_by_cached_key(|(p, _)| std::cmp::Reverse(stamp(p)));
        for (path, kind) in paths {
            let st = stamp(&path);
            let wal = if kind == Source::OpenCode {
                stamp(&path.with_extension("db-wal"))
            } else {
                (SystemTime::UNIX_EPOCH, 0)
            };
            seen.insert(path.clone());
            if self
                .cache
                .get(&path)
                .is_some_and(|entry| entry.stamp == (st, wal))
            {
                continue;
            }
            let Ok(mut rows) = read_path(&path, kind) else {
                errors += 1;
                continue;
            };
            rows.retain(|s| !s.native.is_empty() && !s.messages.is_empty());
            let profile = self
                .claude
                .iter()
                .filter(|(_, root)| kind == Source::Claude && path.starts_with(root))
                .max_by_key(|(_, root)| root.components().count())
                .map(|(profile, _)| profile.as_str())
                .unwrap_or("");
            let sessions = rows
                .into_iter()
                .map(|mut s| {
                    let changed = st.0.duration_since(SystemTime::UNIX_EPOCH);
                    let changed = changed.unwrap_or_default().as_millis();
                    s.changed = changed as i64;
                    if kind == Source::Codex
                        && let Some(row) = metadata.get(&s.native)
                    {
                        if !row.title.is_empty() {
                            s.title = clip(&row.title, 160)
                        }
                        if s.history.owner.is_empty() {
                            s.history.owner.clone_from(&row.owner)
                        }
                        if s.history.workspace.is_empty() {
                            s.history.workspace.clone_from(&row.workspace)
                        }
                    }
                    if s.updated.is_empty() {
                        s.updated = changed.to_string()
                    }
                    s.profile = profile.into();
                    s.finish();
                    Arc::new(s)
                })
                .collect();
            self.cache.insert(
                path,
                Cached {
                    stamp: (st, wal),
                    sessions,
                },
            );
            changed = true;
        }
        self.cache.retain(|p, _| {
            let keep = seen.contains(p);
            changed |= !keep;
            keep
        });
        let mut lib = lib.write().unwrap();
        lib.scanning = false;
        lib.warnings = if errors > 0 {
            vec![format!("{errors} source files unavailable. Retrying.")]
        } else {
            vec![]
        };
        if !changed {
            return;
        }
        lib.sessions.retain(|_, s| s.machine != "Local");
        for session in self.cache.values().flat_map(|c| &c.sessions) {
            match lib.sessions.get(&session.id) {
                Some(prev)
                    if session.agent == "Gemini CLI" && prev.prompt_log != session.prompt_log =>
                {
                    let merged = combine_gemini(prev, session);
                    lib.sessions.insert(session.id.clone(), Arc::new(merged));
                }
                Some(prev) if prev.messages.len() >= session.messages.len() => (),
                _ => {
                    lib.sessions.insert(session.id.clone(), session.clone());
                }
            }
        }
        lib.revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn codex_accepts_zstd_and_keeps_one_visible_copy() {
        let input = r#"{"type":"session_meta","payload":{"id":"original","cwd":"/project"}}
{"type":"response_item","payload":{"type":"message","role":"developer","content":"hidden"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"world_state"}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"world_state"}]}}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":"visible"}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"visible"}]}}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Reasoning","text":"hidden"}}}
{"type":"event_msg","payload":{"type":"task_complete"}}
{"type":"truncated"#;
        let z = zstd::encode_all(input.as_bytes(), 1).unwrap();
        let mut s = codex(zstd::Decoder::new(z.as_slice()).unwrap(), "fallback").unwrap();
        s.finish();
        assert_eq!(s.id, "Local:Codex:original");
        assert_eq!(s.count, 2);
        assert!(!s.search.contains("hidden"));
        assert!(s.search.contains("visible"));
        assert_eq!(s.status, "Completed");
    }
    #[test]
    fn claude_only_shows_conversation() {
        let input = r#"{"type":"api-request-blob","message":{"content":"hidden"}}
{"type":"user","sessionId":"session-a","uuid":"first","message":{"content":"visible"}}
{"type":"user","sessionId":"session-a","uuid":"first","message":{"content":"visible"}}
{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"hidden"},{"type":"text","text":"reply"},{"type":"tool_use","name":"test"}]}}
{"type":"user","message":{"content":[{"type":"tool_result","content":"hidden"}]}}"#;
        let mut s = claude(input.as_bytes(), "a").unwrap();
        s.finish();
        assert_eq!(s.count, 2);
        assert_eq!(s.tools, 1);
        assert!(!s.search.contains("hidden"));
        assert_eq!(s.native, "session-a");
    }
    #[test]
    fn subagents_name_their_parent() {
        let dir = std::env::temp_dir().join(format!(
            "tyrant-parent-{}",
            crate::agents::random_id().unwrap()
        ));
        let folder = dir.join("main/subagents");
        fs::create_dir_all(&folder).unwrap();
        let line = json!({"type":"user","sessionId":"main","message":{"content":"question"}});
        for (file, native, parent) in [
            (folder.join("agent-one.jsonl"), "main:agent-one", "main"),
            (dir.join("main.jsonl"), "main", ""),
        ] {
            fs::write(&file, format!("{line}\n")).unwrap();
            let s = &read_path(&file, Source::Claude).unwrap()[0];
            assert_eq!((s.native.as_str(), s.parent.as_str()), (native, parent));
            assert_eq!(s.child, !parent.is_empty());
        }
        fs::remove_dir_all(dir).unwrap();

        let meta =
            json!({"type":"session_meta","payload":{"id":"nested","parent_thread_id":"outer"}});
        let s = codex(meta.to_string().as_bytes(), "fallback").unwrap();
        assert_eq!((s.native.as_str(), s.parent.as_str()), ("nested", "outer"));
        assert!(s.child);
    }
    #[test]
    fn preserve_repeated_gemini_prompts() {
        let log = gemini(
            &json!([{"sessionId":"g","message":"one","timestamp":"1","type":"user"},{"sessionId":"g","message":"one","timestamp":"3","type":"user"}]),
        );
        let chat = gemini(
            &json!({"sessionId":"g","messages":[{"type":"user","content":"one","timestamp":"1"},{"type":"gemini","content":"ok","timestamp":"2"}]}),
        );
        let s = combine_gemini(&chat[0], &log[0]);
        assert_eq!(s.count, 3);
        assert_eq!(s.messages[1].text, "ok");
    }
    #[test]
    fn scan_refreshes_on_changes_without_erasing_organization() {
        let dir = std::env::temp_dir().join(format!(
            "tyrant-scan-{}",
            crate::agents::random_id().unwrap()
        ));
        let folder = dir.join("projects/test");
        fs::create_dir_all(&folder).unwrap();
        let f = folder.join("s.jsonl");
        let line =
            "{\"type\":\"user\",\"sessionId\":\"test\",\"message\":{\"content\":\"question\"}}\n";
        fs::write(&f, line).unwrap();
        let mut scanner = Scanner {
            home: dir.clone(),
            claude: vec![(String::new(), dir.clone())],
            codex: dir.clone(),
            cache: HashMap::new(),
        };
        let shared = Arc::new(RwLock::new(Library::open(&dir).unwrap()));
        scanner.scan(&shared);
        let id = "Local:Claude Code:test";
        let org = crate::library::Organization {
            group: "work".into(),
            ..Default::default()
        };
        shared.write().unwrap().organize(id, org).unwrap();
        fs::write(
            f,
            format!("{line}{{\"type\":\"assistant\",\"message\":{{\"content\":\"answer\"}}}}\n"),
        )
        .unwrap();
        scanner.scan(&shared);
        let l = shared.read().unwrap();
        assert_eq!(l.sessions.len(), 1);
        assert_eq!(l.sessions[id].count, 2);
        assert_eq!(l.org[id].group, "work");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn scan_keeps_claude_profiles_apart() {
        let home = std::env::temp_dir().join(format!(
            "tyrant-profiles-{}",
            crate::agents::random_id().unwrap()
        ));
        for (file, id) in [
            (".claude/projects/a/s.jsonl", "one"),
            (".claude-second/projects/a/t.jsonl", "two"),
        ] {
            let file = home.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let line = json!({"type":"user","sessionId":id,"message":{"content":"question"}});
            fs::write(file, format!("{line}\n")).unwrap();
        }
        fs::create_dir_all(home.join(".claude-empty")).unwrap();
        let profiles = claude_profiles(&home, None);
        assert_eq!(profiles.len(), 2);
        assert_eq!(claude_profiles(&home, Some(home.join(".claude"))), profiles);
        let mut scanner = Scanner {
            home: home.clone(),
            claude: profiles,
            codex: home.clone(),
            cache: HashMap::new(),
        };
        let shared = Arc::new(RwLock::new(Library::default()));
        scanner.scan(&shared);
        let l = shared.read().unwrap();
        assert_eq!(l.sessions["Local:Claude Code:one"].profile, "");
        assert!(
            l.sessions["Local:Claude Code:two"]
                .profile
                .ends_with(".claude-second")
        );
        fs::remove_dir_all(home).unwrap();
    }
}
