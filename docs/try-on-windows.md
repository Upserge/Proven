# Try Proven on a Windows PC

About ten minutes. Use a personal PC, unless work has approved this. It uses your own Claude account, so it counts towards your normal usage.

## Set up

1. In PowerShell, run `claude`. Sign in if it asks, then type `/exit`. If it is not installed, run `irm https://claude.ai/install.ps1 | iex` first and open a new PowerShell window.
2. Download [Proven-Setup.exe](https://github.com/Upserge/Proven/releases/latest/download/Proven-Setup.exe) and open it. It is not signed yet, so Windows may warn you: press **More info** and then **Run anyway**. If Smart App Control blocks it, stop there and tell us. Do not turn Smart App Control off for this.
3. Press **Install**. Proven opens, and is in the Start menu from then on.
4. Make an empty folder named `proven-test` in your home folder.

## Test

| Do this | You should see |
| --- | --- |
| Press **Choose a folder** under the message box, then **Open folder**, and choose `proven-test` in your home folder. Type `Create hello.txt containing the word hi` and press Enter | A question whether you trust the folder |
| Press **Trust and start** | A card showing the file and its text |
| Press **Deny** | Claude says it could not. No file in the folder |
| Ask again, then press **Allow once** | `hello.txt` appears in the folder |
| Type `Write a 1000 word story`, then press the stop button (or Esc) while it writes | The story stops and you can type again |
| Ask for the story again, close the window while it writes, and open it again | The chat is still there, and Claude kept writing |
| Press **Stop everything** in the sidebar, then **Resume**, and ask `What file did you make?` | Claude remembers `hello.txt` |

Then look around: pin or rename a chat with the **⋯** next to it, search with Ctrl+K, choose another model under the message box, and try **Dark** and the themes in **Settings**. Ctrl+/ lists the shortcuts.

## Tell us

What did not match the table, and what `claude --version` says. A card has to appear before the file is made, whatever your Claude settings allow, so say so if none did.

To remove it, uninstall **Proven** in the Windows settings under **Apps**. It asks whether your chats, notes and settings go too. Then delete the `proven-test` folder.
