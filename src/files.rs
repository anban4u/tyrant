//! Which files of a folder a pattern like `src/**/*.py` names.
use std::{
    ffi::{OsStr, OsString},
    fs,
    path::Path,
};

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
#[derive(Default)]
pub struct Found {
    pub files: Vec<String>,
    /// There are others, or there may be.
    pub more: bool,
    /// What is missing in the list. Empty if nothing is.
    pub text: String,
}
/// The files below `dir` that `pattern` names, sorted, and at most `MOST`. In a repository only those
/// that Git knows. A link counts if it stays inside.
pub fn find(dir: &Path, pattern: &str) -> Found {
    search(dir, pattern, LOOKS)
}
fn search(dir: &Path, pattern: &str, looks: usize) -> Found {
    let glob = Glob::new(pattern);
    let (mut out, cut) = match crate::tree::known(dir) {
        Some(mut all) => {
            all.retain(|f| glob.matches(&f.to_string_lossy()));
            (all, false)
        }
        None => walk(dir, &glob, looks),
    };
    out.sort();
    out.dedup();
    let top = dir.canonicalize().unwrap_or_default();
    let inside = |f: &OsString| {
        let real = dir.join(f).canonicalize();
        real.is_ok_and(|p| p.starts_with(&top) && p.is_file())
    };
    let (strange, plain): (Vec<_>, Vec<_>) = out.into_iter().partition(|f| odd(f));
    let strange = strange.iter().filter(|f| inside(f)).count();
    let mut plain = plain.into_iter().filter(inside);
    let files = plain.by_ref().take(MOST);
    let files = files.filter_map(|f| f.into_string().ok()).collect();
    let many = plain.next().is_some();
    let mut text = vec![];
    if many {
        text.push("More files match. These are the first 5,000.".to_owned())
    }
    if cut {
        text.push("This folder is too large to search all of it, so files may be missing.".into())
    }
    match strange {
        0 => (),
        1 => text.push("1 file with an unusual name was left out.".into()),
        n => text.push(format!("{n} files with unusual names were left out.")),
    }
    Found {
        files,
        more: many || cut,
        text: text.join(" "),
    }
}
/// Whether this path cannot be an item: those are lines of text without space around them.
fn odd(path: &OsStr) -> bool {
    path.to_str().is_none_or(|p| {
        p.contains(char::is_control) || p.split('/').any(|name| name.trim() != name)
    })
}
/// Look at up to `left` names. The second answer says whether there were more.
fn walk(dir: &Path, glob: &Glob, mut left: usize) -> (Vec<OsString>, bool) {
    let mut out = vec![];
    let mut open = vec![OsString::new()];
    while let Some(folder) = open.pop() {
        for e in fs::read_dir(dir.join(&folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            if left == 0 {
                return (out, true);
            }
            left -= 1;
            let name = e.file_name();
            let mut path = folder.clone();
            path.push(&name);
            // Links are not followed here.
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                let name = name.to_string_lossy();
                if !name.starts_with('.') && !matches!(&*name, "node_modules" | "target") {
                    path.push("/");
                    open.push(path)
                }
            } else if glob.matches(&path.to_string_lossy()) {
                out.push(path)
            }
        }
    }
    (out, false)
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
        let names = |pattern: &str| find(&dir, pattern).files;
        assert_eq!(names("**/*.py"), ["a.py", "b/c.py", "same.py"]);
        assert_eq!(names("*"), ["a.py", "same.py"]);
        assert!(
            names("far/*").is_empty() && names("../*").is_empty() && names("/a.py") == ["a.py"]
        );
        // Not all of it was searched.
        let whole = find(&dir, "**/*.py");
        assert!(!whole.more && whole.text.is_empty());
        let part = search(&dir, "**/*.py", 3);
        assert!(part.more && part.files.len() < 3);
        assert!(part.text.contains("files may be missing"), "{}", part.text);
        fs::remove_dir_all(top).unwrap()
    }
    #[test]
    fn unusual_names_are_left_out_and_counted() {
        use std::os::unix::ffi::OsStrExt;
        for name in ["a\nb.py", "a\tb.py", " a.py", "a.py ", "x /a.py", "a\u{7f}"] {
            assert!(odd(name.as_ref()), "{name:?}")
        }
        // Not every file system can hold this one.
        assert!(odd(OsStr::from_bytes(b"a\xff.py")));
        for name in ["a b.py", "é/ü.py", "-a", ".a"] {
            assert!(!odd(name.as_ref()), "{name:?}")
        }
        let id = crate::agents::random_id().unwrap();
        let dir = std::env::temp_dir().join(format!("tyrant-files-{id}"));
        fs::create_dir(&dir).unwrap();
        for name in ["a.py", "b\nc.py", " d.py", "e.rs", " f.rs"] {
            fs::write(dir.join(name), "").unwrap()
        }
        let check = || {
            let found = find(&dir, "*.py");
            assert_eq!(found.files, ["a.py"]);
            assert_eq!(found.text, "2 files with unusual names were left out.");
            assert!(!found.more);
            let one = find(&dir, "*.rs");
            assert_eq!(one.text, "1 file with an unusual name was left out.");
        };
        check();
        for args in [&["init", "-q"][..], &["add", "-A"]] {
            let git = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .status();
            assert!(git.unwrap().success())
        }
        check();
        fs::remove_dir_all(dir).unwrap()
    }
}
