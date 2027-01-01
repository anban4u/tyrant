//! Goals that are kept alive. Tyrant looks at them again and again, and starts work only when a
//! look finds a reason. A look is a shell command, which costs no tokens, or one task for an agent.
use super::*;

/// What the human wants looked at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Watch {
    pub minutes: i64,
    /// A shell command that passes as long as all is well. Empty to have an agent look.
    pub probe: String,
    /// What an agent does: when the command fails, or at every look if there is none.
    pub task: String,
}
/// One look that is due.
pub struct Look {
    pub watch: Watch,
    /// Where the goal is in its repository, and whether its tasks have their own copies.
    pub trees: Trees,
    pub isolate: bool,
    pub base: String,
    /// Nothing landed since the last merge.
    pub empty: bool,
}
pub enum Found {
    /// Its work waits for the human to merge it, and later work would build on that.
    Unmerged,
    Passed,
    /// The exit code and the end of the output.
    Failed(i32, String),
    /// There is no command, so an agent looks.
    Agent,
    /// The look itself was not possible.
    Error(String),
}
/// One failure may be chance, and a second look costs nothing.
const STRIKES: i64 = 2;
const AGAIN: i64 = 60_000;
/// How often work may start without the command passing in between, before the human is asked.
/// Agents that may not edit can only say what is wrong, and do so once.
const ROUNDS: i64 = 3;
/// Agents cost tokens.
const LEAST: i64 = 15;
const MOST: i64 = 30 * 24 * 60;
const DAY: i64 = 24 * 3_600_000;
/// A merge outside of Tyrant is noticed after this many minutes at most.
const MERGED: i64 = 5;
const OPEN: &str = "EXISTS(SELECT 1 FROM tasks WHERE goal=g.id
    AND state IN ('proposed','todo','running','asking','checking','failed'))";

impl Watch {
    pub fn check(&self) -> Result<()> {
        if self.probe.is_empty() && self.task.is_empty() {
            return Err("Enter a command to check, or what an agent should do".into());
        }
        if !(1..=MOST).contains(&self.minutes) {
            return Err("Look every 1 minute to 30 days".into());
        }
        if self.probe.is_empty() && self.minutes < LEAST {
            return Err(
                format!("Without a command, look every {LEAST} minutes or less often").into(),
            );
        }
        Ok(())
    }
}
/// "5 minutes", "1 hour", "2 days".
fn every(minutes: i64) -> String {
    let (n, unit) = match minutes {
        m if m % 1440 == 0 => (m / 1440, "day"),
        m if m % 60 == 0 => (m / 60, "hour"),
        m => (m, "minute"),
    };
    match n {
        1 => unit.into(),
        n => format!("{n} {unit}s"),
    }
}
pub(super) fn of(c: &Connection, goal: &str) -> Result<Option<Watch>> {
    let sql = "SELECT minutes,probe,task FROM watches WHERE goal=?";
    let row = |r: &Row| {
        Ok(Watch {
            minutes: r.get(0)?,
            probe: r.get(1)?,
            task: r.get(2)?,
        })
    };
    Ok(c.prepare_cached(sql)?.query_row([goal], row).optional()?)
}
/// Keep a goal alive this way from now on, or no longer.
pub(super) fn set(tx: &Transaction, id: &str, watch: Option<&Watch>) -> Result<()> {
    let old = of(tx, id)?;
    if old.as_ref() == watch {
        return Ok(());
    }
    let Some(w) = watch else {
        tx.execute("DELETE FROM watches WHERE goal=?", [id])?;
        return event(tx, id, 0, "watch.ended", "No longer kept alive");
    };
    w.check()?;
    let g = goal(tx, id)?;
    if g.isolate && g.base.is_empty() {
        return Err("This goal did not start on a branch, so Tyrant cannot follow your code. Check out a branch and create the goal again.".into());
    }
    let sql = "INSERT OR REPLACE INTO watches(goal,minutes,probe,task) VALUES(?,?,?,?)";
    tx.execute(sql, params![id, w.minutes, w.probe, w.task])?;
    let text = format!("Kept alive: a look every {}", every(w.minutes));
    event(tx, id, 0, "watch.set", &text)
}
/// The human merged, or wants to know now. One failure is enough to go on after they looked at it.
pub(super) fn soon(tx: &Transaction, id: &str, again: bool) -> Result<bool> {
    let sql = "UPDATE watches SET next=0,strikes=iif(?2 AND state='stuck',1,strikes),
        rounds=iif(?2,0,rounds),state=iif(?2,'',state) WHERE goal=?1";
    Ok(tx.execute(sql, params![id, again])? > 0)
}
/// How many tasks the goal got within a day. Its limit is about that, since it never ends.
pub(super) fn today(c: &Connection, id: &str) -> Result<i64> {
    let sql = "SELECT count(*) FROM tasks WHERE goal=? AND created>? AND state!='proposed'";
    Ok(c.query_row(sql, params![id, now() - DAY], |r| r.get(0))?)
}
pub(super) fn due(c: &Connection, now: i64) -> Result<Vec<String>> {
    let sql = format!(
        "SELECT g.id FROM watches w JOIN goals g ON g.id=w.goal
         WHERE g.state='active' AND w.next<=? AND NOT {OPEN}"
    );
    collect(c, &sql, [now], |r| r.get(0))
}
fn brief(g: &Goal, w: &Watch, code: i32, output: &str, round: i64) -> String {
    let mut text = format!(
        "This goal is kept alive: Tyrant runs this command every {}, and it has to pass.\n\n{}\n\nIt failed {STRIKES} times in a row, the last time with exit code {code}.",
        every(w.minutes),
        w.probe
            .lines()
            .map(|l| format!("    {l}"))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    if !output.trim().is_empty() {
        text += &format!(" The output ends with:\n{}", quote(output))
    }
    if round > 1 {
        text += "\n\nAn earlier task tried to solve this and the command still fails. Its result is above. Find out why that was not enough."
    }
    let what = match (w.task.as_str(), g.write) {
        ("", true) => {
            "Find the cause and fix it, so that the command passes. Change nothing else, and do not weaken the command or what it tests."
        }
        ("", false) => "Find the cause and say what would fix it.",
        (task, _) => task,
    };
    format!("{text}\n\n{what}")
}

impl Store {
    /// The look at this goal that is due now.
    pub fn look(&self, id: &str) -> Result<Option<Look>> {
        let db = self.db.lock().unwrap();
        let sql = format!(
            "SELECT tip='' OR tip=merged FROM watches w JOIN goals g ON g.id=w.goal
             WHERE g.id=? AND g.state='active' AND w.next<=? AND NOT {OPEN}"
        );
        let found = db.query_row(&sql, params![id, now()], |r| r.get(0));
        let Some(empty) = found.optional()? else {
            return Ok(None);
        };
        let g = goal(&db, id)?;
        Ok(g.watch.clone().map(|watch| Look {
            watch,
            trees: self.trees(id, &g),
            isolate: g.isolate,
            base: g.base,
            empty,
        }))
    }
    /// Whether its answer still matters.
    pub fn looks(&self, l: &Look) -> bool {
        let same = |now: Option<Look>| now.is_some_and(|now| now.watch == l.watch);
        self.look(&l.trees.goal).is_ok_and(same)
    }
    /// The goal goes on from this commit of the human's branch, which has all of its work.
    pub fn renewed(&self, id: &str, commit: &str) -> Result<()> {
        let sql = "UPDATE goals SET base_commit=?,tip='',merged='' WHERE id=?";
        self.db.lock().unwrap().execute(sql, params![commit, id])?;
        Ok(())
    }
    /// Look at it now, and if the human was asked, try again.
    pub fn look_now(&self, id: &str) -> Result<()> {
        self.write(|tx| match soon(tx, id, true)? {
            true => Ok(()),
            false => Err("This goal is not kept alive".into()),
        })
    }
    /// Take note of a look, and start work if there is a reason.
    pub fn looked(&self, l: &Look, found: &Found) -> Result<()> {
        if !self.looks(l) {
            return Ok(());
        }
        let (id, w) = (&l.trees.goal, &l.watch);
        self.write(|tx| {
            let g = goal(tx, id)?;
            let sql = "SELECT state,strikes,rounds,last FROM watches WHERE goal=?";
            let (was, strikes, rounds, last): (String, i64, i64, i64) =
                tx.query_row(sql, [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?;
            let at = now();
            let later = at + w.minutes * 60_000;
            let note = |state: &str, next: i64, strikes: i64, rounds: i64, text: &str| {
                let sql = "UPDATE watches SET state=?,next=?,strikes=?,rounds=?,text=?,at=? WHERE goal=?";
                tx.execute(sql, params![state, next, strikes, rounds, text, at, id])
            };
            let stuck = |text: &str, strikes: i64| -> Result<()> {
                note("stuck", later, strikes, rounds, text)?;
                match was.as_str() {
                    "stuck" => Ok(()),
                    _ => event(tx, id, 0, "watch.stuck", clip(text, 300).as_str()),
                }
            };
            let begin = |title: &str, brief: String| -> Result<()> {
                // What the last one found is part of the prompt.
                let sql = "SELECT EXISTS(SELECT 1 FROM tasks WHERE goal=? AND n=? AND state='done')";
                let before: bool = tx.query_row(sql, params![id, last], |r| r.get(0))?;
                let t = NewTask {
                    title: title.into(),
                    brief,
                    after: before.then_some(last).into_iter().collect(),
                    ..Default::default()
                };
                let n = insert(tx, id, "work", "todo", 0, &t)?;
                tx.execute("UPDATE tasks SET origin='watch' WHERE goal=? AND n=?", params![id, n])?;
                tx.execute("UPDATE watches SET last=? WHERE goal=?", params![n, id])?;
                event(tx, id, n, "task.added", title)
            };
            let full = today(tx, id)? >= g.budget;
            let limit = format!("This goal reached its limit of {} within a day.", count_tasks(g.budget));
            match found {
                Found::Unmerged => {
                    let next = at + w.minutes.min(MERGED) * 60_000;
                    note("merge", next, 0, rounds, "")?;
                }
                Found::Error(e) => stuck(&format!("Tyrant could not look. {e}"), 0)?,
                Found::Passed => {
                    note("holds", later, 0, 0, "")?;
                    if was != "holds" {
                        let text = if matches!(was.as_str(), "fails" | "stuck") || rounds > 0 {
                            "The command passes again"
                        } else {
                            "The command passes"
                        };
                        event(tx, id, 0, "watch.holds", text)?
                    }
                }
                Found::Agent if full => stuck(&limit, 0)?,
                Found::Agent => {
                    note("", later, 0, 0, "")?;
                    let title = line(w.task.lines().next().unwrap_or(""));
                    let text = format!(
                        "{}\n\nThis goal is kept alive: an agent gets this task every {}. If an earlier result is above, say what changed since. If nothing needs to be done, say so in one sentence.",
                        w.task,
                        every(w.minutes)
                    );
                    begin(&clip(&title, 100), text)?
                }
                Found::Failed(code, output) => {
                    let output = output.trim();
                    let text = format!("Exit {code}. {output}");
                    let most = if g.write { ROUNDS } else { 1 };
                    if was == "stuck" {
                        // Work starts again once it passed, or the human says so.
                        note("stuck", later, 0, rounds, &text)?;
                    } else if strikes + 1 < STRIKES {
                        let next = at + AGAIN.min(w.minutes * 60_000);
                        note(if was == "fails" { "fails" } else { "doubt" }, next, strikes + 1, rounds, &text)?;
                    } else if rounds >= most {
                        stuck(&text, 0)?
                    } else if full {
                        stuck(&limit, 0)?
                    } else {
                        // The next look comes as soon as the work is over.
                        note("fails", 0, 0, rounds + 1, &text)?;
                        event(tx, id, 0, "watch.fails", &format!("The command failed (exit {code})"))?;
                        let verb = if g.write { "Fix" } else { "Find out why it fails" };
                        let title = format!("{verb}: {}", clip(&line(&w.probe), 80));
                        begin(&title, brief(&g, w, *code, output, rounds + 1))?
                    }
                }
            }
            Ok(())
        })
    }
    /// The tasks of goals that never end which were over this many days ago.
    pub fn bygone(&self, days: i64) -> Result<HashMap<String, (Trees, HashSet<i64>)>> {
        let sql = "SELECT goal,n FROM tasks WHERE goal IN (SELECT goal FROM watches)
            AND state IN ('done','cancelled') AND updated<?";
        let db = self.db.lock().unwrap();
        let all: Vec<(String, i64)> = collect(&db, sql, [now() - days * DAY], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        let mut out: HashMap<String, (Trees, HashSet<i64>)> = HashMap::new();
        for (id, n) in all {
            if !out.contains_key(&id) {
                let trees = self.trees(&id, &goal(&db, &id)?);
                out.insert(id.clone(), (trees, HashSet::new()));
            }
            out.get_mut(&id).unwrap().1.insert(n);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(write: bool, probe: &str, task: &str) -> (Store, String) {
        let s = Store::init(Connection::open_in_memory().unwrap(), "/trees".into(), 10).unwrap();
        let g = Goal {
            title: "Stay green".into(),
            cwd: "/work".into(),
            write,
            max_agents: 2,
            budget: 200,
            runners: vec![Runner {
                agent: "Codex".into(),
                ..Default::default()
            }],
            watch: Some(Watch {
                minutes: 60,
                probe: probe.into(),
                task: task.into(),
            }),
            ..Default::default()
        };
        let id = s.create(&g, None, false, &[]).unwrap();
        (s, id)
    }
    fn watch(s: &Store, id: &str) -> Value {
        s.detail(id).unwrap()["goal"]["watch"].clone()
    }
    /// One look, as if its time had come.
    fn look(s: &Store, id: &str, found: Found) {
        let sql = "UPDATE watches SET next=0";
        s.db.lock().unwrap().execute(sql, []).unwrap();
        let l = s.look(id).unwrap().expect("not due");
        s.looked(&l, &found).unwrap()
    }
    fn fail(s: &Store, id: &str) {
        look(s, id, Found::Failed(3, "It is red".into()))
    }
    fn work(s: &Store, id: &str) -> Task {
        let start = s.start(id).unwrap().expect("nothing to start");
        let t = task(&s.db.lock().unwrap(), id, start.n).unwrap();
        let report = "```tyrant\n{\"status\":\"done\",\"summary\":\"I tried\"}\n```";
        let end = Outcome {
            text: report.into(),
            ok: true,
            ..Default::default()
        };
        s.finalize(id, start.n, &end).unwrap();
        t
    }
    fn total(s: &Store, id: &str) -> i64 {
        s.detail(id).unwrap()["goal"]["total"].as_i64().unwrap()
    }
    fn cards(s: &Store) -> Vec<Value> {
        let all = s.overview(8, None).unwrap()["inbox"].clone();
        all.as_array().unwrap().clone()
    }

    #[test]
    fn nothing_starts_while_all_is_well() {
        let (s, id) = setup(true, "make check", "");
        assert_eq!(s.chores().unwrap(), vec![id.clone()]);
        for _ in 0..3 {
            look(&s, &id, Found::Passed)
        }
        let w = watch(&s, &id);
        assert_eq!((&w["state"], total(&s, &id)), (&json!("holds"), 0));
        assert!(w["next"].as_i64().unwrap() > now() + 59 * 60_000);
        assert!(s.chores().unwrap().is_empty() && s.look(&id).unwrap().is_none());
        assert!(cards(&s).is_empty());
        // One failure is only a reason to look again soon.
        fail(&s, &id);
        let w = watch(&s, &id);
        assert_eq!((&w["state"], total(&s, &id)), (&json!("doubt"), 0));
        assert!(w["next"].as_i64().unwrap() <= now() + AGAIN);
        look(&s, &id, Found::Passed);
        fail(&s, &id);
        assert_eq!(total(&s, &id), 0);
    }
    #[test]
    fn work_starts_when_it_fails_and_the_human_is_asked_in_the_end() {
        let (s, id) = setup(true, "make check", "");
        for round in 1..=ROUNDS {
            fail(&s, &id);
            fail(&s, &id);
            assert_eq!(total(&s, &id), round);
            // No look while there is work.
            assert!(s.look(&id).unwrap().is_none() && s.chores().unwrap().is_empty());
            let t = work(&s, &id);
            assert!(t.brief.contains("    make check") && t.brief.contains("> It is red"));
            assert_eq!(t.after, if round == 1 { vec![] } else { vec![round - 1] });
            assert_eq!(t.brief.contains("still fails"), round > 1);
            // The next look is due at once, and the goal does not count as finished.
            assert_eq!(s.chores().unwrap(), vec![id.clone()]);
            assert!(cards(&s).is_empty())
        }
        fail(&s, &id);
        fail(&s, &id);
        fail(&s, &id);
        let all = cards(&s);
        assert_eq!((all.len(), &all[0]["kind"]), (1, &json!("watch")));
        assert!(all[0]["text"].as_str().unwrap().contains("It is red"));
        assert_eq!(total(&s, &id), ROUNDS);
        // They try again, and one failure is enough then.
        s.look_now(&id).unwrap();
        assert!(cards(&s).is_empty());
        fail(&s, &id);
        assert_eq!(total(&s, &id), ROUNDS + 1);
        work(&s, &id);
        look(&s, &id, Found::Passed);
        let w = watch(&s, &id);
        assert_eq!((&w["state"], &w["rounds"]), (&json!("holds"), &json!(0)));
    }
    #[test]
    fn a_card_goes_when_it_passes_again() {
        let (s, id) = setup(false, "make check", "");
        fail(&s, &id);
        fail(&s, &id);
        // Agents that may not edit get one try to explain it.
        assert!(work(&s, &id).title.starts_with("Find out why"));
        fail(&s, &id);
        fail(&s, &id);
        assert_eq!((cards(&s).len(), total(&s, &id)), (1, 1));
        look(&s, &id, Found::Passed);
        assert!(cards(&s).is_empty());
        look(&s, &id, Found::Error("No branch".into()));
        assert!(cards(&s)[0]["text"].as_str().unwrap().contains("No branch"));
    }
    #[test]
    fn an_agent_looks_where_there_is_no_command() {
        let (s, id) = setup(false, "", "Read the new issues\nand sort them.");
        look(&s, &id, Found::Agent);
        let t = work(&s, &id);
        assert_eq!(t.title, "Read the new issues");
        assert!(s.look(&id).unwrap().is_none() && cards(&s).is_empty());
        look(&s, &id, Found::Agent);
        assert_eq!(work(&s, &id).after, [1]);
        // The limit is for a day.
        let edit = |budget| Edit {
            budget: Some(budget),
            ..Default::default()
        };
        s.update(&id, &edit(2)).unwrap();
        look(&s, &id, Found::Agent);
        assert!(
            cards(&s)[0]["text"]
                .as_str()
                .unwrap()
                .contains("limit of 2 tasks")
        );
        let old = "UPDATE tasks SET created=created-?";
        s.db.lock().unwrap().execute(old, [DAY + 1]).unwrap();
        look(&s, &id, Found::Agent);
        assert_eq!((total(&s, &id), cards(&s).len()), (3, 0));
    }
    #[test]
    fn a_late_answer_changes_nothing() {
        let (s, id) = setup(true, "make check", "");
        let l = s.look(&id).unwrap().unwrap();
        let edit = Edit {
            watch: Some(Some(Watch {
                probe: "make other".into(),
                ..l.watch.clone()
            })),
            ..Default::default()
        };
        s.update(&id, &edit).unwrap();
        s.looked(&l, &Found::Passed).unwrap();
        assert_eq!(watch(&s, &id)["state"], "");
        // The same settings again are no change.
        look(&s, &id, Found::Passed);
        s.update(&id, &edit).unwrap();
        assert_eq!(watch(&s, &id)["state"], "holds");
        s.set_state(&id, "paused", false).unwrap();
        s.look_now(&id).unwrap();
        assert!(s.look(&id).unwrap().is_none());
        s.set_state(&id, "active", false).unwrap();
        assert!(s.look(&id).unwrap().is_some());
        let end = Edit {
            watch: Some(None),
            ..Default::default()
        };
        s.update(&id, &end).unwrap();
        assert!(watch(&s, &id).is_null() && s.look(&id).unwrap().is_none());
        assert!(s.look_now(&id).is_err());
    }
    #[test]
    fn settings_make_sense() {
        let w = |minutes, probe: &str, task: &str| {
            let (probe, task) = (probe.into(), task.into());
            Watch {
                minutes,
                probe,
                task,
            }
            .check()
        };
        assert!(w(1, "a", "").is_ok() && w(LEAST, "", "a").is_ok());
        for bad in [
            w(5, "", "a"),
            w(60, "", ""),
            w(0, "a", ""),
            w(MOST + 1, "a", ""),
        ] {
            assert!(bad.is_err())
        }
        let names = [1, 15, 60, 120, 1440, 2880].map(every);
        assert_eq!(
            names,
            ["minute", "15 minutes", "hour", "2 hours", "day", "2 days"]
        );
    }
}
