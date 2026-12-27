# Proven

A desktop app for Claude CLI, written in Rust. It starts the unmodified `claude` program that is already on your computer and shows its requests to you. An independent project, not made or endorsed by Anthropic.

There is no window yet. This is the engine and a plain terminal front end:

```
cargo run -p proven-harness -- path/to/project
```

To try it on Windows without installing Rust, see [docs/try-on-windows.md](docs/try-on-windows.md).

## How a change is kept from breaking things

| Part | What it does | How it is checked |
| --- | --- | --- |
| `crates/core` | Makes every decision that lets Claude act | Proven in Lean for every possible sequence of events |
| `crates/harness` | Starts `claude`, reads its messages, finds and checks programs and folders | Tests against a misbehaving stand-in and the real `claude`, on Windows and Linux |
| `crates/history` | Saves, searches, reopens and deletes chats | Tests, including the real `claude`, on Windows and Linux |
| `crates/memory` | Keeps the notes that a project's chats share, and works out what each running chat should be told next | Tests, including one that kills it mid-write |
| `crates/testkit` | The stand-ins | Not shipped |

The harness can only tell `claude` "allowed" by using up an `Approval`, and only the core can make one. The Rust compiler enforces that.

The rules are in `proofs/Proofs.lean`; search for "RULE". **A change to a rule, or to the shared vocabulary above it, needs a person to agree with it.** Proofs show that the code follows the rules, not that the rules are the right ones.

Not proven: `claude` itself, the Rust compiler, the translator, the operating system, and whether the harness reports events truthfully. If `claude`'s own settings already allow a tool, it never asks, so the core never sees it.

Shared notes: a note waits for you if its chat has read the web or a connected tool. A shell command counts as reading from outside unless every part of it is on a short list of local ones. A project's own scripts and tests are on it, although they could download something. Text that looks like a password or key is refused, but no such check finds every secret.

## Checks

```
cargo test
proofs/tools.sh && proofs/check.sh      # Linux
python3 proofs/mutants.py               # breaks the core 32 ways; every one must be caught
CLAUDE_BIN=/path/to/claude cargo test -p testkit -p proven-history --test real -- --ignored
```

After changing `crates/core`, run `proofs/check.sh --update` and commit `proofs/ProvenCore.lean`.
