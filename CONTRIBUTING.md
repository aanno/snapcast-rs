# Contributing to snapcast-rs

## Development

Use the repository's Rust toolchain and run the relevant checks before opening a
pull request:

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --all-targets -- -D warnings
```

Keep a pull request focused. Describe the behaviour changed, compatibility
impact and verification performed. Conventional Commit titles and commit
subjects are checked by CI.

## Contribution licence

External pull request authors, commit authors, and named co-authors grant
[Apache-2.0](LICENSES/Apache-2.0.txt) rights to everyone for their own
contributions. Read the [English CLA](CONTRIBUTION-LICENSE.md) and its
[German translation](CONTRIBUTION-LICENSE.de.md). The project is distributed
under [GPL-3.0-only](LICENSE).

1. Open a PR and follow the instructions in the Contribution licence workflow
   summary. Post the exact declaration as an unedited top-level comment from
   your own GitHub account. If the summary lists earlier commits, verify their
   attribution and include the listed historical grant in the same comment.
   Contact a maintainer before accepting if the list needs correction or you
   need a rights holder to authorise the grant.
2. On subsequent PRs, post the current declaration and, if you already granted
   the same historical list, add a blank line and
   `Previous historical grant: <URL of your original PR comment>`.
3. Sign off on every commit containing your material using `git commit -s`.
   Every named co-author adds a matching `Signed-off-by:` trailer. GitHub must
   link each author email to the account that posts the corresponding declaration.
4. Identify third-party and AI-assisted material, including applicable sources
   and licences. Obtain permission for employer-owned or confidential material
   before submission.

The `contribution-licence/v2` head status is required for merges to
`main`. Checks use the policy from `main` and run on PR updates, comment
creation, edits and deletions. The project owner and approved project bots
are exempt for their own work on same-repository PRs. External contributors
on those PRs still need their own declarations and sign-offs.

The historical list covers GitHub-linked authors and co-authors in the Git
history reachable from [the historical baseline](https://github.com/metaneutrons/snapcast-rs/commit/f5420d2064966f28639c8ea0cc49758e3222243e).
Before rollout, update the baseline SHA in the checker and this document if new
third-party contributions have landed. Contributions whose attribution is
missing from GitHub need a separately recorded declaration with their exact
PRs or commits. Contributors who do not open another PR may give the same
historical grant separately. Retain the declaration and its list.

For distributions that include Apache-2.0 contributions, include the
[Apache-2.0 licence text](LICENSES/Apache-2.0.txt) and preserve applicable
notices as required by section 4.
