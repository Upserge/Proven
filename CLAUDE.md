# Working on Proven

- Decisions about what Claude may do belong in `crates/core`, with a rule in `proofs/Proofs.lean` and its name in `proofs/rules.txt`. Add a deliberate bug to `proofs/mutants.py` for each new rule.
- `crates/core` has no files, network, clock, threads or `unsafe`. Keep it to simple recursion and matches, so it can be translated.
- Never weaken a rule, remove a line from `rules.txt`, or skip a check to make a change pass. Say what is in the way instead.
- `proofs/ProvenCore.lean` is generated. Never edit it.
- When `claude` sends something unknown, refuse it and carry on. Never treat it as permission.
- Windows is the first platform. Code that differs by platform needs a test that runs on both.
- Write message definitions from observed traffic. Do not copy Anthropic's Agent SDK.

## Merging

The owner has asked for pull requests to be merged without waiting for them, once reviewed:

1. Every check passes on the newest commit.
2. A separate reviewer that did not write the change (`/code-review`) has read the newest commit, and no important finding is open. Write its result in the pull request description.
3. Then squash and merge, naming the commit that was reviewed.

Leave the merge to the owner when a change touches `proofs/rules.txt`, or anything in `proofs/Proofs.lean` other than proof steps (every `def`, `inductive`, `structure` and theorem statement there is part of what the rules mean), weakens a check or this process, adds a licence, publishes anything outside the repository, or when a finding is disputed.
