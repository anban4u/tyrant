use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Organization {
    pub name: String,
    pub group: String,
    pub labels: Vec<String>,
    pub pinned: bool,
}
impl Organization {
    fn clean(mut self) -> Result<Self, String> {
        fn valid(s: &str, max: usize) -> Result<String, String> {
            let s = s.trim();
            if s.chars().count() > max || s.chars().any(char::is_control) {
                return Err("Invalid or overly long name".into());
            }
            Ok(s.to_owned())
        }
        self.name = valid(&self.name, 160)?;
        self.group = valid(&self.group, 80)?;
        if self.group.eq_ignore_ascii_case("ungrouped") {
            self.group.clear()
        }
        let mut out: Vec<String> = vec![];
        for l in &self.labels {
            let l = valid(l, 48)?;
            if l.contains(',') {
                return Err("Separate labels with commas".into());
            }
            if !l.is_empty() && !out.iter().any(|s| s.to_lowercase() == l.to_lowercase()) {
                out.push(l)
            }
        }
        self.labels = out;
        Ok(self)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub text: String,
    pub at: String,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: String,
    pub agent: String,
    pub native: String,
    pub profile: String,
    pub machine: String,
    pub title: String,
    pub cwd: String,
    pub model: String,
    pub updated: String,
    pub status: String,
    pub count: usize,
    pub tools: usize,
    pub truncated: bool,
    pub prompt_log: bool,
    pub history: crate::usage::History,
    pub child: bool,
    /// Native id of the parent conversation. Empty for a top-level session.
    pub parent: String,
    #[serde(skip_serializing)]
    pub messages: Vec<Message>,
    #[serde(skip)]
    pub search: String,
    /// When its file last changed, in ms.
    #[serde(skip)]
    pub changed: i64,
}
pub fn clip(s: &str, limit: usize) -> String {
    if s.len() <= limit {
        return s.to_owned();
    }
    format!("{}…", &s[..s.floor_char_boundary(limit)])
}
/// The time of a message in ms: agents write either that or an ISO date in UTC. 0 if it is neither.
pub fn moment(at: &str) -> i64 {
    if let Ok(ms) = at.parse() {
        return ms;
    }
    let part = |range: std::ops::Range<usize>| at.get(range).and_then(|s| s.parse::<i64>().ok());
    let read = || {
        let (y, m, d) = (part(0..4)?, part(5..7)?, part(8..10)?);
        // Days since 1970, in years that begin in March.
        let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
        let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 719_469;
        let time = part(11..13).unwrap_or(0) * 3600
            + part(14..16).unwrap_or(0) * 60
            + part(17..19).unwrap_or(0);
        Some((days * 86400 + time) * 1000)
    };
    read().unwrap_or(0)
}
impl Session {
    pub fn new(agent: &str, id: &str) -> Self {
        Self {
            machine: "Local".into(),
            native: id.into(),
            agent: agent.into(),
            status: "History".into(),
            ..Default::default()
        }
    }
    pub fn push(&mut self, role: &str, text: &str, at: &str) {
        let text = text.trim();
        if text.is_empty() || !matches!(role, "user" | "assistant" | "tool") {
            return;
        }
        if role == "user" && self.title.is_empty() {
            self.title = clip(text.lines().next().unwrap_or(""), 140)
        }
        if text.len() > 64000 {
            self.truncated = true
        }
        self.messages.push(Message {
            role: role.into(),
            text: clip(text, 64000),
            at: at.into(),
        });
        if !at.is_empty() {
            self.updated = at.to_owned()
        }
    }
    pub fn finish(&mut self) {
        self.id = format!("{}:{}:{}", self.machine, self.agent, self.native);
        self.count = self.messages.len();
        if self.title.trim().is_empty() {
            self.title = format!("{} session · {}", self.agent, clip(&self.native, 12))
        }
        self.title = clip(self.title.trim(), 180);
        self.search = [
            &self.title,
            &self.agent,
            &self.model,
            &self.cwd,
            &self.machine,
            &self.native,
            &self.profile,
        ]
        .into_iter()
        .map(String::as_str)
        .chain(self.messages.iter().map(|m| m.text.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    }
}

#[derive(Default)]
pub struct Library {
    pub sessions: BTreeMap<String, Arc<Session>>,
    pub org: BTreeMap<String, Organization>,
    path: PathBuf,
    pub scanning: bool,
    pub warnings: Vec<String>,
    pub peers: BTreeMap<String, bool>,
    pub live: BTreeMap<String, String>,
    /// Whether `live` was filled, or never will be.
    pub looked: bool,
    pub revision: u64,
}
/// Make a folder that only this user can enter, or make one that exists so.
pub fn private(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    if dir.metadata()?.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?
    }
    Ok(())
}
impl Library {
    pub fn open(dir: &Path) -> io::Result<Self> {
        private(dir)?;
        let path = dir.join("organization.json");
        let org = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid organization.json. Original file preserved.",
                )
            })?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            path,
            org,
            scanning: true,
            ..Default::default()
        })
    }
    pub fn organize(&mut self, id: &str, edit: Organization) -> Result<Organization, String> {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        if !self.sessions.contains_key(id) {
            return Err("Unknown session".into());
        }
        let mut edit = edit.clean()?;
        for item in self.org.values() {
            if item.group.to_lowercase() == edit.group.to_lowercase() {
                edit.group.clone_from(&item.group)
            }
            for label in &mut edit.labels {
                if let Some(m) = item
                    .labels
                    .iter()
                    .find(|l| l.to_lowercase() == label.to_lowercase())
                {
                    label.clone_from(m)
                }
            }
        }
        let mut next = self.org.clone();
        if edit == Organization::default() {
            next.remove(id);
        } else {
            next.insert(id.into(), edit.clone());
        }
        let write = || -> io::Result<()> {
            let tmp = self
                .path
                .with_extension(format!("tmp-{}", std::process::id()));
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)?;
            let result = (|| {
                file.write_all(&serde_json::to_vec_pretty(&next)?)?;
                file.sync_all()?;
                fs::rename(&tmp, &self.path)
            })();
            if result.is_err() {
                let _ = fs::remove_file(tmp);
            }
            result
        };
        write().map_err(|_| {
            "Could not save organization. Check the Tyrant data directory.".to_string()
        })?;
        self.org = next;
        self.revision += 1;
        Ok(edit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_kinds_of_time() {
        assert_eq!(moment("1970-01-01T00:00:01Z"), 1000);
        assert_eq!(moment("2024-02-29T12:30:05.123Z"), 1_709_209_805_000);
        assert_eq!(moment("2026-12-31"), 1_798_675_200_000);
        assert_eq!(moment("1709209805000"), 1_709_209_805_000);
        assert_eq!((moment(""), moment("yesterday")), (0, 0));
    }
    #[test]
    fn organization_is_durable() {
        let dir = std::env::temp_dir().join(format!(
            "tyrant-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut lib = Library::open(&dir).unwrap();
        assert!(lib.organize("missing", Default::default()).is_err());
        lib.sessions
            .insert("local:test:1".into(), Default::default());
        let edit = lib
            .organize(
                "local:test:1",
                Organization {
                    name: "  hello ".into(),
                    group: "Release".into(),
                    labels: vec!["a".into(), " A ".into(), "backend".into()],
                    pinned: true,
                },
            )
            .unwrap();
        assert_eq!(edit.labels, ["a", "backend"]);
        assert_eq!(edit.name, "hello");
        assert_eq!(Library::open(&dir).unwrap().org["local:test:1"], edit);
        fs::remove_dir_all(dir).unwrap();
    }
}
