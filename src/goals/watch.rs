//! The definition of done: a list of aims. Every goal has one, and so has every vision, which is a goal
//! whose tasks find other goals. Once all work is over Tyrant tests the aims, the cheapest first:
//! commands cost nothing, then an agent looks, and the human is only asked about taste once all
//! that can be verified is true. If an aim is not met, more work starts: tasks for a goal, suggested
//! goals for a vision. A goal that is kept alive is tested again and again.
use super::*;

/// A target, and who can tell that it is met.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Aim {
    /// In words. A command may do without.
    pub text: String,
    /// A shell command that passes once it is met. Without one an agent looks,
    pub command: String,
    /// or the human, because it is a matter of taste.
    pub taste: bool,
    /// The command is about something that only changes after the merge.
    pub live: bool,
}
/// How the human knows that it is done.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Watch {
    /// How often to test again once all is met. 0 for never.
    pub minutes: i64,
    pub aims: Vec<Aim>,
    /// Without aims this is all there is: a task that comes again and again, and is never done.
    pub task: String,
}
/// What the last test said about an aim.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Seen {
    /// The place of the aim, from 0.
    pub aim: usize,
    pub met: bool,
    /// What proves it, or what is missing.
    pub text: String,
}
/// One test that is due.
pub struct Look {
    pub watch: Watch,
    /// Where the goal is in its repository, and whether its tasks have their own copies.
    pub trees: Trees,
    pub isolate: bool,
    pub base: String,
    /// Nothing landed since the last merge.
    pub empty: bool,
    /// The newest work passed already.
    pub tested: bool,
}
pub enum Found {
    /// Its work waits for the human to merge it.
    Unmerged,
    /// What the commands said.
    Tested(Vec<Seen>),
    /// The same of an agent,
    Judged(Vec<Seen>),
    /// and of the human.
    Answered(Vec<Seen>),
    /// The test itself was not possible.
    Error(String),
}
/// One failure may be chance, and a second look costs nothing.
const AGAIN: i64 = 60_000;
/// How often work may start without the definition being met in between, before the human is asked.
/// Agents that may not edit can only say why a command fails, and do so once.
const ROUNDS: i64 = 3;
const AIMS: usize = 12;
/// Agents cost tokens.
const LEAST: i64 = 15;
const MOST: i64 = 30 * 24 * 60;
const DAY: i64 = 24 * 3_600_000;
const NEVER: i64 = 1 << 52;
/// A merge outside of Tyrant is noticed after this many minutes at most.
const MERGED: i64 = 5;
/// What still goes on below a goal `g` with the definition `w`. A vision waits for its goals, unless
/// the human wants more of them now.
const OPEN: &str = "(EXISTS(SELECT 1 FROM tasks WHERE goal=g.id
    AND state IN ('proposed','todo','running','asking','checking','failed'))
    OR g.vision='' AND w.next>=0 AND EXISTS(SELECT 1 FROM goals k LEFT JOIN watches x ON x.goal=k.id
     WHERE k.vision=g.id AND k.state!='done' AND coalesce(x.state,'')!='holds'))";
/// The goals of a vision that are reached.
const MET: &str = "SELECT count(*) FROM goals k LEFT JOIN watches x ON x.goal=k.id
    WHERE k.vision=? AND (k.state='done' OR x.state='holds')";
const JUDGE: &str = r#"Check each aim yourself, in the files and with commands that only read. What agents say they did is no proof. An aim that you cannot verify is not met.

Add one entry for each of these aims to your report, with its number: "aims":[{"aim":1,"met":true,"proof":"what you saw and where"}]. If it is not met, "proof" says what is missing. The human reads it: one to three short sentences, the most important first."#;
const DISCOVER: &str = r#"This is a task about what to do next: change nothing. Find what stands between today and the aims, and suggest the goals that bring them closest. Return them under "goals" in your report:

"goals":[{"title":"...","why":"...","today":"...","after":"...","steps":["..."],"avoid":["..."],"done":[{"aim":"..."}],"labels":["..."],"write":true}]

The human decides from "title", "why", "today", "after" and the aims alone, often in a few seconds and without knowing the code. Write these in everyday words and short sentences, without names of files, functions or settings:
- "title": what is better once it is reached, in at most ten words.
- "why": one sentence on how that brings the vision closer.
- "today": one to three sentences on what goes wrong or is missing now, with an example of what the human runs into.
- "after": one to three sentences on what the human or a user can do then.

The agents that do the work read these as well, and the details are for them:
- "steps": what to do, one thing each, with every file name, command and decision they need.
- "avoid": what to leave alone, if anything.

- One to five goals, the most valuable first. Fewer is better.
- "done" lists one to six aims that tell when the goal is reached. Add "command":"..." to an aim that a shell command can verify, and "taste":true to one that only the human can judge. An agent verifies the others.
- "write" is true if its agents have to edit files.
- The goals run side by side. Leave out one that has to wait for another: you are asked again once these are reached.
- Use a label that exists already where one fits.
- Do not repeat a goal from the list above, also not one that was discarded.
- If nothing useful is left that agents could do, return none and say why in "summary"."#;

impl Aim {
    /// On one line.
    fn name(&self) -> String {
        line(if self.text.is_empty() {
            &self.command
        } else {
            &self.text
        })
    }
}
impl Watch {
    pub fn check(&self) -> Result<()> {
        if self.aims.is_empty() && self.task.is_empty() {
            return Err("Add at least one aim: what is true when it is done?".into());
        }
        if self.aims.len() > AIMS {
            return Err(format!("Use up to {AIMS} aims").into());
        }
        for a in &self.aims {
            if a.text.is_empty() && a.command.is_empty() {
                return Err("An aim needs words or a command".into());
            }
            if a.taste && !a.command.is_empty() {
                return Err("An aim is either verified by a command or a matter of taste".into());
            }
        }
        if !self.aims.is_empty() && !self.task.is_empty() {
            return Err("A task that comes again has no aims".into());
        }
        if !(0..=MOST).contains(&self.minutes) || self.aims.is_empty() && self.minutes == 0 {
            return Err("Look every 1 minute to 30 days".into());
        }
        let free = self.aims.iter().all(|a| !a.command.is_empty() || a.taste);
        if (self.aims.is_empty() || !free) && (1..LEAST).contains(&self.minutes) {
            return Err(format!(
                "Where an agent has to look, do so every {LEAST} minutes or less often"
            )
            .into());
        }
        if self.minutes > 0 && !self.aims.is_empty() && self.aims.iter().all(|a| a.taste) {
            return Err("To keep testing it, at least one aim must be verifiable".into());
        }
        Ok(())
    }
    /// What every agent on the goal is told about it.
    pub(super) fn section(&self) -> String {
        let row = |(i, a): (usize, &Aim)| {
            let words = indent(&a.text);
            let how = match (a.command.is_empty(), a.taste) {
                (false, _) if a.text.is_empty() => {
                    return format!("{}. This command passes:\n{}", i + 1, indent(&a.command));
                }
                (false, _) => format!("\n   This command verifies it:\n{}", indent(&a.command)),
                (_, true) => "\n   The human judges this.".into(),
                _ => String::new(),
            };
            format!("{}. {}{how}", i + 1, words.trim_start())
        };
        self.aims
            .iter()
            .enumerate()
            .map(row)
            .collect::<Vec<_>>()
            .join("\n")
    }
}
fn indent(text: &str) -> String {
    let rows: Vec<_> = lines(text).map(|l| format!("    {l}")).collect();
    rows.join("\n")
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
    let sql = "SELECT minutes,aims,task FROM watches WHERE goal=?";
    let row = |r: &Row| {
        Ok(Watch {
            minutes: r.get(0)?,
            aims: decode(r.get(1)?),
            task: r.get(2)?,
        })
    };
    Ok(c.prepare_cached(sql)?.query_row([goal], row).optional()?)
}
/// What done means from now on. None leaves it to the human, who sees when the tasks are over.
pub(super) fn set(tx: &Transaction, id: &str, watch: Option<&Watch>) -> Result<()> {
    let g = goal(tx, id)?;
    if g.watch.as_ref() == watch {
        return Ok(());
    }
    let Some(w) = watch else {
        if g.vision.is_empty() {
            return Err("A vision needs a definition of done".into());
        }
        tx.execute("DELETE FROM watches WHERE goal=?", [id])?;
        return event(tx, id, 0, "watch.ended", "Done when you say so");
    };
    w.check()?;
    if g.vision.is_empty() && w.aims.is_empty() {
        return Err("A vision needs a definition of done".into());
    }
    if g.isolate && g.base.is_empty() {
        return Err("This goal did not start on a branch, so Tyrant cannot follow your code. Check out a branch and create the goal again.".into());
    }
    // What the human said about an aim stays with it, and the rest is tested again.
    let old = g.watch.as_ref().map_or(vec![], |w| w.aims.clone());
    let kept = results(tx, id)?.into_iter().filter(|s| s.met);
    let kept = kept.filter_map(|s| {
        let aim = old.get(s.aim).filter(|a| a.taste)?;
        let aim = w.aims.iter().position(|a| a == aim)?;
        Some(Seen { aim, ..s })
    });
    let kept = json!(kept.collect::<Vec<_>>()).to_string();
    let sql = "INSERT OR REPLACE INTO watches(goal,minutes,aims,task,results) VALUES(?,?,?,?,?)";
    tx.execute(
        sql,
        params![id, w.minutes, json!(w.aims).to_string(), w.task, kept],
    )?;
    let aims = match w.aims.len() {
        1 => "1 aim".into(),
        n => format!("{n} aims"),
    };
    let text = match (w.minutes, w.aims.is_empty()) {
        (0, _) => format!("Done means {aims}"),
        (m, false) => format!("Kept alive: {aims}, tested every {}", every(m)),
        (m, true) => format!("The task comes again every {}", every(m)),
    };
    event(tx, id, 0, "watch.set", &text)
}
/// The aims that wait for the human, with their places.
pub(super) fn asks(c: &Connection, id: &str) -> Result<Vec<Value>> {
    let aims = of(c, id)?.unwrap_or_default().aims;
    let known = results(c, id)?;
    let open = |i: usize| !known.iter().any(|s| s.aim == i && s.met);
    let all = aims.iter().enumerate().filter(|(i, a)| a.taste && open(*i));
    Ok(all.map(|(i, a)| json!({"aim":i,"text":a.text})).collect())
}
fn results(c: &Connection, id: &str) -> Result<Vec<Seen>> {
    let sql = "SELECT results FROM watches WHERE goal=?";
    let text: Option<String> = c.query_row(sql, [id], |r| r.get(0)).optional()?;
    Ok(text.map(decode).unwrap_or_default())
}
/// The human merged. What was tested before that and cannot change by it is done.
pub(super) fn merged(tx: &Transaction, id: &str) -> Result<()> {
    let sql = "UPDATE watches SET (state,next)=(SELECT iif(ok,'holds',state),iif(ok,?2,0) FROM
        (SELECT minutes=0 AND NOT EXISTS(SELECT 1 FROM json_each(aims) WHERE value->>'live')
          AND tested!='' AND tested=(SELECT tip FROM goals WHERE id=?1) ok)) WHERE goal=?1";
    tx.execute(sql, params![id, NEVER])?;
    Ok(())
}
/// There is new work, or the human wants to know now. It starts from the beginning, also with what
/// the human said about it.
pub(super) fn again(tx: &Transaction, id: &str, next: i64, fresh: bool) -> Result<bool> {
    // One failure is enough to go on after the human looked at it.
    let sql = "UPDATE watches SET next=?2,rounds=0,state=iif(state='stuck' AND minutes>0,'doubt',''),
        results=iif(?3,(SELECT json_group_array(json(r.value)) FROM json_each(results) r
         WHERE NOT aims->('$['||(r.value->>'aim')||']')->>'taste'),results) WHERE goal=?1 AND (aims!='[]' OR NOT ?3)";
    Ok(tx.execute(sql, params![id, next, fresh])? > 0)
}
/// The human stopped the test itself.
pub(super) fn ended(tx: &Transaction, id: &str) -> Result<()> {
    let sql = "UPDATE watches SET state='stuck',next=?,text='You cancelled the test of its aims.' WHERE goal=?";
    tx.execute(sql, params![NEVER, id])?;
    Ok(())
}
/// How many tasks count against the limit: for a goal that never ends, those within a day.
pub(super) fn used(c: &Connection, id: &str, w: &Watch) -> Result<i64> {
    let since = if w.minutes > 0 { now() - DAY } else { 0 };
    let sql = "SELECT count(*) FROM tasks WHERE goal=? AND created>? AND state!='proposed'";
    Ok(c.query_row(sql, params![id, since], |r| r.get(0))?)
}
pub(super) fn due(c: &Connection, now: i64) -> Result<Vec<String>> {
    let sql = format!(
        "SELECT g.id FROM watches w JOIN goals g ON g.id=w.goal
         WHERE g.state='active' AND w.next<=? AND NOT {OPEN}"
    );
    collect(c, &sql, [now], |r| r.get(0))
}
/// The goals of a vision, for an agent that judges it or looks for more.
fn goals(c: &Connection, id: &str) -> Result<String> {
    let sql = "SELECT g.title,g.state,g.labels,coalesce(w.state,''),coalesce(w.aims,'[]')
        FROM goals g LEFT JOIN watches w ON w.goal=g.id WHERE g.vision=?1
        UNION ALL SELECT title,'discarded','[]','','[]' FROM discarded WHERE vision=?1";
    let row = |r: &Row| {
        let (title, state, labels): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let (found, aims): (String, String) = (r.get(3)?, r.get(4)?);
        let state = match (state.as_str(), found.as_str()) {
            ("done", _) | (_, "holds") => "reached",
            ("suggested", _) => "suggested, not started",
            ("discarded", _) => "discarded by the human",
            _ => "open",
        };
        let labels = decode::<Vec<String>>(labels).join(", ");
        let labels = if labels.is_empty() {
            labels
        } else {
            format!(" [{labels}]")
        };
        let aims: Vec<_> = decode::<Vec<Aim>>(aims).iter().map(Aim::name).collect();
        let done = clip(&aims.join("; "), 300);
        let done = if done.is_empty() {
            done
        } else {
            format!(" Done means: {done}")
        };
        Ok(format!("- {} ({state}){labels}{done}\n", line(&title)))
    };
    let mut rows = String::new();
    for row in collect(c, sql, [id], row)?.into_iter().rev() {
        if rows.len() + row.len() > 12_000 {
            break;
        }
        rows += &row
    }
    Ok(match rows.trim_end() {
        "" => "It has no goals yet.".into(),
        rows => format!("Its goals, the newest first:\n{}", quote(rows)),
    })
}
/// What an agent needs to judge whether a goal or a vision is done.
fn question(c: &Connection, id: &str, g: &Goal, w: &Watch) -> Result<String> {
    let kind = if g.vision.is_empty() {
        "vision"
    } else {
        "goal"
    };
    let mut rows = String::new();
    for (i, a) in w.aims.iter().enumerate() {
        if a.command.is_empty() && !a.taste {
            rows += &format!("{}. {}\n", i + 1, indent(&a.text).trim_start())
        }
    }
    let mut text = format!(
        "Find out whether this {kind} is done. These are its aims, written or approved by the human:\n\n{rows}\n{JUDGE}"
    );
    if g.vision.is_empty() {
        text += &format!("\n\n{}", goals(c, id)?)
    }
    if g.isolate && !g.vision.is_empty() {
        text += &format!(
            "\n\nYour folder has the work of its tasks. See it with: git diff {}...HEAD",
            g.base_commit
        )
    }
    let sql = "SELECT n,title,result FROM tasks WHERE goal=? AND kind='work' AND state='done' AND result!=''
        ORDER BY updated DESC LIMIT 30";
    let row = |r: &Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?));
    let mut size = 0;
    for (n, title, result) in collect::<(i64, String, String)>(c, sql, [id], row)? {
        let part = format!(
            "\n\nReport of task {n}, {}:\n{}",
            line(&title),
            quote(&clip(&result, 2000))
        );
        size += part.len();
        if size > 20_000 {
            break;
        }
        text += &part
    }
    Ok(text)
}
/// What an agent needs to close the gap.
fn gap(g: &Goal, w: &Watch, missed: &[&Seen], round: i64) -> String {
    let mut text = String::from("Not every aim of this goal is met yet.");
    for s in missed {
        let Some(a) = w.aims.get(s.aim) else { continue };
        let about = match (a.taste, a.command.is_empty()) {
            (true, _) => format!("The human says what is missing:\n\n{}", s.text),
            (_, true) => format!("An agent checked it and found:\n{}", quote(&s.text)),
            _ => format!(
                "This command has to pass:\n\n{}\n\nIt said:\n{}",
                indent(&a.command),
                quote(&s.text)
            ),
        };
        let name = if a.text.is_empty() {
            String::new()
        } else {
            format!(": {}", a.text)
        };
        text += &format!("\n\nAim {}{name}\n\n{about}", s.aim + 1)
    }
    if round > 1 {
        text += "\n\nAn earlier task tried to solve this, and it was not enough. Its result is above. Find out why."
    }
    text += if g.write {
        "\n\nFind the cause and do what is missing. Leave the aims that are met as they are, and do not weaken a command or what it tests."
    } else {
        "\n\nFind the cause. Do what you can without editing files, and say what else would help."
    };
    text
}
/// Take note of a test, and start work if there is a reason.
pub(super) fn settle(tx: &Transaction, id: &str, found: &Found) -> Result<()> {
    let g = goal(tx, id)?;
    let Some(w) = &g.watch else { return Ok(()) };
    let sql = "SELECT w.state,rounds,last,g.tip,isolate AND tip!='' AND tip!=merged,seen
        FROM watches w JOIN goals g ON g.id=w.goal WHERE goal=?";
    type Known = (String, i64, i64, String, bool, i64);
    let (was, rounds, last, tip, unmerged, seen): Known = tx.query_row(sql, [id], |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
        ))
    })?;
    let vision = g.vision.is_empty();
    let at = now();
    let later = if w.minutes > 0 {
        at + w.minutes * 60_000
    } else {
        NEVER
    };
    let note = |state: &str, next: i64, rounds: i64, text: &str| {
        let sql = "UPDATE watches SET state=?,next=?,rounds=?,text=?,at=? WHERE goal=?";
        tx.execute(sql, params![state, next, rounds, text, at, id])
    };
    let stuck = |text: &str| -> Result<()> {
        note("stuck", later, rounds, text)?;
        match was.as_str() {
            "stuck" => Ok(()),
            _ => event(tx, id, 0, "watch.stuck", clip(text, 300).as_str()),
        }
    };
    let add = |kind: &str, title: &str, brief: String| -> Result<i64> {
        // What the last one found is part of the prompt.
        let sql = "SELECT EXISTS(SELECT 1 FROM tasks WHERE goal=? AND n=? AND state='done')";
        let before: bool = tx.query_row(sql, params![id, last], |r| r.get(0))?;
        let t = NewTask {
            title: title.into(),
            brief,
            after: (before && kind != "judge")
                .then_some(last)
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let n = insert(tx, id, kind, "todo", 0, &t)?;
        let sql = "UPDATE tasks SET origin='watch' WHERE goal=? AND n=?";
        tx.execute(sql, params![id, n])?;
        event(tx, id, n, "task.added", title)?;
        Ok(n)
    };
    let begin = |kind: &str, title: &str, brief: String| -> Result<()> {
        let n = add(kind, title, brief)?;
        tx.execute("UPDATE watches SET last=? WHERE goal=?", params![n, id])?;
        Ok(())
    };
    let full = used(tx, id, w)? >= g.budget;
    let within = if w.minutes > 0 { " within a day" } else { "" };
    let limit = format!(
        "This goal reached its limit of {}{within}.",
        count_tasks(g.budget)
    );
    // What is known about each aim by now.
    let mut all = results(tx, id)?;
    let taste = |aim: usize| w.aims.get(aim).is_some_and(|a| a.taste);
    let by = match found {
        Found::Unmerged => {
            let wait = if w.minutes > 0 {
                w.minutes.min(MERGED)
            } else {
                MERGED
            };
            note("merge", at + wait * 60_000, rounds, "")?;
            return Ok(());
        }
        Found::Error(e) => return stuck(&format!("Tyrant could not test it. {e}")),
        Found::Tested(_) if w.aims.is_empty() => {
            if full {
                return stuck(&limit);
            }
            note("", later, 0, "")?;
            let title = line(w.task.lines().next().unwrap_or(""));
            let text = format!(
                "{}\n\nAn agent gets this task every {}. If an earlier result is above, say what changed since. If nothing needs to be done, say so in one sentence.",
                w.task,
                every(w.minutes)
            );
            return begin("work", &clip(&title, 100), text);
        }
        Found::Tested(new) => {
            all.retain(|s| taste(s.aim));
            new
        }
        Found::Judged(new) | Found::Answered(new) => {
            all.retain(|s| new.iter().all(|n| n.aim != s.aim));
            new
        }
    };
    all.extend(by.iter().cloned());
    all.sort_by_key(|s| s.aim);
    let sql = "UPDATE watches SET results=? WHERE goal=?";
    tx.execute(sql, params![json!(all).to_string(), id])?;
    let missed: Vec<_> = by.iter().filter(|s| !s.met).collect();
    if missed.is_empty() {
        let words = w.aims.iter().any(|a| a.command.is_empty() && !a.taste);
        if matches!(found, Found::Tested(_)) && words {
            if full {
                return stuck(&limit);
            }
            note(&was, 0, rounds, "")?;
            let n = add("judge", "Is it done?", question(tx, id, &g, w)?)?;
            tx.execute("UPDATE watches SET judge=? WHERE goal=?", params![n, id])?;
            return Ok(());
        }
        if (0..w.aims.len()).any(|i| taste(i) && !all.iter().any(|s| s.aim == i && s.met)) {
            note("ask", NEVER, rounds, "")?;
            return event(tx, id, 0, "watch.asked", "All that can be verified is true");
        }
        if unmerged {
            note("merge", at + MERGED * 60_000, 0, "")?;
            let sql = "UPDATE watches SET tested=? WHERE goal=?";
            tx.execute(sql, params![tip, id])?;
        } else {
            note("holds", later, 0, "")?;
        }
        if matches!(was.as_str(), "holds" | "merge") {
            return Ok(());
        }
        return if w.minutes == 0 {
            event(tx, id, 0, "goal.finished", "All aims are met")
        } else if matches!(was.as_str(), "fails" | "stuck") || rounds > 0 {
            event(tx, id, 0, "watch.holds", "All aims are met again")
        } else {
            event(tx, id, 0, "watch.holds", "All aims are met")
        };
    }
    let row = |s: &&Seen| {
        format!(
            "{}: {}",
            w.aims
                .get(s.aim)
                .map_or(String::new(), |a| clip(&a.name(), 120)),
            s.text
        )
    };
    let text = clip(&missed.iter().map(row).collect::<Vec<_>>().join("\n"), 2000);
    let human = matches!(found, Found::Answered(_));
    // Their answer is a new beginning.
    let rounds = if human { 0 } else { rounds };
    let commands = matches!(found, Found::Tested(_));
    let most = if g.write || !commands { ROUNDS } else { 1 };
    if was == "stuck" && !human {
        // Work starts again once it passed, or the human says so.
        note("stuck", later, rounds, &text)?;
    } else if commands && w.minutes > 0 && was != "doubt" {
        let next = at + AGAIN.min(w.minutes * 60_000);
        note("doubt", next, rounds, &text)?;
    } else if full {
        stuck(&limit)?
    } else if vision {
        let met: i64 = tx.query_row(MET, [id], |r| r.get(0))?;
        if rounds > 0 && met <= seen {
            return stuck(&format!(
                "None of its goals was reached since the last look. {text}"
            ));
        }
        note("fails", 0, rounds + 1, &text)?;
        tx.execute("UPDATE watches SET seen=? WHERE goal=?", params![met, id])?;
        let lead = gap(&g, w, &missed, 1);
        let lead = lead.rsplit_once("\n\n").map_or("", |(lead, _)| lead);
        let lead = lead.replacen("this goal", "this vision", 1);
        let brief = format!("{lead}\n\n{}\n\n{DISCOVER}", goals(tx, id)?);
        begin("discover", "Find the next goals", brief)?
    } else if rounds >= most {
        stuck(&text)?
    } else {
        // The next test comes as soon as the work is over.
        note("fails", 0, rounds + 1, &text)?;
        event(tx, id, 0, "watch.fails", "Not every aim is met")?;
        let first = missed
            .first()
            .and_then(|s| w.aims.get(s.aim))
            .map_or(String::new(), Aim::name);
        let verb = if g.write || !commands {
            "Reach"
        } else {
            "Find out why it fails"
        };
        let more = if missed.len() > 1 {
            format!(" and {} more", missed.len() - 1)
        } else {
            String::new()
        };
        let title = format!("{verb}: {}{more}", clip(&first, 90));
        begin("work", &title, gap(&g, w, &missed, rounds + 1))?
    }
    Ok(())
}
/// An agent judged, or looked for goals. Its answer only counts for the definition it was about.
pub(super) fn answered(tx: &Transaction, id: &str, t: &Task, r: &Report) -> Result<()> {
    let w = goal(tx, id)?.watch.unwrap_or_default();
    // Each aim that the agent was asked about, with what it said. None without an answer.
    let seen = match (t.kind.as_str(), verdict(&r.verdict)) {
        ("judge", None) if r.aims.is_empty() => None,
        ("judge", whole) => {
            let asked = w.aims.iter().enumerate();
            let asked = asked.filter(|(_, a)| a.command.is_empty() && !a.taste);
            let one = |(aim, _): (usize, &Aim)| {
                let said = r.aims.iter().find(|s| s.aim == aim + 1);
                match (said, whole) {
                    (Some(s), _) => Seen { aim, ..s.clone() },
                    (_, Some(met)) if r.aims.is_empty() => Seen {
                        aim,
                        met,
                        text: r.summary.clone(),
                    },
                    _ => Seen {
                        aim,
                        met: false,
                        text: "The agent did not say whether this is met.".into(),
                    },
                }
            };
            Some(asked.map(one).collect::<Vec<_>>())
        }
        _ => (r.status == Status::Done).then(Vec::new),
    };
    let sql = "UPDATE tasks SET result=? WHERE goal=? AND n=?";
    tx.execute(sql, params![r.summary, id, t.n])?;
    let Some(seen) = seen else {
        let why = if r.summary.is_empty() {
            NO_VERDICT
        } else {
            &r.summary
        };
        return fail(tx, id, t, "failed", why);
    };
    scores::note(tx, id, t, "passed")?;
    shift(tx, id, t.n, "done")?;
    event(
        tx,
        id,
        t.n,
        "task.done",
        &format!("{}: {}", t.title, r.summary),
    )?;
    let sql = "SELECT EXISTS(SELECT 1 FROM watches WHERE goal=? AND ?=iif(?,judge,last))";
    let judge = t.kind == "judge";
    if !tx.query_row(sql, params![id, t.n, judge], |r| r.get(0))? {
        return Ok(());
    }
    if judge {
        return settle(tx, id, &Found::Judged(seen));
    }
    if visions::suggest(tx, id, &r.goals, t.n)? == 0 {
        tx.execute(
            "UPDATE watches SET state='stuck',text=?,next=? WHERE goal=?",
            params![
                clip(
                    &format!("No agent found another goal for it. {}", r.summary),
                    1500
                ),
                NEVER,
                id
            ],
        )?;
        event(tx, id, 0, "watch.stuck", "No more goals found")?
    }
    Ok(())
}

impl Store {
    /// The test of this goal that is due now.
    pub fn look(&self, id: &str) -> Result<Option<Look>> {
        let db = self.db.lock().unwrap();
        let sql = format!(
            "SELECT tip='' OR tip=merged,tip!='' AND tip=tested FROM watches w JOIN goals g ON g.id=w.goal
             WHERE g.id=? AND g.state='active' AND w.next<=? AND NOT {OPEN}"
        );
        let found = db.query_row(&sql, params![id, now()], |r| Ok((r.get(0)?, r.get(1)?)));
        let Some((empty, tested)) = found.optional()? else {
            return Ok(None);
        };
        let g = goal(&db, id)?;
        Ok(g.watch.clone().map(|watch| Look {
            watch,
            trees: self.trees(id, &g),
            isolate: g.isolate,
            base: g.base,
            empty,
            tested,
        }))
    }
    /// Whether its answer still matters.
    pub fn looks(&self, l: &Look) -> bool {
        let same = |now: Option<Look>| now.is_some_and(|now| now.watch == l.watch);
        self.look(&l.trees.goal).is_ok_and(same)
    }
    /// The goal goes on from this commit of the human's branch, which has all of its work.
    pub fn renewed(&self, id: &str, commit: &str) -> Result<()> {
        self.write(|tx| {
            merged(tx, id)?;
            let sql = "UPDATE goals SET base_commit=?,tip='',merged='' WHERE id=?";
            tx.execute(sql, params![commit, id])?;
            Ok(())
        })
    }
    /// Test it now, and if the human was asked, try again. A vision also looks for more goals while
    /// others are open.
    pub fn look_now(&self, id: &str) -> Result<()> {
        self.write(|tx| {
            let vision = goal(tx, id)?.vision.is_empty();
            match again(tx, id, if vision { -1 } else { 0 }, false)? {
                true => Ok(()),
                false => Err("This goal is done when you say so".into()),
            }
        })
    }
    pub fn looked(&self, l: &Look, found: &Found) -> Result<()> {
        if !self.looks(l) {
            return Ok(());
        }
        self.write(|tx| settle(tx, &l.trees.goal, found))
    }
    /// The human's answer about the aims of taste: what is `missing` from which. The others are met.
    pub fn confirm(&self, id: &str, missing: &[Seen]) -> Result<()> {
        self.write(|tx| {
            let sql = "SELECT EXISTS(SELECT 1 FROM watches WHERE goal=? AND state='ask')";
            if !tx.query_row(sql, [id], |r| r.get::<_, bool>(0))? {
                return Err(STALE.into());
            }
            let w = goal(tx, id)?.watch.unwrap_or_default();
            let known = results(tx, id)?;
            let asks = |i: &usize| w.aims[*i].taste && !known.iter().any(|s| s.aim == *i && s.met);
            let all: Vec<_> = (0..w.aims.len()).filter(asks).collect();
            if missing.iter().any(|m| !all.contains(&m.aim)) {
                return Err(STALE.into());
            }
            let one = |aim: usize| {
                let said = missing.iter().find(|m| m.aim == aim);
                said.cloned().unwrap_or(Seen {
                    aim,
                    met: true,
                    text: String::new(),
                })
            };
            settle(tx, id, &Found::Answered(all.into_iter().map(one).collect()))
        })
    }
    /// The tasks of goals that never end which were over this many days ago.
    pub fn bygone(&self, days: i64) -> Result<HashMap<String, (Trees, HashSet<i64>)>> {
        let sql =
            "SELECT goal,n FROM tasks WHERE goal IN (SELECT goal FROM watches WHERE minutes>0)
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

    fn aim(text: &str, command: &str, taste: bool) -> Aim {
        Aim {
            text: text.into(),
            command: command.into(),
            taste,
            live: false,
        }
    }
    fn setup(write: bool, probe: &str, task: &str) -> (Store, String) {
        let aims = [probe].into_iter().filter(|p| !p.is_empty());
        let aims = aims.map(|p| aim("", p, false)).collect();
        begin(write, 60, aims, task)
    }
    fn begin(write: bool, minutes: i64, aims: Vec<Aim>, task: &str) -> (Store, String) {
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
                minutes,
                aims,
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
        let text = "Exit 3. It is red".into();
        let aim = 0;
        look(
            s,
            id,
            Found::Tested(vec![Seen {
                aim,
                met: false,
                text,
            }]),
        )
    }
    fn pass(s: &Store, id: &str) {
        let (aim, met) = (0, true);
        look(
            s,
            id,
            Found::Tested(vec![Seen {
                aim,
                met,
                ..Default::default()
            }]),
        )
    }
    /// Nothing that a command could test.
    fn none() -> Found {
        Found::Tested(vec![])
    }
    fn work(s: &Store, id: &str) -> Task {
        run(s, id, json!({"status":"done","summary":"I tried"})).0
    }
    fn run(s: &Store, id: &str, report: Value) -> (Task, String) {
        let start = s.start(id).unwrap().expect("nothing to start");
        let t = task(&s.db.lock().unwrap(), id, start.n).unwrap();
        let end = Outcome {
            text: format!("```tyrant\n{report}\n```"),
            ok: true,
            ..Default::default()
        };
        s.finalize(id, start.n, &end).unwrap();
        (t, start.spec["prompt"].as_str().unwrap().into())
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
            pass(&s, &id)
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
        pass(&s, &id);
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
            assert!(t.brief.contains("    make check") && t.brief.contains("> Exit 3. It is red"));
            assert_eq!(t.after, if round == 1 { vec![] } else { vec![round - 1] });
            assert_eq!(t.brief.contains("An earlier task tried"), round > 1);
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
        pass(&s, &id);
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
        pass(&s, &id);
        assert!(cards(&s).is_empty());
        look(&s, &id, Found::Error("No branch".into()));
        assert!(cards(&s)[0]["text"].as_str().unwrap().contains("No branch"));
    }
    #[test]
    fn an_agent_looks_where_there_is_no_command() {
        let (s, id) = setup(false, "", "Read the new issues\nand sort them.");
        look(&s, &id, none());
        let t = work(&s, &id);
        assert_eq!(t.title, "Read the new issues");
        assert!(s.look(&id).unwrap().is_none() && cards(&s).is_empty());
        look(&s, &id, none());
        assert_eq!(work(&s, &id).after, [1]);
        // The limit is for a day.
        let edit = |budget| Edit {
            budget: Some(budget),
            ..Default::default()
        };
        s.update(&id, &edit(2)).unwrap();
        look(&s, &id, none());
        assert!(
            cards(&s)[0]["text"]
                .as_str()
                .unwrap()
                .contains("limit of 2 tasks within a day")
        );
        let old = "UPDATE tasks SET created=created-?";
        s.db.lock().unwrap().execute(old, [DAY + 1]).unwrap();
        look(&s, &id, none());
        assert_eq!((total(&s, &id), cards(&s).len()), (3, 0));
    }
    #[test]
    fn a_late_answer_changes_nothing() {
        let (s, id) = setup(true, "make check", "");
        let l = s.look(&id).unwrap().unwrap();
        let edit = Edit {
            watch: Some(Some(Watch {
                aims: vec![aim("", "make other", false)],
                ..l.watch.clone()
            })),
            ..Default::default()
        };
        s.update(&id, &edit).unwrap();
        let met = Seen {
            met: true,
            ..Default::default()
        };
        s.looked(&l, &Found::Tested(vec![met])).unwrap();
        assert_eq!(watch(&s, &id)["state"], "");
        // The same settings again are no change.
        pass(&s, &id);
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
    fn aims_are_tested_the_cheapest_first() {
        let all = vec![
            aim("The tests pass", "make test", false),
            aim("A new user\n## gets it", "", false),
            aim("It feels calm", "", true),
        ];
        let (s, id) = begin(true, 0, all, "");
        pass(&s, &id);
        // An agent looks only where no command can.
        let no = json!({"status":"done","summary":"No.","aims":[{"aim":2,"met":false,"proof":"No guide"}]});
        let (t, prompt) = run(&s, &id, no);
        assert_eq!((t.kind.as_str(), cards(&s).len()), ("judge", 0));
        assert!(t.brief.contains("2. A new user\n    ## gets it") && !t.brief.contains("calm"));
        assert!(prompt.contains("## The goal is done when\n\n1. The tests pass"));
        assert!(prompt.contains("3. It feels calm\n   The human judges this."));
        let t = work(&s, &id);
        assert!(t.title.starts_with("Reach: A new user") && t.brief.contains("> No guide"));
        pass(&s, &id);
        // An aim that it says nothing about is not met.
        run(
            &s,
            &id,
            json!({"status":"done","summary":"Fine.","aims":[{"aim":1,"met":true}]}),
        );
        assert!(work(&s, &id).brief.contains("did not say whether"));
        pass(&s, &id);
        run(
            &s,
            &id,
            json!({"status":"done","summary":"Yes.","aims":[{"aim":2,"met":true,"proof":"Read it"}]}),
        );
        // All that can be verified is true, so now it is a matter of taste.
        let card = &cards(&s)[0];
        assert_eq!(
            (&card["kind"], &card["asks"]),
            (&json!("taste"), &json!([{"aim":2,"text":"It feels calm"}]))
        );
        let missing = |aim, text: &str| Seen {
            aim,
            met: false,
            text: text.into(),
        };
        assert!(s.confirm(&id, &[missing(0, "x")]).is_err());
        s.confirm(&id, &[missing(2, "Too loud")]).unwrap();
        assert!(s.confirm(&id, &[]).is_err());
        assert!(
            work(&s, &id)
                .brief
                .contains("says what is missing:\n\nToo loud")
        );
        pass(&s, &id);
        run(
            &s,
            &id,
            json!({"status":"done","verdict":"pass","summary":"Yes."}),
        );
        s.confirm(&id, &[]).unwrap();
        let w = watch(&s, &id);
        assert_eq!(
            (&w["state"], w["results"].as_array().unwrap().len()),
            (&json!("holds"), 3)
        );
        assert_eq!(cards(&s)[0]["kind"], "finished");
        assert!(s.chores().unwrap().is_empty());
        // More work makes it open again.
        let more = NewTask {
            title: "More".into(),
            ..Default::default()
        };
        s.add_task(&id, &more, "", false).unwrap();
        assert!(cards(&s).is_empty());
        work(&s, &id);
        assert_eq!(s.chores().unwrap(), vec![id.clone()]);
    }
    #[test]
    fn a_test_that_is_cancelled_does_not_come_back() {
        let (s, id) = begin(false, 0, vec![aim("Known", "", false)], "");
        look(&s, &id, none());
        s.settle(&id, Which::One(1), "cancel", "", None, false)
            .unwrap();
        assert!(s.chores().unwrap().is_empty());
        assert_eq!(cards(&s)[0]["kind"], "watch");
        s.look_now(&id).unwrap();
        // Without an answer it is tried again, and then the human is asked.
        look(&s, &id, none());
        for _ in 0..8 {
            if s.queue().unwrap().is_empty() {
                break;
            }
            run(&s, &id, json!({"status":"done"}));
        }
        assert!(
            cards(&s)[0]["text"]
                .as_str()
                .unwrap()
                .contains("could not test")
        );
    }
    #[test]
    fn settings_make_sense() {
        let w = |minutes, aims: &[Aim], task: &str| {
            let (aims, task) = (aims.to_vec(), task.into());
            Watch {
                minutes,
                aims,
                task,
            }
            .check()
        };
        let (command, words, taste) =
            (aim("", "a", false), aim("a", "", false), aim("a", "", true));
        for good in [
            w(1, std::slice::from_ref(&command), ""),
            w(0, &[command.clone(), words.clone(), taste.clone()], ""),
            w(1, &[command.clone(), taste.clone()], ""),
            w(LEAST, &[], "a"),
            w(LEAST, std::slice::from_ref(&words), ""),
        ] {
            good.unwrap()
        }
        for bad in [
            w(5, &[], "a"),
            w(5, std::slice::from_ref(&words), ""),
            w(60, &[], ""),
            w(0, &[], "a"),
            w(60, std::slice::from_ref(&taste), ""),
            w(60, std::slice::from_ref(&command), "a"),
            w(0, &[aim("", "", false)], ""),
            w(0, &[aim("", "a", true)], ""),
            w(0, &vec![words; AIMS + 1], ""),
            w(MOST + 1, &[command], ""),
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
