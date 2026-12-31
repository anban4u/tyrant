//! Git worktrees and branches of goals whose tasks each work in their own copy. Everything here
//! stays in Tyrant's own worktrees and `tyrant/` branches. Only `deliver` changes the human's.
use crate::{connect::SSH, library::clip};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

/// These would point Git, or an agent that calls it, at another repository.
pub const GIT_ENV: [&str; 3] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"];

fn command(dir: &Path) -> Result<Command> {
    if !dir.is_absolute() {
        return Err("Git needs an absolute folder".into());
    }
    let mut c = Command::new("git");
    // Without optional locks, looking at the human's checkout leaves its index as it is.
    c.arg("--no-optional-locks").arg("-C").arg(dir);
    c.args(["-c", "core.quotepath=off"]).stdin(Stdio::null());
    for key in GIT_ENV {
        c.env_remove(key);
    }
    Ok(c)
}
/// Git without the hooks, signing and housekeeping of the human's configuration.
fn own(dir: &Path) -> Result<Command> {
    let mut c = command(dir)?;
    c.args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "commit.gpgsign=false", "-c", "gc.auto=0"])
        .env("LC_ALL", "C");
    Ok(c)
}
fn finish(mut c: Command) -> Result<String> {
    said(c.output().map_err(|e| format!("Git did not start: {e}"))?)
}
/// The same for a command that talks to another machine, which may never answer.
fn finish_within(mut c: Command, limit: Duration) -> Result<String> {
    c.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("Git did not start: {e}"))?;
    let mut pipe = child.stderr.take().unwrap();
    let reader = thread::spawn(move || {
        let mut text = vec![];
        let _ = pipe.read_to_end(&mut text);
        text
    });
    let begin = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if begin.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Git: no answer in {} seconds", limit.as_secs()));
        }
        thread::sleep(Duration::from_millis(10))
    };
    said(Output {
        status,
        stdout: vec![],
        stderr: reader.join().unwrap_or_default(),
    })
}
fn said(out: Output) -> Result<String> {
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout)
            .trim_end_matches('\n')
            .into());
    }
    let (err, said) = (
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout),
    );
    let text = if err.trim().is_empty() { said } else { err };
    Err(format!("Git: {}", clip(text.trim(), 600)))
}
fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut c = own(dir)?;
    c.args(args);
    finish(c)
}
/// Settings for an identity, where the human has none.
fn identity(dir: &Path) -> Vec<&'static str> {
    [
        ("user.name", "user.name=Tyrant"),
        ("user.email", "user.email=tyrant@localhost"),
    ]
    .into_iter()
    .filter(|(key, _)| git(dir, &["config", "--get", key]).is_err())
    .flat_map(|(_, value)| ["-c", value])
    .collect()
}
/// Run `f` again while another Git process holds a lock.
fn patient<T>(mut f: impl FnMut() -> Result<T>) -> Result<T> {
    for i in 1..8 {
        match f() {
            Err(e) if e.contains("lock") => thread::sleep(Duration::from_millis(100 * i)),
            other => return other,
        }
    }
    f()
}
fn is_ancestor(dir: &Path, old: &str, new: &str) -> bool {
    git(dir, &["merge-base", "--is-ancestor", old, new]).is_ok()
}
fn head(dir: &Path) -> Result<String> {
    git(dir, &["rev-parse", "HEAD"])
}
fn conflicts(dir: &Path) -> Vec<String> {
    let list = git(dir, &["diff", "--name-only", "--diff-filter=U", "-z"]);
    let list = list.unwrap_or_default();
    list.split('\0')
        .filter(|f| !f.is_empty())
        .map(Into::into)
        .collect()
}

/// Goal ids are the start of a random UUID.
pub fn is_goal(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
/// The bare repository that holds a goal on another machine, made unless it is there. It belongs to
/// the connection that asked last, and only that one may start runs from it.
pub fn receive(path: &Path, owner: &str) -> Result<()> {
    if !path.join("owner").exists() {
        found(path)?
    }
    fs::write(path.join("owner"), owner).map_err(|e| e.to_string())
}
fn found(path: &Path) -> Result<()> {
    let dir = path.parent().ok_or("Git needs an absolute folder")?;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = path.to_str().ok_or("The data folder is not valid UTF-8")?;
    git(dir, &["init", "-q", "--bare", "--template=", name])?;
    // What is pushed here must not run the hooks of that machine's human.
    git(path, &["config", "core.hooksPath", "/dev/null"]).map(drop)
}

/// Where a folder is in its repository.
#[derive(Debug, Default, PartialEq)]
pub struct Place {
    /// Relative to the top of the work tree.
    pub folder: String,
    /// Empty for a detached HEAD.
    pub branch: String,
    pub commit: String,
}
/// None when the folder is not in a work tree with at least one commit.
pub fn probe(cwd: &Path) -> Option<Place> {
    let args = [
        "rev-parse",
        "--is-inside-work-tree",
        "--show-prefix",
        "HEAD^{commit}",
    ];
    let out = git(cwd, &args).ok()?;
    let mut lines = out.lines();
    if lines.next()? != "true" {
        return None;
    }
    Some(Place {
        folder: lines.next()?.trim_end_matches('/').into(),
        commit: lines.next()?.into(),
        branch: git(cwd, &["symbolic-ref", "-q", "--short", "HEAD"]).unwrap_or_default(),
    })
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Trees {
    /// `<data_dir>/trees`, which holds every worktree.
    pub dir: PathBuf,
    /// The goal's folder in the human's repository.
    pub repo: PathBuf,
    /// The same folder relative to the top of the repository.
    pub folder: String,
    pub goal: String,
    /// The commit that the goal branch starts at.
    pub base: String,
}
/// The state of a merge that is not on the goal branch yet.
#[derive(Debug, PartialEq)]
pub enum Merge {
    /// All of it is on the goal branch already, with this commit if it was a merge.
    Landed(String),
    Made {
        before: String,
        after: String,
        /// Other work landed since the task started.
        moved: bool,
    },
    Conflict(Vec<String>),
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stat {
    pub files: u64,
    pub added: u64,
    pub removed: u64,
    pub commits: u64,
}
pub struct Diff {
    pub stat: String,
    pub text: String,
    pub clipped: bool,
}

/// `name` is the goal itself or one of its runs, `<goal>-<n>-<start>`.
impl Trees {
    pub fn check(&self, name: &str) -> Result<()> {
        let id = !self.goal.is_empty() && self.goal.bytes().all(|b| b.is_ascii_alphanumeric());
        let ours = name.strip_prefix(&self.goal).is_some_and(|rest| {
            let mut parts = rest.split('-');
            let number = |p: Option<&str>| {
                p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            };
            rest.is_empty()
                || parts.next() == Some("")
                    && number(parts.next())
                    && number(parts.next())
                    && parts.next().is_none()
        });
        if id && ours && self.dir.is_absolute() {
            Ok(())
        } else {
            Err(format!("{name} does not belong to this goal"))
        }
    }
    pub fn branch(&self, name: &str) -> String {
        format!("tyrant/{name}")
    }
    fn full(&self, name: &str) -> String {
        format!("refs/heads/tyrant/{name}")
    }
    pub fn root(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
    /// The goal's folder in this worktree.
    pub fn work(&self, name: &str) -> PathBuf {
        if self.folder.is_empty() {
            self.root(name)
        } else {
            self.root(name).join(&self.folder)
        }
    }
    pub fn tip(&self, name: &str) -> Option<String> {
        let commit = self.full(name) + "^{commit}";
        git(&self.repo, &["rev-parse", "-q", "--verify", &commit]).ok()
    }
    /// Held while the landing worktree is made or removed, by workers as well as the server.
    pub fn lock(&self) -> Result<File> {
        self.check(&self.goal)?;
        let open = || {
            fs::create_dir_all(&self.dir)?;
            let path = self.dir.join(format!("{}.lock", self.goal));
            let file = File::options()
                .create(true)
                .write(true)
                .truncate(false)
                .open(path)?;
            file.lock()?;
            Ok(file)
        };
        open().map_err(|e: std::io::Error| format!("Worktree lock: {e}"))
    }
    fn exists(&self, name: &str) -> bool {
        self.root(name).join(".git").exists()
    }
    /// Check out an existing branch, or a new one that starts where the branch of `from` is.
    fn checkout(&self, name: &str, from: Option<&str>) -> Result<()> {
        self.check(name)?;
        let (root, branch) = (self.root(name), self.branch(name));
        let root = root.to_str().ok_or("The data folder is not valid UTF-8")?;
        patient(|| {
            self.drop_tree(name)?;
            if let Some(from) = from {
                self.drop_branch(name)?;
                git(
                    &self.repo,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        "--no-track",
                        "-b",
                        &branch,
                        root,
                        &self.full(from),
                    ],
                )
            } else {
                git(&self.repo, &["worktree", "add", "-q", root, &branch])
            }
        })?;
        self.fill(name)
    }
    /// Git does not keep a folder without files.
    fn fill(&self, name: &str) -> Result<()> {
        fs::create_dir_all(self.work(name)).map_err(|e| e.to_string())
    }
    /// Make the goal branch, unless it exists. Returns its tip.
    pub fn found(&self) -> Result<String> {
        let _lock = self.lock()?;
        self.begin()?;
        let missing = || format!("{} is missing", self.branch(&self.goal));
        self.tip(&self.goal).ok_or_else(missing)
    }
    fn begin(&self) -> Result<()> {
        if self.tip(&self.goal).is_none() {
            let branch = self.branch(&self.goal);
            patient(|| {
                git(
                    &self.repo,
                    &["branch", "-q", "--no-track", &branch, &self.base],
                )
            })?;
        }
        Ok(())
    }
    /// Make the goal branch and its landing worktree, unless they exist.
    pub fn prepare(&self) -> Result<()> {
        let _lock = self.lock()?;
        self.begin()?;
        if self.exists(&self.goal) {
            self.fill(&self.goal)
        } else {
            self.checkout(&self.goal, None)
        }
    }
    /// A new worktree and branch for one run, from the current tip of the goal branch.
    pub fn add(&self, run: &str) -> Result<()> {
        self.copy(run, &self.goal)
    }
    /// The same from the branch of another run, or of the goal.
    pub fn copy(&self, run: &str, from: &str) -> Result<()> {
        if run == self.goal {
            return Err("A run needs its own name".into());
        }
        self.check(from)?;
        self.checkout(run, Some(from))
    }
    /// The worktree of a run that has a branch, made again if it is gone.
    pub fn open(&self, run: &str) -> Result<()> {
        self.check(run)?;
        if self.exists(run) {
            self.fill(run)
        } else {
            self.checkout(run, None)
        }
    }
    /// Commit everything in the worktree of a run to its branch.
    pub fn save(&self, run: &str, message: &str) -> Result<()> {
        self.check(run)?;
        let root = self.root(run);
        let branch = self.full(run);
        // An agent that switched branches anyway must not add this commit to someone else's.
        let away = git(&root, &["symbolic-ref", "-q", "HEAD"]).ok() != Some(branch.clone());
        if away {
            if !is_ancestor(&root, &branch, "HEAD") {
                return Err(format!("The agent left its branch {}", self.branch(run)));
            }
            git(&root, &["checkout", "-q", "--detach"])?;
        }
        patient(|| git(&root, &["add", "-A"]))?;
        if git(&root, &["diff", "--cached", "--quiet"]).is_err() {
            let mut args = identity(&root);
            args.extend(["commit", "-q", "-m", message]);
            patient(|| git(&root, &args))?;
        }
        if away {
            git(&root, &["update-ref", &branch, "HEAD"])?;
        }
        Ok(())
    }
    /// The merge commit that brought `commit` to the goal branch. Empty if there is none.
    fn landed_with(&self, commit: &str) -> String {
        let range = format!("{}..{}", self.base, self.full(&self.goal));
        let args = [
            "log",
            "--first-parent",
            "--merges",
            "--format=%h %P",
            &range,
        ];
        let list = git(&self.repo, &args).unwrap_or_default();
        list.lines()
            .find(|l| l.split(' ').nth(2) == Some(commit))
            .and_then(|l| l.split(' ').next())
            .unwrap_or("")
            .into()
    }
    /// Merge a run in the landing worktree. The goal branch stays where it is until `advance`, so
    /// nobody starts from work that is thrown away again.
    pub fn merge(&self, run: &str, message: &str) -> Result<Merge> {
        self.check(run)?;
        self.prepare()?;
        let (root, goal) = (self.root(&self.goal), self.full(&self.goal));
        // Whatever an interrupted landing or a check left there.
        patient(|| git(&root, &["reset", "-q", "--hard"]))?;
        patient(|| git(&root, &["checkout", "-q", "-f", "--detach", &goal]))?;
        git(&root, &["clean", "-q", "-fd"])?;
        let before = head(&root)?;
        let Some(work) = self.tip(run) else {
            self.settle()?;
            return Ok(Merge::Landed(String::new()));
        };
        if is_ancestor(&root, &work, &before) {
            self.settle()?;
            return Ok(Merge::Landed(self.landed_with(&work)));
        }
        let mut args = identity(&root);
        args.extend(["merge", "-q", "--no-ff", "--no-edit", "-m", message, &work]);
        if let Err(e) = git(&root, &args) {
            let files = conflicts(&root);
            if git(&root, &["merge", "--abort"]).is_err() {
                git(&root, &["reset", "-q", "--hard", &before])?;
            }
            self.settle()?;
            return if files.is_empty() {
                Err(e)
            } else {
                Ok(Merge::Conflict(files))
            };
        }
        self.fill(&self.goal)?;
        Ok(Merge::Made {
            moved: !is_ancestor(&root, &before, &work),
            after: head(&root)?,
            before,
        })
    }
    /// Move the goal branch to a merge that is accepted.
    pub fn advance(&self, before: &str, after: &str) -> Result<()> {
        let branch = self.full(&self.goal);
        patient(|| {
            git(
                &self.repo,
                &["update-ref", "-m", "tyrant: land", &branch, after, before],
            )
        })
        .map(drop)
    }
    pub fn short(&self, commit: &str) -> Result<String> {
        git(&self.repo, &["rev-parse", "--short", commit])
    }
    /// Return the landing worktree to the goal branch, without any merge that was not accepted.
    pub fn settle(&self) -> Result<()> {
        let root = self.root(&self.goal);
        patient(|| git(&root, &["reset", "-q", "--hard"]))?;
        patient(|| git(&root, &["checkout", "-q", "-f", &self.branch(&self.goal)]))?;
        self.fill(&self.goal)
    }
    /// The newest attempt up to `start` that has work which is not on the goal branch.
    pub fn unlanded(&self, n: i64, start: i64) -> Option<String> {
        let goal = self.full(&self.goal);
        (1..=start)
            .rev()
            .map(|i| format!("{}-{n}-{i}", self.goal))
            .find(|run| {
                self.tip(run)
                    .is_some_and(|tip| !is_ancestor(&self.repo, &tip, &goal))
            })
    }
    /// Names of the goal's worktrees and of its branches.
    pub fn list(&self) -> Result<(Vec<String>, Vec<String>)> {
        let ours = |name: &String| self.check(name).is_ok();
        let trees = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let trees = trees
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(ours)
            .collect();
        let pattern = self.full(&self.goal) + "*";
        let args = ["for-each-ref", "--format=%(refname:strip=3)", &pattern];
        let branches = git(&self.repo, &args)?;
        let branches = branches.lines().map(str::to_owned).filter(ours).collect();
        Ok((trees, branches))
    }
    pub fn drop_tree(&self, name: &str) -> Result<()> {
        self.check(name)?;
        let root = self.root(name);
        let path = root.to_str().ok_or("The data folder is not valid UTF-8")?;
        let remove = || git(&self.repo, &["worktree", "remove", "-f", "-f", path]);
        // It fails for a folder that is no worktree any more, or not yet.
        if remove().is_err() && root.symlink_metadata().is_ok() {
            fs::remove_dir_all(&root).map_err(|e| format!("{path}: {e}"))?;
            let _ = remove();
        }
        Ok(())
    }
    pub fn drop_branch(&self, name: &str) -> Result<()> {
        self.check(name)?;
        if self.tip(name).is_some() {
            patient(|| git(&self.repo, &["branch", "-q", "-D", &self.branch(name)]))?;
        }
        Ok(())
    }

    /// Git over SSH, with the same options as every other connection. Slow for a large repository.
    fn transfer(&self, args: &[&str]) -> Result<()> {
        let mut c = own(&self.repo)?;
        c.args(["-c", "maintenance.auto=false", "-c", "push.gpgSign=false"])
            .args(args)
            .env("GIT_SSH_COMMAND", format!("ssh {}", SSH.join(" ")))
            .env("GIT_SSH_VARIANT", "ssh")
            .env("GIT_TERMINAL_PROMPT", "0");
        // After its reason Git adds advice about access rights.
        let short = |e: String| e.split("\n\n").next().unwrap_or("").to_owned();
        let done = finish_within(c, Duration::from_secs(600));
        done.map(drop).map_err(short)
    }
    /// Put these branches of the goal, each at a commit, into its repository on another machine.
    pub fn push(&self, url: &str, tips: &[(String, String)]) -> Result<()> {
        let mut args = vec!["push", "-q", "--force", "--no-verify"];
        args.extend(["--recurse-submodules=no", "--", url]);
        let mut refs = vec![];
        for (name, tip) in tips {
            self.check(name)?;
            refs.push(format!("{tip}:{}", self.full(name)))
        }
        args.extend(refs.iter().map(String::as_str));
        self.transfer(&args)
    }
    /// Bring the branch of a run home.
    pub fn fetch(&self, url: &str, run: &str) -> Result<()> {
        self.check(run)?;
        if run == self.goal {
            return Err("The goal branch is only written here".into());
        }
        let branch = self.full(run);
        let refs = format!("+{branch}:{branch}");
        let mut args = vec!["fetch", "-q", "--no-tags", "--no-write-fetch-head"];
        args.extend(["--recurse-submodules=no", "--", url, &refs]);
        self.transfer(&args)
    }

    /// Everything the goal branch has on top of its start.
    pub fn stat(&self) -> Result<Stat> {
        let goal = self.full(&self.goal);
        let range = format!("{}...{goal}", self.base);
        let text = git(
            &self.repo,
            &["diff", "--no-ext-diff", "--shortstat", &range],
        )?;
        let mut stat = Stat::default();
        for part in text.split(',') {
            let mut words = part.split_whitespace();
            let count = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            match words.next() {
                Some(w) if w.starts_with("file") => stat.files = count,
                Some(w) if w.starts_with("insertion") => stat.added = count,
                Some(w) if w.starts_with("deletion") => stat.removed = count,
                _ => (),
            }
        }
        let range = format!("{}..{goal}", self.base);
        let count = git(&self.repo, &["rev-list", "--count", "--no-merges", &range])?;
        stat.commits = count.parse().unwrap_or(0);
        Ok(stat)
    }
    /// The whole goal.
    pub fn goal_diff(&self, max: usize) -> Result<Diff> {
        self.diff(&format!("{}...{}", self.base, self.full(&self.goal)), max)
    }
    /// What a run would add to the goal branch.
    pub fn run_diff(&self, run: &str, max: usize) -> Result<Diff> {
        self.check(run)?;
        self.diff(
            &format!("{}...{}", self.full(&self.goal), self.full(run)),
            max,
        )
    }
    /// One landed task, by its merge.
    pub fn commit_diff(&self, commit: &str, max: usize) -> Result<Diff> {
        if commit.is_empty() || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Unknown commit".into());
        }
        self.diff(&format!("{commit}^1..{commit}"), max)
    }
    fn diff(&self, range: &str, max: usize) -> Result<Diff> {
        let stat = git(&self.repo, &["diff", "--no-ext-diff", "--stat", range])?;
        let mut c = own(&self.repo)?;
        c.args(["diff", "--no-ext-diff", "--no-textconv", "--no-color"])
            .args(["-M", "--no-relative", "--src-prefix=a/", "--dst-prefix=b/"])
            .arg(range)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = c.spawn().map_err(|e| e.to_string())?;
        let mut bytes = vec![];
        let out = child.stdout.take().unwrap();
        let read = out.take(max as u64 + 1).read_to_end(&mut bytes);
        let clipped = bytes.len() > max;
        if clipped {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        read.map_err(|e| e.to_string())?;
        if !clipped && !status.success() {
            return Err("Git could not compare these versions".into());
        }
        bytes.truncate(max);
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        text.truncate(text.floor_char_boundary(max));
        Ok(Diff {
            stat,
            text,
            clipped,
        })
    }

    /// Merge the goal branch into the branch the human has checked out. Returns the merged commit.
    /// This is the human's own commit, so their hooks and signing apply.
    pub fn deliver(&self, base: &str, message: &str) -> Result<String> {
        self.check(&self.goal)?;
        let folder = self.repo.display();
        if base.is_empty() {
            let branch = self.branch(&self.goal);
            return Err(format!(
                "This goal did not start on a branch. Merge {branch} yourself."
            ));
        }
        match git(&self.repo, &["symbolic-ref", "-q", "--short", "HEAD"]) {
            Ok(now) if now == base => (),
            Ok(now) => return Err(format!("{folder} is on branch {now}, not {base}.")),
            Err(_) => return Err(format!("{folder} is not on branch {base}.")),
        }
        let status = ["status", "--porcelain", "--untracked-files=no"];
        if !git(&self.repo, &status)?.is_empty() || self.merging() {
            return Err(format!(
                "Commit or stash your own changes in {folder} first."
            ));
        }
        let tip = self.tip(&self.goal).filter(|tip| *tip != self.base);
        let tip = tip.ok_or("Nothing to merge yet.")?;
        let mut c = command(&self.repo)?;
        c.args(identity(&self.repo));
        c.args(["merge", "--no-ff", "--no-edit", "-m", message, &tip]);
        if let Err(e) = finish(c) {
            let files = conflicts(&self.repo);
            // Git may also have refused before it changed anything.
            if self.merging() {
                git(&self.repo, &["merge", "--abort"])?;
            }
            return Err(if files.is_empty() {
                format!("Not merged. {e}")
            } else {
                format!("Not merged. {base} conflicts in: {}.", files.join(", "))
            });
        }
        Ok(tip)
    }
    fn merging(&self) -> bool {
        git(&self.repo, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Lab {
        root: PathBuf,
        trees: Trees,
    }
    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    impl Lab {
        /// A repository with one commit on `main`, and a goal in its folder `app`.
        fn new() -> Self {
            let id = crate::agents::random_id().unwrap();
            let root = std::env::temp_dir().join(format!("tyrant-tree-{id}"));
            fs::create_dir_all(root.join("repo/app")).unwrap();
            let root = root.canonicalize().unwrap();
            let repo = root.join("repo");
            fs::write(repo.join("app/line.txt"), "one\n").unwrap();
            git(&repo, &["init", "-q", "-b", "main"]).unwrap();
            for (key, value) in [("user.name", "Human"), ("user.email", "human@example.com")] {
                git(&repo, &["config", key, value]).unwrap();
            }
            git(&repo, &["add", "-A"]).unwrap();
            git(&repo, &["commit", "-q", "-m", "Start"]).unwrap();
            let app = repo.join("app");
            let trees = Trees {
                dir: root.join("trees"),
                base: probe(&app).unwrap().commit,
                repo: app,
                folder: "app".into(),
                goal: "ab12cd34".into(),
            };
            Self { root, trees }
        }
        fn run(&self, run: &str, file: &str, text: &str) {
            self.trees.add(run).unwrap();
            fs::write(self.trees.work(run).join(file), text).unwrap();
            self.trees.save(run, "Work").unwrap()
        }
        fn land(&self, run: &str) -> String {
            match self.trees.merge(run, "Work (#1)").unwrap() {
                Merge::Made { before, after, .. } => {
                    self.trees.advance(&before, &after).unwrap();
                    self.trees.settle().unwrap();
                    self.trees.short(&after).unwrap()
                }
                other => panic!("{other:?}"),
            }
        }
        fn on_goal(&self, file: &str) -> Result<String> {
            let path = format!("tyrant/ab12cd34:app/{file}");
            git(&self.trees.repo, &["show", &path])
        }
    }
    const A: &str = "ab12cd34-1-1";
    const B: &str = "ab12cd34-2-1";

    #[test]
    fn goal_ids_are_eight_digits() {
        assert!(is_goal("ab12cd34"));
        for id in [
            "",
            "ab12cd3",
            "ab12cd345",
            "ab12cd3g",
            "../../ab",
            "ab12cd3/",
        ] {
            assert!(!is_goal(id), "{id}")
        }
    }
    #[test]
    fn a_place_needs_a_commit() {
        let lab = Lab::new();
        let t = &lab.trees;
        let place = probe(&t.repo).unwrap();
        assert_eq!((place.folder.as_str(), &*place.branch), ("app", "main"));
        assert_eq!(probe(&lab.root.join("repo")).unwrap().folder, "");
        git(&t.repo, &["checkout", "-q", "--detach"]).unwrap();
        assert_eq!(probe(&t.repo).unwrap().branch, "");
        assert_eq!(probe(&lab.root), None);
        let empty = lab.root.join("empty");
        fs::create_dir(&empty).unwrap();
        git(&empty, &["init", "-q"]).unwrap();
        assert_eq!(probe(&empty), None);
        assert_eq!(probe(&empty.join(".git")), None);
        assert_eq!(probe(Path::new("")), None);
    }
    #[test]
    fn work_lands_on_the_goal_branch_only() {
        let lab = Lab::new();
        let t = &lab.trees;
        let index = fs::read(lab.root.join("repo/.git/index")).unwrap();
        t.prepare().unwrap();
        t.prepare().unwrap();
        lab.run(A, "new.txt", "new\n");
        lab.run(B, "other.txt", "other\n");
        // The agent works in the same folder of its own copy.
        assert!(t.work(A).ends_with("trees/ab12cd34-1-1/app"));
        assert!(t.work(A).join("line.txt").exists());
        let short = lab.land(A);
        assert_eq!(lab.on_goal("new.txt").unwrap(), "new");
        // The second one did not start from the current tip.
        let Merge::Made { moved, before, .. } = t.merge(B, "B").unwrap() else {
            panic!()
        };
        assert!(moved && lab.on_goal("other.txt").is_err());
        // A merge that is not accepted leaves nothing behind.
        t.settle().unwrap();
        assert_eq!(t.tip("ab12cd34"), Some(before));
        assert!(!t.work("ab12cd34").join("other.txt").exists());
        // Again after an interruption: landed counts as landed.
        assert_eq!(t.merge(A, "A").unwrap(), Merge::Landed(short.clone()));
        assert_eq!(t.unlanded(1, 1), None);
        assert_eq!(t.unlanded(2, 3).as_deref(), Some(B));
        assert_eq!(
            t.stat().unwrap(),
            Stat {
                files: 1,
                added: 1,
                removed: 0,
                commits: 1
            }
        );
        let diff = t.commit_diff(&short, 9000).unwrap();
        assert!(diff.text.contains("+++ b/app/new.txt") && !diff.clipped);
        let diff = t.run_diff(B, 20).unwrap();
        assert!(diff.clipped && diff.text.len() == 20 && diff.stat.contains("other.txt"));
        for name in [A, B] {
            t.drop_tree(name).unwrap();
            t.drop_branch(name).unwrap();
        }
        assert_eq!(
            t.list().unwrap(),
            (vec!["ab12cd34".into()], vec!["ab12cd34".into()])
        );
        // The human's checkout is as it was.
        assert_eq!(index, fs::read(lab.root.join("repo/.git/index")).unwrap());
        assert_eq!(head(&t.repo).unwrap(), t.base);
        assert_eq!(git(&t.repo, &["status", "--porcelain"]).unwrap(), "");
    }
    #[test]
    fn a_conflict_names_the_files_and_leaves_nothing() {
        let lab = Lab::new();
        let t = &lab.trees;
        t.prepare().unwrap();
        lab.run(A, "line.txt", "two\n");
        lab.run(B, "line.txt", "three\n");
        lab.land(A);
        let files = Merge::Conflict(vec!["app/line.txt".into()]);
        assert_eq!(t.merge(B, "B").unwrap(), files);
        let landing = t.root("ab12cd34");
        assert_eq!(git(&landing, &["status", "--porcelain"]).unwrap(), "");
        assert_eq!(lab.on_goal("line.txt").unwrap(), "two");
        assert!(t.tip(B).is_some());
    }
    #[test]
    fn nothing_to_merge_counts_as_landed() {
        let lab = Lab::new();
        let t = &lab.trees;
        t.prepare().unwrap();
        t.add(A).unwrap();
        t.save(A, "Nothing").unwrap();
        for run in [A, "ab12cd34-9-9"] {
            assert_eq!(t.merge(run, "A").unwrap(), Merge::Landed(String::new()));
        }
        // An interrupted merge in the landing worktree does not get in the way.
        lab.run(B, "b.txt", "b\n");
        assert!(matches!(t.merge(B, "B").unwrap(), Merge::Made { .. }));
        fs::write(t.work("ab12cd34").join("line.txt"), "junk").unwrap();
        fs::write(t.work("ab12cd34").join("junk.txt"), "junk").unwrap();
        lab.land(B);
        assert!(lab.on_goal("junk.txt").is_err() && lab.on_goal("line.txt").unwrap() == "one");
    }
    #[test]
    fn an_agent_that_commits_or_switches_keeps_its_work() {
        let lab = Lab::new();
        let t = &lab.trees;
        t.prepare().unwrap();
        t.add(A).unwrap();
        let root = t.root(A);
        git(&root, &["switch", "-q", "-c", "mine"]).unwrap();
        fs::write(t.work(A).join("a.txt"), "a\n").unwrap();
        git(&root, &["add", "-A"]).unwrap();
        git(&root, &["commit", "-q", "-m", "Own"]).unwrap();
        let own = head(&root).unwrap();
        fs::write(t.work(A).join("b.txt"), "b\n").unwrap();
        t.save(A, "Rest").unwrap();
        assert_eq!(git(&root, &["rev-parse", "mine"]).unwrap(), own);
        lab.land(A);
        assert!(lab.on_goal("a.txt").is_ok() && lab.on_goal("b.txt").is_ok());
        // A worktree that was deleted by hand comes back from its branch.
        fs::remove_dir_all(&root).unwrap();
        t.open(A).unwrap();
        assert!(t.work(A).join("b.txt").exists());
    }
    #[test]
    fn a_bare_repository_serves_runs() {
        let lab = Lab::new();
        let t = &lab.trees;
        let tip = t.found().unwrap();
        assert_eq!(
            (tip.clone(), t.found().unwrap()),
            (t.base.clone(), tip.clone())
        );
        assert!(!t.root("ab12cd34").exists());
        let far = Trees {
            dir: lab.root.join("far/trees"),
            repo: lab.root.join("far/repos/ab12cd34.git"),
            ..t.clone()
        };
        receive(&far.repo, "a").unwrap();
        receive(&far.repo, "b").unwrap();
        assert_eq!(fs::read(far.repo.join("owner")).unwrap(), b"b");
        // A folder stands for the other machine, so nothing connects anywhere.
        let url = far.repo.to_str().unwrap();
        let goal = |tip: &str| [("ab12cd34".to_owned(), tip.to_owned())];
        t.push(url, &goal(&tip)).unwrap();
        far.copy(A, "ab12cd34").unwrap();
        fs::write(far.work(A).join("far.txt"), "far\n").unwrap();
        far.save(A, "Work").unwrap();
        t.fetch(url, A).unwrap();
        assert_eq!(t.tip(A), far.tip(A));
        assert!(!lab.root.join("repo/.git/FETCH_HEAD").exists());
        lab.land(A);
        // The goal branch is nowhere checked out there, so it can move while others work.
        t.push(url, &goal(&t.found().unwrap())).unwrap();
        far.copy(B, A).unwrap();
        assert!(far.run_diff(B, 9000).unwrap().text.is_empty());
        assert!(far.work(B).join("far.txt").exists());
        assert!(t.fetch(url, "ab12cd34").is_err() && t.fetch(url, "main").is_err());
        assert!(t.push(url, &[("main".into(), tip)]).is_err());
        far.drop_tree(A).unwrap();
        far.drop_branch(A).unwrap();
        assert_eq!(far.list().unwrap().0, [B]);
    }
    #[test]
    fn a_missing_identity_is_filled_in() {
        let lab = Lab::new();
        let t = &lab.trees;
        for key in ["user.name", "user.email"] {
            git(&t.repo, &["config", "--unset", key]).unwrap();
        }
        let known = |key: &str| git(&t.repo, &["config", "--get", key]).is_ok();
        let expected = |key: &str, value: &str| {
            let filled = identity(&t.repo).contains(&format!("{key}={value}").as_str());
            assert_eq!(filled, !known(key))
        };
        expected("user.name", "Tyrant");
        expected("user.email", "tyrant@localhost");
        t.prepare().unwrap();
        lab.run(A, "a.txt", "a\n");
        lab.land(A);
    }
    #[test]
    fn foreign_names_are_refused() {
        let lab = Lab::new();
        let t = &lab.trees;
        git(&t.repo, &["branch", "tyrant/other"]).unwrap();
        fs::create_dir_all(t.dir.join("other")).unwrap();
        for name in [
            "other",
            "",
            "main",
            "../repo",
            "ab12cd34-1",
            "ab12cd34-1-1-1",
            "ab12cd34-1-x",
            "ab12cd345-1-1",
            "ab12cd34/../../repo",
        ] {
            assert!(t.drop_tree(name).is_err(), "{name}");
            assert!(t.drop_branch(name).is_err(), "{name}");
            assert!(t.add(name).is_err() && t.open(name).is_err());
            assert!(t.save(name, "x").is_err() && t.merge(name, "x").is_err());
        }
        assert!(t.add("ab12cd34").is_err());
        let relative = Trees {
            dir: "trees".into(),
            ..t.clone()
        };
        assert!(relative.drop_tree(A).is_err() && relative.lock().is_err());
        assert!(t.dir.join("other").exists() && lab.root.join("repo/app").exists());
        assert!(git(&t.repo, &["rev-parse", "tyrant/other"]).is_ok());
        assert!(t.list().unwrap() == (vec![], vec![]));
        assert!(t.commit_diff("--output=x", 9).is_err());
    }
    #[test]
    fn delivery_needs_a_clean_checkout_of_the_base() {
        let lab = Lab::new();
        let t = &lab.trees;
        let folder = t.repo.display();
        let refused = |base: &str| t.deliver(base, "Goal").unwrap_err();
        assert_eq!(refused("main"), "Nothing to merge yet.");
        t.prepare().unwrap();
        lab.run(A, "line.txt", "two\n");
        lab.land(A);
        assert!(refused("").contains("Merge tyrant/ab12cd34 yourself"));
        assert_eq!(
            refused("dev"),
            format!("{folder} is on branch main, not dev.")
        );
        fs::write(t.repo.join("line.txt"), "mine\n").unwrap();
        assert_eq!(
            refused("main"),
            format!("Commit or stash your own changes in {folder} first.")
        );
        git(&t.repo, &["commit", "-qam", "Mine"]).unwrap();
        assert_eq!(
            refused("main"),
            "Not merged. main conflicts in: app/line.txt."
        );
        assert_eq!(git(&t.repo, &["status", "--porcelain"]).unwrap(), "");
        git(&t.repo, &["reset", "-q", "--hard", "HEAD^"]).unwrap();
        // The human's hooks apply here, and a refusal leaves nothing behind.
        let hook = lab.root.join("repo/.git/hooks/commit-msg");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, "#!/bin/sh\necho no >&2\nexit 1\n").unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        fs::set_permissions(&hook, mode).unwrap();
        assert!(refused("main").contains("no"));
        assert!(!t.merging() && head(&t.repo).unwrap() == t.base);
        fs::remove_file(hook).unwrap();
        // Untracked files are the human's business.
        fs::write(t.repo.join("scratch.txt"), "x").unwrap();
        assert_eq!(t.deliver("main", "Goal"), Ok(t.tip("ab12cd34").unwrap()));
        assert_eq!(fs::read(t.repo.join("line.txt")).unwrap(), b"two\n");
        let subject = git(&t.repo, &["log", "-1", "--format=%s"]).unwrap();
        assert_eq!(subject, "Goal");
    }
}
