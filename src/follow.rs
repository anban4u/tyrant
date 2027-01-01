//! An agent of a goal in a terminal: what it says and does while it works, and how to go on with its
//! conversation afterwards.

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
    if task["state"] != "running" || run.is_empty() {
        return Err("Its agent is done. Continue its conversation instead.".into());
    }
    let dir = runs.join(run);
    let mine = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = [text(&mine), "follow".into(), "--run".into(), text(&dir)];
    let mut opened = opened.lock().unwrap();
    let there = opened.get(run).filter(|(s, b)| connect::has_block(s, b));
    let (session, block) = match there {
        Some(found) => found.clone(),
        None => connect::open_block(PLACE, &title(task), &text(runs), &command)?,
    };
    opened.insert(run.into(), (session.clone(), block.clone()));
    let shown = connect::show_block(&session, &block);
    Ok(json!({"place":PLACE,"shown":shown}))
}
fn text(path: &Path) -> String {
    path.to_string_lossy().into()
}
fn title(task: &Value) -> String {
    let name = crate::goals::line(task["title"].as_str().unwrap_or(""));
    let short: String = name.chars().take(40).collect();
    format!("#{} {short}", task["n"])
}
/// What a human can paste into a terminal to go on with a conversation, whichever shell is there.
/// An agent finds it in any folder, but only with the profile that it was held in. `cwds` are the
/// folders to go to, the best first.
pub fn command(
    agent: &str,
    profile: &str,
    session: &str,
    cwds: &[&str],
    first: Option<&str>,
) -> Option<String> {
    if !crate::agents::safe_id(session) {
        return None;
    }
    let resume = match agent {
        "Codex" => format!("codex resume {session}"),
        "Claude Code" if profile.is_empty() => {
            format!("env -u CLAUDE_CONFIG_DIR claude --resume {session}")
        }
        "Claude Code" => format!(
            "CLAUDE_CONFIG_DIR={} claude --resume {session}",
            quote(profile)
        ),
        _ => return None,
    };
    let cwd = cwds.iter().find(|c| Path::new(c).is_dir());
    let cd = cwd.map_or(String::new(), |c| format!("cd {}; ", quote(c)));
    let first = first.map_or(String::new(), |c| format!("{c}; "));
    Some(cd + &first + &resume)
}
/// What stops the agent of a task for the human. `data` is the data folder, unless it is the usual.
pub fn take(id: &str, n: i64, data: Option<&str>) -> String {
    let mine = std::env::current_exe().map_or("tyrant".into(), |p| text(&p));
    let data = data.map_or(String::new(), |d| format!(" --data-dir {}", quote(d)));
    format!("{}{data} goal take {id} {n}", quote(&mine))
}
fn quote(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./".contains(c);
    if s.chars().all(plain) {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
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
    println!(
        "\n{}",
        bold("The agent is done. Tyrant has the result, and can copy the command to continue.")
    );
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
    fn a_conversation_goes_on_in_any_terminal() {
        let id = "0a1b2c3d-0000-4000-8000-000000000001";
        let of = |agent, profile, cwds: &[&str]| command(agent, profile, id, cwds, None).unwrap();
        // In the first folder that is still there.
        assert_eq!(
            of("Claude Code", "/a b/c", &["/no/such/folder", "/"]),
            format!("cd /; CLAUDE_CONFIG_DIR='/a b/c' claude --resume {id}")
        );
        assert_eq!(
            of("Claude Code", "", &["/"]),
            format!("cd /; env -u CLAUDE_CONFIG_DIR claude --resume {id}")
        );
        assert_eq!(of("Codex", "", &[]), format!("codex resume {id}"));
        assert_eq!(
            command("Codex", "", &format!("{id}; rm x"), &[], None),
            None
        );
        assert_eq!(command("Other", "", id, &[], None), None);
        // One that is at work is stopped first.
        let stop = take("g1", 2, Some("/a b"));
        assert!(stop.ends_with(" --data-dir '/a b' goal take g1 2"));
        assert_eq!(
            command("Codex", "", id, &["/"], Some("stop")).unwrap(),
            format!("cd /; stop; codex resume {id}")
        );
    }
}
