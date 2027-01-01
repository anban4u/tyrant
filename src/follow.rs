//! An agent of a goal in a terminal: what it says and does while it works, or its conversation to
//! go on with.

use crate::{connect, worker};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, IsTerminal, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;
/// The Rex session with these terminals. The others are left alone.
const PLACE: &str = "Tyrant agents";
const SHOWN: usize = 12;

/// Terminals that were opened: what is in them, and where they are.
pub type Open = Mutex<HashMap<String, (String, String)>>;

/// Show the run of `task` in Rex, in the terminal it already has or in a new one.
pub fn open(opened: &Open, runs: &Path, task: &Value) -> Result<Value> {
    let get = |key: &str| task[key].as_str().unwrap_or("");
    let run = get("run");
    if !task["runner"]["machine"].as_str().unwrap_or("").is_empty() {
        return Err("This task ran on another machine.".into());
    }
    let dir = runs.join(run);
    let spec = std::fs::read(dir.join("spec.json"));
    let spec: Option<Value> = spec.ok().and_then(|s| serde_json::from_slice(&s).ok());
    let spec = spec
        .filter(|_| !run.is_empty())
        .ok_or("There is nothing to open: no agent worked on this task, or it was long ago.")?;
    let busy = matches!(get("state"), "running" | "checking");
    let resume = if busy { None } else { resume(&spec, task) };
    let mine = std::env::current_exe().map_err(|e| e.to_string())?;
    let follow = || {
        let run = ["follow".into(), "--run".into(), text(&dir)];
        [vec![text(&mine)], run.to_vec()].concat()
    };
    let goes_on = resume.is_some();
    let (cwd, command) = resume.unwrap_or_else(|| (text(runs), follow()));
    let key = format!("{run} {goes_on}");
    let mut opened = opened.lock().unwrap();
    let there = opened.get(&key).filter(|(s, b)| connect::has_block(s, b));
    let (session, block) = match there {
        Some(found) => found.clone(),
        None => connect::open_block(PLACE, &title(task), &cwd, &command)?,
    };
    opened.insert(key, (session.clone(), block.clone()));
    let shown = connect::show_block(&session, &block);
    Ok(json!({"resumed":goes_on,"place":PLACE,"shown":shown}))
}
fn text(path: &Path) -> String {
    path.to_string_lossy().into()
}
fn title(task: &Value) -> String {
    let name = crate::goals::line(task["title"].as_str().unwrap_or(""));
    let short: String = name.chars().take(40).collect();
    format!("#{} {short}", task["n"])
}
/// The folder and the command to go on with a conversation. Its own copy of the files is gone once
/// the work landed, and an agent finds a conversation only in the folder where it was.
fn resume(spec: &Value, task: &Value) -> Option<(String, Vec<String>)> {
    let get = |key: &str| spec[key].as_str().unwrap_or("");
    let (cwd, session) = (get("cwd"), task["session"].as_str().unwrap_or(""));
    // A copy for one task goes when Tyrant no longer needs it, with what is changed there.
    let own = spec["kind"] == "work" && !spec["trees"].is_null();
    if own || session.is_empty() || session.starts_with('-') || !Path::new(cwd).is_dir() {
        return None;
    }
    let words: Vec<String> = if get("agent") == "Codex" {
        vec!["codex".into(), "resume".into(), session.into()]
    } else {
        let profile = match get("profile") {
            "" => vec!["-u".into(), "CLAUDE_CONFIG_DIR".into()],
            p => vec![format!("CLAUDE_CONFIG_DIR={p}")],
        };
        let mut all = vec!["/usr/bin/env".into()];
        all.extend(profile);
        all.extend(["claude".into(), "--resume".into(), session.into()]);
        if spec["trust"] != true {
            all.extend(worker::OWN_SETTINGS.map(String::from))
        }
        // An agent that only had to look asks before it does more.
        if spec["write"] != true || !spec["trees"].is_null() {
            all.extend(["--permission-mode".into(), "plan".into()])
        }
        all
    };
    Some((cwd.into(), words))
}

/// Print a run until it is over.
pub fn run(dir: PathBuf) -> std::io::Result<()> {
    let spec: Value = serde_json::from_slice(&std::fs::read(dir.join("spec.json"))?)?;
    let colors = std::io::stdout().is_terminal();
    let bold = |s: &str| paint(s, "1", colors);
    let soft = |s: &str| paint(s, "2", colors);
    let prompt = spec["prompt"].as_str().unwrap_or("");
    let task = prompt.rfind("\n## Your task (").map(|at| &prompt[at + 4..]);
    let task = task.and_then(|t| t.lines().next()).unwrap_or("A task");
    let who = [&spec["agent"], &spec["model"], &spec["cwd"]];
    let who: Vec<_> = who.iter().filter_map(|v| v.as_str()).collect();
    let who = who.iter().filter(|s| !s.is_empty()).map(|s| clean(s));
    println!("{}", bold(&clean(task)));
    println!("{}", soft(&who.collect::<Vec<_>>().join(" · ")));
    println!(
        "{}",
        soft("You are watching. Closing this does not stop the agent.")
    );
    let mut file = None;
    let mut line = vec![];
    loop {
        // Asked first, so that nothing is missed that comes before the end.
        let over = !worker::going(&dir, 0);
        if file.is_none() {
            file = File::open(dir.join("out.jsonl")).ok().map(BufReader::new)
        }
        while let Some(f) = &mut file
            && f.read_until(b'\n', &mut line)? > 0
        {
            // The rest of a line that is being written comes later.
            if !line.ends_with(b"\n") && !over {
                break;
            }
            if let Ok(v) = serde_json::from_slice(&line) {
                for (lead, text) in told(&v) {
                    let text = clean(&text);
                    if lead.is_empty() {
                        println!("\n{text}")
                    } else {
                        println!("{}", soft(&format!("  {lead} {text}")))
                    }
                }
            }
            line.clear()
        }
        std::io::stdout().flush()?;
        if over {
            break;
        }
        thread::sleep(Duration::from_millis(400))
    }
    println!("\n{}", bold("The agent is done. Tyrant has the result."));
    if colors && std::io::stdin().is_terminal() {
        println!("{}", soft("Press Enter to close."));
        std::io::stdin().read_line(&mut String::new())?;
    }
    Ok(())
}
fn paint(s: &str, code: &str, colors: bool) -> String {
    if colors {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.into()
    }
}
/// What an agent wrote must not control the terminal.
fn clean(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
fn short(s: &str) -> String {
    let all = crate::goals::line(s);
    let mut out: String = all.chars().take(160).collect();
    if out.len() < all.len() {
        out.push('…')
    }
    out
}
/// The first lines of some output, below what led to it.
fn output(s: &str) -> Vec<(&'static str, String)> {
    let all: Vec<_> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut out: Vec<_> = all.iter().take(SHOWN).map(|l| ("  ", short(l))).collect();
    if all.len() > SHOWN {
        out.push(("  ", format!("… {} more lines", all.len() - SHOWN)))
    }
    out
}
/// What one event says to a human. Without a lead it is the agent that speaks.
fn told(v: &Value) -> Vec<(&'static str, String)> {
    let str = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let words = |v: &Value| match v {
        Value::Array(all) => {
            let all: Vec<_> = all.iter().filter_map(|b| b["text"].as_str()).collect();
            all.join("\n")
        }
        v => str(v),
    };
    let item = &v["item"];
    match (str(&v["type"]).as_str(), str(&item["type"]).as_str()) {
        // Claude Code
        ("assistant" | "user", _) => {
            let mut out = vec![];
            for b in v["message"]["content"].as_array().into_iter().flatten() {
                match b["type"].as_str() {
                    Some("text") if v["type"] == "assistant" => out.push(("", str(&b["text"]))),
                    Some("tool_use") => {
                        let input = &b["input"];
                        let keys = [
                            "command",
                            "file_path",
                            "pattern",
                            "url",
                            "query",
                            "description",
                            "skill",
                        ];
                        let what = keys.iter().find_map(|k| input[*k].as_str()).unwrap_or("");
                        out.push(("→", short(&format!("{} {what}", str(&b["name"])))))
                    }
                    Some("tool_result") => out.extend(output(&words(&b["content"]))),
                    _ => (),
                }
            }
            out
        }
        // Codex
        ("item.started", "command_execution") => vec![("→", short(&str(&item["command"])))],
        ("item.completed", "command_execution") => output(&str(&item["aggregated_output"])),
        ("item.completed", "agent_message") => vec![("", str(&item["text"]))],
        ("item.completed", "file_change") => {
            let all = item["changes"].as_array().into_iter().flatten();
            all.map(|c| ("→", short(&format!("Edit {}", str(&c["path"])))))
                .collect()
        }
        ("error", _) => vec![("✗", short(&str(&v["message"])))],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_reads_like_a_conversation() {
        let said = json!({"type":"assistant","message":{"content":[
            {"type":"thinking","thinking":"hidden"},{"type":"text","text":"Looking."},
            {"type":"tool_use","name":"Bash","input":{"command":"ls\n-la"}}]}});
        assert_eq!(
            told(&said),
            [("", "Looking.".into()), ("→", "Bash ls -la".to_owned())]
        );
        let long = (0..20).map(|n| format!("{n}\n")).collect::<String>();
        let got =
            json!({"type":"user","message":{"content":[{"type":"tool_result","content":long}]}});
        assert_eq!(told(&got).len(), SHOWN + 1);
        assert_eq!(told(&got)[SHOWN].1, "… 8 more lines");
        let codex = json!({"type":"item.completed","item":{"type":"agent_message","text":"Hi"}});
        assert_eq!(told(&codex), [("", "Hi".to_owned())]);
        assert_eq!(told(&json!({"type":"system"})), []);
        assert_eq!(clean("a\x1b]0;x\x07\r\nb\tc"), "a]0;x\nb\tc");
    }
    #[test]
    fn a_conversation_goes_on_where_it_was() {
        let here = text(&std::env::temp_dir());
        let task = json!({"session":"s1"});
        let words = |spec: Value| resume(&spec, &task).map(|(_, all)| all.join(" "));
        let base = json!({"agent":"Claude Code","profile":"","cwd":here,"kind":"work","trees":null,"trust":true,"write":true});
        let with = |key: &str, v: Value| {
            let mut s = base.clone();
            s[key] = v;
            s
        };
        let plain = "/usr/bin/env -u CLAUDE_CONFIG_DIR claude --resume s1";
        assert_eq!(words(base.clone()).unwrap(), plain);
        let other = words(with("profile", json!("/p"))).unwrap();
        assert_eq!(
            other,
            "/usr/bin/env CLAUDE_CONFIG_DIR=/p claude --resume s1"
        );
        assert!(
            words(with("write", json!(false)))
                .unwrap()
                .ends_with("plan")
        );
        assert!(
            words(with("trust", json!(false)))
                .unwrap()
                .contains("--strict-mcp-config")
        );
        assert_eq!(
            words(with("agent", json!("Codex"))).unwrap(),
            "codex resume s1"
        );
        // Its copy of the files is temporary, or gone.
        assert_eq!(words(with("trees", json!({}))), None);
        assert_eq!(words(with("cwd", json!("/no/such/folder"))), None);
        assert_eq!(resume(&base, &json!({"session":"--x"})), None);
    }
}
