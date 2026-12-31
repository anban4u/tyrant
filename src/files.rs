//! Which files of a folder a pattern like `src/**/*.py` names.
use std::{fs, path::Path};

/// As many as a goal takes.
pub const MOST: usize = 5000;
/// How many names a folder without a repository is searched for.
const LOOKS: usize = 200_000;

/// Whether `text` fits `pattern`, where a `star` stands for any number of parts, also none.
fn fits<P, T>(
    pattern: &[P],
    text: &[T],
    star: impl Fn(&P) -> bool,
    same: impl Fn(&P, &T) -> bool,
) -> bool {
    let (mut p, mut t) = (0, 0);
    // The last star, and where what follows it was tried last.
    let mut back = None;
    while t < text.len() {
        if pattern.get(p).is_some_and(&star) {
            back = Some((p, t));
            p += 1
        } else if pattern.get(p).is_some_and(|x| same(x, &text[t])) {
            (p, t) = (p + 1, t + 1)
        } else if let Some((at, from)) = back {
            back = Some((at, from + 1));
            (p, t) = (at + 1, from + 1)
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(star)
}
/// `*` and `?` stay inside one name, and `**` stands for any number of folders.
struct Glob(Vec<Vec<char>>);
impl Glob {
    fn new(pattern: &str) -> Self {
        let parts = pattern
            .trim()
            .split('/')
            .filter(|p| !matches!(*p, "" | "."));
        Self(parts.map(|p| p.chars().collect()).collect())
    }
    fn matches(&self, path: &str) -> bool {
        let names: Vec<Vec<char>> = path.split('/').map(|n| n.chars().collect()).collect();
        let name =
            |p: &Vec<char>, n: &Vec<char>| fits(p, n, |c| *c == '*', |c, x| *c == '?' || c == x);
        fits(&self.0, &names, |p| p == &['*', '*'], name)
    }
}
/// The files below `dir` that `pattern` names, sorted, and whether there are more than `MOST`. In a
/// repository only those that Git knows. A link counts if it stays inside.
pub fn find(dir: &Path, pattern: &str) -> (Vec<String>, bool) {
    let glob = Glob::new(pattern);
    let mut out = match crate::tree::known(dir) {
        Some(mut all) => {
            all.retain(|f| glob.matches(f));
            all
        }
        None => walk(dir, &glob),
    };
    out.sort();
    out.dedup();
    let top = dir.canonicalize().unwrap_or_default();
    let mut inside = out.into_iter().filter(|f| {
        let real = dir.join(f).canonicalize();
        real.is_ok_and(|p| p.starts_with(&top) && p.is_file())
    });
    let first = inside.by_ref().take(MOST).collect();
    (first, inside.next().is_some())
}
fn walk(dir: &Path, glob: &Glob) -> Vec<String> {
    let mut out = vec![];
    let mut open = vec![String::new()];
    let mut left = LOOKS;
    while let Some(folder) = open.pop() {
        for e in fs::read_dir(dir.join(&folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            if left == 0 {
                return out;
            }
            left -= 1;
            // A name that is not UTF-8 cannot be an item.
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            // Links are not followed here.
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if !name.starts_with('.') && !matches!(name.as_str(), "node_modules" | "target") {
                    open.push(format!("{folder}{name}/"))
                }
            } else if glob.matches(&format!("{folder}{name}")) {
                out.push(format!("{folder}{name}"))
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patterns() {
        for (pattern, yes, no) in [
            ("*.py", &["a.py", ".py"][..], &["a/b.py", "a.pyc", "py"][..]),
            (
                "src/*.rs",
                &["src/a.rs"],
                &["src/a/b.rs", "a.rs", "lib/src/a.rs"],
            ),
            (
                "src/**/*.py",
                &["src/a.py", "src/b/c/a.py"],
                &["a.py", "src/a.rs", "src"],
            ),
            (
                "**/test_*.py",
                &["test_a.py", "x/y/test_.py"],
                &["x/a_test_b.py"],
            ),
            ("**", &["a", "a/b/c"], &[]),
            ("a/**", &["a/b", "a/b/c", "a"], &["b/a"]),
            ("a/**/b/**/c", &["a/b/c", "a/x/b/b/y/c"], &["a/c", "a/b/x"]),
            ("?.t?t", &["a.txt", "é.tüt"], &["ab.txt", "a.tt"]),
            ("*a*b*", &["ab", "xaxxbx", "aab"], &["ba", "a/b"]),
            ("./a//b", &["a/b"], &["a"]),
            ("a**b", &["ab", "axxb"], &["a/b"]),
            ("[a].b", &["[a].b"], &["a.b"]),
            ("", &[], &["a"]),
        ] {
            let glob = Glob::new(pattern);
            for path in yes {
                assert!(glob.matches(path), "{pattern} {path}")
            }
            for path in no {
                assert!(!glob.matches(path), "{pattern} {path}")
            }
        }
        // This would take forever if every star were tried with every other.
        let glob = Glob::new(&"*a".repeat(40));
        assert!(!glob.matches(&("a".repeat(200) + "b")));
        let glob = Glob::new(&("**/a/".repeat(20) + "b"));
        assert!(!glob.matches(&"a/".repeat(200)));
    }
    #[test]
    fn a_folder_is_searched_without_what_is_hidden_or_outside() {
        let id = crate::agents::random_id().unwrap();
        let top = std::env::temp_dir().join(format!("tyrant-files-{id}"));
        let dir = top.join("in");
        for file in [
            "a.py",
            "b/c.py",
            "b/d.rs",
            ".h/e.py",
            "node_modules/f.py",
            "b/target/g.py",
            "../out.py",
            "../far/i.py",
        ] {
            let path = dir.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap()
        }
        let link = |to: &str, name: &str| std::os::unix::fs::symlink(to, dir.join(name)).unwrap();
        link("../out.py", "out.py");
        link("../far", "far");
        link("a.py", "same.py");
        let names = |pattern: &str| find(&dir, pattern).0;
        assert_eq!(names("**/*.py"), ["a.py", "b/c.py", "same.py"]);
        assert_eq!(names("*"), ["a.py", "same.py"]);
        assert!(
            names("far/*").is_empty() && names("../*").is_empty() && names("/a.py") == ["a.py"]
        );
        fs::remove_dir_all(top).unwrap()
    }
}
