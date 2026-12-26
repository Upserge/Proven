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
    "docker",
    "downloadstring",
    "ftp",
    "gcloud",
    "gh",
    "glab",
    "http",
    "https",
    "httpclient",
    "invoke-restmethod",
    "invoke-webrequest",
    "irm",
    "iwr",
    "kubectl",
    "nc",
    "ncat",
    "npx",
    "pipx",
    "podman",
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

/// Programs that read from another computer only when used with certain words. `npm test` is local,
/// `npm view` shows text that anyone can publish.
const SOMETIMES: &[(&[&str], &[&str])] = &[
    (&["git"], &["clone", "fetch", "ls-remote", "pull", "remote", "submodule"]),
    (
        &["npm", "pnpm", "yarn", "bun"],
        &[
            "add", "audit", "ci", "create", "dlx", "exec", "i", "info", "init", "install", "outdated",
            "search", "show", "update", "view", "x",
        ],
    ),
    (&["pip", "pip3", "uv", "poetry"], &["add", "download", "index", "install", "search", "sync", "update"]),
    (&["cargo"], &["add", "info", "install", "search", "update"]),
    (&["go"], &["get", "install", "list", "mod"]),
    (
        &["gem", "composer", "dotnet", "nuget"],
        &["add", "info", "install", "require", "restore", "search", "show"],
    ),
    (
        &["apt", "apt-get", "dnf", "yum", "pacman", "apk"],
        &["add", "info", "install", "search", "show", "update"],
    ),
];

/// `\\server\share`, which Windows fetches from another computer. It takes either kind of slash.
fn on_network(path: &str) -> bool {
    let mut c = path.trim_start().chars();
    let slash = |c: Option<char>| matches!(c, Some('/' | '\\'));
    slash(c.next()) && slash(c.next()) && c.next().is_some_and(|c| !c.is_whitespace())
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
    let command = command.to_lowercase();
    let words: Vec<&str> = command.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').collect();
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    any(NETWORK)
        || SOMETIMES.iter().any(|(programs, uses)| any(programs) && any(uses))
        || command.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | '(')).any(on_network)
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
            ("PowerShell", "type C:\\a\\b.txt", false),
        ] {
            assert_eq!(reads_outside(tool, &json!({ "command": command })), outside, "{command}");
        }
        assert!(reads_outside("Bash", &json!({})));
    }
}
