//! Has a chat read something from outside the computer?
use serde_json::Value;

/// Tools that only touch this computer. Everything else counts as outside, including tools we have
/// never heard of.
const LOCAL: &[&str] = &[
    "AskUserQuestion",
    "BashOutput",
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
    "Skill",
    "TodoWrite",
    "ToolSearch",
    "Write",
];

/// Words in a shell command that mean it probably reads from another computer.
const NETWORK: &[&str] = &[
    "aws",
    "az",
    "curl",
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
    "rsync",
    "scp",
    "sftp",
    "ssh",
    "start-bitstransfer",
    "webclient",
    "wget",
];

const GIT: &[&str] = &["clone", "fetch", "ls-remote", "pull", "submodule"];

/// A shell command can hide what it does, so for shells this catches the ordinary cases, not a
/// determined attempt. The person's approval of the command is the protection there.
pub fn reads_outside(tool: &str, input: &Value) -> bool {
    if tool != "Bash" && tool != "PowerShell" {
        return !LOCAL.contains(&tool);
    }
    let Some(command) = input.get("command").and_then(Value::as_str) else { return true };
    let command = command.to_lowercase();
    let words: Vec<&str> = command.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').collect();
    words.iter().any(|w| NETWORK.contains(w))
        || (words.contains(&"git") && words.iter().any(|w| GIT.contains(w)))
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
        ] {
            assert_eq!(reads_outside(tool, &json!({ "command": command })), outside, "{command}");
        }
        assert!(reads_outside("Bash", &json!({})));
    }
}
