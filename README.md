# Proven

A desktop app for Claude CLI, written in Rust. It starts the unmodified `claude` program that is already on your computer and shows its requests to you. An independent project, not made or endorsed by Anthropic.

On Windows, download [Proven-Setup.exe](https://github.com/Upserge/Proven/releases/latest/download/Proven-Setup.exe) and open it. It installs for you alone, so it needs no administrator. To build it yourself:

```
cargo build --release
target/release/proven-window
```

There is also a plain terminal front end: `cargo run -p proven-harness -- path/to/project`

For a first tour, see [docs/try-on-windows.md](docs/try-on-windows.md). What the painted looks learn from is in [docs/credits.md](docs/credits.md).

## The picture of the day

Each time Claude finishes something, the picture of the day gets another layer of paint, up to eight. It counts when Claude has done something with a tool and then ends its turn without trouble. Talk alone does not count, and neither do the notes and messages that the chats of a project share. A day begins at 4 in the morning, and a day off leaves no gap. You can look at all your pictures, or turn them off in the settings.

Only a number that makes your pictures yours and the number of layers of each day are kept, in `pictures.json` in Proven's own folder on your computer. That goes on while the pictures are turned off. They are painted from those numbers when they are shown.

## How a change is kept from breaking things

| Part | What it does | How it is checked |
| --- | --- | --- |
| `crates/browser` | Shows web pages in the window on Windows. Claude is given no way to reach it | Tests of which addresses can be opened, and the run through the real window |
| `crates/core` | Makes every decision that lets Claude act | Proven in Lean for every possible sequence of events |
| `crates/harness` | Starts `claude`, reads its messages, finds and checks programs and folders | Tests against a misbehaving stand-in and the real `claude`, on Windows and Linux |
| `crates/engine` | The background process: runs several sessions at once, outlives the window, hosts the chat history and the shared notes, keeps the activity record | Tests with several windows, killed processes and a misbehaving `claude`, on Windows and Linux |
| `crates/link` | The connection between a window and the background process, and every message they exchange | The same tests |
| `crates/terminal` | Runs your shell for the terminal in the window. Claude is given no way to reach it | Tests that use a real shell on Windows and Linux |
| `crates/window` | What you see, laid out like Claude Desktop. It reports what you press and never decides anything | Tests of everything it shows and asks for, and a run through the real window on Windows |
| `crates/paint` | Paints the picture of the day, from nothing but a number and how many layers it has | Tests that a day looks the same for ever, on Windows and Linux |
| `crates/history` | Saves, searches, reopens and deletes chats | When a chat may be added to or deleted is proven in the core. The rest, such as removing every file, is tested, also with the real `claude`, on Windows and Linux |
| `crates/memory` | Keeps the notes that a project's chats share, and works out what each running chat should be told next | Which notes may reach a chat is proven in the core. The rest is tested, on Windows and Linux |
| `crates/update` | Finds, checks and installs a newer version, on Windows | Tests of every way that can go, and a run in which the real installer updates an open window |
| `crates/testkit` | The stand-ins | Not shipped |

The harness can only tell `claude` "allowed" by using up an `Approval`, and only the core can make one. The Rust compiler enforces that.

You choose how much Claude may do without asking. **Manual** asks before it changes files or runs commands. **Accept edits** lets it change and delete files in the project folder, and asks for the rest. **Plan** lets it look around and write a plan, which you approve before it begins. `claude` itself decides what falls under each mode. The core decides which mode it is told to use, in the same way as above, and ends it if it says that it is in another one that asks less. The modes in which Claude or a check at the model service decides instead of you are not offered.

Before every tool, `claude` tells Proven what it is about to do, whatever its own settings allow. The core lets it go on without a question only if the tool just looks around in the project folder, or changes files there in Accept edits. Everything else has to ask you, also what you once allowed in `claude`'s settings. What is not written plainly enough to tell counts as everything else, and so does git in a repository with unusual settings. Settings in the project, which is nearly every file and folder whose name begins with a dot, are never changed or deleted without a question. If one of them only points to an ordinary file, that file is changed like any other. What `claude` keeps for itself, such as its plans and its own notes about the project, it may read and write. If `claude` says that a tool succeeded which neither Proven nor you let through, it is ended. One that failed looks the same as one that was refused, so that is not noticed.

The rules are in `proofs/Proofs.lean`; search for "RULE". **A change to a rule, or to the shared vocabulary above it, needs a person to agree with it.** Proofs show that the code follows the rules, not that the rules are the right ones.

A window can only report what the person pressed. The background process refuses a connection from another person's programs, and from `claude` or anything `claude` started, so that Claude cannot press Allow. It also only accepts programs installed next to it.

These checks stop scripts and accidents, not a determined attack: a program you allow Claude to run has all the rights of your account. On Windows it could ask a system service to start something outside the group that gets cleaned up. On Linux it can leave that group by itself, and ordinary programs can also stay behind there if the background process is killed.

Not proven: `claude` itself, the Rust compiler, the translator, the operating system, and whether the harness reports events truthfully. So it is assumed that `claude` tells Proven about each tool and waits for the answer. That is tested with three versions of the real one. Which tools only look around is worked out by tested code, not by the core. Commands that run without being a tool are not seen: hooks, tool servers, and those written inside a skill that you start yourself. A hook that you or the project set up can also change what a tool does after Proven has looked at it, or allow it in your place. In the second case `claude` is ended, but only once the tool has run.

A ring next to the model shows how full the conversation is and how much of your plan is used, as `claude` reports it. The menu of the model also chooses how much Claude thinks before it answers.

Ctrl+O shows more or less of the steps Claude takes. What needs your answer is always shown, and so is a step that failed or was refused, unless the chat history does not say so. Chats can be put in sections of your own, archived, or deleted several at a time after one question. When Claude is done or needs you while you are in another window, Windows shows a notification with the title of the chat. The settings turn that off.

Two chats fit next to each other: hold Alt and click the second one in the list. With Ctrl, the chat gets a window of its own. The menu of each chat has both.

The page with changes lists what Claude's own editing tools changed in a chat. Where `claude` does not say which lines those were, as for its helper agents and notebooks, the page says so. What a command changed is not in it.

The folder at the top right opens a panel with the files of the chat's folder. A file opens in it to be read or edited. What you type is saved by itself, but never over a change that Claude or another program made meanwhile: then you choose which version stays. The panel only shows the settings that decide what `claude` starts by itself, and does not follow links. Claude is not told what you look at there.

Next to it, or with Ctrl+`, the panel opens a terminal: your own shell in the chat's folder, PowerShell on Windows. It is yours alone: Proven gives Claude no way to see it or type in it. What you type there is not asked about or checked. "Stop everything" stops Claude and leaves your terminal alone. Closing the window ends it.

The panel also has a browser on Windows (Ctrl+Shift+B), for a server you run on your computer or any page on the web. It uses WebView2, which is part of Windows, and keeps its cookies apart from those of your own browser. Only http and https addresses can be opened. Proven gives Claude no way to see the page or use it, and gives the page no connection to Proven.

Files that you add to a message are read by `claude` itself, wherever they are, because you named them. Pictures that you paste are kept in the app's own folder until you delete the chat.

An installed copy looks for a newer version when it opens and then once a day, at the releases of this repository on GitHub. It sends nothing about you or your chats. It installs a newer version while you work, and the window offers to restart. The download has to match the checksum in the release. Neither is signed yet, so whoever can publish a release here can update every installed copy. The settings turn this off. A copy that you built or unpacked yourself never looks.

After a restart, chats that still run go on in the background process that they started in. If the new version cannot talk to that one, the window asks you to end them first. They stay saved.

Main chats: a project can have a main chat, whose Claude can start other chats in the same folder and end them. It does so without asking you. What the other chats do is asked as usual, in each of them. A chat that was started this way gets the mode that you chose for the main chat, or the one that was chosen last for that chat if it is stricter, and cannot start chats itself. The same goes each time the main chat writes to it: if the main chat has the stricter mode, the other chat changes to it, until you choose again. It uses the model of the main chat. The last thing it says in each turn goes to its main chat, unless you were the one who stopped it.

Messages between chats: every open chat of a project can list the others and write to them, also to those of your other projects, without asking you. So what one project knows can reach another, although their notes stay apart. Chats that you open with New chat take no part. Claude is told that such a message is not from you and approves nothing. The chat that receives it works on it in its own mode, so a chat in Plan can ask one in Accept edits to change something. Only a message from its own main chat makes a chat stricter. A message from a chat that has read the web or a connected tool is passed on, and marks the chat that receives it in the same way, so that its notes wait for you too. In the list, a title that such a chat wrote is left out for chats without the mark.

At most 16 chats run in a folder, and after 50 messages sent by the chats of a folder they wait until you say something there. What waits is lost when the background process ends, but it is still in the chat that said it.

Shared notes: Claude may save and read them without asking, through two tools that the app carries itself. Every other tool goes through `claude`'s usual questions. A note waits for you if its chat has read the web or a connected tool, or got a message from a chat that had. The window lists those, and shows each one in full before you can share it. A shell command counts as reading from outside unless every part of it is on a short list of local ones. A project's own scripts and tests are on it, although they could download something. This stops accidents, not a command built to get past it. So does a chat that got a command other than a few of `claude`'s own, one that went on outside the app, and one that was running when the background process was killed, because nobody noticed what those read. The mark belongs to one chat: if that chat writes web text to a file and another chat reads the file, the other chat is not marked. Text that looks like a password or key is refused, but no such check finds every secret.

## Publish a version

1. Raise `version` in `Cargo.toml` and merge that.
2. Open [Checks](https://github.com/Upserge/Proven/actions/workflows/checks.yml), choose **Run workflow** on `main` and tick the box.

When every check has passed, the installer is published as a release, and installed copies update to it. Nothing else publishes one.

## Checks

```
./check.sh                              # before a push: everything below that applies here
cargo test
proofs/tools.sh && proofs/check.sh      # Linux
python3 proofs/mutants.py               # breaks the core 71 ways and fakes a rule in 8 ways; all must be caught
CLAUDE_BIN=/path/to/claude cargo test -p testkit -p proven-history --test real -- --ignored
```

After changing `crates/core`, run `proofs/check.sh --update` and commit `proofs/ProvenCore.lean`.

## Licence

Proven's own code is under the [Apache License 2.0](LICENSE). What it is built with keeps its own licences. The window uses [Slint](https://slint.dev) under its [royalty-free licence](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md), which asks for a credit: keep the Slint notice on the About screen. The Windows download includes the licences and copyright notices of the libraries in it, collected by `release/licences.py`.
