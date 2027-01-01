# Working on Proven

- Decisions about what Claude may do belong in `crates/core`, with a rule in `proofs/Proofs.lean` and its name in `proofs/rules.txt`. Add a deliberate bug to `proofs/mutants.py` for each new rule.
- `crates/core` has no files, network, clock, threads or `unsafe`. Keep it to simple recursion and matches, so it can be translated.
- Never weaken a rule, remove a line from `rules.txt`, or skip a check to make a change pass. Say what is in the way instead.
- `proofs/ProvenCore.lean` is generated. Never edit it.
- When `claude` sends something unknown, refuse it and carry on. Never treat it as permission.
- Windows is the first platform. Code that differs by platform needs a test that runs on both.
- Write message definitions from observed traffic. Do not copy Anthropic's Agent SDK.

## Using GitHub's computers

The owner gets an email for each run that fails, so a failed run should mean that something is wrong.

- Run `./check.sh` before each push to a pull request, and fix what it finds first. Push finished work, not each step: a newer push cancels the checks of the one before.
- To try something out on GitHub, such as on its Windows, use a workflow of its own that starts only on pushes to your branch. Give every job `continue-on-error: true`. The run then counts as passed even when the trial fails, so read the result from the job, never from the run. Remove the workflow before the pull request is merged.
- Never put `continue-on-error` in `checks.yml`, or move a check out of it into a trial.

## Merging

The owner has asked for pull requests to be merged without waiting for them, once reviewed:

1. Every check passes on the newest commit.
2. A separate reviewer that did not write the change (`/code-review`) has read the newest commit, and no important finding is open. Write its result in the pull request description.
3. Then squash and merge, naming the commit that was reviewed.

Leave the merge to the owner when a change touches `proofs/rules.txt`, or anything in `proofs/Proofs.lean` other than proof steps (every `def`, `inductive`, `structure` and theorem statement there is part of what the rules mean), weakens a check or this process, adds a licence, publishes anything outside the repository, or when a finding is disputed.
