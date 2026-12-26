# Try Proven on a Windows PC

About ten minutes. Use a personal PC, unless work has approved this. It uses your own Claude account, so it counts towards your normal usage.

## Set up

1. In PowerShell, run `claude`. Sign in if it asks, then type `/exit`. If it is not installed, run `irm https://claude.ai/install.ps1 | iex` first and open a new PowerShell window.
2. Open the newest passing run in [this list](https://github.com/Upserge/Proven/actions/workflows/checks.yml?query=branch%3Amain+event%3Apush+is%3Asuccess), scroll to **Artifacts** and download **proven-windows**. You must be signed in.
3. In PowerShell, unpack it and make an empty test folder:

```powershell
Expand-Archive "$HOME\Downloads\proven-windows.zip" "$HOME\proven" -Force
Unblock-File "$HOME\proven\proven.exe"
New-Item -ItemType Directory -Force "$HOME\proven-test" | Out-Null
& "$HOME\proven\proven.exe" "$HOME\proven-test"
```

The program is not signed yet, so Windows may warn you. If Smart App Control blocks it, stop there and tell us. Do not turn Smart App Control off for this.

## Test

| Do this | You should see |
| --- | --- |
| Type `trust` | `Ready.` |
| Type `Create hello.txt containing the word hi` | A card showing the file and its text |
| Type `n 1`, using the number on the card | Claude says it could not. No file in the folder |
| Ask again, then type `y` and the new card's number | `hello.txt` appears in the folder |
| Type `Write a 1000 word story`, then `/stop` while it writes | The story stops and you can type again |
| Type `/quit` | `claude has ended` |
| Run the last command above again with `--resume` and the session shown in square brackets, then ask `What file did you make?` | Claude remembers `hello.txt` |

To resume: `& "$HOME\proven\proven.exe" --resume SESSION "$HOME\proven-test"`

## Tell us

What did not match the table, and the `claude` version and mode shown in square brackets. If no card appeared before the file was made, say so: your Claude settings may already allow it.

To remove everything, delete the `proven` and `proven-test` folders in your home folder.
