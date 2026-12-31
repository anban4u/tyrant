//! Rules that the human made for every goal, or for all in one folder.
use super::*;

/// How much of a prompt they may take.
const ROOM: usize = 3000;
/// How much of a question and of its answer a rule quotes.
const QUOTED: usize = 240;

pub(super) struct Rule {
    text: String,
    folder: String,
    /// The question it was the answer to, as `question_key` has it, and the whole answer.
    question: String,
    answer: String,
}
fn rule(r: &Row) -> rusqlite::Result<Rule> {
    Ok(Rule {
        text: r.get("text")?,
        folder: r.get("folder")?,
        question: r.get("question")?,
        answer: r.get("answer")?,
    })
}
fn line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn quote(text: &str) -> String {
    clip(&line(text), QUOTED)
}
/// The rules for work in this folder: those of folders first, each newest first.
pub(super) fn applying(c: &Connection, cwd: &str) -> Result<Vec<Rule>> {
    let sql = "SELECT * FROM rules WHERE enabled ORDER BY folder='',created DESC,id DESC";
    let mut all = collect(c, sql, [], rule)?;
    all.retain(|r| r.folder.is_empty() || Path::new(cwd).starts_with(&r.folder));
    Ok(all)
}
/// What they say in a prompt, as far as there is room.
pub(super) fn section(rules: &[Rule]) -> String {
    let (mut out, mut left) = (String::new(), ROOM);
    for r in rules {
        let row = format!("- {}\n", r.text);
        let Some(rest) = left.checked_sub(row.chars().count()) else {
            break;
        };
        left = rest;
        out += &row
    }
    out
}
/// The answer that a rule gives to exactly this question.
pub(super) fn answer(rules: &[Rule], question: &str) -> Option<String> {
    let found = rules.iter().find(|r| r.question == question);
    found.map(|r| r.answer.clone())
}
/// Where a rule holds that was made in this goal: its repository, unless that is not all inside
/// `root`, or its folder.
fn scope(g: &Goal, root: &Path) -> String {
    let cwd = Path::new(&g.cwd);
    let top = cwd
        .ancestors()
        .nth(Path::new(&g.folder).components().count());
    let top = top.filter(|t| t.starts_with(root) && t.join(&g.folder) == cwd);
    top.unwrap_or(cwd).to_string_lossy().into()
}
/// Keep an answer for all goals around this one. It replaces the earlier answer there.
pub(super) fn remember(
    tx: &Transaction,
    id: &str,
    g: &Goal,
    root: &Path,
    t: &Task,
    answer: &str,
) -> Result<()> {
    let (folder, key) = (scope(g, root), question_key(&t.question, &t.options));
    let sql = "DELETE FROM rules WHERE folder=? AND question=?";
    tx.execute(sql, [&folder, &key])?;
    let text = format!("{} → {}", quote(&t.question), quote(answer));
    let sql = "INSERT INTO rules(text,folder,created,goal,n,question,answer) VALUES(?,?,?,?,?,?,?)";
    tx.execute(sql, params![text, folder, now(), id, t.n, key, answer])?;
    event(tx, id, t.n, "rule.added", &text)
}
impl Store {
    pub fn rules(&self) -> Result<Vec<Value>> {
        let sql = "SELECT * FROM rules ORDER BY created DESC,id DESC";
        collect(&self.db.lock().unwrap(), sql, [], |r| {
            Ok(
                json!({"id":r.get::<_, i64>("id")?,"text":r.get::<_, String>("text")?,
                "folder":r.get::<_, String>("folder")?,"created":r.get::<_, i64>("created")?,
                "goal":r.get::<_, String>("goal")?,"task":r.get::<_, i64>("n")?,
                "enabled":r.get::<_, bool>("enabled")?}),
            )
        })
    }
    /// An empty `folder` is everywhere.
    pub fn add_rule(&self, text: &str, folder: &str) -> Result<i64> {
        let db = self.db.lock().unwrap();
        let sql = "INSERT INTO rules(text,folder,created) VALUES(?,?,?)";
        db.execute(sql, params![line(text), folder, now()])?;
        Ok(db.last_insert_rowid())
    }
    pub fn update_rule(
        &self,
        id: i64,
        text: Option<&str>,
        folder: Option<&str>,
        enabled: Option<bool>,
    ) -> Result<()> {
        self.write(|tx| {
            let sql = "SELECT * FROM rules WHERE id=?";
            let old = tx.query_row(sql, [id], rule).optional()?;
            let mut r = old.ok_or("Unknown rule")?;
            if let Some(text) = text.map(line).filter(|t| *t != r.text) {
                // The question may still be there, with another answer. Otherwise it is asked again.
                let asked = r.text.strip_suffix(&quote(&r.answer));
                let answer = asked.filter(|_| !r.question.is_empty());
                match answer.and_then(|asked| text.strip_prefix(asked)) {
                    Some(answer) if !answer.is_empty() => r.answer = answer.into(),
                    _ => (r.question, r.answer) = Default::default(),
                }
                r.text = text
            }
            let sql =
                "UPDATE rules SET text=?,folder=coalesce(?,folder),enabled=coalesce(?,enabled),
                question=?,answer=? WHERE id=?";
            tx.execute(
                sql,
                params![r.text, folder, enabled, r.question, r.answer, id],
            )?;
            Ok(())
        })
    }
    pub fn remove_rule(&self, id: i64) -> Result<()> {
        let db = self.db.lock().unwrap();
        if db.execute("DELETE FROM rules WHERE id=?", [id])? == 0 {
            return Err("Unknown rule".into());
        }
        Ok(())
    }
}
