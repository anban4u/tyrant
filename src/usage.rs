use crate::{agents, connect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Window {
    pub name: String,
    pub left: Option<f64>,
    pub reset: Option<i64>,
}
#[derive(Clone, Default, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct History {
    pub windows: Vec<Window>,
    pub at: String,
    pub plan: String,
    pub tokens: Option<u64>,
    pub provider: String,
    #[serde(skip)]
    pub owner: String,
    #[serde(skip)]
    pub workspace: String,
}
#[derive(Clone, Default, Serialize)]
pub struct Account {
    pub email: String,
    pub plan: String,
    pub workspace: String,
    pub provider: String,
    pub checked: u64,
    pub windows: Vec<Window>,
    pub notice: String,
    #[serde(skip)]
    owner: String,
    #[serde(skip)]
    workspace_id: String,
}
#[derive(Default)]
pub struct Cache(Mutex<HashMap<String, Account>>);
fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn string(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}
fn remaining(used: Option<f64>) -> Option<f64> {
    used.filter(|u| u.is_finite() && *u >= 0.0)
        .map(|u| (100.0 - u).clamp(0., 100.))
}
fn label(mins: Option<i64>, default: &str) -> String {
    match mins {
        Some(10080) => "Weekly".into(),
        Some(1440) => "Daily".into(),
        Some(m) if m > 0 && m % 60 == 0 => format!("{} hour", m / 60),
        Some(m) if m > 0 => format!("{m} minute"),
        _ => default.into(),
    }
}
pub fn codex_windows(info: &Value) -> Vec<Window> {
    let mut out = vec![];
    for (k, fallback) in [("primary", "Primary"), ("secondary", "Secondary")] {
        let v = &info[k];
        if !v.is_object() {
            continue;
        }
        let left = remaining(
            v["usedPercent"]
                .as_f64()
                .or_else(|| v["used_percent"].as_f64()),
        );
        let reset = v["resetsAt"].as_i64().or_else(|| v["resets_at"].as_i64());
        let mins = v["windowDurationMins"]
            .as_i64()
            .or_else(|| v["window_minutes"].as_i64());
        if left.is_some() || reset.is_some() {
            out.push(Window {
                name: label(mins, fallback),
                left,
                reset,
            })
        }
    }
    out
}
impl Account {
    fn identity(&self) -> String {
        if self.email.is_empty() {
            return String::new();
        }
        // FNV-1a, which is the same in every build.
        let text = format!("{}\n{}", self.email.to_lowercase(), self.workspace_id);
        let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| {
            (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        format!("{hash:016x}")
    }
}
impl History {
    pub fn codex_usage(&mut self, p: &Value, at: &str) {
        let rate = &p["rate_limits"];
        if let Some(total) = p["info"]["total_token_usage"]["total_tokens"].as_u64() {
            self.tokens = Some(total)
        }
        let windows = codex_windows(rate);
        if !windows.is_empty() {
            self.at = at.to_owned();
            self.windows = windows;
            self.plan = string(&rate["plan_type"]);
            self.provider = string(&rate["limit_id"]);
        }
    }
    pub fn claude_event(&mut self, v: &Value) {
        let rate = &v["rate_limit_info"];
        for (key, name) in [
            ("five_hour", "5 hour"),
            ("seven_day", "Weekly"),
            ("seven_day_opus", "Weekly Opus"),
            ("seven_day_sonnet", "Weekly Sonnet"),
        ] {
            // Older versions report only the window that changed.
            let window = match &rate["unifiedWindows"] {
                Value::Null if rate["rateLimitType"] == key => rate,
                all => &all[key],
            };
            let left = remaining(window["utilization"].as_f64().map(|u| u * 100.));
            let reset = window["resetsAt"].as_i64();
            if left.is_none() && reset.is_none() {
                continue;
            }
            self.windows.retain(|w| w.name != name);
            self.windows.push(Window {
                name: name.into(),
                left,
                reset,
            });
            self.at = (now() * 1000).to_string();
        }
    }
    fn association(&self, a: &Account) -> &'static str {
        let mut matched = false;
        for (old, new) in [(&self.owner, &a.owner), (&self.workspace, &a.workspace_id)] {
            if old.is_empty() || new.is_empty() {
                continue;
            }
            if old != new {
                return "different";
            }
            matched = true;
        }
        if !matched {
            return "unknown";
        }
        if !self.owner.is_empty() && self.owner == a.owner {
            if !self.workspace.is_empty() && a.workspace_id.is_empty() {
                return "user";
            }
            return "matched";
        }
        "workspace"
    }
}
/// The current windows of the Codex account. Empty if the CLI does not tell. Takes seconds.
pub fn codex_limits() -> Vec<Window> {
    codex_profile().windows
}
/// A name for the account that this agent is signed in to, so that two machines can find out whether
/// they use the same one. Nobody can read the account from it. Empty if there is no sign-in, or one
/// without an account, such as an API key. Takes seconds.
pub fn identity(agent: &str, profile: &str) -> String {
    let a = match agent {
        "Codex" => codex_profile(),
        _ => claude_profile(profile),
    };
    a.identity()
}
fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_reader(fs::File::open(p).ok()?.take(12_000_000)).ok()
}
fn claude_profile(profile: &str) -> Account {
    let mut a = Account::default();
    if let Ok(bytes) = connect::run_claude(profile, &["auth", "status", "--json"], 8)
        && let Ok(d) = serde_json::from_slice::<Value>(&bytes)
        && d["loggedIn"] == true
    {
        a.email = string(&d["email"]);
        a.plan = string(&d["subscriptionType"]);
        a.provider = string(&d["authMethod"]);
        a.workspace = string(&d["orgName"]);
        a.workspace_id = string(&d["orgId"]);
        let root = if profile.is_empty() {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        } else {
            profile.into()
        };
        if let Some(saved) = read_json(&root.join(".claude.json"))
            && !a.email.is_empty()
            && saved["oauthAccount"]["emailAddress"] == a.email
        {
            a.owner = string(&saved["oauthAccount"]["accountUuid"]);
        }
        a.notice="Claude reports limits through supported status line or agent events. Use /usage in Claude Code when no snapshot is available.".into();
    } else {
        a.notice = "Claude Code did not report a signed-in account.".into()
    }
    a
}
fn gemini_profile() -> Account {
    let mut a = Account::default();
    let root = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".gemini");
    if let Some(settings) = read_json(&root.join("settings.json"))
        && (settings["security"]["auth"]["selectedType"] == "oauth-personal"
            || settings["selectedAuthType"] == "oauth-personal")
        && let Some(profile) = read_json(&root.join("google_accounts.json"))
    {
        a.email = string(&profile["active"]);
        a.provider = "Google · saved CLI selection".into();
    }
    a.notice =
        "Gemini usage limits and reset times are unavailable in the local chat records.".into();
    a
}

// Request only public account metadata from the CLI. Never read authentication files.
fn codex_profile() -> Account {
    let unavailable = || Account {
        notice: "Codex account details unavailable. Check the CLI sign-in.".into(),
        ..Default::default()
    };
    let Ok(mut child) = Command::new("codex")
        .args(["app-server", "--stdio"])
        .env_remove("CODEX_THREAD_ID")
        .env_remove("REX_BLOCK")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return unavailable();
    };
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(16);
    thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["method"].is_null()
                && tx.send(v).is_err()
            {
                break;
            }
        }
    });
    let mut call = |id: u64, method: &str, params: Value| -> Option<Value> {
        writeln!(
            input,
            "{}",
            json!({"id":id,"method":method,"params":params})
        )
        .ok()?;
        let v = rx.recv_timeout(Duration::from_secs(10)).ok()?;
        if v["id"] != id || v["result"].is_null() {
            return None;
        }
        if id == 1 {
            writeln!(input, "{}", json!({"method":"initialized","params":{}})).ok()?
        }
        Some(v["result"].clone())
    };
    let read = (|| {
        call(
            1,
            "initialize",
            json!({"clientInfo":{"name":"tyrant","title":"Tyrant","version":"0.1.0"}}),
        )?;
        let user = call(2, "account/read", json!({"refreshToken":false}))?;
        let info = &user["account"];
        if !info.is_object() {
            return None;
        }
        let mut a = Account {
            email: string(&info["email"]),
            plan: string(&info["planType"]),
            workspace: string(&info["workspaceName"]),
            provider: string(&info["type"]),
            owner: string(&user["userId"]),
            workspace_id: string(&user["workspaceRouting"]["chatgptAccountId"]),
            ..Default::default()
        };
        if a.provider == "chatgpt"
            && let Some(limits) = call(
                3,
                "account/rateLimits/read",
                json!({"excludeResetCreditDetails":true}),
            )
        {
            let owner = string(&limits["accountId"]);
            if !owner.is_empty() && !a.workspace_id.is_empty() && a.workspace_id != owner {
                a.notice = "Account changed while fetching usage. Refresh to check again.".into();
                return Some(a);
            }
            if a.workspace_id.is_empty() {
                a.workspace_id = owner
            }
            a.windows = codex_windows(&limits["rateLimits"]);
            if limits["ordinaryUsageAllowed"] == false {
                a.notice = "Codex reports standard usage is currently unavailable.".into()
            }
        }
        if a.windows.is_empty() {
            a.notice = "The CLI did not return current rate limits for this account.".into()
        }
        Some(a)
    })();
    drop(input);
    let stop = Instant::now() + Duration::from_secs(1);
    while Instant::now() < stop {
        if child.try_wait().ok().flatten().is_some() {
            return read.unwrap_or_else(unavailable);
        }
        thread::sleep(Duration::from_millis(20))
    }
    let _ = child.kill();
    let _ = child.wait();
    read.unwrap_or_else(unavailable)
}
impl Cache {
    pub fn details(
        &self,
        agent: &str,
        profile: &str,
        mut h: History,
        local: bool,
        live: bool,
        refresh: bool,
    ) -> Value {
        let a = if local && live {
            let mut cache = self.0.lock().unwrap();
            let acc = cache.entry(format!("{agent}\n{profile}")).or_default();
            if now().saturating_sub(acc.checked) >= if refresh { 5 } else { 120 } {
                *acc = match agent {
                    "Codex" => codex_profile(),
                    "Claude Code" => claude_profile(profile),
                    "Gemini CLI" => gemini_profile(),
                    _ => Account {
                        notice: "OpenCode uses provider-specific sign-ins. This source does not expose account quotas or reset times.".into(),
                        ..Default::default()
                    },
                };
                acc.checked = now();
            }
            acc.clone()
        } else {
            Account {
                notice: if !local {
                    "Remote transcript. The account signed in on this Mac is not applied."
                } else {
                    "Live account checks are disabled."
                }
                .into(),
                ..Default::default()
            }
        };
        let association = h.association(&a);
        if h.owner.is_empty() && h.workspace.is_empty() && agent != "Codex" {
            h.plan.clear()
        }
        let hint = if !h.workspace.is_empty() {
            &h.workspace
        } else {
            &h.owner
        };
        let suffix = if agents::safe_id(hint) {
            &hint[hint.len() - 6..]
        } else {
            ""
        };
        json!({"account":a,"recorded":h,"association":association,"suffix":suffix})
    }
}

// Optional Claude status-line sink. Never persist the original payload or the conversation.
pub fn capture_claude(dir: &Path, input: impl Read) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let value: Value = serde_json::from_reader(input.take(2_000_000))?;
    let Some(id) = value["session_id"].as_str().filter(|s| agents::safe_id(s)) else {
        return Ok(());
    };
    let mut snapshot = History::default();
    for (key, name) in [
        ("five_hour", "5 hour"),
        ("seven_day", "Weekly"),
        ("spend_limit", "Spend limit"),
    ] {
        let d = &value["rate_limits"][key];
        let left = remaining(d["used_percentage"].as_f64());
        let reset = d["resets_at"].as_i64();
        if left.is_some() || reset.is_some() {
            snapshot.windows.push(Window {
                name: name.into(),
                left,
                reset,
            })
        }
    }
    if snapshot.windows.is_empty() {
        return Ok(());
    }
    let dest = dir.join("claude-usage");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dest)?;
    let tmp = dest.join(agents::random_id()?);
    let mut file = fs::OpenOptions::new()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(&tmp)?;
    serde_json::to_writer(&mut file, &json!({"windows":snapshot.windows}))?;
    fs::rename(tmp, dest.join(format!("{id}.json")))
}
/// The windows that status lines captured since the last look, by profile, oldest first, with their
/// time in ms. `profile` finds that of a session. One it does not know yet is looked at again.
pub fn captured(
    dir: &Path,
    seen: &mut HashMap<String, SystemTime>,
    profile: impl Fn(&str) -> Option<String>,
) -> Vec<(i64, String, Vec<Window>)> {
    let mut out = vec![];
    for entry in fs::read_dir(dir.join("claude-usage"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if seen.get(id) == Some(&modified) {
            continue;
        }
        let Some(profile) = profile(id) else { continue };
        seen.insert(id.into(), modified);
        let mut h = History::default();
        attach_capture(dir, id, &mut h);
        if let Ok(at) = h.at.parse() {
            out.push((at, profile, h.windows))
        }
    }
    out.sort_by_key(|(at, ..)| *at);
    out
}
pub fn attach_capture(dir: &Path, id: &str, h: &mut History) {
    let session = id.split(':').next().unwrap_or("");
    if !agents::safe_id(session) {
        return;
    }
    let path = dir.join("claude-usage").join(format!("{session}.json"));
    if let Ok(modified) = fs::metadata(&path).and_then(|m| m.modified())
        && let Ok(elapsed) = modified.duration_since(SystemTime::UNIX_EPOCH)
        && elapsed.as_millis() > h.at.parse::<u128>().unwrap_or(0)
        && let Some(v) = read_json(&path)
        && let Ok(saved) = serde_json::from_value::<History>(v)
    {
        h.at = elapsed.as_millis().to_string();
        h.windows = saved.windows;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_attribute_old_quota_to_another_workspace() {
        let a = Account {
            owner: "first".into(),
            workspace_id: "one".into(),
            ..Default::default()
        };
        let mut h = History::default();
        assert_eq!(h.association(&a), "unknown");
        h.owner = "first".into();
        h.workspace = "one".into();
        assert_eq!(h.association(&a), "matched");
        h.workspace = "two".into();
        assert_eq!(h.association(&a), "different");
        assert!(!serde_json::to_string(&h).unwrap().contains("first"));
    }
    #[test]
    fn windows_support_both_schemas() {
        let w = codex_windows(
            &json!({"primary":{"usedPercent":25,"resetsAt":2000,"windowDurationMins":300},"secondary":{"used_percent":100,"window_minutes":10080}}),
        );
        assert_eq!(w[0].left, Some(75.));
        assert_eq!(w[0].reset, Some(2000));
        assert_eq!(w[1].left, Some(0.));
        assert_eq!(w[1].name, "Weekly");
        assert!(codex_windows(&Value::Null).is_empty());
    }
    #[test]
    fn claude_events_name_every_window() {
        let mut h = History::default();
        let line = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1799085600,"rateLimitType":"seven_day","unifiedWindows":{"seven_day":{"utilization":0.01,"resetsAt":1799085600,"status":"allowed"}}}}"#;
        let window = |name: &str, left, reset| Window {
            name: name.into(),
            left: Some(left),
            reset: Some(reset),
        };
        h.claude_event(&serde_json::from_str(line).unwrap());
        assert_eq!(h.windows, [window("Weekly", 99., 1799085600)]);
        h.claude_event(&json!({"rate_limit_info":{"rateLimitType":"seven_day","unifiedWindows":{
            "five_hour":{"utilization":0.5,"resetsAt":10},"seven_day":{"utilization":0.25,"resetsAt":20},
            "other":{"utilization":1,"resetsAt":30}}}}));
        let both = [window("5 hour", 50., 10), window("Weekly", 75., 20)];
        assert_eq!(h.windows, both);
        h.claude_event(
            &json!({"rate_limit_info":{"rateLimitType":"five_hour","utilization":1,"resetsAt":40}}),
        );
        assert_eq!(h.windows, [both[1].clone(), window("5 hour", 0., 40)]);
    }
    #[test]
    fn claude_snapshot_preserves_no_input_text() {
        let id = agents::random_id().unwrap();
        let dir = std::env::temp_dir().join(format!("tyrant-quota-{id}"));
        let value = json!({"session_id":id,"transcript_path":"PRIVATE","rate_limits":{"five_hour":{"used_percentage":42.5,"resets_at":2000}}});
        capture_claude(&dir, value.to_string().as_bytes()).unwrap();
        let mut h = History::default();
        attach_capture(&dir, &id, &mut h);
        assert_eq!(h.windows[0].left, Some(57.5));
        assert_eq!(h.windows[0].reset, Some(2000));
        assert!(
            !fs::read_to_string(dir.join("claude-usage").join(format!("{id}.json")))
                .unwrap()
                .contains("PRIVATE")
        );
        fs::remove_dir_all(dir).unwrap()
    }
}
