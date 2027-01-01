//! One account per provider. A goal may mix providers, but Tyrant never moves work between two
//! accounts of the same one: the human chooses the account, and a limit there means waiting.
use super::*;

const PROFILES: &str = "Choose one Claude account for a goal. Tyrant does not spread work across accounts of the same provider.";

/// The runner whose account counts for the provider of `r`: this computer's, or else the first.
fn lead<'a>(runners: &'a [Runner], r: &Runner) -> Option<&'a Runner> {
    let all = runners.iter().filter(|x| x.agent == r.agent);
    all.min_by_key(|x| !x.machine.is_empty())
}
impl Limits {
    /// Whether both are the same sign-in, as far as that is known. Another machine has its own, which
    /// may be for the same account.
    fn same(&self, a: &Runner, b: &Runner) -> bool {
        let id = |r: &Runner| self.signed.get(&r.key()).filter(|id| !id.is_empty());
        a.key() == b.key() || a.machine != b.machine && id(a).is_some() && id(a) == id(b)
    }
    /// Whether a goal with these runners may use this one. One of each provider decides, so this
    /// also holds for goals from before, and after someone signed in to another account.
    pub(super) fn counts(&self, runners: &[Runner], r: &Runner) -> bool {
        lead(runners, r).is_none_or(|first| self.same(first, r))
    }
    /// Why these cannot be chosen together.
    pub(super) fn apart(&self, runners: &[Runner]) -> Option<String> {
        let r = runners.iter().find(|r| !self.counts(runners, r))?;
        let first = lead(runners, r)?;
        if first.machine == r.machine {
            return Some(PROFILES.into());
        }
        let place = |r: &Runner| match r.machine.as_str() {
            "" => "this computer".to_owned(),
            name => name.to_owned(),
        };
        let known = |r: &Runner| self.signed.get(&r.key()).is_some_and(|id| !id.is_empty());
        let (agent, a, b) = (&r.agent, place(first), place(r));
        Some(if known(first) && known(r) {
            format!("{agent} on {a} and on {b} are signed in to different accounts. Choose one.")
        } else {
            format!(
                "Tyrant cannot tell yet whether {agent} on {a} and on {b} use the same account. Choose one, or try again in a minute."
            )
        })
    }
}
/// Goals from before this rule keep the first Claude account they had on each machine.
pub(super) fn settle(tx: &Transaction) -> Result<()> {
    let sql = "SELECT id,runners FROM goals WHERE state!='done'";
    let all: Vec<(String, String)> = collect(tx, sql, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    for (id, runners) in all {
        let all: Vec<Runner> = decode(runners);
        let first = |r: &&Runner| {
            let same = |x: &&Runner| (&x.agent, &x.machine) == (&r.agent, &r.machine);
            all.iter().find(same).is_none_or(|x| x.profile == r.profile)
        };
        let kept: Vec<_> = all.iter().filter(first).collect();
        if kept.len() < all.len() {
            let sql = "UPDATE goals SET runners=? WHERE id=?";
            tx.execute(sql, params![json!(kept).to_string(), id])?;
            let text = "This goal now uses one Claude account only, the first it had";
            event(tx, &id, 0, "goal.accounts", text)?
        }
    }
    Ok(())
}
impl Store {
    /// Note which account each agent on this computer is signed in to, see `usage::identity`.
    pub fn sign(&self, all: Vec<(String, String, String)>) {
        let all = all.into_iter();
        let all = all.map(|(agent, profile, id)| ((String::new(), agent, profile), id));
        *self.signed.lock().unwrap() = all.collect()
    }
    /// The accounts on all machines. The others say so when they are connected.
    pub(super) fn signed(&self, machines: &[Machine]) -> BTreeMap<Key, String> {
        let mut all = self.signed.lock().unwrap().clone();
        for m in machines {
            let codex = ("Codex", String::new(), &m.hello.codex);
            let claude = m.hello.profiles.iter();
            let claude = claude.map(|p| ("Claude Code", p.path.clone(), &p.account));
            for (agent, profile, id) in claude.chain([codex]) {
                all.insert((m.name.clone(), agent.into(), profile), id.clone());
            }
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(machine: &str, agent: &str, profile: &str) -> Runner {
        Runner {
            agent: agent.into(),
            profile: profile.into(),
            machine: machine.into(),
            ..Default::default()
        }
    }
    fn signed(all: &[(&Runner, &str)]) -> Limits {
        Limits {
            signed: all.iter().map(|(r, id)| (r.key(), (*id).into())).collect(),
            ..Default::default()
        }
    }
    #[test]
    fn a_provider_has_one_account_in_a_goal() {
        let (codex, home) = (on("", "Codex", ""), on("", "Claude Code", ""));
        let work = on("", "Claude Code", "/h/.claude-work");
        let (mill, barn) = (on("mill", "Claude Code", ""), on("barn", "Claude Code", ""));
        let used = |l: &Limits, all: &[&Runner]| {
            let all: Vec<_> = all.iter().map(|r| (*r).clone()).collect();
            let n = all.iter().filter(|r| l.counts(&all, r)).count();
            assert_eq!(l.apart(&all).is_none(), n == all.len());
            n
        };
        let l = signed(&[
            (&home, "me"),
            (&work, "me"),
            (&mill, "me"),
            (&barn, "other"),
        ]);
        // Two providers are fine, and so are two models of one account.
        assert_eq!(used(&l, &[&codex, &home]), 2);
        assert_eq!(used(&l, &[&home, &home]), 2);
        // Two profiles on one computer never are.
        assert_eq!(used(&l, &[&codex, &home, &work]), 2);
        // Another machine only if it is the same account.
        assert_eq!(used(&l, &[&home, &mill]), 2);
        assert_eq!(used(&l, &[&home, &mill, &barn]), 2);
        assert!(
            l.apart(&[home.clone(), barn])
                .unwrap()
                .contains("different accounts")
        );
        // What is not known does not count as the same.
        for l in [
            signed(&[]),
            signed(&[(&home, ""), (&mill, "")]),
            signed(&[(&home, "me")]),
        ] {
            assert_eq!(used(&l, &[&home, &mill]), 1);
            let why = l.apart(&[home.clone(), mill.clone()]).unwrap();
            assert!(why.starts_with("Tyrant cannot tell yet whether Claude Code on this computer"))
        }
    }
    #[test]
    fn a_goal_never_moves_to_another_account() {
        let db = Connection::open_in_memory().unwrap();
        let s = Store::init(db, "/trees".into(), 10).unwrap();
        let (home, work) = (on("", "Claude Code", ""), on("", "Claude Code", "/work"));
        let mut g = Goal {
            max_agents: 9,
            runners: vec![home.clone(), work.clone()],
            ..Default::default()
        };
        let task = || NewTask {
            title: "x".into(),
            ..Default::default()
        };
        let all = [task(), task(), task()];
        assert_eq!(
            s.create(&g, None, false, &all).unwrap_err().to_string(),
            PROFILES
        );
        g.runners = vec![on("", "Codex", ""), work.clone()];
        let id = s.create(&g, None, false, &all).unwrap();
        let edit = Edit {
            runners: Some(vec![home.clone(), work.clone()]),
            ..Default::default()
        };
        assert_eq!(s.update(&id, &edit).unwrap_err().to_string(), PROFILES);
        // A goal from before, whose first account is at its limit, waits for it.
        let old = json!([home, work]).to_string();
        s.write(|tx| Ok(tx.execute("UPDATE goals SET runners=?", [&old])?))
            .unwrap();
        let spent = Window {
            name: "Weekly".into(),
            left: Some(0.),
            reset: Some(now() / 1000 + 900),
        };
        s.learn("", "Claude Code", "", &[spent]).unwrap();
        assert!(s.start(&id).unwrap().is_none());
        assert_ne!(s.detail(&id).unwrap()["goal"]["waitingUntil"], 0);
        // The next start of Tyrant drops the other one, and says so once.
        let mut s = s;
        for _ in 0..2 {
            s = Store::init(s.db.into_inner().unwrap(), "/trees".into(), 10).unwrap();
        }
        let v = s.detail(&id).unwrap();
        assert_eq!(v["goal"]["runners"], json!([home]));
        let told = v["events"].as_array().unwrap().iter();
        assert_eq!(told.filter(|e| e["kind"] == "goal.accounts").count(), 1);
    }
}
