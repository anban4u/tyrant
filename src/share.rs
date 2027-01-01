//! A second listener, for people on the human's private network. Tailscale Serve stands before it and
//! says who they are. It only reads, and only what `goals::shares` names: no way leads from here to
//! the API of the page.
use crate::{
    connect,
    goals::{Shared, Store, login},
    host, web,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Server};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// How many requests are answered at once. The others are turned away.
const BUSY: usize = 16;
const UNKNOWN: &str = "Open this through your Tailscale network. Tyrant could not see who you are.";
/// Says the same about a goal of someone else and one that never was.
const NOTHING: &str = "There is nothing here, or it is not shared with you.";
const HTML: &str = "text/html; charset=utf-8";

#[derive(Debug)]
struct Reply {
    status: u16,
    mime: &'static str,
    body: String,
}
fn reply(mime: &'static str, body: impl Into<String>) -> Reply {
    Reply {
        status: 200,
        mime,
        body: body.into(),
    }
}
fn data(v: &Value) -> Reply {
    reply("application/json", v.to_string())
}
fn say(status: u16, text: &str) -> Reply {
    let body = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Tyrant</title><p>{text}</p></html>"
    );
    Reply {
        status,
        ..reply(HTML, body)
    }
}

/// Whether this is a name that only Tailscale gives out.
pub fn is_ts(name: &str) -> bool {
    let good = |part: &str| {
        !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    name.len() <= 253
        && name
            .strip_suffix(".ts.net")
            .is_some_and(|rest| rest.split('.').all(good))
}
/// Whether a request for this host is for us. A page elsewhere could give its own name our address.
fn is_ours(host: &str, port: u16) -> bool {
    let host = host.to_ascii_lowercase();
    if host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}") {
        return true;
    }
    // Serve can use another port than 443.
    let (name, at) = host.split_once(':').unwrap_or((&host, "443"));
    is_ts(name) && at.parse::<u16>().is_ok_and(|n| n.to_string() == at)
}
/// Who sent this. Serve names everyone once and removes what they say about themselves. It has no name
/// for those from the internet and for devices that belong to nobody.
fn visitor(headers: &[Header], port: u16) -> Option<String> {
    let all = |key: &'static str| -> Vec<&str> {
        let own = headers.iter().filter(|h| h.field.equiv(key));
        own.map(|h| h.value.as_str()).collect()
    };
    let ([host], [who], []) = (
        &all("Host")[..],
        &all("Tailscale-User-Login")[..],
        &all("Tailscale-Funnel-Request")[..],
    ) else {
        return None;
    };
    Some(login(who)).filter(|who| !who.is_empty() && is_ours(host, port))
}

/// Takes the folders of this computer out of whatever a visitor gets.
struct Veil(Vec<String>);
impl Veil {
    fn new(folders: &[PathBuf], home: &Path) -> Self {
        let mut all = HashSet::new();
        let homes = [home.to_owned(), home.canonicalize().unwrap_or_default()];
        for path in folders.iter().chain([&homes[0]]) {
            for path in [path.clone(), path.canonicalize().unwrap_or_default()] {
                for home in homes.iter().filter(|h| h.components().count() > 1) {
                    if let Ok(rest) = path.strip_prefix(home)
                        && rest.components().count() > 0
                    {
                        all.insert(format!("~/{}", rest.display()));
                    }
                }
                let path = path.to_string_lossy();
                let path = path.trim_end_matches('/');
                // What macOS keeps there is known without it as well.
                all.extend(path.strip_prefix("/private").map(Into::into));
                all.insert(path.into());
            }
        }
        let mut all: Vec<_> = all.into_iter().filter(|p| p.len() > 1).collect();
        // The longest first: the others are parts of them.
        all.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
        Self(all)
    }
    fn text(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for path in &self.0 {
            if text.contains(path) {
                text = text.replace(path, "…")
            }
        }
        afar(&text)
    }
    fn all(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.text(s),
            Value::Array(all) => all.iter_mut().for_each(|v| self.all(v)),
            Value::Object(all) => all.values_mut().for_each(|v| self.all(v)),
            _ => (),
        }
    }
}
/// The same for the worktrees on other machines, whose homes nobody here knows.
fn afar(text: &str) -> String {
    const TREES: &str = "/.tyrant/trees";
    let mut parts = text.split(TREES);
    let mut out = parts.next().unwrap_or("").to_owned();
    for part in parts {
        let ends = |c: char| c.is_whitespace() || "\"'`()[]<>{},;:=|".contains(c);
        let start = out.rfind(ends).map_or(0, |i| out.ceil_char_boundary(i + 1));
        out.truncate(start);
        out.push('…');
        out += part
    }
    out
}

pub struct Door {
    pub store: Arc<Store>,
    pub home: PathBuf,
    pub port: u16,
}
impl Door {
    pub fn serve(self: Arc<Self>, server: &Server) {
        // Everyone at work holds one of these.
        let slots = Arc::new(());
        let send = |req, r: Reply| web::respond(req, r.status, r.mime, r.body);
        for req in server.incoming_requests() {
            if Arc::strong_count(&slots) > BUSY {
                send(req, say(503, "Tyrant is busy. Try again in a moment."));
                continue;
            }
            let (door, slot) = (self.clone(), slots.clone());
            // Without a thread the request is dropped, which ends it with an error.
            let _ = thread::Builder::new().spawn(move || {
                let _slot = slot;
                let r = door.answer(req.method(), req.url(), req.headers());
                send(req, r)
            });
        }
    }
    /// Nobody learns anything before it is known who they are. What they send along is not looked at.
    fn answer(&self, method: &Method, url: &str, headers: &[Header]) -> Reply {
        let Some(who) = visitor(headers, self.port) else {
            return say(403, UNKNOWN);
        };
        if !matches!(method, Method::Get | Method::Head) {
            return say(405, "This page can only be read.");
        }
        match self.route(&who, url) {
            Ok(Some(r)) => r,
            Ok(None) => say(404, NOTHING),
            // An error could name a folder.
            Err(_) => say(500, "Tyrant could not read this. Try again in a moment."),
        }
    }
    fn route(&self, who: &str, url: &str) -> Result<Option<Reply>, Error> {
        let page = || reply(HTML, include_str!("../web/share.html"));
        let parts: Vec<_> = url.split('/').collect();
        Ok(match parts[..] {
            ["", ""] => Some(page()),
            ["", "text.js"] => {
                let text = include_str!("../web/text.js");
                Some(reply("text/javascript; charset=utf-8", text))
            }
            ["", "share.js"] => {
                let text = include_str!("../web/share.js");
                Some(reply("text/javascript; charset=utf-8", text))
            }
            ["", "share.css"] => {
                let text = concat!(
                    include_str!("../web/style.css"),
                    include_str!("../web/share.css")
                );
                Some(reply("text/css; charset=utf-8", text))
            }
            ["", "logo.svg"] => Some(reply("image/svg+xml", include_str!("../web/logo.svg"))),
            ["", "g", id] => self.find(who, id)?.map(|_| page()),
            ["", "api", "goals"] => {
                let mut goals = vec![];
                for mut s in self.store.shared(who, None)? {
                    if let Some(goal) = s.goal.as_object_mut() {
                        goal.remove("brief");
                    }
                    self.veil(&s).all(&mut s.goal);
                    goals.push(s.goal)
                }
                Some(data(&json!({"you":who,"goals":goals})))
            }
            ["", "api", "goal", id] => match self.find(who, id)? {
                Some(s) => {
                    let mut v = json!({"goal":s.goal,"tasks":self.store.shared_tasks(&s)?,
                        "changes":s.changes});
                    if s.notes {
                        v["notes"] = json!(self.store.shared_notes(&s)?)
                    }
                    self.veil(&s).all(&mut v);
                    v["you"] = json!(who);
                    Some(data(&v))
                }
                None => None,
            },
            ["", "api", "goal", id, "task", n] => match (self.find(who, id)?, number(n)) {
                (Some(s), Some(n)) => self.store.shared_task(&s, n)?.map(|mut task| {
                    self.veil(&s).all(&mut task);
                    data(&json!({"task":task}))
                }),
                _ => None,
            },
            ["", "api", "goal", id, "diff"] => {
                self.find(who, id)?.filter(|s| s.changes).map(|s| {
                    // There is no branch before the first work landed, or once the human removed it.
                    let mut v = match self.store.diff(&s.id, None, 400_000) {
                        Ok(d) => json!({"stat":d.stat,"diff":d.text,"clipped":d.clipped}),
                        Err(_) => json!({"stat":"","diff":"","clipped":false}),
                    };
                    self.veil(&s).all(&mut v);
                    data(&v)
                })
            }
            _ => None,
        })
    }
    fn find(&self, who: &str, id: &str) -> Result<Option<Shared>, Error> {
        if id.len() != 8 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Ok(None);
        }
        Ok(self.store.shared(who, Some(id))?.pop())
    }
    fn veil(&self, s: &Shared) -> Veil {
        Veil::new(&s.folders, &self.home)
    }
}
fn number(text: &str) -> Option<i64> {
    text.parse().ok().filter(|n: &i64| n.to_string() == text)
}

/* What the human still has to do */

/// What `tailscale` said last about this computer.
#[derive(Default)]
pub struct Status(Mutex<Option<(Instant, Value)>>);
impl Status {
    /// Looks at most every 30 seconds, unless the human asks for it. It never changes anything.
    pub fn get(&self, port: Option<u16>, refresh: bool) -> Value {
        let mut known = self.0.lock().unwrap();
        if let Some((at, v)) = &*known
            && !refresh
            && at.elapsed() < Duration::from_secs(30)
        {
            return v.clone();
        }
        let ask = |args: &[&str]| -> Value {
            let out = connect::run("tailscale", args, 5).unwrap_or_default();
            serde_json::from_slice(&out).unwrap_or_default()
        };
        let installed = host::on_path("tailscale");
        let (mut own, mut serve) = Default::default();
        if installed {
            own = ask(&["status", "--json"])
        }
        if own["BackendState"] == "Running" {
            serve = ask(&["serve", "status", "--json"])
        }
        let v = status(port, installed, &own, &serve);
        *known = Some((Instant::now(), v.clone()));
        v
    }
}
fn entries<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = (&'a String, &'a Value)> {
    v[key].as_object().into_iter().flatten()
}
/// `own` and `serve` are what the two commands printed, in which nothing can be relied on.
/// `served` says that Serve leads here, `funnel` that the internet does too. With `raw` somebody passes
/// on the connection as it is, with whatever name a visitor gives.
pub fn status(port: Option<u16>, installed: bool, own: &Value, serve: &Value) -> Value {
    let here = |v: &Value| {
        let target = v.as_str().unwrap_or("");
        let target = target.split_once("://").map_or(target, |(_, rest)| rest);
        let target = target.split('/').next().unwrap_or("");
        let at = target.rsplit_once(':').map_or(target, |(host, at)| {
            let local = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
            if local { at } else { "" }
        });
        port.is_some_and(|port| at == port.to_string())
    };
    let name = own["Self"]["DNSName"].as_str().unwrap_or("");
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let name = Some(name).filter(|n| is_ts(n));
    let parts = || {
        [serve]
            .into_iter()
            .chain(entries(serve, "Foreground").map(|(_, v)| v))
    };
    let open: HashSet<&str> = parts()
        .flat_map(|c| entries(c, "AllowFunnel"))
        .filter(|(_, on)| **on == true)
        .filter_map(|(at, _)| at.rsplit_once(':'))
        .map(|(_, at)| at)
        .collect();
    let (mut funnel, mut raw) = (false, false);
    let mut urls = vec![];
    for c in parts() {
        for (at, _) in entries(c, "TCP").filter(|(_, v)| here(&v["TCPForward"])) {
            raw = true;
            funnel |= open.contains(at.as_str())
        }
        for (place, web) in entries(c, "Web") {
            let Some((host, at)) = place.rsplit_once(':') else {
                continue;
            };
            for (path, _) in entries(web, "Handlers").filter(|(_, v)| here(&v["Proxy"])) {
                funnel |= open.contains(at);
                let known = name.as_ref().filter(|n| host.eq_ignore_ascii_case(n));
                if let (Some(name), "/", Ok(port)) = (known, path.as_str(), at.parse::<u16>()) {
                    let plain = c["TCP"][at]["HTTP"] == true;
                    let (scheme, usual) = if plain { ("http", 80) } else { ("https", 443) };
                    let port = if port == usual {
                        String::new()
                    } else {
                        format!(":{port}")
                    };
                    urls.push((plain, port.len(), format!("{scheme}://{name}{port}/")))
                }
            }
        }
    }
    let connected = own["BackendState"] == "Running" && name.is_some();
    let url = urls.into_iter().min().map(|(_, _, url)| url);
    json!({"listening":port,"installed":installed,"connected":connected,"served":url.is_some(),
        "funnel":funnel,"raw":raw,"url":url})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        goals::{Goal, NewTask, Runner},
        tree::tests::Lab,
    };
    use rusqlite::Connection;

    fn headers(all: &[(&str, &str)]) -> Vec<Header> {
        let one = |(k, v): &(&str, &str)| Header::from_bytes(*k, *v).unwrap();
        all.iter().map(one).collect()
    }
    fn from(all: &[(&str, &str)]) -> Option<String> {
        visitor(&headers(all), 4318)
    }
    const HOST: (&str, &str) = ("Host", "mac.tail1.ts.net");
    const WHO: (&str, &str) = ("Tailscale-User-Login", " Alice@Example.com ");
    #[test]
    fn only_tailscale_says_who_visits() {
        assert_eq!(from(&[HOST, WHO]).unwrap(), "alice@example.com");
        let lower = ("tailscale-user-login", "alice@example.com");
        assert!(from(&[HOST, lower]).is_some());
        for all in [
            &[HOST][..],
            &[WHO],
            &[HOST, HOST, WHO],
            &[HOST, ("Tailscale-User-Login", " ")],
            &[HOST, WHO, WHO],
            &[HOST, WHO, lower],
            &[HOST, WHO, ("Tailscale-User-Login", "")],
            &[HOST, WHO, ("Tailscale-Funnel-Request", "?1")],
            &[HOST, WHO, ("tailscale-funnel-request", "")],
            &[HOST, ("Tailscale-User-Name", "Alice")],
            &[("Host", "example.com"), WHO],
        ] {
            assert_eq!(from(all), None, "{all:?}")
        }
    }
    #[test]
    fn only_our_own_names_are_answered() {
        for host in [
            "127.0.0.1:4318",
            "localhost:4318",
            "LocalHost:4318",
            "mac.tail1.ts.net",
            "Mac.Tail1.TS.net",
            "mac.tail1.ts.net:8443",
        ] {
            assert!(is_ours(host, 4318), "{host}")
        }
        for host in [
            "",
            "127.0.0.1",
            "localhost",
            "127.0.0.1:4317",
            "localhost:43180",
            "127.0.0.2:4318",
            "0.0.0.0:4318",
            "[::1]:4318",
            "ts.net",
            ".ts.net",
            "evil.com",
            "evilts.net",
            "mac.ts.net.evil.com",
            "evil.com/.ts.net",
            "evil.com#.ts.net",
            "a@b.ts.net",
            "a..ts.net",
            "mac.ts.net.",
            "mac.ts.net:",
            "mac.ts.net:x",
            "mac.ts.net:+80",
            "evil.com:80.ts.net",
        ] {
            assert!(!is_ours(host, 4318), "{host}")
        }
    }
    #[test]
    fn folders_are_taken_out() {
        let veil = Veil::new(
            &["/Users/me/dev/shop/api".into(), "/Users/me/dev/shop".into()],
            Path::new("/Users/me/"),
        );
        for (text, want) in [
            ("in /Users/me/dev/shop/api/a.py", "in …/a.py"),
            ("/Users/me/dev/shop/b.py:3", "…/b.py:3"),
            ("file:///Users/me/notes", "file://…/notes"),
            ("~/dev/shop/api/a.py and ~/x", "…/a.py and ~/x"),
            ("/Users/me", "…"),
            (
                "see `/home/bob/.tyrant/trees/ab-1-1/x`, ~/.tyrant/trees/ab-1-1",
                "see `…/ab-1-1/x`, …/ab-1-1",
            ),
            ("é/.tyrant/trees", "…"),
            ("a / b, /usr/bin", "a / b, /usr/bin"),
        ] {
            assert_eq!(veil.text(text), want)
        }
        // A folder that is everything would leave nothing.
        assert_eq!(Veil::new(&["/".into()], Path::new("/")).text("a/b"), "a/b");
        let mut v = json!({"a":["/Users/me/x"],"b":{"c":"/Users/me"},"n":1});
        veil.all(&mut v);
        assert_eq!(v, json!({"a":["…/x"],"b":{"c":"…"},"n":1}));
    }

    struct Place {
        lab: Lab,
        door: Door,
        id: String,
    }
    impl Place {
        /// A goal in a repository, with a task of its own work, one that failed and a review.
        fn new() -> Self {
            let lab = Lab::new();
            let data = lab.root.join("canary-data");
            std::fs::create_dir(&data).unwrap();
            let store = Store::open(&data, 10).unwrap();
            let g = Goal {
                title: "Ship".into(),
                cwd: lab.trees.repo.to_string_lossy().into(),
                write: true,
                max_agents: 1,
                budget: 10,
                runners: vec![Runner {
                    agent: "Codex".into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let tasks = ["One", "Two", "Three"].map(|title| NewTask {
                title: title.into(),
                ..Default::default()
            });
            let id = store.create(&g, None, false, &tasks).unwrap();
            let door = Door {
                store: Arc::new(store),
                home: lab.root.join("canary-home"),
                port: 4318,
            };
            Self { lab, door, id }
        }
        fn sql(&self) -> Connection {
            Connection::open(self.lab.root.join("canary-data/tyrant.db")).unwrap()
        }
        fn get(&self, who: &str, url: &str) -> Reply {
            let headers = headers(&[HOST, ("Tailscale-User-Login", who)]);
            self.door.answer(&Method::Get, url, &headers)
        }
        fn urls(&self) -> Vec<String> {
            let id = &self.id;
            let mut all: Vec<_> = [
                "/",
                "/share.js",
                "/text.js",
                "/share.css",
                "/logo.svg",
                "/api/goals",
            ]
            .map(Into::into)
            .into();
            all.extend(
                ["", "/diff", "/task/1", "/task/2", "/task/3"]
                    .map(|x| format!("/api/goal/{id}{x}")),
            );
            all.push(format!("/g/{id}"));
            all
        }
    }
    #[test]
    fn a_visitor_sees_nothing_but_what_is_meant_for_them() {
        let p = Place::new();
        let db = p.sql();
        // Every text there is, whatever it is called and whenever it was added.
        let tables: Vec<String> = db
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for (table, row) in [("events", "1,'x',1,'x','x'"), ("notes", "1,'x',1,'x'")] {
            let names = if table == "notes" {
                "at,goal,task,text"
            } else {
                "at,goal,task,kind,text"
            };
            let row = row.replacen("'x'", &format!("'{}'", p.id), 1);
            let sql = format!("INSERT INTO {table}({names}) VALUES({row})");
            db.execute(&sql, []).unwrap();
        }
        db.execute(
            "INSERT INTO rules(text,folder,created) VALUES('x','x',1)",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO answers VALUES(?,'x','x')", [&p.id])
            .unwrap();
        db.execute("INSERT INTO machines(name,slots) VALUES('x',1)", [])
            .unwrap();
        db.execute("INSERT INTO accounts(agent,profile) VALUES('x','x')", [])
            .unwrap();
        let mut marked = 0;
        // The canaries are no states that exist.
        db.execute_batch("PRAGMA ignore_check_constraints=ON")
            .unwrap();
        for table in &tables {
            let columns: Vec<String> = db
                .prepare("SELECT name FROM pragma_table_info(?) WHERE type='TEXT'")
                .unwrap()
                .query_map([table], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            for column in columns {
                if ["id", "goal", "state", "cwd", "folder"].contains(&column.as_str()) {
                    continue;
                }
                let sql = format!("UPDATE {table} SET \"{column}\"='canary-{table}-{column}'");
                marked += db.execute(&sql, []).unwrap()
            }
        }
        assert!(marked > 60, "{marked}");
        // What is meant for them names every folder.
        let root = p.lab.root.display();
        let text = format!(
            "at {root}/repo/app/a {root}/repo/b {root}/canary-data/trees/c {root}/canary-home/d"
        );
        db.execute("UPDATE goals SET title=?1,brief=?1", [&text])
            .unwrap();
        db.execute("UPDATE tasks SET title=?1,brief=?1", [&text])
            .unwrap();
        let sql = "UPDATE tasks SET state='done',result=? WHERE n=1";
        db.execute(sql, [&text]).unwrap();
        db.execute("UPDATE tasks SET state='failed' WHERE n=2", [])
            .unwrap();
        // The reviewer said what is wrong with an attempt.
        db.execute("UPDATE tasks SET state='done',kind='review' WHERE n=3", [])
            .unwrap();
        db.execute("UPDATE notes SET text=?", [&text]).unwrap();
        for note in [
            "Decision: canary question → canary answer",
            "Decision: canary rule",
        ] {
            let sql = "INSERT INTO notes(goal,at,task,text) VALUES(?,1,1,?)";
            db.execute(sql, [&p.id, note]).unwrap();
        }
        p.door
            .store
            .share(&p.id, "alice@example.com", true, true)
            .unwrap();
        p.door
            .store
            .share(&p.id, "canary@example.com", true, true)
            .unwrap();
        let seen = "at …/a …/b …/c …/d";
        for url in p.urls() {
            let r = p.get("alice@example.com", &url);
            assert_eq!(r.status, 200, "{url}");
            for word in ["canary", &root.to_string(), "Codex", "main"] {
                let fixed = word == "main" && !url.contains("/api/");
                assert!(
                    fixed || !r.body.contains(word),
                    "{word} in {url}: {}",
                    r.body
                )
            }
            if url.contains("/task/") {
                let v: Value = serde_json::from_str(&r.body).unwrap();
                assert_eq!(v["task"]["brief"], seen);
                assert_eq!(
                    v["task"]["result"],
                    if url.ends_with('1') { seen } else { "" }
                );
            }
        }
        let v: Value = serde_json::from_str(
            &p.get("alice@example.com", &format!("/api/goal/{}", p.id))
                .body,
        )
        .unwrap();
        assert_eq!(v["notes"], json!([{"at":1,"task":1,"text":seen}]));
        // An error names nothing either.
        db.execute("ALTER TABLE tasks RENAME TO gone", []).unwrap();
        let r = p.get("alice@example.com", "/api/goals");
        assert!(r.status == 500 && !r.body.contains("tasks"), "{r:?}");
    }
    #[test]
    fn what_is_not_shared_is_not_there() {
        let p = Place::new();
        let (alice, store) = ("alice@example.com", &p.door.store);
        let own = format!("/api/goal/{}", p.id);
        let nothing = p.get(alice, "/api/goal/00000000").body;
        assert!(nothing.contains(NOTHING));
        let hidden = |who: &str| {
            for url in p.urls().into_iter().filter(|u| u.contains(&p.id)) {
                let r = p.get(who, &url);
                assert_eq!((r.status, &r.body), (404, &nothing), "{url}")
            }
            let r = p.get(who, "/api/goals");
            assert_eq!(r.body, json!({"you":who,"goals":[]}).to_string())
        };
        hidden(alice);
        store.share(&p.id, alice, false, false).unwrap();
        hidden("bob@example.com");
        hidden("alice@example.com.evil.com");
        assert_eq!(p.get(" ALICE@example.com", &own).status, 200);
        let v: Value = serde_json::from_str(&p.get(alice, &own).body).unwrap();
        assert!(v.get("notes").is_none() && v["changes"] == false);
        assert_eq!(p.get(alice, &format!("{own}/diff")).status, 404);
        for url in [
            format!("{own}/"),
            format!("{own}?x"),
            format!("/{own}"),
            format!("{own}/task/0"),
            format!("{own}/task/01"),
            format!("{own}/task/+1"),
            format!("{own}/task/1/"),
            format!("{own}/run"),
            format!("/api/goal/{}", p.id.to_uppercase() + "x"),
            format!("/api/goal/../goal/{}", p.id),
            format!("/api/goal/%2e%2e/{}", p.id),
            format!("/api/goal/{}%00", p.id),
            format!("http://127.0.0.1:4318{own}"),
            "/api/goal/________".into(),
            "/api/goal".into(),
            "/api/overview".into(),
            "/index.html".into(),
            "/../src/main.rs".into(),
            "*".into(),
            String::new(),
        ] {
            let r = p.get(alice, &url);
            assert_eq!((r.status, &r.body), (404, &nothing), "{url}")
        }
        let who = headers(&[HOST, WHO]);
        for method in [Method::Post, Method::Put, Method::Delete, Method::Options] {
            assert_eq!(p.door.answer(&method, &own, &who).status, 405);
            assert_eq!(p.door.answer(&method, &own, &[]).status, 403);
        }
        assert_eq!(p.door.answer(&Method::Head, &own, &who).status, 200);
        assert_eq!(p.door.answer(&Method::Get, "/share.js", &[]).status, 403);
        // A goal that has not started stays with the human, even if it was shared.
        let state = |s: &str| {
            p.sql()
                .execute("UPDATE goals SET state=? WHERE vision!=''", [s])
                .unwrap()
        };
        state("suggested");
        hidden(alice);
        assert!(store.share(&p.id, alice, true, true).is_err());
        state("done");
        assert_eq!(p.get(alice, &own).status, 200);
        store.unshare(&p.id, alice).unwrap();
        hidden(alice);
        assert!(store.unshare(&p.id, alice).is_err());
    }
    #[test]
    fn a_goal_has_at_most_fifty_readers() {
        let p = Place::new();
        let store = &p.door.store;
        for i in 0..50 {
            store.share(&p.id, &format!("{i}@x"), false, false).unwrap()
        }
        assert!(store.share(&p.id, "one@more", false, false).is_err());
        store.share(&p.id, "7@x", true, false).unwrap();
        let v = store.detail(&p.id).unwrap();
        assert_eq!(v["goal"]["shared"], 50);
        let seven = |v: &Value| {
            let all = v["shares"].as_array().unwrap();
            all.iter().find(|s| s["login"] == "7@x").unwrap().clone()
        };
        assert!(seven(&v)["notes"] == true && seven(&v)["seen"] == 0);
        // A visit is written down once a minute.
        let visit = || {
            assert_eq!(p.get("7@x", &format!("/g/{}", p.id)).status, 200);
            seven(&store.detail(&p.id).unwrap())["seen"]
                .as_i64()
                .unwrap()
        };
        let first = visit();
        thread::sleep(Duration::from_millis(3));
        assert!(first > 0 && visit() == first);
        p.sql()
            .execute("UPDATE shares SET seen=seen-61000", [])
            .unwrap();
        assert!(visit() >= first);
    }

    fn own(state: &str) -> Value {
        json!({"BackendState":state,"Self":{"DNSName":"Mac.tail1.ts.net."}})
    }
    fn web(at: &str, path: &str, proxy: &str) -> Value {
        json!({"TCP":{"443":{"HTTPS":true},"80":{"HTTP":true}},
            "Web":{at:{"Handlers":{path:{"Proxy":proxy}}}}})
    }
    #[test]
    fn the_state_of_tailscale_is_read_with_care() {
        let get = |serve: &Value| status(Some(4318), true, &own("Running"), serve);
        const AT: &str = "mac.tail1.ts.net:443";
        let good = web(AT, "/", "http://127.0.0.1:4318");
        assert_eq!(
            get(&good),
            json!({"listening":4318,"installed":true,"connected":true,"served":true,"funnel":false,
                "raw":false,"url":"https://mac.tail1.ts.net/"})
        );
        for proxy in ["http://localhost:4318/", "localhost:4318", "4318"] {
            assert_eq!(get(&web(AT, "/", proxy))["served"], true, "{proxy}")
        }
        for (at, url) in [
            ("mac.tail1.ts.net:8443", "https://mac.tail1.ts.net:8443/"),
            ("mac.tail1.ts.net:80", "http://mac.tail1.ts.net/"),
        ] {
            assert_eq!(get(&web(at, "/", "4318"))["url"], url)
        }
        for serve in [
            json!(null),
            json!({}),
            json!([1]),
            json!({"Web":[],"TCP":3,"Foreground":"x","AllowFunnel":{"x":true}}),
            json!({"Web":{"x":{"Handlers":{"/":7}},AT:null}}),
            web(AT, "/", "http://127.0.0.1:4317"),
            web(AT, "/", "http://127.0.0.1:43180"),
            web(AT, "/", "http://10.0.0.1:4318"),
            web(AT, "/other", "http://127.0.0.1:4318"),
            web("<b>:443", "/", "http://127.0.0.1:4318"),
        ] {
            let v = get(&serve);
            assert!(
                v["served"] == false && v["url"].is_null() && v["funnel"] == false,
                "{v}"
            )
        }
        // The internet, by way of a browser session in a terminal, or of another part of the page.
        let front = json!({"Foreground":{"s":good},"AllowFunnel":{AT:true}});
        assert!(get(&front)["funnel"] == true && get(&front)["served"] == true);
        let mut part = web(AT, "/other", "4318");
        part["AllowFunnel"] = json!({AT:true});
        assert!(get(&part)["funnel"] == true && get(&part)["served"] == false);
        part["AllowFunnel"] = json!({AT:"true"});
        assert_eq!(get(&part)["funnel"], false);
        // Such a connection carries whatever name its sender likes.
        let raw = json!({"TCP":{"443":{"TCPForward":"127.0.0.1:4318"}},"AllowFunnel":{AT:true}});
        let v = get(&raw);
        assert!(v["raw"] == true && v["funnel"] == true && v["served"] == false);

        let v = status(None, true, &own("Running"), &good);
        assert!(v["listening"].is_null() && v["served"] == false && v["connected"] == true);
        assert_eq!(
            status(Some(4318), true, &own("Stopped"), &Value::Null)["connected"],
            false
        );
        let odd = json!({"BackendState":"Running","Self":{"DNSName":"<script>"}});
        let v = status(Some(4318), true, &odd, &good);
        assert!(v["connected"] == false && v["url"].is_null());
        assert_eq!(
            status(Some(4318), false, &Value::Null, &Value::Null)["installed"],
            false
        );
    }
}
