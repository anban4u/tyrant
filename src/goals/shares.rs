//! Goals that others may read, and all that they get to see of them. Every field is named here, so
//! nothing that a goal gains later reaches a visitor by itself.
use super::*;

/// How many people one goal can be shared with.
const PEOPLE: i64 = 50;
/// A visitor gets this many tasks of a goal, the open ones first.
const SHOWN: i64 = 500;
/// `seen` is this exact, in ms.
const VISIT: i64 = 60_000;

/// How a login is kept and compared.
pub fn login(text: &str) -> String {
    text.trim().to_lowercase()
}
/// A goal as one visitor may see it.
pub struct Shared {
    pub id: String,
    pub goal: Value,
    pub notes: bool,
    /// Only a goal with a branch has any.
    pub changes: bool,
    /// Where it is on this computer, which is no business of theirs.
    pub folders: Vec<PathBuf>,
}
pub(super) fn all(c: &Connection, id: &str) -> Result<Vec<Value>> {
    let sql =
        "SELECT login,notes,changes,created,seen FROM shares WHERE goal=? ORDER BY created,login";
    collect(c, sql, [id], |r| {
        Ok(
            json!({"login":r.get::<_, String>(0)?,"notes":r.get::<_, bool>(1)?,
            "changes":r.get::<_, bool>(2)?,"created":r.get::<_, i64>(3)?,"seen":r.get::<_, i64>(4)?}),
        )
    })
}
impl Store {
    /// Again for the same login, it changes what they see.
    pub fn share(&self, id: &str, login: &str, notes: bool, changes: bool) -> Result<()> {
        self.write(|tx| {
            if goal(tx, id)?.suggested {
                return Err(UNDECIDED.into());
            }
            let sql = "SELECT count(*) FROM shares WHERE goal=? AND login!=?";
            if tx.query_row(sql, [id, login], |r| r.get::<_, i64>(0))? >= PEOPLE {
                return Err(format!("A goal can be shared with up to {PEOPLE} people.").into());
            }
            let sql = "INSERT INTO shares(goal,login,notes,changes,created) VALUES(?,?,?,?,?)
                ON CONFLICT DO UPDATE SET notes=excluded.notes,changes=excluded.changes";
            tx.execute(sql, params![id, login, notes, changes, now()])?;
            Ok(())
        })
    }
    pub fn unshare(&self, id: &str, login: &str) -> Result<()> {
        let db = self.db.lock().unwrap();
        goal(&db, id)?;
        let sql = "DELETE FROM shares WHERE goal=? AND login=?";
        if db.execute(sql, [id, login])? == 0 {
            return Err(format!("This goal is not shared with {login}.").into());
        }
        Ok(())
    }
    /// The goals that `login` may read, or only the one with this ID, which counts as a visit.
    pub fn shared(&self, login: &str, id: Option<&str>) -> Result<Vec<Shared>> {
        let db = self.db.lock().unwrap();
        let sql =
            "SELECT g.id,g.title,g.brief,g.state,g.created,g.updated,s.notes,s.changes AND g.isolate,
            g.cwd,g.folder FROM shares s JOIN goals g ON g.id=s.goal
            WHERE s.login=?1 AND (?2 IS NULL OR g.id=?2) AND g.state!='suggested'
            ORDER BY g.state='done',g.created DESC,g.id";
        let mut all = collect(&db, sql, params![login, id], |r| {
            let id: String = r.get(0)?;
            let cwd = PathBuf::from(r.get::<_, String>(8)?);
            let inside = PathBuf::from(r.get::<_, String>(9)?);
            let top = cwd.ancestors().nth(inside.components().count());
            let top = top.unwrap_or(&cwd).to_owned();
            Ok(Shared {
                goal: json!({"id":id,"title":r.get::<_, String>(1)?,"brief":r.get::<_, String>(2)?,
                    "state":r.get::<_, String>(3)?,"created":r.get::<_, i64>(4)?,
                    "updated":r.get::<_, i64>(5)?}),
                id,
                notes: r.get(6)?,
                changes: r.get(7)?,
                folders: vec![cwd, top, self.trees.clone()],
            })
        })?;
        for s in &mut all {
            let mut counts = json!({});
            for state in STATES {
                counts[state] = json!(0)
            }
            let sql = "SELECT state,count(*) FROM tasks WHERE goal=? GROUP BY state";
            for (state, n) in collect(&db, sql, [&s.id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })? {
                counts[state] = json!(n)
            }
            s.goal["counts"] = counts
        }
        if id.is_some() && !all.is_empty() {
            let sql = "UPDATE shares SET seen=?1 WHERE goal=?2 AND login=?3 AND seen<=?1-?4";
            db.prepare_cached(sql)?
                .execute(params![now(), id, login, VISIT])?;
        }
        Ok(all)
    }
    pub fn shared_tasks(&self, s: &Shared) -> Result<Vec<Value>> {
        let sql = "SELECT n,title,state,iif(state='done',updated,0) finished FROM tasks WHERE goal=?
            ORDER BY CASE WHEN state IN ('running','checking') THEN 0 WHEN state IN ('asking','failed')
             THEN 1 WHEN state='todo' THEN 2 WHEN state='proposed' THEN 3 WHEN state='done' THEN 4 ELSE 5 END,
             finished DESC,n LIMIT ?";
        collect(&self.db.lock().unwrap(), sql, params![s.id, SHOWN], |r| {
            Ok(
                json!({"n":r.get::<_, i64>(0)?,"title":r.get::<_, String>(1)?,
                "state":r.get::<_, String>(2)?,"finished":r.get::<_, i64>(3)?}),
            )
        })
    }
    /// The result of work that is not done, or of a review, says what was wrong with an attempt.
    pub fn shared_task(&self, s: &Shared, n: i64) -> Result<Option<Value>> {
        let sql = "SELECT n,title,state,iif(state='done',updated,0),brief,
            iif(state='done' AND kind!='review',result,'') FROM tasks WHERE goal=? AND n=?";
        let db = self.db.lock().unwrap();
        let row = db.query_row(sql, params![s.id, n], |r| {
            Ok(
                json!({"n":r.get::<_, i64>(0)?,"title":r.get::<_, String>(1)?,
                "state":r.get::<_, String>(2)?,"finished":r.get::<_, i64>(3)?,
                "brief":r.get::<_, String>(4)?,"result":r.get::<_, String>(5)?}),
            )
        });
        Ok(row.optional()?)
    }
    /// The latest notes, newest first. A decision quotes a question with its answer, or a rule.
    pub fn shared_notes(&self, s: &Shared) -> Result<Vec<Value>> {
        let sql = format!(
            "SELECT at,task,text FROM notes WHERE goal=? AND text NOT GLOB '{DECISION}*'
             ORDER BY rowid DESC LIMIT 200"
        );
        collect(&self.db.lock().unwrap(), &sql, [&s.id], note_json)
    }
}
