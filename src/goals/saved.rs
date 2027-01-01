//! The library: agents that the human saved to use again. Each is a way of working: what it is good
//! for, how it goes about it, who runs it and whether it may edit. There is no hierarchy among them,
//! and a task that names none goes to any agent of its goal.
use super::*;

/// How much of a plan's prompt the list of them may take.
const ROOM: usize = 4000;
/// What its work is measured from: a change of these makes it another agent.
const ANEW: &str = "how=?3 AND agent=?4 AND model=?5 AND write=?6";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub name: String,
    /// What it is good for, on one line.
    pub good: String,
    /// Its instructions.
    pub how: String,
    /// Codex or Claude Code. Empty for whatever the goal uses.
    pub agent: String,
    pub model: String,
    /// It may edit files, where its goal allows that.
    pub write: bool,
}
impl Saved {
    fn fits(&self, runners: &[Runner]) -> bool {
        self.agent.is_empty() || runners.iter().any(|r| r.agent == self.agent)
    }
    /// The goal's runners that can do its work.
    pub(super) fn runners(&self, all: &[Runner]) -> Vec<Runner> {
        let mut all = all.to_vec();
        if !self.agent.is_empty() {
            all.retain(|r| r.agent == self.agent)
        }
        if !self.model.is_empty() {
            for r in &mut all {
                r.model.clone_from(&self.model)
            }
        }
        all
    }
    /// What it is told beyond the rules.
    pub(super) fn section(&self) -> String {
        format!("You are “{}”. Work like this:\n\n{}", self.name, self.how)
    }
}
fn saved(r: &Row) -> rusqlite::Result<Saved> {
    Ok(Saved {
        name: r.get("name")?,
        good: r.get("good")?,
        how: r.get("how")?,
        agent: r.get("agent")?,
        model: r.get("model")?,
        write: r.get("write")?,
    })
}
/// The one a task names, also if it was removed since then. None for 0.
pub(super) fn of(c: &Connection, id: i64) -> Result<Option<Saved>> {
    let sql = "SELECT * FROM saved WHERE id=?";
    Ok(c.query_row(sql, [id], saved).optional()?)
}
/// Its number, by name. Large and small letters are the same.
fn find(c: &Connection, name: &str) -> Result<Option<(i64, Saved)>> {
    let name = line(name).to_lowercase();
    let sql = "SELECT * FROM saved WHERE NOT gone";
    let all = collect(c, sql, [], |r| Ok((r.get(0)?, saved(r)?)))?;
    Ok(all.into_iter().find(|(_, s)| s.name.to_lowercase() == name))
}
/// The number for the name in a new task. An agent may name one that is not there or that does not
/// fit, which then counts as none.
pub(super) fn named(c: &Connection, goal: &str, name: &str) -> Result<i64> {
    if name.is_empty() {
        return Ok(0);
    }
    let found = find(c, name)?;
    let runners = self::goal(c, goal)?.runners;
    Ok(found
        .filter(|(_, s)| s.fits(&runners))
        .map_or(0, |(id, _)| id))
}
/// The same for the human, who wants to know.
pub(super) fn check(c: &Connection, runners: &[Runner], name: &str) -> Result<()> {
    if name.is_empty() {
        return Ok(());
    }
    let (_, s) = find(c, name)?.ok_or_else(|| format!("There is no saved agent “{name}”."))?;
    if !s.fits(runners) {
        return Err(format!(
            "“{}” needs {}, which this goal does not use.",
            s.name, s.agent
        )
        .into());
    }
    Ok(())
}
/// Every open task must find the provider that its saved agent needs.
pub(super) fn fitting(tx: &Transaction) -> Result<()> {
    let sql = "SELECT s.name,s.agent,g.title,t.n FROM tasks t JOIN saved s ON s.id=t.who
        JOIN goals g ON g.id=t.goal
        WHERE t.who!=0 AND s.agent!='' AND t.state NOT IN ('done','cancelled') AND g.state!='done'
        AND NOT EXISTS(SELECT 1 FROM json_each(g.runners) r WHERE r.value->>'agent'=s.agent) LIMIT 1";
    let text = |r: &Row| {
        let (name, agent): (String, String) = (r.get(0)?, r.get(1)?);
        let (title, n): (String, i64) = (r.get(2)?, r.get(3)?);
        Ok(format!(
            "“{name}” needs {agent} for task #{n} of “{title}”, and that goal does not use {agent}."
        ))
    };
    let wrong: Option<String> = tx.query_row(sql, [], text).optional()?;
    wrong.map_or(Ok(()), |why| Err(why.into()))
}
/// The provider that every ready task of this goal needs, if they all need the same one.
pub(super) fn provider(c: &Connection, goal: &str) -> Result<Option<String>> {
    let sql = "SELECT EXISTS(SELECT 1 FROM tasks WHERE goal=? AND state='todo' AND who!=0)";
    if !c.query_row(sql, [goal], |r| r.get(0))? {
        return Ok(None);
    }
    let sql = format!(
        "SELECT DISTINCT coalesce((SELECT agent FROM saved WHERE id=t.who),'') FROM tasks t
         WHERE t.goal=? AND {READY}"
    );
    let all: Vec<String> = collect(c, &sql, [goal], |r| r.get(0))?;
    Ok(match &all[..] {
        [one] if !one.is_empty() => Some(one.clone()),
        _ => None,
    })
}
/// What a plan says about them: those that this goal can use. Empty without any.
pub(super) fn offer(c: &Connection, runners: &[Runner]) -> Result<String> {
    let sql = "SELECT * FROM saved WHERE NOT gone ORDER BY name";
    let mut rows = String::new();
    for s in collect(c, sql, [], saved)? {
        let row = format!("- {}: {}\n", s.name, s.good);
        if s.fits(runners) && rows.len() + row.len() <= ROOM {
            rows += &row
        }
    }
    if rows.is_empty() {
        return Ok(rows);
    }
    Ok(format!(
        "If one of these clearly suits a task, add \"agent\":\"its name\" to that task. Leave it out otherwise.\n\n{}",
        rows.trim_end()
    ))
}
/// Give one new instructions.
pub(super) fn rework(tx: &Transaction, id: i64, how: &str) -> Result<()> {
    drafts::ended(tx, id, how)?;
    let sql = "UPDATE saved SET how=?,changed=? WHERE id=?";
    tx.execute(sql, params![how, now(), id])?;
    Ok(())
}
impl Store {
    /// All of them with their record: the tasks since the last change of how they work, as the
    /// scorecard counts them.
    pub fn saved_agents(&self) -> Result<Vec<Value>> {
        let first = scores::FIRST;
        let record = format!(
            "FROM outcomes o JOIN tasks t ON t.goal=o.goal AND t.n=o.n
             WHERE t.who=s.id AND o.at>=s.changed AND {first}"
        );
        let sql = format!("SELECT s.*,
            (SELECT count(*) FROM tasks t JOIN goals g ON g.id=t.goal WHERE who=s.id AND g.state!='done'
             AND t.state NOT IN ('done','cancelled')) open,
            (SELECT count(*) {record} AND o.result NOT IN ('limited','asked','cancelled')) fresh,
            (SELECT count(*) {record} AND o.result='passed') passed,
            (SELECT json_object('fresh',fresh,'passed',passed) FROM versions WHERE saved=s.id AND how!=s.how
             ORDER BY id DESC LIMIT 1) before
            FROM saved s WHERE NOT gone ORDER BY name COLLATE NOCASE");
        collect(&self.db.lock().unwrap(), &sql, [], |r| {
            let s = saved(r)?;
            Ok(
                json!({"id":r.get::<_, i64>("id")?,"name":s.name,"good":s.good,"how":s.how,
                "agent":s.agent,"model":s.model,"write":s.write,"open":r.get::<_, i64>("open")?,
                "fresh":r.get::<_, i64>("fresh")?,"passed":r.get::<_, i64>("passed")?,
                "changed":r.get::<_, i64>("changed")?,
                "before":decode::<Value>(r.get::<_, Option<String>>("before")?.unwrap_or_default())}),
            )
        })
    }
    /// A new one without an `id`.
    pub fn save_agent(&self, id: Option<i64>, s: &Saved) -> Result<i64> {
        if s.agent.is_empty() && !s.model.is_empty() {
            return Err("Choose a provider to name a model".into());
        }
        self.write(|tx| {
            if find(tx, &s.name)?.is_some_and(|(other, _)| Some(other) != id) {
                return Err(format!("“{}” is already in the library.", s.name).into());
            }
            let id = match id {
                Some(id) => id,
                None => {
                    let sql = "INSERT INTO saved(name,good,how,agent,model,write,changed)
                        VALUES('','','','','',0,0) RETURNING id";
                    tx.query_row(sql, [], |r| r.get(0))?
                }
            };
            let sql = format!("SELECT NOT({}) FROM saved WHERE id=?1", ANEW);
            let row = params![id, 0, s.how, s.agent, s.model, s.write];
            if tx.query_row(&sql, row, |r| r.get(0)).optional()? == Some(true) {
                drafts::ended(tx, id, &s.how)?
            }
            let sql = format!(
                "UPDATE saved SET name=?1,good=?2,how=?3,agent=?4,model=?5,write=?6,
                 changed=iif({ANEW},changed,?7) WHERE id=?8 AND NOT gone"
            );
            let row = params![s.name, s.good, s.how, s.agent, s.model, s.write, now(), id];
            if tx.execute(&sql, row)? == 0 {
                return Err("This agent is no longer in the library.".into());
            }
            fitting(tx)?;
            Ok(id)
        })
    }
    /// Take one out of the library. Tasks that have it keep it.
    pub fn remove_agent(&self, id: i64) -> Result<()> {
        let db = self.db.lock().unwrap();
        if db.execute("UPDATE saved SET gone=1 WHERE id=? AND NOT gone", [id])? == 0 {
            return Err("This agent is no longer in the library.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str, agent: &str, write: bool) -> Saved {
        Saved {
            name: name.into(),
            good: format!("Good for {name}"),
            how: format!("First {name}."),
            agent: agent.into(),
            write,
            ..Default::default()
        }
    }
    fn task(title: &str, who: &str) -> NewTask {
        NewTask {
            title: title.into(),
            who: who.into(),
            ..Default::default()
        }
    }
    fn goal(agents: &[&str]) -> Goal {
        let runner = |agent: &&str| Runner {
            agent: (*agent).into(),
            ..Default::default()
        };
        Goal {
            title: "Ship".into(),
            write: true,
            max_agents: 9,
            check: "true".into(),
            runners: agents.iter().map(runner).collect(),
            ..Default::default()
        }
    }
    fn store() -> Store {
        Store::init(Connection::open_in_memory().unwrap(), "/trees".into(), 10).unwrap()
    }
    fn end(s: &Store, id: &str, n: i64, v: Value) {
        let end = Outcome {
            text: format!("```tyrant\n{v}\n```"),
            ok: true,
            ..Default::default()
        };
        s.finalize(id, n, &end).unwrap()
    }
    fn full(s: &Store, agent: &str) {
        let spent = Window {
            name: "Weekly".into(),
            left: Some(0.),
            reset: Some(now() / 1000 + 900),
        };
        s.learn("", agent, "", &[spent]).unwrap()
    }
    #[test]
    fn a_saved_agent_brings_its_own_way_of_working() {
        let s = store();
        let mut checks = agent("Check claims", "Claude Code", false);
        checks.model = "opus".into();
        s.save_agent(None, &checks).unwrap();
        s.save_agent(None, &agent("Cover with tests", "", true))
            .unwrap();
        let all = [
            task("a", " check  CLAIMS "),
            task("b", "Cover with tests"),
            task("c", ""),
        ];
        let id = s
            .create(&goal(&["Codex", "Claude Code"]), None, false, &all)
            .unwrap();
        let specs: Vec<_> = (0..3)
            .map(|_| s.start(&id).unwrap().unwrap().spec)
            .collect();
        let prompt = |i: usize| specs[i]["prompt"].as_str().unwrap();
        // Who runs it, with which model, and that it does not edit although its goal allows it.
        let a = &specs[0];
        assert_eq!(
            (&a["agent"], &a["model"], &a["write"], &a["check"]),
            (
                &json!("Claude Code"),
                &json!("opus"),
                &json!(false),
                &json!("")
            )
        );
        assert!(
            prompt(0).contains("You are “Check claims”. Work like this:\n\nFirst Check claims.")
        );
        assert!(prompt(0).contains("read-only access"));
        assert_eq!(
            (&specs[1]["write"], &specs[1]["check"]),
            (&json!(true), &json!("true"))
        );
        assert!(
            prompt(1).contains("First Cover with tests.") && !prompt(2).contains("How you work")
        );
        let v = s.detail(&id).unwrap();
        let who: Vec<_> = v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| &t["who"])
            .collect();
        assert_eq!(
            who,
            [
                &json!("Check claims"),
                &json!("Cover with tests"),
                &Value::Null
            ]
        );
    }
    #[test]
    fn a_saved_agent_that_waits_holds_up_nobody_else() {
        let s = store();
        s.save_agent(None, &agent("X", "Claude Code", true))
            .unwrap();
        full(&s, "Claude Code");
        let all = [task("a", "X"), task("b", "")];
        let id = s
            .create(&goal(&["Codex", "Claude Code"]), None, false, &all)
            .unwrap();
        assert_eq!(s.start(&id).unwrap().unwrap().n, 2);
        assert!(s.start(&id).unwrap().is_none());
        // It never moves to another provider, and the goal says what it waits for.
        end(&s, &id, 2, json!({"status":"done","summary":"x"}));
        assert!(s.start(&id).unwrap().is_none());
        assert_ne!(s.detail(&id).unwrap()["goal"]["waitingUntil"], 0);
    }
    #[test]
    fn a_plan_may_name_saved_agents() {
        let s = store();
        s.save_agent(None, &agent("X", "", true)).unwrap();
        s.save_agent(None, &agent("Y", "Claude Code", true))
            .unwrap();
        let gone = s.save_agent(None, &agent("Z", "", true)).unwrap();
        s.remove_agent(gone).unwrap();
        let id = s.create(&goal(&["Codex"]), None, true, &[]).unwrap();
        let prompt = s.start(&id).unwrap().unwrap().spec["prompt"].clone();
        let prompt = prompt.as_str().unwrap();
        assert!(prompt.contains("- X: Good for X"));
        // Not one that this goal cannot run, and not one that was removed.
        assert!(!prompt.contains("- Y:") && !prompt.contains("- Z:"));
        let tasks = json!([{"title":"a","agent":"x"},{"title":"b","agent":"Y"},
            {"title":"c","agent":"Z"},{"title":"d","agent":7},{"title":"e"}]);
        end(
            &s,
            &id,
            1,
            json!({"status":"done","summary":"x","tasks":tasks}),
        );
        let v = s.detail(&id).unwrap();
        let all = v["tasks"].as_array().unwrap().iter();
        let who: Vec<_> = all
            .filter(|t| t["kind"] == "work")
            .map(|t| &t["who"])
            .collect();
        assert_eq!(
            who,
            [
                &json!("X"),
                &Value::Null,
                &Value::Null,
                &Value::Null,
                &Value::Null
            ]
        );
    }
    #[test]
    fn the_human_hears_what_does_not_fit() {
        let s = store();
        let x = s.save_agent(None, &agent("X", "", true)).unwrap();
        let error = |r: Result<()>| r.unwrap_err().to_string();
        let all = [task("a", "Nobody")];
        let made = s.create(&goal(&["Codex"]), None, false, &all).map(drop);
        assert_eq!(error(made), "There is no saved agent “Nobody”.");
        assert!(error(s.save_agent(None, &agent("x", "", true)).map(drop)).contains("already"));
        let id = s
            .create(&goal(&["Codex"]), None, false, &[task("a", "X")])
            .unwrap();
        // The library cannot take the provider away from an open task, and neither can its goal.
        let wrong =
            "“X” needs Claude Code for task #1 of “Ship”, and that goal does not use Claude Code.";
        let claude = agent("X", "Claude Code", true);
        assert_eq!(error(s.save_agent(Some(x), &claude).map(drop)), wrong);
        assert_eq!(s.saved_agents().unwrap()[0]["agent"], "");
        s.save_agent(Some(x), &agent("X", "Codex", true)).unwrap();
        let edit = Edit {
            runners: Some(goal(&["Claude Code"]).runners),
            ..Default::default()
        };
        assert!(error(s.update(&id, &edit)).starts_with("“X” needs Codex for task #1"));
        // A task keeps its agent after that was removed from the library.
        s.remove_agent(x).unwrap();
        assert!(s.remove_agent(x).is_err() && s.saved_agents().unwrap().is_empty());
        let prompt = s.start(&id).unwrap().unwrap().spec["prompt"].clone();
        assert!(prompt.as_str().unwrap().contains("First X."));
        let more = s.add_task(&id, &task("b", "X"), "", false).map(drop);
        assert_eq!(error(more), "There is no saved agent “X”.");
    }
    #[test]
    fn the_record_starts_again_when_an_agent_changes() {
        let s = store();
        let x = s.save_agent(None, &agent("X", "", true)).unwrap();
        let mut g = goal(&["Codex"]);
        g.write = false;
        let id = s
            .create(&g, None, false, &[task("a", "X"), task("b", "X")])
            .unwrap();
        for status in ["done", "failed"] {
            let n = s.start(&id).unwrap().unwrap().n;
            end(&s, &id, n, json!({"status":status,"summary":"x"}))
        }
        let record = || {
            let v = &s.saved_agents().unwrap()[0];
            (v["fresh"].as_i64().unwrap(), v["passed"].as_i64().unwrap())
        };
        assert_eq!(record(), (2, 1));
        // Another name or description is no other way of working.
        let mut same = agent("X", "", true);
        (same.name, same.good) = ("Xx".into(), "More".into());
        s.save_agent(Some(x), &same).unwrap();
        assert_eq!(record(), (2, 1));
        std::thread::sleep(Duration::from_millis(3));
        same.how = "Otherwise.".into();
        s.save_agent(Some(x), &same).unwrap();
        assert_eq!(record(), (0, 0));
    }
}
