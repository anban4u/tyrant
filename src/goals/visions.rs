//! A vision is a goal of a higher level: it has a definition of done as well, and its tasks find the
//! goals that lead there. What an agent finds waits for the human. Labels group the goals of a vision.
use super::*;

/// How many suggestions of one vision may wait.
const OPEN: i64 = 8;
const LABELS: usize = 8;
/// Between the brief of a suggestion and the reason for it.
pub(super) const WHY: &str = "\n\nWhy: ";
/// A goal that an agent found.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub title: String,
    pub brief: String,
    pub done: Watch,
    pub labels: Vec<String>,
    pub write: bool,
}
/// Those in a report that say when they are done.
pub(super) fn parse(v: &Value) -> Vec<Found> {
    let st = |v: &Value, size| clip(v.as_str().unwrap_or("").trim(), size);
    let aim = |v: &Value| {
        let words = if v.is_string() { v } else { &v["aim"] };
        let command = st(&v["command"], 2000);
        Aim {
            text: st(words, 1000),
            taste: v["taste"] == true && command.is_empty(),
            command,
            live: false,
        }
    };
    let one = |v: &Value| {
        let done = &v["done"];
        let mut brief = st(&v["brief"], 6000);
        // What the human reads first, and below the first heading what only agents need.
        let told = [("**Today:** ", "today"), ("**Afterwards:** ", "after")];
        for (name, key) in told.iter().rev() {
            let text = st(&v[*key], 1000);
            if !text.is_empty() {
                brief = format!("{name}{text}\n\n{brief}").trim().into()
            }
        }
        for (name, key) in [("What to do", "steps"), ("What to leave alone", "avoid")] {
            let all = strings(&v[key], 20, 1000);
            if !all.is_empty() {
                let all: Vec<_> = all.iter().map(|s| format!("- {}", line(s))).collect();
                brief = format!("{brief}\n\n## {name}\n\n{}", all.join("\n"))
                    .trim()
                    .into()
            }
        }
        let single = [done.clone()];
        let aims = done.as_array().map_or(&single[..], |all| all);
        let why = st(&v["why"], 600);
        if !why.is_empty() {
            brief = format!("{brief}{WHY}{why}").trim().into()
        }
        let found = Found {
            title: line(&st(&v["title"], 160)),
            brief,
            done: Watch {
                aims: aims.iter().map(aim).take(6).collect(),
                ..Default::default()
            },
            labels: labels(&strings(&v["labels"], LABELS, 40)),
            write: v["write"] == true,
        };
        (!found.title.is_empty() && found.done.check().is_ok()).then_some(found)
    };
    let all = v.as_array().into_iter().flatten();
    all.filter_map(one).take(5).collect()
}
/// Each on one line and only once. Large and small letters are the same.
pub fn labels(all: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let all = all.iter().map(|l| clip(&line(&l.replace(',', " ")), 40));
    all.filter(|l| !l.is_empty() && seen.insert(l.to_lowercase()))
        .take(LABELS)
        .collect()
}
/// What a goal leads to has to be a vision, and not another goal.
pub(super) fn check(c: &Connection, vision: &str) -> Result<()> {
    if vision.is_empty() {
        return Err(HOMELESS.into());
    }
    match goal(c, vision) {
        Ok(v) if v.vision.is_empty() => Ok(()),
        _ => Err("Unknown vision".into()),
    }
}
/// Suggest goals for a vision, as task `n` of it or of one of its goals found them. Returns how many
/// are new.
pub(super) fn suggest(tx: &Transaction, from: &str, all: &[Found], n: i64) -> Result<usize> {
    let g = goal(tx, from)?;
    let own = g.vision.is_empty();
    let vision = if own { from } else { &g.vision };
    if all.is_empty() {
        return Ok(0);
    }
    let v = goal(tx, vision)?;
    let mut count = 0;
    for f in all {
        let sql = "SELECT (SELECT count(*) FROM goals WHERE vision=?1 AND state='suggested')>=?3
            OR EXISTS(SELECT 1 FROM goals WHERE vision=?1 AND title=?2 COLLATE NOCASE)
            OR EXISTS(SELECT 1 FROM discarded WHERE vision=?1 AND title=?2 COLLATE NOCASE)
            OR (SELECT count(*) FROM goals WHERE state='suggested')>=?4";
        let row = params![vision, f.title, OPEN, MAX_SUGGESTED];
        if tx.query_row(sql, row, |r| r.get(0))? {
            continue;
        }
        let by = if own {
            "the vision".into()
        } else {
            format!("task {n} of “{}”", clip(&line(&g.title), 60))
        };
        let new = Goal {
            title: f.title.clone(),
            brief: f.brief.clone(),
            cwd: v.cwd.clone(),
            write: f.write,
            max_agents: v.max_agents.min(SUGGESTED_AGENTS),
            review: v.review,
            runners: v.runners.clone(),
            check: v.check.clone(),
            budget: 200,
            suggested: true,
            by,
            vision: vision.into(),
            labels: f.labels.clone(),
            watch: Some(f.done.clone()),
            ..Default::default()
        };
        let place = tree::Place {
            folder: v.folder.clone(),
            branch: v.base.clone(),
            commit: v.base_commit.clone(),
        };
        let isolate = f.write && !v.base_commit.is_empty();
        let tasks = [NewTask {
            title: f.title.clone(),
            brief: "Reach the definition of done of this goal. If that is more than one sitting, do the first part and propose the others as tasks.".into(),
            ..Default::default()
        }];
        let id = random_id()?[..8].to_owned();
        create(tx, &id, &new, isolate, &place, false, &tasks, None)?;
        count += 1
    }
    if count > 0 {
        let s = if count == 1 { "goal" } else { "goals" };
        event(
            tx,
            from,
            n,
            "goals.found",
            &format!("{count} {s} suggested"),
        )?
    }
    Ok(count)
}
/// What an agent is told about the vision that its goal serves.
pub(super) fn section(c: &Connection, g: &Goal) -> Result<String> {
    if g.vision.is_empty() {
        return Ok(String::new());
    }
    let v = goal(c, &g.vision)?;
    let done = v.watch.map(|w| w.section()).unwrap_or_default();
    Ok(format!(
        "{}\n\n{}\n\nIt is reached when:\n\n{}\n\nIf you find work that serves it but not your goal, do not do it. Add it to your report as \"goals\":[{{\"title\":\"...\",\"why\":\"how it serves the vision, in one sentence\",\"today\":\"what goes wrong or is missing\",\"after\":\"what the human can do then\",\"steps\":[\"what agents have to do\"],\"done\":[{{\"aim\":\"how to tell that it is done\"}}]}}]. The human decides about it: use everyday words and short sentences, and keep names of files and functions to \"steps\".",
        line(&v.title),
        clip(&v.brief, 4000),
        done
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(title: &str) -> Goal {
        Goal {
            title: title.into(),
            cwd: "/work".into(),
            max_agents: 2,
            budget: 200,
            runners: vec![Runner {
                agent: "Codex".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }
    fn words(text: &str) -> Option<Watch> {
        Some(Watch {
            aims: vec![Aim {
                text: text.into(),
                ..Default::default()
            }],
            ..Default::default()
        })
    }
    fn setup() -> (Store, String) {
        let s = Store::init(Connection::open_in_memory().unwrap(), "/trees".into(), 10).unwrap();
        let v = Goal {
            brief: "People trust it.".into(),
            watch: words("Ten people use it every week."),
            ..goal("A tool people love")
        };
        let id = s.create_with(&v, None, false, &[], None).unwrap();
        (s, id)
    }
    /// The test of a goal is due, and an agent gets it.
    fn look(s: &Store, id: &str) {
        let l = s.look(id).unwrap().expect("not due");
        s.looked(&l, &super::super::Found::Tested(vec![])).unwrap()
    }
    fn run(s: &Store, id: &str, v: Value) -> (Task, String) {
        let start = s.start(id).unwrap().expect("nothing to start");
        let t = task(&s.db.lock().unwrap(), id, start.n).unwrap();
        let end = Outcome {
            text: format!("```tyrant\n{v}\n```"),
            ok: true,
            ..Default::default()
        };
        s.finalize(id, start.n, &end).unwrap();
        (t, start.spec["prompt"].as_str().unwrap().into())
    }
    fn no(why: &str) -> Value {
        json!({"status":"done","verdict":"fail","summary":why})
    }
    fn yes() -> Value {
        json!({"status":"done","verdict":"pass","summary":"Seen."})
    }
    fn overview(s: &Store) -> Value {
        s.overview(8, None).unwrap()
    }
    fn cards(s: &Store, kind: &str) -> Vec<Value> {
        let v = overview(s);
        let all = [&v["inbox"], &v["suggested"]];
        let all = all.iter().flat_map(|l| l.as_array().unwrap());
        all.filter(|i| i["kind"] == kind).cloned().collect()
    }

    #[test]
    fn a_vision_finds_goals_until_it_is_reached() {
        let (s, v) = setup();
        look(&s, &v);
        let (t, prompt) = run(&s, &v, no("Nobody uses it."));
        assert_eq!(t.kind, "judge");
        assert!(
            prompt.contains("1. Ten people use it every week.")
                && prompt.contains("It has no goals yet.")
        );
        let found = json!({"status":"done","summary":"Two things.","goals":[
            {"title":"Fast start","brief":"Cut the setup.","done":[{"aim":"It starts fast","command":"make fast"},{"aim":"It feels light","taste":true}],"why":"People leave.","labels":["First use","first USE"],"write":true},
            {"title":"No done"},
            {"title":"Clear docs","done":"A new person gets through them."}]});
        let (t, prompt) = run(&s, &v, found);
        assert_eq!(t.kind, "discover");
        assert!(prompt.contains("> Nobody uses it."));
        let all = cards(&s, "goal");
        assert_eq!(all.len(), 2);
        assert_eq!(
            (&all[0]["vision"], &all[0]["visionTitle"]),
            (&json!(v), &json!("A tool people love"))
        );
        // Nothing of it runs, and the vision waits for what the human decides.
        assert!(s.queue().unwrap().is_empty() && s.chores().unwrap().is_empty());
        let goals = overview(&s)["goals"].clone();
        let id = |title: &str| {
            let mut all = goals.as_array().unwrap().iter();
            all.find(|g| g["title"] == title).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let (fast, docs) = (id("Fast start"), id("Clear docs"));
        assert_eq!(
            s.detail(&fast).unwrap()["goal"]["labels"],
            json!(["First use"])
        );
        s.discard(&fast).unwrap();
        s.set_state(&docs, "active", false).unwrap();
        // The goal knows what it serves, and may find more.
        let more = json!({"status":"done","summary":"Written.","goals":[{"title":"Translate them","done":"In French."},{"title":"fast START","done":"x"}]});
        let (_, prompt) = run(&s, &docs, more);
        assert!(
            prompt.contains("People trust it.")
                && prompt.contains("A new person gets through them.")
        );
        assert_eq!(cards(&s, "goal").len(), 1);
        assert_eq!(s.chores().unwrap(), vec![docs.clone()]);
        look(&s, &docs);
        run(&s, &docs, yes());
        assert!(
            cards(&s, "finished")
                .iter()
                .any(|i| i["goal"] == json!(docs))
        );
        s.discard(&id_of(&s, "Translate them")).unwrap();
        // A goal was reached, so it is worth another look.
        look(&s, &v);
        run(&s, &v, no("Three people use it."));
        let (_, prompt) = run(&s, &v, json!({"status":"done","summary":"Nothing."}));
        assert!(
            prompt.contains("> - Clear docs (reached)")
                && prompt.contains("Fast start (discarded by the human)")
        );
        assert!(
            cards(&s, "watch")[0]["text"]
                .as_str()
                .unwrap()
                .contains("No agent found another goal")
        );
        s.look_now(&v).unwrap();
        look(&s, &v);
        run(&s, &v, yes());
        assert_eq!(
            cards(&s, "finished")
                .iter()
                .filter(|i| i["goal"] == json!(v))
                .count(),
            1
        );
    }
    fn id_of(s: &Store, title: &str) -> String {
        let goals = overview(s)["goals"].clone();
        let mut all = goals.as_array().unwrap().iter();
        all.find(|g| g["title"] == title).unwrap()["id"]
            .as_str()
            .unwrap()
            .into()
    }
    #[test]
    fn a_vision_without_progress_asks_the_human() {
        let (s, v) = setup();
        look(&s, &v);
        run(&s, &v, no("Not yet."));
        run(
            &s,
            &v,
            json!({"status":"done","summary":"One.","goals":[{"title":"A","done":"b"}]}),
        );
        s.discard(&id_of(&s, "A")).unwrap();
        look(&s, &v);
        run(&s, &v, no("Not yet."));
        assert!(s.start(&v).unwrap().is_none());
        assert!(
            cards(&s, "watch")[0]["text"]
                .as_str()
                .unwrap()
                .starts_with("None of its goals")
        );
        // A goal of the human gets it going again.
        let g = Goal {
            vision: v.clone(),
            watch: words("c"),
            ..goal("Mine")
        };
        let mine = s.create(&g, None, false, &[]).unwrap();
        assert!(cards(&s, "watch").is_empty() && s.look(&v).unwrap().is_none());
        // More goals can be looked for while it is open.
        s.look_now(&v).unwrap();
        assert!(s.look(&v).unwrap().is_some());
        s.set_state(&mine, "done", false).unwrap();
    }
    #[test]
    fn a_suggestion_says_first_what_the_human_needs() {
        let found = parse(&json!([
            {"title":"T","why":"It helps.","today":"It is slow.","after":"It is fast.","steps":["Change `a.rs`","Two\nlines"],"avoid":["b.rs"],"done":"x"},
            {"title":"Old","brief":"Do it.","why":"So.","done":"x"}]));
        assert_eq!(
            found[0].brief,
            "**Today:** It is slow.\n\n**Afterwards:** It is fast.\n\n## What to do\n\n- Change `a.rs`\n- Two lines\n\n## What to leave alone\n\n- b.rs\n\nWhy: It helps."
        );
        assert_eq!(found[1].brief, "Do it.\n\nWhy: So.");
    }
    #[test]
    fn visions_have_rules() {
        let (s, v) = setup();
        let add = |g: &Goal, tasks: &[NewTask]| s.create_with(g, None, false, tasks, None);
        // Nothing but a definition of done makes a vision, and only the human has any.
        let one = Goal {
            watch: words("x"),
            ..goal("One more")
        };
        let task = NewTask {
            title: "t".into(),
            ..Default::default()
        };
        assert!(add(&goal("No definition"), &[]).is_err() && add(&one, &[task]).is_err());
        for change in [
            |g: &mut Goal| g.suggested = true,
            |g: &mut Goal| g.write = true,
        ] {
            let mut g = one.clone();
            change(&mut g);
            assert_eq!(add(&g, &[]).unwrap_err().to_string(), HOMELESS)
        }
        let second = add(&one, &[]).unwrap();
        let mut g = goal("A goal");
        g.vision = "none".into();
        assert!(add(&g, &[]).is_err());
        g.vision = second;
        let g = add(&g, &[]).unwrap();
        let below = Goal {
            vision: g.clone(),
            ..goal("Below a goal")
        };
        assert!(add(&below, &[]).is_err());
        let edit = |vision: &str| Edit {
            vision: Some(vision.into()),
            labels: Some(vec!["a,b".into(), " A B ".into()]),
            ..Default::default()
        };
        s.update(&g, &edit(&v)).unwrap();
        let now = s.detail(&g).unwrap()["goal"].clone();
        assert_eq!(
            (&now["vision"], &now["labels"]),
            (&json!(v), &json!(["a b"]))
        );
        for (id, to) in [(&v, &g), (&v, &v), (&g, &g), (&g, &String::new())] {
            assert!(s.update(id, &edit(to)).is_err(), "{id} to {to}")
        }
        assert!(
            s.update(
                &v,
                &Edit {
                    watch: Some(None),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}
