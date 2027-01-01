//! One instruction for many items: a task for each, of which the first few can be tried alone.
use super::*;

/// Stands for the item in an instruction.
const ITEM: &str = "{item}";
/// How many tasks are tried first, and from how many items on that happens unless the human says so.
const TRIED: usize = 3;
const MANY: usize = 5;
/// The tasks that wait for those that are tried, and those.
const REST: &str = "origin='each' AND state='proposed'";
const TRYING: &str = "origin='each' AND state IN ('todo','running','asking','checking')";

#[derive(Debug)]
pub struct Each {
    task: String,
    items: Vec<String>,
    first: bool,
    /// As in `NewTask`.
    pub who: String,
}
impl Each {
    /// `first` tries a few, and without it that depends on how many items there are.
    pub fn new(task: &str, items: &[String], first: Option<bool>) -> Result<Self> {
        let mut seen = HashSet::new();
        let items = items.iter().map(|i| i.trim());
        let items: Vec<_> = items.filter(|i| !i.is_empty() && seen.insert(*i)).collect();
        let bad = |i: &&str| i.chars().count() > 500 || i.contains(['\n', '\r', '\0']);
        if !(1..=files::MOST).contains(&items.len()) || items.iter().any(bad) {
            return Err("Use 1–5,000 items of up to 500 characters, one per line".into());
        }
        Ok(Self {
            task: task.into(),
            first: first.unwrap_or(items.len() > MANY),
            items: items.into_iter().map(Into::into).collect(),
            who: String::new(),
        })
    }
    /// How many tasks wait until the others were tried.
    fn rest(&self) -> usize {
        self.items.len().saturating_sub(TRIED) * usize::from(self.first)
    }
    /// The tasks and reviews there will be, which the human asked for.
    pub(super) fn budget(&self, review: bool) -> i64 {
        self.items.len() as i64 * (1 + i64::from(review))
    }
    /// Into a goal without tasks.
    pub(super) fn insert(&self, tx: &Transaction, id: &str) -> Result<()> {
        let sql = "UPDATE goals SET each_task=? WHERE id=?";
        tx.execute(sql, [&self.task, id])?;
        let start = self.items.len() - self.rest();
        let mut add = tx.prepare(
            "INSERT INTO tasks(goal,n,title,brief,kind,state,origin,item,created,updated,who)
             VALUES(?1,?2,?3,?4,'work',?5,'each',?6,?7,?7,?8)",
        )?;
        let who = saved::named(tx, id, &self.who)?;
        for (i, item) in self.items.iter().enumerate() {
            let (title, brief) = fill(&self.task, item)?;
            let state = if i < start { "todo" } else { "proposed" };
            add.execute(params![
                id,
                i as i64 + 1,
                title,
                brief,
                state,
                item,
                now(),
                who
            ])?;
        }
        let text = count_tasks(self.items.len());
        event(tx, id, 0, "each.added", &text)
    }
}
/// The title and the brief of the task for one item.
fn fill(task: &str, item: &str) -> Result<(String, String)> {
    let brief = if task.contains(ITEM) {
        task.replace(ITEM, item)
    } else {
        format!("{task}\nItem: {item}")
    };
    if brief.chars().count() > 16_000 {
        return Err("The task for an item has more than 16,000 characters".into());
    }
    let title = line(&clip(brief.lines().next().unwrap_or(""), 160));
    Ok((title, brief))
}
/// The tasks that were tried, for their card, and how many there are.
pub(super) fn tried(c: &Connection, id: &str) -> Result<(Vec<Value>, i64)> {
    let sql = "SELECT n,title,state,iif(state='failed',feedback,result) FROM tasks
        WHERE goal=? AND origin='each' AND state!='proposed' ORDER BY n LIMIT 5";
    let tasks = collect(c, sql, [id], |r| {
        Ok(
            json!({"n":r.get::<_, i64>(0)?,"title":r.get::<_, String>(1)?,
            "state":r.get::<_, String>(2)?,"text":clip(&r.get::<_, String>(3)?, 240)}),
        )
    })?;
    let sql = "SELECT count(*) FROM tasks WHERE goal=? AND origin='each' AND state!='proposed'";
    Ok((tasks, c.query_row(sql, [id], |r| r.get(0))?))
}
impl Store {
    /// Start the rest after the trial, with another instruction if there is one.
    pub fn go_on(&self, id: &str, task: Option<&str>) -> Result<()> {
        self.write(|tx| {
            goal(tx, id)?;
            let sql = format!("SELECT n,item FROM tasks WHERE goal=? AND {REST} ORDER BY n");
            let rest: Vec<(i64, String)> = collect(tx, &sql, [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let sql = format!("SELECT EXISTS(SELECT 1 FROM tasks WHERE goal=? AND {TRYING})");
            if rest.is_empty() || tx.query_row(&sql, [id], |r| r.get(0))? {
                return Err(STALE.into());
            }
            if let Some(task) = task {
                let sql = "UPDATE goals SET each_task=? WHERE id=?";
                tx.execute(sql, [task, id])?;
                let sql = "UPDATE tasks SET title=?,brief=?,theirs=0 WHERE goal=? AND n=?";
                let mut change = tx.prepare(sql)?;
                for (n, item) in &rest {
                    let (title, brief) = fill(task, item)?;
                    change.execute(params![title, brief, id, n])?;
                }
                let text = format!("New instruction for {}", count_tasks(rest.len()));
                event(tx, id, 0, "each.changed", &text)?
            }
            let sql = format!("UPDATE tasks SET state='todo',updated=? WHERE goal=? AND {REST}");
            tx.execute(&sql, params![now(), id])?;
            let text = format!("{} started", count_tasks(rest.len()));
            event(tx, id, 0, "each.continued", &text)
        })
    }
    /// Cancel the rest.
    pub fn stop_each(&self, id: &str) -> Result<()> {
        self.write(|tx| {
            goal(tx, id)?;
            let sql =
                format!("UPDATE tasks SET state='cancelled',updated=? WHERE goal=? AND {REST}");
            let n = tx.execute(&sql, params![now(), id])?;
            if n == 0 {
                return Err(STALE.into());
            }
            event(
                tx,
                id,
                0,
                "each.stopped",
                &format!("{} cancelled", count_tasks(n)),
            )?;
            finish(tx, id)
        })
    }
}
