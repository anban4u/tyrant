use crate::library::{Library, Message, Session, clip};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::{Arc, RwLock},
    thread,
    time::{Duration, Instant},
};

/// For every connection to another machine: never ask for anything, never forward anything, and
/// notice a dead connection within a minute.
pub const SSH: [&str; 7] = [
    "-T",
    "-oBatchMode=yes",
    "-oConnectTimeout=8",
    "-oServerAliveInterval=15",
    "-oServerAliveCountMax=3",
    "-oClearAllForwardings=yes",
    "-oForwardAgent=no",
];
/// Whether this can name another machine, as an SSH alias.
pub fn is_alias(name: &str) -> bool {
    !name.eq_ignore_ascii_case("local")
        && !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
}

pub fn export(lib: &Library) -> std::io::Result<()> {
    let mut stdout = std::io::BufWriter::new(std::io::stdout().lock());
    writeln!(stdout, "tyrant-snapshot-1")?;
    for s in lib.sessions.values() {
        serde_json::to_writer(&mut stdout, &(&**s, &s.messages))?;
        writeln!(stdout)?;
    }
    stdout.flush()
}
fn import(name: &str, reader: impl BufRead) -> Result<Vec<Arc<Session>>, ()> {
    let mut lines = reader.lines();
    if lines.next().transpose().map_err(|_| ())?.as_deref() != Some("tyrant-snapshot-1") {
        return Err(());
    }
    let mut sessions = vec![];
    for l in lines {
        let (mut s, messages): (Session, Vec<Message>) =
            serde_json::from_str(&l.map_err(|_| ())?).map_err(|_| ())?;
        if !matches!(
            s.agent.as_str(),
            "Codex" | "Claude Code" | "OpenCode" | "Gemini CLI"
        ) || s.native.is_empty()
        {
            return Err(());
        }
        s.machine = name.into();
        s.messages = messages;
        s.finish();
        sessions.push(Arc::new(s))
    }
    Ok(sessions)
}
pub fn peer(lib: Arc<RwLock<Library>>, name: String) {
    loop {
        let args = [&SSH[..], &["--", &name, "tyrant", "snapshot"]].concat();
        let response =
            run("ssh", &args, 45).and_then(|v| import(&name, BufReader::new(v.as_slice())));
        {
            let mut lib = lib.write().unwrap();
            match response {
                Ok(rows) => {
                    lib.sessions.retain(|_, s| s.machine != name);
                    for s in rows {
                        lib.sessions.insert(s.id.clone(), s);
                    }
                    lib.peers.insert(name.clone(), true);
                }
                Err(_) => {
                    lib.peers.insert(name.clone(), false);
                }
            }
            lib.revision += 1;
        }
        thread::sleep(Duration::from_secs(120));
    }
}

pub(crate) fn run(bin: &str, args: &[&str], timeout: u64) -> Result<Vec<u8>, ()> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    run_command(cmd, timeout)
}
pub(crate) fn claude_env(cmd: &mut Command, profile: &str) {
    if profile.is_empty() {
        cmd.env_remove("CLAUDE_CONFIG_DIR");
    } else {
        cmd.env("CLAUDE_CONFIG_DIR", profile);
    }
}
pub(crate) fn run_claude(profile: &str, args: &[&str], timeout: u64) -> Result<Vec<u8>, ()> {
    let mut cmd = Command::new("claude");
    cmd.args(args);
    claude_env(&mut cmd, profile);
    run_command(cmd, timeout)
}
fn run_command(mut cmd: Command, timeout: u64) -> Result<Vec<u8>, ()> {
    use std::io::Read;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ())?;
    let mut pipe = child.stdout.take().unwrap().take(128 * 1024 * 1024 + 1);
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut bytes = vec![];
        let result = pipe.read_to_end(&mut bytes).map(|_| bytes);
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let status = loop {
        if let Ok(Some(code)) = child.try_wait() {
            break code;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(());
        }
        thread::sleep(Duration::from_millis(10))
    };
    if !status.success() {
        return Err(());
    }
    let bytes = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| ())?
        .map_err(|_| ())?;
    if bytes.len() > 128 * 1024 * 1024 {
        return Err(());
    }
    Ok(bytes)
}
fn rex(args: &[&str]) -> Result<Value, ()> {
    let mut a = vec!["--autostart=false", "--timeout", "2s"];
    a.extend(args);
    serde_json::from_slice(&run("rex", &a, 4)?).map_err(|_| ())
}
fn valid_target(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|suffix| {
        suffix.len() >= 10
            && suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}
/// Whether this terminal is still open.
pub fn has_block(sid: &str, bid: &str) -> bool {
    let blocks = rex(&["block", "ls", "-s", sid, "--json"]).unwrap_or_default();
    let mut all = blocks["blocks"].as_array().into_iter().flatten();
    all.any(|b| b["block_id"] == bid)
}
/// A new terminal with `command` in the session that is called `place`, which is made if needed.
pub fn open_block(
    place: &str,
    title: &str,
    cwd: &str,
    command: &[String],
) -> Result<(String, String), String> {
    let sessions = rex(&["ls", "--json"]).map_err(|_| "Rex is not running.")?;
    let all = sessions["sessions"].as_array().into_iter().flatten();
    let mut ours = all.filter(|s| s["label"] == place);
    let found = ours.find_map(|s| s["session_id"].as_str());
    let mut args = match found {
        Some(sid) => vec!["run", "-s", sid, "--label", title],
        None => vec!["new", place, "--window", title],
    };
    args.extend(["--cwd", cwd, "--json", "--"]);
    args.extend(command.iter().map(String::as_str));
    let made = rex(&args).map_err(|_| "Rex could not open a terminal.")?;
    let sid = found.or(made["session_id"].as_str());
    let first = &made["initial_windows"][0]["block_ids"][0];
    let bid = made["block_ids"][0].as_str().or(first.as_str());
    match (sid, bid) {
        (Some(s), Some(b)) if valid_target(s, "session:") && valid_target(b, "block:") => {
            Ok((s.into(), b.into()))
        }
        _ => Err("Rex did not say which terminal it opened.".into()),
    }
}
/// Bring a terminal to the front. False if Rex could not change what its app shows.
pub fn show_block(sid: &str, bid: &str) -> bool {
    let focused = run("rex", &["--autostart=false", "focus", "-s", sid, bid], 5);
    let select = format!("session_id={sid}");
    let args = ["--autostart=false", "do", "session.select", &select];
    let shown = focused.is_ok() && run("rex", &args, 5).is_ok();
    if shown && cfg!(target_os = "macos") {
        let _ = run("open", &["-a", "Rex"], 5);
    }
    shown
}
pub fn panes() -> Result<Value, String> {
    let sessions = rex(&["ls", "--json"]).map_err(|_| "Rex is unavailable")?;
    let mut result = vec![];
    for session in sessions["sessions"].as_array().into_iter().flatten() {
        let Some(sid) = session["session_id"]
            .as_str()
            .filter(|s| valid_target(s, "session:"))
        else {
            continue;
        };
        let Ok(blocks) = rex(&["block", "ls", "-s", sid, "--json"]) else {
            continue;
        };
        for b in blocks["blocks"].as_array().into_iter().flatten() {
            let Some(bid) = b["block_id"].as_str().filter(|s| valid_target(s, "block:")) else {
                continue;
            };
            if let Some(pane) = inspect(sid, bid) {
                result.push(
                    json!({"session":sid,"block":bid,"label":session["label"],"program":pane}),
                );
            }
        }
    }
    Ok(Value::Array(result))
}
fn inspect(sid: &str, bid: &str) -> Option<Value> {
    if !valid_target(sid, "session:") || !valid_target(bid, "block:") {
        return None;
    }
    let p = rex(&["block", "call", "-s", sid, "-b", bid, "process"]).ok()?;
    let fg = &p["foreground"];
    let name = fg["name"].as_str()?.to_ascii_lowercase();
    let status = rex(&["block", "call", "-s", sid, "-b", bid, "program_status"]).ok()?;
    let record = status["records"]
        .as_array()?
        .iter()
        .find(|r| r["owner"]["pid"] == fg["pid"] && r["owner"]["name"] == fg["name"]);
    let app = record
        .and_then(|r| r["app"].as_str())
        .unwrap_or(&name)
        .to_ascii_lowercase();
    if !matches!(
        app.as_str(),
        "codex" | "claude" | "claude code" | "opencode" | "gemini" | "gemini-cli"
    ) {
        return None;
    }
    Some(json!({"app":app,"state":record.map(|r|&r["state"]),"pid":fg["pid"],"cwd":fg["cwd"]}))
}
pub fn pane_action(req: &Value, focus: bool) -> Result<Value, String> {
    let s = req["session"].as_str().unwrap_or("");
    let b = req["block"].as_str().unwrap_or("");
    let p = inspect(s, b).ok_or("Agent is no longer in this pane")?;
    if !p["pid"].is_number()
        || req["program"]["pid"] != p["pid"]
        || req["program"]["app"] != p["app"]
    {
        return Err("Pane changed. Refresh Rex.".into());
    }
    if focus {
        run("rex", &["--autostart=false", "focus", "-s", s, b], 5)
            .map_err(|_| "Rex could not focus this pane")?;
        run("rex",&["--autostart=false","do","session.select",&format!("session_id={s}")],5).map_err(|_|"Pane focused in its session. To show it, select that session in Rex. Client switching requires an available client with Remote Control.")?;
        return Ok(json!({}));
    }
    let bytes = run(
        "rex",
        &[
            "--autostart=false",
            "capture",
            "-s",
            s,
            "-b",
            b,
            "--trim",
            "--unwrap",
        ],
        8,
    )
    .map_err(|_| "Could not capture pane")?;
    let start = bytes.len().saturating_sub(24000);
    Ok(json!({"screen":clip(&String::from_utf8_lossy(&bytes[start..]),24000)}))
}
pub fn claude_status(profiles: &[(String, PathBuf)]) -> Vec<(String, String)> {
    profiles
        .iter()
        .filter_map(|(profile, _)| run_claude(profile, &["agents", "--json"], 6).ok())
        .filter_map(|output| serde_json::from_slice::<Vec<Value>>(&output).ok())
        .flatten()
        .filter_map(|r| {
            let id = r["sessionId"].as_str()?;
            let state = match r["status"].as_str()? {
                "busy" => "Running",
                "waiting" => "Needs you",
                "idle" => "Idle",
                _ => return None,
            };
            Some((format!("Local:Claude Code:{id}"), state.to_owned()))
        })
        .collect()
}

// "Open" only means the local Codex process holds this rollout for writing.
// A process can hold several rollouts. Never use this hint to route commands to a pane.
#[cfg(target_os = "macos")]
pub fn open_codex(root: &Path) -> Vec<(String, String)> {
    let Ok(user) = std::env::var("USER") else {
        return Vec::new();
    };
    let Ok(bytes) = run(
        "/usr/sbin/lsof",
        &["-n", "-P", "-a", "-u", &user, "-c", "codex", "-F", "pan"],
        4,
    ) else {
        return Vec::new();
    };
    let mut write = false;
    let mut entries = Vec::new();
    for field in String::from_utf8_lossy(&bytes).lines() {
        if field.starts_with('p') {
            write = false
        }
        if let Some(access) = field.strip_prefix('a') {
            write = matches!(access, "w" | "u")
        }
        if write && let Some(path) = field.strip_prefix('n') {
            let path = Path::new(path);
            if !path.starts_with(root) || path.extension().and_then(|s| s.to_str()) != Some("jsonl")
            {
                continue;
            }
            if let Some(name) = path.file_stem().and_then(|s| s.to_str())
                && name.starts_with("rollout-")
                && let Some(id) = name.get(name.len().saturating_sub(36)..)
                && crate::agents::safe_id(id)
            {
                entries.push((format!("Local:Codex:{id}"), "Open".to_string()));
            }
        }
    }
    entries
}
#[cfg(not(target_os = "macos"))]
pub fn open_codex(_root: &Path) -> Vec<(String, String)> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_plain_names_reach_ssh() {
        for name in ["studio", "me@studio.local", "build-1_a"] {
            assert!(is_alias(name), "{name}")
        }
        for name in [
            "",
            "Local",
            "-oProxyCommand=x",
            "a b",
            "a;b",
            "a:b",
            "a/b",
            "$x",
            "ä",
        ] {
            assert!(!is_alias(name), "{name}")
        }
    }
    #[test]
    fn remote_ids_are_namespaced() {
        let rows=import("studio",std::io::Cursor::new("tyrant-snapshot-1\n[{\"native\":\"123\",\"agent\":\"Codex\",\"machine\":\"Local\"},[{\"role\":\"user\",\"text\":\"hi\",\"at\":\"\"}]]\n")).unwrap();
        assert_eq!(rows[0].id, "studio:Codex:123");
        assert_eq!(rows[0].count, 1);
        assert!(import("studio", std::io::Cursor::new("bad\n")).is_err());
    }
}
