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

/// Words in a shell command that mean it probably reads from another computer.
const NETWORK: &[&str] = &[
    "aws",
    "az",
    "brew",
    "bunx",
    "choco",
    "curl",
    "dig",
    "docker",
    "docker-compose",
    "downloadstring",
    "ftp",
    "gcloud",
    "gh",
    "glab",
    "httpclient",
    "invoke-restmethod",
    "invoke-webrequest",
    "irm",
    "iwr",
    "kubectl",
    "nc",
    "ncat",
    "npx",
    "nslookup",
    "pipx",
    "podman",
    "resolve-dnsname",
    "rsync",
    "scoop",
    "scp",
    "sftp",
    "ssh",
    "start-bitstransfer",
    "uvx",
    "webclient",
    "wget",
    "winget",
];

/// Programs that read from another computer only when asked to do certain things. `npm test` is local,
/// `npm view` shows text that anyone can publish.
const SOMETIMES: &[(&[&str], &[&str])] = &[
    (&["git"], &["clone", "fetch", "ls-remote", "pull", "submodule"]),
    (
        &["npm", "pnpm", "yarn", "bun"],
        &[
            "add", "audit", "ci", "create", "dlx", "exec", "i", "info", "init", "install", "outdated",
            "search", "show", "up", "update", "upgrade", "view", "x",
        ],
    ),
    (
        &["pip", "pip3", "uv", "poetry"],
        &["add", "download", "index", "install", "lock", "search", "sync", "update"],
    ),
    (&["cargo"], &["add", "fetch", "info", "install", "search", "update"]),
    (&["go"], &["get", "install", "mod"]),
    (
        &["gem", "composer", "dotnet", "nuget"],
        &["add", "fetch", "info", "install", "require", "restore", "search", "show", "update"],
    ),
    (
        &["apt", "apt-get", "dnf", "yum", "pacman", "apk"],
        &["add", "info", "install", "search", "show", "update", "upgrade"],
    ),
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

/// A shell command can hide what it does, so for shells this catches the ordinary cases, not a
/// determined attempt. The person's approval of the command is the protection there.
pub fn reads_outside(tool: &str, input: &Value) -> bool {
    if tool != "Bash" && tool != "PowerShell" {
        let text = |name: &&str| input.get(*name).and_then(Value::as_str);
        return !LOCAL.contains(&tool)
            || PATHS.iter().filter_map(text).any(on_network)
            || (tool == "Glob" && text(&"pattern").is_some_and(on_network));
    }
    let Some(command) = input.get("command").and_then(Value::as_str) else { return true };
    command.to_lowercase().split(['&', ';', '|', '\n']).any(part_reads_outside)
}

/// One program and its arguments, in small letters.
fn part_reads_outside(part: &str) -> bool {
    let words: Vec<&str> = part
        .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')' | '{' | '}'))
        .filter(|w| !w.is_empty())
        .collect();
    // A commit message can say anything, as long as nothing in it is run.
    if words.starts_with(&["git", "commit"]) && !part.contains('`') && !part.contains("$(") {
        return false;
    }
    words.iter().enumerate().any(|(at, word)| {
        let name = word.rsplit(['/', '\\']).next().unwrap_or("");
        let name = [".exe", ".cmd"].iter().find_map(|end| name.strip_suffix(end)).unwrap_or(name);
        let rest = &words[at + 1..];
        SOMETIMES.iter().any(|(programs, uses)| {
            programs.contains(&name) && asked_for(rest).iter().any(|w| uses.contains(w))
        }) || (name == "yarn" && asked_for(rest).is_empty())
            || (name == "git"
                && asked_for(rest).contains(&"remote")
                && rest.iter().any(|w| ["update", "show", "prune"].contains(w)))
    }) || part.contains("http://")
        || part.contains("https://")
        || words.first().is_some_and(|w| ["http", "https"].contains(w))
        || part.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').any(|w| NETWORK.contains(&w))
        || names_network(part)
}

/// What a program is asked to do: the first word after its options. A word right after an option may
/// belong to that option, as in `git -C folder pull`, so the search goes on after it.
fn asked_for<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut found = vec![];
    let mut after_option = false;
    for word in words {
        if word.starts_with('-') {
            after_option = true;
            continue;
        }
        found.push(*word);
        if !after_option {
            break;
        }
        after_option = false;
    }
    found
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
    fn commands() {
        for (tool, command, outside) in [
            ("Bash", "cargo test --locked", false),
            ("Bash", "git status && git commit -m 'a night of work'", false),
            ("Bash", "/usr/bin/curl -s example.com", true),
            ("PowerShell", "CURL.EXE example.com", true),
            ("PowerShell", "(Invoke-WebRequest example.com).Content", true),
            ("Bash", "python3 -c 'get(\"https://example.com\")'", true),
            ("Bash", "git -C repo pull", true),
            ("Bash", "gh api user", true),
            ("Bash", "git remote update", true),
            ("Bash", "npm test && npm run build", false),
            ("Bash", "npm view left-pad readme", true),
            ("Bash", "npx cowsay", true),
            ("Bash", "pip install requests", true),
            ("Bash", "cargo add serde", true),
            ("Bash", "go get example.com/x", true),
            ("Bash", "docker run alpine", true),
            ("PowerShell", "winget show git", true),
            ("PowerShell", "type \\\\evil.example\\share\\a.txt", true),
            ("PowerShell", "Get-Content \"\\\\evil.example\\a.txt\"", true),
            ("PowerShell", "Get-Content -Path:\\\\evil.example\\s\\a.txt", true),
            ("PowerShell", "gc a.txt,\\\\evil.example\\s\\a.txt", true),
            ("PowerShell", "gc \\\\$h\\s\\a.txt", true),
            ("Bash", "cat <//evil.example/s/a", true),
            ("Bash", "cat \\\\\\\\evil.example\\\\s\\\\a", true),
            ("Bash", "cat src//lib.rs ..//a/b # // comment", false),
            ("Bash", "grep -E '\\\\d+' notes.txt", false),
            ("Bash", "cd app && yarn", true),
            ("Bash", "yarn --frozen-lockfile", true),
            ("Bash", "yarn test", false),
            ("Bash", "docker-compose logs", true),
            ("Bash", "git add . && git commit -m 'update docs, pull in the docker change'", false),
            ("Bash", "git commit -m \"$(curl example.com)\"", true),
            ("Bash", "git show HEAD && git stash list && git remote -v", false),
            ("Bash", "npm --prefix web install", true),
            ("Bash", "npm run update", false),
            ("Bash", "sudo apt-get install jq", true),
            ("Bash", "python3 -m pip install requests", true),
            ("PowerShell", "& \"C:\\Program Files\\Git\\cmd\\git.exe\" pull", true),
            ("Bash", "echo $(git pull)", true),
            ("Bash", "yarn upgrade", true),
            ("Bash", "nslookup -type=txt evil.example", true),
            ("PowerShell", "type C:\\a\\b.txt", false),
        ] {
            assert_eq!(reads_outside(tool, &json!({ "command": command })), outside, "{command}");
        }
        assert!(reads_outside("Bash", &json!({})));
    }
}
