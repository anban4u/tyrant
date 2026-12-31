//! Rules that the human made for every goal, or for all in one folder.
use super::*;

/// How much of a prompt they may take.
const ROOM: usize = 8000;
/// How long a question and its answer may be to become a rule. A longer question was cut off.
const WHOLE: usize = 2000;
/// How much of both a rule quoted before it kept all of them.
const QUOTED: usize = 240;

pub(super) struct Rule {
    text: String,
    folder: String,
    enabled: bool,
    /// The question it was the answer to, whole and as `question_key` has it, and the whole answer.
    asked: String,
    question: String,
    answer: String,
}
impl Rule {
    fn holds(&self, folder: &str) -> bool {
        self.folder.is_empty() || Path::new(folder).starts_with(&self.folder)
    }
    fn entry(&self) -> String {
        format!("- {}\n", self.text)
    }
}
fn both(asked: &str, answer: &str) -> String {
    format!("{} → {}", line(asked), line(answer))
}
fn rule(r: &Row) -> rusqlite::Result<Rule> {
    let mut rule = Rule {
        text: r.get("text")?,
        folder: r.get("folder")?,
        enabled: r.get("enabled")?,
        asked: r.get("asked")?,
        question: r.get("question")?,
        answer: r.get("answer")?,
    };
    if rule.question.is_empty() {
        return Ok(rule);
    }
    if rule.asked.is_empty() {
        // From before it was kept. The key has all of it, but in small letters.
        let end = format!(" → {}", clip(&line(&rule.answer), QUOTED));
        let start = rule.text.strip_suffix(&end);
        let key: Value = decode(rule.question.clone());
        let known = start.filter(|s| !s.ends_with('…')).or(key[0].as_str());
        rule.asked = known.unwrap_or("").into()
    }
    rule.text = both(&rule.asked, &rule.answer);
    Ok(rule)
}
fn all(c: &Connection) -> Result<Vec<Rule>> {
    let sql = "SELECT * FROM rules ORDER BY folder='',created DESC,id DESC";
    collect(c, sql, [], rule)
}
/// The rules for work in this folder: those of folders first, each newest first.
pub(super) fn applying(c: &Connection, cwd: &str) -> Result<Vec<Rule>> {
    let mut all = all(c)?;
    all.retain(|r| r.enabled && r.holds(cwd));
    Ok(all)
}
/// What they say in a prompt: all of it, with those that hold everywhere first.
pub(super) fn section(rules: &[Rule]) -> String {
    let (folders, everywhere): (Vec<_>, Vec<_>) = rules.iter().partition(|r| !r.folder.is_empty());
    let rows = everywhere.into_iter().chain(folders);
    rows.map(Rule::entry).collect()
}
/// The answer that a rule gives to exactly this question.
pub(super) fn answer(rules: &[Rule], question: &str) -> Option<String> {
    let found = rules.iter().find(|r| r.question == question);
    found.map(|r| r.answer.clone())
}
/// Change the rules with `f`, unless that makes them too long for the prompts in some folder.
fn change<T>(tx: &Transaction, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let before = all(tx)?;
    let out = f()?;
    let after = all(tx)?;
    let size = |rules: &[Rule], folder: &str| -> usize {
        let own = rules.iter().filter(|r| r.enabled && r.holds(folder));
        own.map(|r| r.entry().chars().count()).sum()
    };
    for r in &after {
        let n = size(&after, &r.folder);
        // Whatever makes them shorter is fine.
        if n > ROOM && n > size(&before, &r.folder) {
            let error = format!(
                "The rules for this folder are too long together ({},{:03} of 8,000 characters). Shorten or remove one.",
                n / 1000,
                n % 1000
            );
            return Err(error.into());
        }
    }
    Ok(out)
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
    if t.question.len() > WHOLE || answer.chars().count() > WHOLE {
        let error =
            "Only a question and an answer of up to 2,000 characters each can be remembered.";
        return Err(error.into());
    }
    let (folder, key) = (scope(g, root), question_key(&t.question, &t.options));
    let text = both(&t.question, answer);
    change(tx, || {
        let sql = "DELETE FROM rules WHERE folder=? AND question=?";
        tx.execute(sql, [&folder, &key])?;
        let sql = "INSERT INTO rules(text,folder,created,goal,n,question,asked,answer)
            VALUES(?,?,?,?,?,?,?,?)";
        let row = params![text, folder, now(), id, t.n, key, t.question, answer];
        Ok(tx.execute(sql, row)?)
    })?;
    event(tx, id, t.n, "rule.added", &text)
}
/// Fields left out keep their value.
#[derive(Default)]
pub struct RuleEdit {
    pub text: Option<String>,
    /// These two instead, for a rule that is an answer.
    pub question: Option<String>,
    pub answer: Option<String>,
    pub folder: Option<String>,
    pub enabled: Option<bool>,
}
impl Store {
    pub fn rules(&self) -> Result<Vec<Value>> {
        let sql = "SELECT * FROM rules ORDER BY created DESC,id DESC";
        collect(&self.db.lock().unwrap(), sql, [], |r| {
            let own = rule(r)?;
            Ok(
                json!({"id":r.get::<_, i64>("id")?,"text":own.text,"question":own.asked,
                "answer":own.answer,"folder":own.folder,"created":r.get::<_, i64>("created")?,
                "goal":r.get::<_, String>("goal")?,"task":r.get::<_, i64>("n")?,
                "enabled":own.enabled}),
            )
        })
    }
    /// Where an answer in this goal would hold as a rule.
    pub fn scope(&self, id: &str, root: &Path) -> Result<String> {
        Ok(scope(&goal(&self.db.lock().unwrap(), id)?, root))
    }
    /// An empty `folder` is everywhere.
    pub fn add_rule(&self, text: &str, folder: &str) -> Result<i64> {
        self.write(|tx| {
            change(tx, || {
                let sql = "INSERT INTO rules(text,folder,created) VALUES(?,?,?)";
                tx.execute(sql, params![line(text), folder, now()])?;
                Ok(tx.last_insert_rowid())
            })
        })
    }
    pub fn update_rule(&self, id: i64, e: &RuleEdit) -> Result<()> {
        self.write(|tx| {
            let sql = "SELECT * FROM rules WHERE id=?";
            let old = tx.query_row(sql, [id], rule).optional()?;
            let mut r = old.ok_or("Unknown rule")?;
            let asks = !r.question.is_empty();
            if asks && e.text.is_some() || !asks && (e.question.is_some() || e.answer.is_some()) {
                return Err(
                    "An answer has a question and an answer, any other rule a text.".into(),
                );
            }
            if let Some(text) = &e.text {
                r.text = line(text)
            }
            if let Some(question) = &e.question {
                let key: (String, Vec<String>) = decode(r.question);
                r.question = question_key(question, &key.1);
                r.asked.clone_from(question)
            }
            if let Some(answer) = &e.answer {
                r.answer.clone_from(answer)
            }
            if asks {
                r.text = both(&r.asked, &r.answer)
            }
            let sql =
                "UPDATE rules SET text=?,folder=coalesce(?,folder),enabled=coalesce(?,enabled),
                question=?,asked=?,answer=? WHERE id=?";
            let row = params![
                r.text, e.folder, e.enabled, r.question, r.asked, r.answer, id
            ];
            change(tx, || Ok(tx.execute(sql, row)?)).map(drop)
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
