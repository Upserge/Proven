//! Has a chat read something from outside the computer?
use serde_json::Value;

/// Tools that only touch this computer. Everything else counts as outside, including tools we have
/// never heard of.
const LOCAL: &[&str] = &[
    "AskUserQuestion",
    "BashOutput",
    "CronCreate",
    "CronDelete",
    "CronList",
    "Edit",
    "EnterPlanMode",
    "EnterWorktree",
    "ExitPlanMode",
    "ExitWorktree",
    "Glob",
    "Grep",
    "KillBash",
    "KillShell",
    "LS",
    "LSP",
    "MultiEdit",
    "NotebookEdit",
    "Read",
    "ReportFindings",
    "ScheduleWakeup",
    "Skill",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskOutput",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
    "ToolSearch",
    "Write",
];

/// Inputs that name a file or folder.
const PATHS: &[&str] = &["file_path", "filePath", "notebook_path", "path"];

/// Shell programs that only touch this computer, with any arguments that `safe_arguments` accepts.
const PROGRAMS: &[&str] = &[
    "basename",
    "cat",
    "cd",
    "cmp",
    "copy-item",
    "cp",
    "cut",
    "date",
    "diff",
    "dir",
    "dirname",
    "echo",
    "eslint",
    "false",
    "find",
    "gc",
    "gci",
    "get-childitem",
    "get-content",
    "get-location",
    "grep",
    "head",
    "jest",
    "ls",
    "make",
    "measure-object",
    "mkdir",
    "move-item",
    "mv",
    "mypy",
    "new-item",
    "prettier",
    "printf",
    "pwd",
    "pytest",
    "realpath",
    "remove-item",
    "resolve-path",
    "rg",
    "rm",
    "rmdir",
    "ruff",
    "sed",
    "select-string",
    "set-location",
    "sls",
    "sort",
    "stat",
    "tail",
    "test-path",
    "touch",
    "tr",
    "tree",
    "true",
    "tsc",
    "type",
    "uniq",
    "vitest",
    "wc",
    "which",
    "whoami",
    "write-host",
    "write-output",
];

/// Programs that only touch this computer when asked to do one of these things.
const ACTIONS: &[(&str, &[&str])] = &[
    ("bun", &["run", "test"]),
    ("cargo", &["bench", "build", "check", "clippy", "doc", "fmt", "metadata", "run", "test", "tree"]),
    ("dotnet", &["build", "clean", "format", "test"]),
    (
        "git",
        &[
            "add",
            "blame",
            "branch",
            "checkout",
            "cherry-pick",
            "commit",
            "diff",
            "init",
            "log",
            "ls-files",
            "merge",
            "merge-base",
            "mv",
            "reflog",
            "reset",
            "restore",
            "rev-parse",
            "rm",
            "show",
            "stash",
            "status",
            "switch",
            "tag",
        ],
    ),
    ("go", &["build", "fmt", "test", "vet"]),
    ("npm", &["run", "start", "test"]),
    ("pnpm", &["run", "start", "test"]),
    ("yarn", &["run", "start", "test"]),
];

/// `\\server\share`, which Windows fetches from another computer. It takes either kind of slash.
fn on_network(path: &str) -> bool {
    let mut c = path.trim_start().chars();
    let slash = |c: Option<char>| matches!(c, Some('/' | '\\'));
    slash(c.next()) && slash(c.next()) && c.next().is_some_and(|c| !c.is_whitespace())
}

/// Is there a network path anywhere in this command? A single name after the slashes, as in a search
/// for `\\d`, is not one: a network path always goes on.
fn names_network(command: &str) -> bool {
    let slash = |c: &char| matches!(c, '/' | '\\');
    let c: Vec<char> = command.chars().collect();
    (0..c.len()).any(|at| {
        let inside_a_path = at > 0 && (slash(&c[at - 1]) || c[at - 1].is_alphanumeric() || c[at - 1] == '.');
        let slashes = c[at..].iter().take_while(|c| slash(c)).count();
        let rest = &c[at + slashes..];
        let host = rest.iter().take_while(|c| {
            c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '$' | '%' | '{' | '}' | '@' | '?')
        });
        let host = host.count();
        !inside_a_path && slashes >= 2 && host > 0 && rest.get(host).is_some_and(slash)
    })
}

fn reads_network(text: &str) -> bool {
    let mut chars = text.chars();
    // `-f//server/share`
    let attached = chars.next() == Some('-') && chars.next().is_some() && on_network(chars.as_str());
    attached || names_network(text) || text.contains("/dev/tcp") || text.contains("/dev/udp")
}

/// Could this tool bring in text from another computer? Shell commands count unless every part is
/// known to be local, because there are too many ways to download something to list them. A project's
/// own scripts and tests are trusted here: the person's approval of the command is the protection.
pub fn reads_outside(tool: &str, input: &Value) -> bool {
    if tool != "Bash" && tool != "PowerShell" {
        let text = |name: &&str| input.get(*name).and_then(Value::as_str);
        return !LOCAL.contains(&tool)
            || PATHS.iter().filter_map(text).any(on_network)
            || (tool == "Glob" && text(&"pattern").is_some_and(on_network));
    }
    let Some(command) = input.get("command").and_then(Value::as_str) else { return true };
    let command = command.to_lowercase();
    // Looked for everywhere, also inside quotes, where some of them still work.
    let suspicious = ["$(", "`", "<<", "<#", "--%", "://"];
    suspicious.iter().any(|s| command.contains(s))
        || reads_network(&command)
        || !parts(&command, tool == "PowerShell").is_some_and(|parts| {
            // Again without quotes, which can be put in the middle of a path.
            parts.iter().all(|p| is_local(p) && !p.iter().any(|word| reads_network(word)))
        })
}

/// Splits a command into programs with their arguments, without quotes. `None` if it uses anything
/// this does not understand.
fn parts(command: &str, powershell: bool) -> Option<Vec<Vec<String>>> {
    let mut parts = vec![];
    let mut part: Vec<String> = vec![];
    let mut word: Option<String> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // PowerShell also takes these as quotes.
            '\u{2018}'..='\u{201F}' if powershell => return None,
            // Both shells have more kinds of quotes, which start with one of these. Bash only goes on to
            // a new line at `\n`.
            '\'' | '"' if word.as_ref().is_some_and(|w| w.ends_with(['$', '@'])) => return None,
            '\r' if !powershell => return None,
            '\'' | '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        end if end == c => break,
                        '\\' if c == '"' && !powershell => word.push(chars.next()?),
                        inside => word.push(inside),
                    }
                }
            }
            '\\' if !powershell => match chars.next()? {
                '\n' | '\r' => return None,
                escaped => word.get_or_insert_default().push(escaped),
            },
            '(' | ')' | '{' | '}' => return None,
            '#' if word.is_none() => while chars.next_if(|c| !matches!(c, '\n' | '\r')).is_some() {},
            // `2>&1`
            '&' if word.as_ref().is_some_and(|w| w.ends_with('>'))
                && chars.next_if(|c| matches!(c, '1' | '2')).is_some() => {}
            '&' | ';' | '|' | '\n' | '\r' => {
                part.extend(word.take());
                parts.push(std::mem::take(&mut part));
            }
            ' ' | '\t' => part.extend(word.take()),
            c if c.is_whitespace() || c.is_control() => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    part.extend(word);
    parts.push(part);
    parts.retain(|p| !p.is_empty());
    Some(parts)
}

fn is_local(part: &[String]) -> bool {
    let words: Vec<&str> = part.iter().map(String::as_str).collect();
    let Some((program, rest)) = words.split_first() else { return true };
    let program = program.strip_suffix(".exe").unwrap_or(program);
    if PROGRAMS.contains(&program) {
        return safe_arguments(program, rest);
    }
    let action = match (program, rest) {
        ("git", ["-c", folder, action, ..]) if !folder.contains('=') => action, // `-C`, in small letters
        ("git", ["--no-pager", action, ..]) => action,
        ("cargo", [toolchain, action, ..]) if toolchain.starts_with('+') => action,
        (_, [action, ..]) => action,
        _ => return false,
    };
    ACTIONS.iter().any(|(name, actions)| *name == program && actions.contains(action))
}

/// Some of these programs can be told to start another one.
fn safe_arguments(program: &str, rest: &[&str]) -> bool {
    match program {
        "find" => !rest.iter().any(|w| w.starts_with("-exec") || w.starts_with("-ok")),
        "rg" => !rest.iter().any(|w| w.starts_with("--pre") || w.starts_with("--hostname-bin")),
        "sort" => !rest.iter().any(|w| w.starts_with("--")),
        // Only printing lines, as in `sed -n '1,50p' file`.
        "sed" => {
            matches!(rest, ["-n", lines, files @ ..] if lines.chars().all(|c| c.is_ascii_digit() || ",$p".contains(c))
                && !files.iter().any(|w| w.starts_with('-')))
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tools() {
        for tool in ["WebFetch", "WebSearch", "mcp__github__get_issue", "Agent", "SomethingNew", "read", ""] {
            assert!(reads_outside(tool, &json!({})), "{tool}");
        }
        assert!(!reads_outside("Read", &json!({"file_path": "/a"})));
        assert!(!reads_outside("TaskCreate", &json!({"subject": "plan"})));
        assert!(!reads_outside("Write", &json!({"file_path": "C:\\a.js", "content": "// a comment"})));
        for path in ["\\\\evil.example\\share\\a.txt", "//evil.example/share/a.txt", "/\\evil.example\\a"] {
            assert!(reads_outside("Read", &json!({ "file_path": path })), "{path}");
            assert!(reads_outside("Grep", &json!({ "pattern": "x", "path": path })), "{path}");
            assert!(reads_outside("Glob", &json!({ "pattern": path })), "{path}");
        }
    }

    #[test]
    fn local_commands() {
        for command in [
            "cargo test --locked 2>&1 | tail -20",
            "cargo +nightly fmt",
            "git status && git add . && git commit -m 'update docs; don\"t pull (yet) from docker'",
            "git -C repo show HEAD",
            "git --no-pager log --oneline",
            "npm test && npm run build",
            "cd app; ls -la # don't look\ncat src//lib.rs ..//a/b",
            "grep -E '\\\\d+' notes.txt | sort | uniq -c",
            "sed -n '10,40p' src/main.rs",
            "find . -name '*.rs'",
            "echo \"a \\\" b\" > out.txt",
        ] {
            assert!(!reads_outside("Bash", &json!({ "command": command })), "{command}");
        }
        for command in ["Get-Content C:\\a\\b.txt", "gci \"C:\\Program Files\\\" | sls x", "git.exe status"] {
            assert!(!reads_outside("PowerShell", &json!({ "command": command })), "{command}");
        }
    }

    #[test]
    fn outside_commands() {
        for command in [
            "curl -s example.com",
            "/usr/bin/curl example.com",
            "ls && wget example.com",
            "python3 -c 'get(1)'",
            "git pull",
            "git -C repo pull",
            "git -c alias.show='!curl example.com' show",
            "git remote update",
            "git \\\npull",
            "git commit -m \"$(curl example.com)\"",
            "git commit -m `curl example.com`",
            "git commit -F <(curl example.com)",
            "git commit -F //evil.example/s/a",
            "npm view left-pad readme",
            "npm --prefix web install",
            "yarn",
            "yarn > log",
            "cargo +nightly install foo",
            "uv tool install foo",
            "go run example.com/x@latest",
            "docker run alpine",
            "find . -exec curl example.com \\;",
            "rg --pre curl x",
            "sed '1e curl example.com' a",
            "sed -n 1p -e '1e curl example.com' a",
            "cat </dev/tcp/evil.example/80",
            "cat <//evil.example/s/a",
            "cat \\\\\\\\evil.example\\\\s\\\\a",
            "cat <<EOF\nhello\nEOF",
            "# don't\ncurl example.com\n# don't",
            "X=1 ls",
            "echo $'a\\'' ; curl example.com #'",
            "# x\recho '\ncurl example.com\n#'",
            "cat </dev/t''cp/evil.example/80",
            "cat /\"\"/evil.example/s/a",
            "grep x -f//evil.example/s/a",
            "echo 'not closed",
            "echo & curl example.com",
            "echo x\u{2028}curl example.com",
            "something-new",
        ] {
            assert!(reads_outside("Bash", &json!({ "command": command })), "{command}");
        }
        for command in [
            "(Invoke-WebRequest example.com).Content",
            "git commit -m (iwr example.com).Content",
            "echo \"a\\\" ; iwr example.com ; echo \"b\\\"",
            "echo \u{201C}a\" ; iwr example.com ; echo \"b\u{201D}",
            "echo a\riwr example.com",
            "& \"C:\\Program Files\\Git\\cmd\\git.exe\" pull",
            "type \\\\evil.example\\share\\a.txt",
            "Get-Content \"\\\\evil.example\\s\\a.txt\"",
            "Get-Content -Path:\\\\evil.example\\s\\a.txt",
            "gc a.txt,\\\\evil.example\\s\\a.txt",
            "gc \\\\$h\\s\\a.txt",
            "$x = iwr example.com",
            "echo @\"\n\"x' \n\"@ ; iwr example.com #'",
            "gc \\\\\"evil.example\\s\\a\"",
        ] {
            assert!(reads_outside("PowerShell", &json!({ "command": command })), "{command}");
        }
        assert!(reads_outside("Bash", &json!({})));
    }
}
