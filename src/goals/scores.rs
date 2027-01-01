//! How the attempts of each agent and model ended.
use super::*;

/// What the work was, and not the account or the task.
const BAD: [&str; 4] = ["rejected", "check", "conflict", "failed"];
/// Whether nobody had failed the task of an outcome `o` before.
pub(super) const FIRST: &str = "NOT EXISTS(SELECT 1 FROM outcomes WHERE goal=o.goal AND n=o.n
    AND rowid<o.rowid AND result IN ('rejected','check','conflict','failed'))";

/// Note how the last attempt at a task ended. Only the first word about an attempt counts, so work
/// that the human accepts although it failed still failed.
pub(super) fn note(tx: &Transaction, id: &str, t: &Task, result: &str) -> Result<()> {
    let Some(r) = t.runner.as_ref().filter(|_| !t.run.is_empty()) else {
        return Ok(());
    };
    // The agent may have named its session since `t` was read.
    let sql = "INSERT OR IGNORE INTO outcomes(run,at,goal,n,agent,model,result,seconds,session)
        SELECT ?,?,goal,n,?,?,?,?,session FROM tasks WHERE goal=? AND n=?";
    let row = params![t.run, now(), r.agent, t.model, result, t.took, id, t.n];
    tx.execute(sql, row)?;
    Ok(())
}
pub(super) fn median(mut all: Vec<i64>) -> Option<f64> {
    all.sort_unstable();
    let (low, high) = (all.len().checked_sub(1)? / 2, all.len() / 2);
    Some((all[low] + all[high]) as f64 / 2.)
}
#[derive(Default)]
struct Score {
    attempts: i64,
    tasks: HashSet<(String, i64)>,
    /// Tasks that nobody had failed before, and how many of them passed.
    fresh: i64,
    passed: i64,
    seconds: Vec<i64>,
    results: BTreeMap<String, i64>,
}
impl Store {
    /// The work of the last `days`, by agent and model. Plans and reviews are no work.
    pub fn scores(&self, days: i64) -> Result<Vec<Value>> {
        let sql = format!(
            "SELECT o.agent,o.model,o.goal,o.n,o.result,o.seconds,{FIRST} FROM outcomes o
             JOIN tasks t ON t.goal=o.goal AND t.n=o.n
             WHERE t.kind='work' AND o.at>? AND o.result!='cancelled' ORDER BY o.rowid"
        );
        let db = self.db.lock().unwrap();
        let mut query = db.prepare(&sql)?;
        let mut rows = query.query([now() - days * 86_400_000])?;
        let mut all: BTreeMap<(String, String), Score> = BTreeMap::new();
        while let Some(r) = rows.next()? {
            let s = all.entry((r.get(0)?, r.get(1)?)).or_default();
            let result: String = r.get(4)?;
            s.attempts += 1;
            // A limit or a question says nothing about the work.
            if !matches!(result.as_str(), "limited" | "asked") {
                s.tasks.insert((r.get(2)?, r.get(3)?));
                s.seconds.push(r.get(5)?);
                if r.get(6)? {
                    s.fresh += 1;
                    s.passed += i64::from(result == "passed")
                }
            }
            *s.results.entry(result).or_default() += 1
        }
        let mut all: Vec<_> = all.into_iter().collect();
        all.sort_by_key(|(_, s)| std::cmp::Reverse(s.tasks.len()));
        let row = |((agent, model), s): ((String, String), Score)| {
            let model = if model.is_empty() {
                "default model"
            } else {
                &model
            };
            let bad = BAD.iter().filter_map(|b| Some((b, *s.results.get(*b)?)));
            // The first of the most frequent ones.
            let worst = bad.rev().max_by_key(|(_, n)| *n).map(|(b, _)| b);
            json!({"agent":agent,"model":model,"attempts":s.attempts,"tasks":s.tasks.len(),
                "fresh":s.fresh,"passed":s.passed,"results":s.results,"problem":worst,
                "share":(s.fresh > 0).then_some(s.passed as f64 / s.fresh as f64),
                "minutes":median(s.seconds).map(|s| s / 60.)})
        };
        Ok(all.into_iter().map(row).collect())
    }
}
