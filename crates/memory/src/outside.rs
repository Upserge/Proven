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

/// Programs that read from another computer only when used with certain words. `npm test` is local,
/// `npm view` shows text that anyone can publish.
const SOMETIMES: &[&str] = &[
    "apk", "apt", "apt-get", "bun", "cargo", "composer", "dnf", "dotnet", "gem", "git", "go", "npm", "nuget",
    "pacman", "pip", "pip3", "pnpm", "poetry", "uv", "yarn", "yum",
];
const USES: &[&str] = &[
    "add",
    "audit",
    "ci",
    "clone",
    "create",
    "dlx",
    "download",
    "exec",
    "fetch",
    "get",
    "i",
    "index",
    "info",
    "init",
    "install",
    "list",
    "lock",
    "ls-remote",
    "mod",
    "outdated",
    "pull",
    "remote",
    "require",
    "restore",
    "search",
    "show",
    "submodule",
    "sync",
    "up",
    "update",
    "upgrade",
    "view",
    "x",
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
    let command = command.to_lowercase();
    let words: Vec<&str> = command.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').collect();
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    any(NETWORK) || (any(SOMETIMES) && any(USES)) || words == ["yarn"] || names_network(&command)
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
            ("Bash", "yarn", true),
            ("Bash", "yarn upgrade", true),
            ("Bash", "nslookup -type=txt evil.example", true),
            ("PowerShell", "type C:\\a\\b.txt", false),
        ] {
            assert_eq!(reads_outside(tool, &json!({ "command": command })), outside, "{command}");
        }
        assert!(reads_outside("Bash", &json!({})));
    }
}
