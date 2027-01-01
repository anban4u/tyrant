//! Saved agents get better: when the work of one keeps failing, an agent proposes new instructions
//! for it from what went wrong. Only the human puts them in place, and each version has its own
//! record, so that it shows whether a change helped.
use super::{scores::FIRST, *};

/// So many of the last tasks failed at the first attempt.
const BAD: usize = 3;
const LAST: usize = 6;
const HOW: usize = 8000;
/// What says something about how an agent works. One that crashed or never reported does not.
const TELLS: &str =
    "o.result NOT IN ('limited','asked','cancelled','conflict') AND NOT (o.result='failed'
    AND (o.why GLOB 'The agent exited without a report*' OR o.why GLOB 'The agent failed:*'))";
const IMPROVE: &str = r#"This is a task about instructions, not about the project: change no files. Look for what the failures have in common that better instructions would prevent.

- Change as little as you can, and keep what works. Shorter is better.
- Write for every later task, not for these. Name no task, file or project.
- Never tell it to skip, weaken or work around a check or a review.
- If an earlier version did better, you may return to it.
- If the instructions were not the reason, for example because the tasks were unclear or a check is broken, leave "how" out and say so in "summary".

Add the whole new instructions to your report as "how":"...", and say in "summary" what you changed and why, in one or two sentences."#;

/// Propose better instructions for the saved agent that did `t`, if its work failed too often since
/// they last changed or the human last decided about them.
pub(super) fn consider(tx: &Transaction, id: &str, t: &Task) -> Result<()> {
    let Some(s) = saved::of(tx, t.who)? else {
        return Ok(());
    };
    let sql = "SELECT gone OR EXISTS(SELECT 1 FROM drafts d WHERE d.saved=s.id AND (d.state='made'
         OR d.state='asked' AND EXISTS(SELECT 1 FROM tasks t JOIN goals g ON g.id=t.goal WHERE t.goal=d.goal
          AND t.n=d.n AND g.state!='done' AND t.state NOT IN ('done','cancelled')))),
        max(changed,coalesce((SELECT max(at) FROM drafts WHERE saved=s.id),0)) FROM saved s WHERE id=?";
    let (busy, since): (bool, i64) = tx.query_row(sql, [t.who], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let active: bool = tx.query_row("SELECT state='active' FROM goals WHERE id=?", [id], |r| {
        r.get(0)
    })?;
    if busy || !active {
        return Ok(());
    }
    let sql = format!(
        "SELECT o.result,o.why,t.title,t.brief FROM outcomes o JOIN tasks t ON t.goal=o.goal AND t.n=o.n
         WHERE t.who=? AND o.at>=? AND {FIRST} AND {TELLS}
         ORDER BY o.at DESC,o.rowid DESC LIMIT {LAST}"
    );
    let row = |r: &Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?));
    let mut all: Vec<(String, String, String, String)> =
        collect(tx, &sql, params![t.who, since], row)?;
    let of = all.len();
    all.retain(|(result, ..)| result != "passed");
    if all.len() < BAD {
        return Ok(());
    }
    let mut brief = format!(
        "“{}” is a saved agent: a way of working that many tasks use. {} of its last {of} tasks failed at the first attempt. Propose better instructions for it.\n\nIt is good for: {}\n\nIts instructions now:\n{}",
        s.name,
        all.len(),
        line(&s.good),
        quote(&s.how)
    );
    let sql = "SELECT how,fresh,passed FROM versions WHERE saved=? ORDER BY id DESC LIMIT 2";
    let row = |r: &Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?));
    for (how, fresh, passed) in collect::<(String, i64, i64)>(tx, sql, [t.who], row)? {
        brief += &format!(
            "\n\nAn earlier version, with which {passed} of {} passed the first time:\n{}",
            count_tasks(fresh),
            quote(&clip(&how, 3000))
        )
    }
    for (result, why, title, about) in &all {
        let what = match result.as_str() {
            "rejected" => "A reviewer rejected the work",
            "check" => "The check failed",
            _ => "The agent failed",
        };
        brief += &format!("\n\nA task that failed: {}", line(title));
        if !about.trim().is_empty() {
            brief += &format!("\n{}", quote(&clip(about, 500)))
        }
        brief += &format!("\n{what}:\n{}", quote(&clip(why, 700)))
    }
    let new = NewTask {
        title: format!("Improve “{}”", s.name),
        brief: format!("{brief}\n\n{IMPROVE}"),
        ..Default::default()
    };
    let n = insert(tx, id, "improve", "todo", 0, &new)?;
    tx.execute(
        "INSERT INTO drafts(saved,goal,n,state,was,at,failed,tasks) VALUES(?,?,?,'asked',?,?,?,?)",
        params![t.who, id, n, s.how, now(), all.len() as i64, of as i64],
    )?;
    event(tx, id, n, "task.added", &new.title)
}
/// What came of it. A proposal is only worth something to the instructions it was made from, and
/// without one nobody is bothered.
pub(super) fn finished(tx: &Transaction, id: &str, t: &Task, r: &Report) -> Result<()> {
    let how = r.how.trim();
    let sql = "SELECT d.id,d.was FROM drafts d JOIN saved s ON s.id=d.saved
        WHERE d.goal=? AND d.n=? AND d.state='asked' AND NOT s.gone AND s.how=d.was";
    let draft: Option<(i64, String)> = tx
        .query_row(sql, params![id, t.n], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let good = draft.filter(|(_, was)| {
        r.status == Status::Done && !how.is_empty() && how != was && how.chars().count() <= HOW
    });
    let sql = "UPDATE drafts SET state=?,how=?,at=? WHERE goal=? AND n=?";
    let (state, how) = if good.is_some() {
        ("made", how)
    } else {
        ("none", "")
    };
    tx.execute(sql, params![state, how, now(), id, t.n])?;
    let sql = "UPDATE tasks SET result=? WHERE goal=? AND n=?";
    tx.execute(sql, params![r.summary, id, t.n])?;
    let (word, kind) = match r.status {
        Status::Done => ("passed", "task.done"),
        _ => ("cancelled", "task.cancelled"),
    };
    scores::note(tx, id, t, word)?;
    shift(
        tx,
        id,
        t.n,
        if word == "passed" {
            "done"
        } else {
            "cancelled"
        },
    )?;
    event(tx, id, t.n, kind, &format!("{}: {}", t.title, r.summary))
}
/// Keep the record of the instructions that now end, and close what was proposed for them.
pub(super) fn ended(tx: &Transaction, saved: i64, how: &str) -> Result<()> {
    let sql = format!(
        "INSERT INTO versions(saved,how,fresh,passed)
         SELECT s.id,s.how,count(*),sum(o.result='passed') FROM saved s JOIN tasks t ON t.who=s.id
         JOIN outcomes o ON o.goal=t.goal AND o.n=t.n AND o.at>=s.changed AND {FIRST}
          AND o.result NOT IN ('limited','asked','cancelled') WHERE s.id=? GROUP BY s.id"
    );
    tx.execute(&sql, [saved])?;
    let sql = "UPDATE drafts SET state='used',at=? WHERE saved=? AND state='made' AND was!=?";
    tx.execute(sql, params![now(), saved, how])?;
    Ok(())
}
/// The proposals that wait for the human.
pub(super) fn cards(c: &Connection) -> Result<Vec<(i64, Value)>> {
    let sql = "SELECT d.id,s.id agent,s.name,d.was,d.how,t.result,d.at,d.failed,d.tasks FROM drafts d
        JOIN saved s ON s.id=d.saved JOIN tasks t ON t.goal=d.goal AND t.n=d.n WHERE d.state='made' AND NOT s.gone AND s.how=d.was ORDER BY d.at,d.id";
    collect(c, sql, [], |r| {
        let (id, at): (i64, i64) = (r.get(0)?, r.get(6)?);
        Ok((
            at,
            json!({"kind":"better","key":id,"draft":id,"agentId":r.get::<_, i64>(1)?,
                "title":r.get::<_, String>(2)?,"was":r.get::<_, String>(3)?,"how":r.get::<_, String>(4)?,
                "text":clip(&r.get::<_, String>(5)?, 1000),"at":at,"failed":r.get::<_, i64>(7)?,
                "of":r.get::<_, i64>(8)?,"task":0,"count":1,"options":[]}),
        ))
    })
}
impl Store {
    /// Put proposed instructions in place, or leave them as they are.
    pub fn decide_draft(&self, draft: i64, used: bool) -> Result<()> {
        self.write(|tx| {
            let sql = "SELECT d.saved,d.how FROM drafts d JOIN saved s ON s.id=d.saved
                WHERE d.id=? AND d.state='made' AND NOT s.gone AND s.how=d.was";
            let found = tx.query_row(sql, [draft], |r| Ok((r.get(0)?, r.get(1)?)));
            let (saved, how): (i64, String) = found
                .optional()?
                .ok_or("This proposal is no longer open.")?;
            if used {
                return saved::rework(tx, saved, &how);
            }
            let sql = "UPDATE drafts SET state='kept',at=? WHERE id=?";
            tx.execute(sql, params![now(), draft])?;
            Ok(())
        })
    }
    /// Return to the instructions before the last change.
    pub fn go_back(&self, saved: i64) -> Result<()> {
        self.write(|tx| {
            let sql = "SELECT v.how FROM versions v JOIN saved s ON s.id=v.saved
                WHERE s.id=? AND NOT s.gone AND v.how!=s.how ORDER BY v.id DESC LIMIT 1";
            let how: Option<String> = tx.query_row(sql, [saved], |r| r.get(0)).optional()?;
            saved::rework(tx, saved, &how.ok_or("There is no earlier version.")?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Store, String, i64) {
        let s = Store::init(Connection::open_in_memory().unwrap(), "/trees".into(), 10).unwrap();
        let saved = s.save_agent(None, &agent("Look twice.")).unwrap();
        let g = Goal {
            title: "Ship".into(),
            cwd: "/work".into(),
            max_agents: 9,
            budget: 200,
            runners: vec![Runner {
                agent: "Codex".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let id = s.create(&g, None, false, &[]).unwrap();
        (s, id, saved)
    }
    fn agent(how: &str) -> Saved {
        Saved {
            name: "Check claims".into(),
            good: "Whether a text is true".into(),
            how: how.into(),
            ..Default::default()
        }
    }
    fn end(s: &Store, id: &str, v: Value) -> Task {
        let start = s.start(id).unwrap().expect("nothing to start");
        let t = task(&s.db.lock().unwrap(), id, start.n).unwrap();
        let end = Outcome {
            text: format!("```tyrant\n{v}\n```"),
            ok: true,
            ..Default::default()
        };
        s.finalize(id, start.n, &end).unwrap();
        t
    }
    /// A task of the saved agent that passes, or fails once and is given up.
    fn work(s: &Store, id: &str, passes: bool) {
        let new = NewTask {
            title: "Read the page".into(),
            brief: "All of it".into(),
            who: "Check claims".into(),
            ..Default::default()
        };
        let n = s.add_task(id, &new, "", false).unwrap();
        let status = if passes { "done" } else { "failed" };
        end(s, id, json!({"status":status,"summary":"Guessed the date"}));
        if !passes {
            s.decide(id, Which::One(n), "cancel", "").unwrap();
        }
    }
    fn open(s: &Store) -> Vec<Value> {
        let all = s.overview(8, None).unwrap()["inbox"].clone();
        let all = all.as_array().unwrap().iter();
        all.filter(|i| i["kind"] == "better").cloned().collect()
    }
    fn todo(s: &Store, id: &str) -> i64 {
        let v = s.detail(id).unwrap();
        v["goal"]["counts"]["todo"].as_i64().unwrap()
    }
    fn library(s: &Store) -> Value {
        s.saved_agents().unwrap()[0].clone()
    }

    #[test]
    fn work_that_keeps_failing_brings_a_proposal() {
        let (s, id, saved) = setup();
        for passes in [false, true, false] {
            work(&s, &id, passes)
        }
        assert_eq!(todo(&s, &id), 0);
        work(&s, &id, false);
        assert_eq!(todo(&s, &id), 1);
        let t = end(
            &s,
            &id,
            json!({"status":"done","summary":"It guessed.","how":"Look twice.\nNever guess."}),
        );
        assert_eq!((t.kind.as_str(), t.who), ("improve", 0));
        for part in [
            "3 of its last 4 tasks",
            "> Look twice.",
            "A task that failed: Read the page\n> All of it\nThe agent failed:\n> Guessed the date",
            "\"how\":\"...\"",
        ] {
            assert!(t.brief.contains(part), "{part}: {}", t.brief)
        }
        let card = &open(&s)[0];
        assert_eq!(
            (&card["was"], &card["how"], &card["text"]),
            (
                &json!("Look twice."),
                &json!("Look twice.\nNever guess."),
                &json!("It guessed.")
            )
        );
        // Nothing changes without the human, and there is one proposal at a time.
        assert_eq!(library(&s)["how"], "Look twice.");
        work(&s, &id, false);
        assert_eq!(todo(&s, &id), 0);
        let draft = card["draft"].as_i64().unwrap();
        s.decide_draft(draft, true).unwrap();
        assert!(s.decide_draft(draft, true).is_err() && open(&s).is_empty());
        let now = library(&s);
        assert_eq!(
            (&now["how"], &now["fresh"]),
            (&json!("Look twice.\nNever guess."), &json!(0))
        );
        assert_eq!(now["before"], json!({"fresh":5,"passed":1}));
        // The next proposal knows how the earlier version did.
        for _ in 0..BAD {
            work(&s, &id, false)
        }
        let t = end(
            &s,
            &id,
            json!({"status":"done","summary":"The tasks are unclear."}),
        );
        assert!(
            t.brief
                .contains("with which 1 of 5 tasks passed the first time:\n> Look twice.")
        );
        assert!(open(&s).is_empty() && library(&s)["how"] == "Look twice.\nNever guess.");
        s.go_back(saved).unwrap();
        assert_eq!(library(&s)["how"], "Look twice.");
    }
    #[test]
    fn a_proposal_is_only_for_what_it_was_made_from() {
        let (s, id, saved) = setup();
        let propose = |how: &str| {
            for _ in 0..BAD {
                work(&s, &id, false)
            }
            end(&s, &id, json!({"status":"done","summary":"Why","how":how}));
        };
        propose("New");
        let draft = open(&s)[0]["draft"].as_i64().unwrap();
        s.decide_draft(draft, false).unwrap();
        assert!(open(&s).is_empty() && library(&s)["how"] == "Look twice.");
        // It takes as many new failures before it comes back.
        work(&s, &id, false);
        assert_eq!(todo(&s, &id), 0);
        work(&s, &id, false);
        work(&s, &id, false);
        assert_eq!(todo(&s, &id), 1);
        s.save_agent(Some(saved), &agent("My own")).unwrap();
        end(
            &s,
            &id,
            json!({"status":"done","summary":"Why","how":"Late"}),
        );
        assert!(open(&s).is_empty());
        propose("Good");
        // Another name is no answer to it, and other instructions are.
        let named = Saved {
            name: "Check all claims".into(),
            ..agent("My own")
        };
        s.save_agent(Some(saved), &named).unwrap();
        assert_eq!(open(&s).len(), 1);
        s.save_agent(Some(saved), &agent("Good, and edited"))
            .unwrap();
        assert!(open(&s).is_empty());
    }
    #[test]
    fn a_crash_says_nothing_about_the_instructions() {
        let (s, id, _) = setup();
        let new = NewTask {
            title: "Read".into(),
            who: "Check claims".into(),
            ..Default::default()
        };
        for _ in 0..LAST {
            let n = s.add_task(&id, &new, "", false).unwrap();
            s.start(&id).unwrap().unwrap();
            s.finalize(&id, n, &Outcome::default()).unwrap();
            s.decide(&id, Which::One(n), "cancel", "").unwrap();
        }
        assert_eq!(todo(&s, &id), 0);
    }
    #[test]
    fn one_that_fails_bothers_nobody() {
        let (s, id, _) = setup();
        for v in [
            json!({"status":"failed","summary":"No idea"}),
            json!({"status":"blocked","ask":{"question":"Which?"}}),
            json!({"status":"done","summary":"x","how":"y".repeat(HOW + 1)}),
            json!({"status":"done","summary":"x","how":"Look twice."}),
        ] {
            for _ in 0..BAD {
                work(&s, &id, false)
            }
            end(&s, &id, v);
            assert!(open(&s).is_empty() && todo(&s, &id) == 0);
            let v = s.detail(&id).unwrap();
            assert_eq!(
                (
                    &v["goal"]["counts"]["failed"],
                    &v["goal"]["counts"]["asking"]
                ),
                (&json!(0), &json!(0))
            );
        }
    }
}
