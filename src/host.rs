//! The far side of `machine.rs`: `tyrant host` runs agents for a Tyrant on another computer, which
//! talks to it through SSH, one JSON object per line. It decides nothing and remembers nothing
//! beyond its folders, so any number of connections may come and go while agents work.
use crate::{
    agents,
    goals::{Hello, Outcome, Profile},
    library::private,
    sources,
    tree::{self, Trees},
    usage,
    worker::{self, Life},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Child,
    sync::{Arc, Mutex},
    thread,
};

/// 2: workers keep the settings of a project away from Claude Code.
pub const PROTOCOL: i64 = 2;
/// The answer to `start` when the goal's repository belongs to another connection by now.
pub const TAKEN: &str = "Another connection took over";
/// One answer to `poll` stays below this many bytes of replies. The rest follows in the next one.
const ENOUGH: usize = 8 * 1024 * 1024;

type Result<T> = std::result::Result<T, String>;

pub fn on_path(name: &str) -> bool {
    let runs = |dir: PathBuf| {
        let meta = dir.join(name).metadata();
        meta.is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(runs)
}
/// How the page names a Claude profile: "work" for ~/.claude-work.
pub fn profile_name(path: &str) -> String {
    let name = path.rsplit('/').find(|p| !p.is_empty());
    let Some(name) = name else {
        return "default".into();
    };
    let short = name.strip_prefix('.').unwrap_or(name);
    let short = short.strip_prefix("claude-").unwrap_or(short);
    short.into()
}
/// The agent, profile and account of every sign-in on this computer. All are asked at once.
pub fn identities(codex: bool, profiles: &[String]) -> Vec<(String, String, String)> {
    let claude = profiles.iter().map(|p| ("Claude Code", p.clone()));
    let all = codex.then(|| ("Codex", String::new())).into_iter();
    let asked: Vec<_> = all
        .chain(claude)
        .map(|(agent, profile)| {
            thread::spawn(move || {
                let id = usage::identity(agent, &profile);
                (agent.to_owned(), profile, id)
            })
        })
        .collect();
    asked.into_iter().filter_map(|t| t.join().ok()).collect()
}
fn hello(home: &Path) -> Hello {
    let extra = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let agents = [("codex", "Codex"), ("claude", "Claude Code")];
    let agents = agents.into_iter().filter(|(bin, _)| on_path(bin));
    let agents: Vec<String> = agents.map(|(_, name)| name.into()).collect();
    let has = |name: &str| agents.iter().any(|a| a == name);
    let profiles = sources::claude_profiles(home, extra);
    let profiles: Vec<_> = profiles.into_iter().map(|(path, _)| path).collect();
    let claude: &[String] = if has("Claude Code") { &profiles } else { &[] };
    let signed = identities(has("Codex"), claude);
    let account = |agent: &str, profile: &str| {
        let found = signed.iter().find(|(a, p, _)| a == agent && p == profile);
        found.map(|(_, _, id)| id.clone()).unwrap_or_default()
    };
    Hello {
        protocol: PROTOCOL,
        version: env!("CARGO_PKG_VERSION").into(),
        codex: account("Codex", ""),
        profiles: profiles
            .iter()
            .map(|path| Profile {
                name: profile_name(path),
                account: account("Claude Code", path),
                path: path.clone(),
            })
            .collect(),
        agents,
        git: on_path("git"),
    }
}
/// `tyrant host`: serve one connection until it ends. The agents stay.
pub fn serve(data: &Path, home: &Path) -> io::Result<()> {
    private(data)?;
    let mut host = Host::new(&data.canonicalize()?);
    let out = Arc::new(Mutex::new(io::stdout()));
    let say = |out: &Mutex<io::Stdout>, v: Value| {
        let mut out = out.lock().unwrap();
        writeln!(out, "{v}")?;
        out.flush()
    };
    say(&out, json!({"hello":hello(home)}))?;
    for line in io::stdin().lock().lines() {
        let req: Value = serde_json::from_str(&line?).unwrap_or_default();
        let id = req["id"].clone();
        if req["op"] == "limits" {
            // Codex takes seconds to answer, and nothing else should wait for it.
            let out = out.clone();
            thread::spawn(move || say(&out, json!({"id":id,"ok":usage::codex_limits()})));
            continue;
        }
        let answer = match host.answer(&req) {
            Ok(v) => json!({"id":id,"ok":v}),
            Err(e) => json!({"id":id,"error":e}),
        };
        say(&out, answer)?
    }
    Ok(())
}

struct Host {
    runs: PathBuf,
    repos: PathBuf,
    trees: PathBuf,
    /// Names this connection as the owner of a goal's repository.
    me: String,
    /// Wrappers that this connection started. They are waited for, and never stopped with it.
    children: Vec<Child>,
}
impl Host {
    fn new(data: &Path) -> Self {
        Self {
            runs: data.join("runs"),
            repos: data.join("repos"),
            trees: data.join("trees"),
            me: agents::random_id().unwrap_or_default(),
            children: vec![],
        }
    }
    fn goal(&self, id: &str) -> Result<Trees> {
        if !tree::is_goal(id) {
            return Err("Unknown goal".into());
        }
        Ok(Trees {
            dir: self.trees.clone(),
            repo: self.repos.join(format!("{id}.git")),
            goal: id.into(),
            ..Default::default()
        })
    }
    /// The goal of a run, `<goal>-<n>-<start>`.
    fn run(&self, name: &str) -> Result<Trees> {
        let trees = self.goal(name.split('-').next().unwrap_or(""))?;
        if name == trees.goal {
            return Err("Unknown run".into());
        }
        trees.check(name)?;
        Ok(trees)
    }
    fn answer(&mut self, req: &Value) -> Result<Value> {
        self.children
            .retain_mut(|c| matches!(c.try_wait(), Ok(None)));
        let get = |key: &str| req[key].as_str().unwrap_or("");
        let runs = || -> Result<Vec<String>> {
            serde_json::from_value(req["runs"].clone()).map_err(|_| "Invalid runs".into())
        };
        match get("op") {
            "repo" => {
                let trees = self.goal(get("goal"))?;
                tree::receive(&trees.repo, &self.me)?;
                Ok(json!(trees.repo))
            }
            "start" => {
                let run = get("run");
                let spec = self.settle_in(run, &req["spec"])?;
                // A run that is here already is left as it is, whatever became of it.
                if self.runs.join(run).exists() {
                    return Ok(json!({}));
                }
                let owner = self.run(run)?.repo.join("owner");
                if fs::read_to_string(owner).ok().as_ref() != Some(&self.me) {
                    // This request was held up on its way. The run may be over and forgotten.
                    return Err(TAKEN.into());
                }
                self.start(run, &spec)?;
                Ok(json!({}))
            }
            "poll" => self.poll(&runs()?),
            "stop" => {
                self.stop(get("run"))?;
                Ok(json!({}))
            }
            "clean" => {
                let list = match &req["runs"] {
                    Value::Null => None,
                    _ => Some(runs()?),
                };
                self.clean(get("goal"), list)?;
                Ok(json!({}))
            }
            _ => Err("Unknown request".into()),
        }
    }
    /// Fill in the folders of this machine, which the hub does not know.
    fn settle_in(&self, run: &str, spec: &Value) -> Result<Value> {
        let own = self.run(run)?;
        let sent: Trees =
            serde_json::from_value(spec["trees"].clone()).map_err(|_| "Invalid run")?;
        let trees = Trees {
            folder: sent.folder,
            base: sent.base,
            ..own
        };
        let hole = spec["cwd"].as_str().filter(|c| !c.is_empty());
        let hole = hole.ok_or("Invalid run")?;
        if sent.goal != trees.goal || spec["place"] != run {
            return Err("Invalid run".into());
        }
        let cwd = trees.work(run).to_string_lossy().into_owned();
        let mut spec = spec.clone();
        let prompt = spec["prompt"].as_str().unwrap_or("").replace(hole, &cwd);
        spec["prompt"] = json!(prompt);
        spec["cwd"] = json!(cwd);
        spec["trees"] = json!(trees);
        Ok(spec)
    }
    /// An error means that nothing runs.
    fn start(&mut self, run: &str, spec: &Value) -> Result<()> {
        match worker::launch(&self.runs, run, spec) {
            Ok(child) => self.children.push(child),
            // Another connection was faster.
            Err(_) if self.runs.join(run).exists() => (),
            Err(e) => return Err(format!("The agent did not start: {e}")),
        }
        Ok(())
    }
    fn poll(&self, runs: &[String]) -> Result<Value> {
        for run in runs {
            self.run(run)?;
        }
        let mut out = json!({});
        let mut size = 0;
        for (run, life) in runs.iter().zip(worker::look(&self.runs, runs)) {
            out[run] = match life {
                Life::Unknown => json!({"state":"unknown"}),
                Life::Running => {
                    json!({"state":"running","quiet":worker::quiet(&self.runs.join(run))})
                }
                Life::Gone => {
                    // A wrapper that is only late sees this before it starts an agent.
                    let _ = fs::write(self.runs.join(run).join("stop"), "");
                    self.end(run, "gone", Outcome::default())?
                }
                Life::Over(_) if size > ENOUGH => json!({"state":"running"}),
                Life::Over(end) => {
                    size += end.text.len();
                    self.end(run, "done", *end)?
                }
            }
        }
        Ok(out)
    }
    /// Everything the hub needs to know about a run that is over. `branch` is there if it left work.
    fn end(&self, run: &str, state: &str, mut end: Outcome) -> Result<Value> {
        let trees = self.run(run)?;
        let spec = fs::read(self.runs.join(run).join("spec.json")).unwrap_or_default();
        let spec: Value = serde_json::from_slice(&spec).unwrap_or_default();
        let mut branch = None;
        if spec["kind"] == "work" && spec["write"] == true {
            match worker::rescue(&self.runs, &trees, run) {
                Ok(false) => (),
                Ok(true) => {
                    end.fault = worker::fault(&self.runs.join(run));
                    end.kept = trees.kept(run)
                }
                Err(e) => end.check = Some(format!("The work could not be saved. {e}")),
            }
            branch = trees.tip(run)
        }
        Ok(json!({"state":state,"outcome":end,"branch":branch}))
    }
    fn stop(&self, run: &str) -> Result<()> {
        self.run(run)?;
        let dir = self.runs.join(run);
        if dir.exists() {
            // Here already, in case the connection ends before the thread below begins.
            fs::write(dir.join("stop"), "").map_err(|e| e.to_string())?;
            worker::stop(dir)
        }
        Ok(())
    }
    /// Remove these runs, or everything of the goal. Nothing that still runs is touched.
    fn clean(&self, goal: &str, runs: Option<Vec<String>>) -> Result<()> {
        let trees = self.goal(goal)?;
        let whole = runs.is_none();
        let runs = match runs {
            Some(runs) => runs,
            None => {
                let dirs = fs::read_dir(&self.runs).into_iter().flatten().flatten();
                let dirs = dirs.filter_map(|e| e.file_name().into_string().ok());
                let (places, branches) = trees.list().unwrap_or_default();
                let mut all: Vec<_> = dirs.chain(places).chain(branches).collect();
                all.retain(|name| name != goal && trees.check(name).is_ok());
                all.sort();
                all.dedup();
                all
            }
        };
        for run in &runs {
            if run == goal {
                return Err("Unknown run".into());
            }
            trees.check(run)?
        }
        if worker::look(&self.runs, &runs).contains(&Life::Running) {
            return Err("An agent is still working".into());
        }
        for run in &runs {
            if trees.repo.exists() {
                trees.drop_tree(run)?;
                trees.drop_branch(run)?
            }
            remove(&self.trees.join(run))?;
            remove(&self.runs.join(run))?
        }
        if whole {
            remove(&trees.repo)?;
            let _ = fs::remove_file(self.trees.join(format!("{goal}.lock")));
        }
        Ok(())
    }
}
fn remove(dir: &Path) -> Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{}: {e}", dir.display())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RUN: &str = "ab12cd34-1-1";
    fn lab(test: impl FnOnce(&mut Host, &Path)) {
        let id = crate::agents::random_id().unwrap();
        let dir = std::env::temp_dir().join(format!("tyrant-host-{id}"));
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        test(&mut Host::new(&dir), &dir);
        fs::remove_dir_all(dir).unwrap();
    }
    fn spec() -> Value {
        json!({"cwd":"{hole}","place":RUN,"kind":"work","write":true,"from":"ab12cd34",
            "trees":{"dir":"","repo":"","folder":"app","goal":"ab12cd34","base":"c0"},
            "prompt":"Mention {cwd} and {tyrant}.\nWork only inside {hole}."})
    }
    #[test]
    fn the_folders_of_this_machine_are_filled_in() {
        lab(|host, dir| {
            let made = host.settle_in(RUN, &spec()).unwrap();
            let cwd = dir.join("trees").join(RUN).join("app");
            assert_eq!(made["cwd"], json!(cwd));
            let prompt = format!(
                "Mention {{cwd}} and {{tyrant}}.\nWork only inside {}.",
                cwd.display()
            );
            assert_eq!(made["prompt"], prompt);
            assert_eq!(made["trees"]["repo"], json!(dir.join("repos/ab12cd34.git")));
            assert_eq!(
                (&made["trees"]["base"], &made["from"]),
                (&json!("c0"), &json!("ab12cd34"))
            );
            for (key, value) in [
                ("cwd", json!("")),
                ("place", json!("ab12cd34-2-1")),
                ("trees", json!(null)),
            ] {
                let mut bad = spec();
                bad[key] = value;
                assert!(host.settle_in(RUN, &bad).is_err(), "{key}")
            }
            assert!(host.settle_in("ab12cd35-1-1", &spec()).is_err());
        })
    }
    #[test]
    fn a_run_that_is_there_does_not_start_again() {
        lab(|host, dir| {
            // Nothing may be spawned here, because this is not the real binary.
            fs::create_dir_all(dir.join("runs").join(RUN)).unwrap();
            let start = json!({"op":"start","run":RUN,"spec":spec()});
            let repo = json!({"op":"repo","goal":"ab12cd34"});
            host.answer(&repo).unwrap();
            assert_eq!(host.answer(&start), Ok(json!({})));
            assert!(host.children.is_empty());
            assert_eq!(fs::read_dir(dir.join("runs").join(RUN)).unwrap().count(), 0);
            // Also when another connection took over since, or the hub would give it up.
            Host::new(dir).answer(&repo).unwrap();
            assert_eq!(host.answer(&start), Ok(json!({})));
            // Neither does one that arrives late, through a connection that was given up, even if
            // the run is forgotten by now.
            fs::remove_dir(dir.join("runs").join(RUN)).unwrap();
            let late = Err(TAKEN.into());
            assert_eq!(host.answer(&start), late);
            fs::remove_dir_all(dir.join("repos")).unwrap();
            assert_eq!(host.answer(&start), late);
            // Stopping a run that never came is fine.
            assert!(host.answer(&json!({"op":"stop","run":RUN})).is_ok());
            let v = host.answer(&json!({"op":"poll","runs":[RUN]})).unwrap();
            assert_eq!(v[RUN]["state"], "unknown");
        })
    }
    #[test]
    fn cleaning_stays_inside_the_goal() {
        lab(|host, dir| {
            let repo = host.answer(&json!({"op":"repo","goal":"ab12cd34"}));
            assert_eq!(repo, Ok(json!(dir.join("repos/ab12cd34.git"))));
            host.answer(&json!({"op":"repo","goal":"ff12cd34"}))
                .unwrap();
            for name in [RUN, "ab12cd34-2-1", "ff12cd34-1-1", "ab12cd34x", "notes"] {
                fs::create_dir_all(dir.join("runs").join(name)).unwrap();
                fs::write(dir.join("runs").join(name).join("exit"), "0").unwrap()
            }
            fs::create_dir_all(dir.join("trees").join(RUN)).unwrap();
            let left = |name: &str| dir.join("runs").join(name).exists();
            let clean = |runs: Value| json!({"op":"clean","goal":"ab12cd34","runs":runs});
            for bad in [
                json!(["ff12cd34-1-1"]),
                json!(["../notes"]),
                json!(["ab12cd34"]),
                json!("x"),
            ] {
                assert!(host.answer(&clean(bad)).is_err())
            }
            for bad in ["", "..", "ab12cd34/../x", "zz12cd34"] {
                for op in ["repo", "clean"] {
                    assert!(host.answer(&json!({"op":op,"goal":bad})).is_err())
                }
                for op in ["stop", "start"] {
                    assert!(host.answer(&json!({"op":op,"run":bad})).is_err())
                }
            }
            host.answer(&clean(json!([RUN]))).unwrap();
            assert!(!left(RUN) && !dir.join("trees").join(RUN).exists() && left("ab12cd34-2-1"));
            fs::remove_file(dir.join("runs/ab12cd34-2-1/exit")).unwrap();
            assert!(
                host.answer(&json!({"op":"clean","goal":"ab12cd34"}))
                    .is_err()
            );
            fs::write(dir.join("runs/ab12cd34-2-1/exit"), "0").unwrap();
            for _ in 0..2 {
                host.answer(&json!({"op":"clean","goal":"ab12cd34"}))
                    .unwrap();
            }
            assert!(!left("ab12cd34-2-1") && !dir.join("repos/ab12cd34.git").exists());
            assert!(left("ff12cd34-1-1") && left("ab12cd34x") && left("notes"));
            assert!(dir.join("repos/ff12cd34.git").exists());
        })
    }
    #[test]
    fn profiles_have_short_names() {
        let names = ["", "/h/.claude-work", "/h/.config/", "/h/other"];
        let short = ["default", "work", "config", "other"];
        assert_eq!(names.map(profile_name), short);
    }
    #[test]
    fn an_unknown_request_is_an_error() {
        lab(|host, _| {
            assert!(host.answer(&Value::Null).is_err());
            assert!(host.answer(&json!({"op":"poll","runs":["x"]})).is_err());
        })
    }
}
