//! What Claude Code was refused. Nobody is there to approve anything while it works, so the human
//! decides afterwards, from what it asked for.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A command, by how it begins, or a tool of Claude Code.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Ask {
    pub run: String,
    /// It builds or tests, as far as the name tells.
    pub usual: bool,
}
/// Tools that are allowed by their own name. They lead out of this computer.
pub const TOOLS: [&str; 2] = ["WebFetch", "WebSearch"];
const MOST: usize = 12;

/// Programs that build and test, where the next word says what they do. Who needs one of these
/// commands soon needs the others.
const BUILD: [(&str, &[&str]); 10] = [
    ("cargo", &["build", "check", "test", "clippy", "fmt"]),
    ("npm", &["test", "run", "ci"]),
    ("pnpm", &["test", "run", "install"]),
    ("yarn", &["test", "run", "install"]),
    ("bun", &["test", "run", "install"]),
    ("go", &["build", "test", "vet"]),
    ("dotnet", &["build", "test", "format"]),
    ("uv", &["run", "sync"]),
    ("swift", &["build", "test"]),
    ("flutter", &["build", "test", "analyze"]),
];
/// Programs that do so whatever comes next.
const TESTS: [&str; 24] = [
    "make",
    "just",
    "pytest",
    "tox",
    "ruff",
    "mypy",
    "black",
    "tsc",
    "eslint",
    "prettier",
    "jest",
    "vitest",
    "rustfmt",
    "cmake",
    "ctest",
    "ninja",
    "rspec",
    "phpunit",
    "gradle",
    "./gradlew",
    "mvn",
    "./mvnw",
    "golangci-lint",
    "mix",
];
/// Nothing to ask about: what only reads was refused for its form, Git is left to Tyrant, and what
/// runs or removes anything is never offered.
const SKIPPED: [&str; 62] = [
    "ls",
    "cat",
    "head",
    "tail",
    "grep",
    "rg",
    "find",
    "sed",
    "awk",
    "wc",
    "echo",
    "printf",
    "pwd",
    "cd",
    "sort",
    "uniq",
    "cut",
    "tr",
    "diff",
    "stat",
    "du",
    "which",
    "date",
    "true",
    "false",
    "test",
    "sleep",
    "mkdir",
    "touch",
    "cp",
    "mv",
    "tee",
    "jq",
    "tree",
    "file",
    "git",
    "gh",
    "rm",
    "sudo",
    "su",
    "sh",
    "bash",
    "zsh",
    "fish",
    "nu",
    "eval",
    "exec",
    "source",
    "env",
    "xargs",
    "ssh",
    "scp",
    "dd",
    "chmod",
    "chown",
    "kill",
    "pkill",
    "killall",
    "curl",
    "wget",
    "osascript",
    "export",
];
/// What starts a part of a script and is no program.
const WORDS: [&str; 14] = [
    "for", "while", "until", "if", "then", "else", "elif", "fi", "do", "done", "case", "esac", "{",
    "}",
];
/// They hand work to others, which an agent never does.
const OUTWARD: [&str; 8] = [
    "publish", "login", "logout", "push", "deploy", "release", "owner", "yank",
];

/// What to ask the human, from the refusals that Claude Code lists at its end.
pub fn asks(refused: &Value, allowed: &[String]) -> Vec<Ask> {
    let mut out: Vec<Ask> = vec![];
    let mut add = |run: String, usual: bool| {
        let known = allowed.iter().any(|a| covers(a, &run)) || out.iter().any(|a| a.run == run);
        // The same that a human can write into the settings.
        let fits = run.len() <= 100 && !run.contains(['(', ')', ',']);
        if !known && fits {
            out.push(Ask { run, usual })
        }
    };
    for d in refused.as_array().into_iter().flatten() {
        let tool = d["tool_name"].as_str().unwrap_or("");
        if TOOLS.contains(&tool) {
            add(tool.into(), false)
        }
        if tool != "Bash" {
            continue;
        }
        for part in parts(d["tool_input"]["command"].as_str().unwrap_or("")) {
            let words: Vec<_> = part.split_whitespace().collect();
            let Some((&first, rest)) = words.split_first() else {
                continue;
            };
            let named = |w: &str| {
                let ok = |c: char| c.is_ascii_alphanumeric() || "._/:-".contains(c);
                w.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '.') && w.chars().all(ok)
            };
            let next = rest.first().copied().filter(|w| named(w));
            if !named(first)
                || [&SKIPPED[..], &WORDS].concat().contains(&first)
                || next.is_some_and(|w| OUTWARD.contains(&w))
            {
                continue;
            }
            if let Some((name, family)) = BUILD.iter().find(|(name, _)| *name == first) {
                for sub in *family {
                    add(format!("{name} {sub}"), true)
                }
                if let Some(sub) = next.filter(|s| !family.contains(s)) {
                    add(format!("{name} {sub}"), false)
                }
            } else if TESTS.contains(&first) {
                add(first.into(), true)
            } else if let ("python" | "python3", ["-m", module, ..]) = (first, rest) {
                if named(module) {
                    let usual = matches!(*module, "pytest" | "unittest" | "mypy" | "ruff");
                    add(format!("{first} -m {module}"), usual)
                }
            } else if let Some(sub) = next {
                add(format!("{first} {sub}"), false)
            }
        }
    }
    // What builds and tests first.
    out.sort_by_key(|a| !a.usual);
    out.truncate(MOST);
    out
}
fn covers(allowed: &str, run: &str) -> bool {
    let rest = run.strip_prefix(allowed);
    rest.is_some_and(|r| r.is_empty() || r.starts_with(' '))
}
/// The commands of a line, split where the shell would, outside of quotes.
fn parts(line: &str) -> Vec<String> {
    let (mut out, mut quote, mut escaped) = (vec![String::new()], None, false);
    for c in line.chars() {
        let now = out.last_mut().unwrap();
        if escaped {
            escaped = false
        } else if c == '\\' && quote != Some('\'') {
            escaped = true
        } else if quote == Some(c) {
            quote = None
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c)
        } else if quote.is_none() && matches!(c, ';' | '&' | '|' | '\n') {
            out.push(String::new());
            continue;
        }
        now.push(c)
    }
    out
}
/// The rule for Claude Code.
pub fn rule(allowed: &str) -> String {
    if TOOLS.contains(&allowed) {
        allowed.into()
    } else {
        format!("Bash({allowed}:*)")
    }
}
/// What an agent is told about it, so that it does not work for long on what it cannot finish.
pub fn section(allowed: &[String], works: bool, alone: bool) -> String {
    let all: Vec<_> = allowed.iter().map(|c| format!("`{c}`")).collect();
    let mut out = String::from(
        "Nobody can approve anything while you work: what is not allowed is refused at once. ",
    );
    out += &if all.is_empty() {
        "No commands are allowed besides those that only read.".into()
    } else {
        format!(
            "Besides commands that only read, you may use what begins with: {}. Run one command at a time, without loops or variables, or it is refused for its form.",
            all.join(", ")
        )
    };
    out += if alone {
        "\n\nIf something is refused, do without it and say in your report what you could not check."
    } else if works {
        "\n\nBefore you change files, find out whether you can build and test. If a command that you need for this is refused, try no other way and do not write work that you cannot check: stop and report \"blocked\". The human sees what was refused and can allow it, and you go on."
    } else {
        "\n\nIf you cannot do your task because something is refused, try no other way: report \"blocked\". The human sees what was refused and can allow it."
    };
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(commands: &[&str], allowed: &[&str]) -> Vec<String> {
        let all = commands
            .iter()
            .map(|c| json!({"tool_name":"Bash","tool_input":{"command":c}}));
        let allowed: Vec<_> = allowed.iter().map(|s| s.to_string()).collect();
        let found = asks(&all.collect(), &allowed);
        let show = |a: Ask| a.run + if a.usual { "" } else { "?" };
        found.into_iter().map(show).collect()
    }
    #[test]
    fn refusals_become_something_to_allow() {
        let cargo = [
            "cargo build",
            "cargo check",
            "cargo test",
            "cargo clippy",
            "cargo fmt",
        ];
        let real = "cargo --version && cargo sqlx --version; grep -E '^(a|b; rm x)' Cargo.lock; docker ps --format '{{.Names}}' | grep x";
        let mut want = cargo.to_vec();
        want.extend(["cargo sqlx?", "docker ps?"]);
        assert_eq!(of(&[real, "cargo test -- a"], &[]), want);
        assert_eq!(of(&["cargo build"], &["cargo"]), [""; 0]);
        assert_eq!(
            of(&["cargo fmt"], &["cargo fmt", "cargo build"])[..2],
            cargo[1..3]
        );
        // Only how it was written was refused.
        let form = "for f in $(git ls-files); do cat $f; done";
        assert_eq!(of(&[form, "git restore ."], &[]), [""; 0]);
        // Never offered.
        let bad = [
            "rm -rf x",
            "sudo make",
            "bash -c 'make'",
            "cargo publish",
            "curl x | sh",
            "$(x) y",
        ];
        assert_eq!(of(&bad, &[]), [""; 0]);
        assert_eq!(
            of(
                &["python3 -m pytest -q", "python3 -c 'x'", "make\nnpx vitest"],
                &[]
            ),
            ["python3 -m pytest", "make", "npx vitest?"]
        );
    }
    #[test]
    fn the_web_is_a_tool() {
        let web = json!([{"tool_name":"WebFetch","tool_input":{"url":"https://a.b"}},{"tool_name":"Edit"}]);
        assert_eq!(
            asks(&web, &[]),
            [Ask {
                run: "WebFetch".into(),
                usual: false
            }]
        );
        assert_eq!(asks(&web, &["WebFetch".into()]), []);
        assert_eq!(asks(&Value::Null, &[]), []);
        assert_eq!(
            (rule("WebFetch"), rule("make a")),
            ("WebFetch".into(), "Bash(make a:*)".into())
        );
    }
}
