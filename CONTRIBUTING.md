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

The project remains GPL-3.0-only. A separate prospective contribution licence
gives Fabian Schmieder (GitHub `metaneutrons`) a direct, non-exclusive right
to use, modify, combine, distribute and sublicense an accepted contribution,
including in proprietary products. It does not transfer copyright, change the
public GPL licence, or clear earlier or third-party code.

Read the full [English Contribution Licence](CONTRIBUTION-LICENSE.md) and the
[German version](CONTRIBUTION-LICENSE.de.md) before submitting code.

1. As an external pull request author, commit author, or named co-author,
   post the exact declaration as an unedited top-level comment from your own
   GitHub account after the agreement has been published.

   `I accept CONTRIBUTION-LICENSE v1 for my contribution to this pull request, including Fabian Schmieder's right to use, relicense, and sublicense it without copyleft.`

2. Sign off on every commit containing your material using `git commit -s`.
   Every named co-author adds a matching `Signed-off-by:` trailer. Use an
   email address GitHub links to your account for the commit or co-author
   trailer. If the check reports an unlinked author, correct the attribution
   and push again.
3. Identify third-party and AI-assisted material, including applicable sources
   and licences. Obtain permission for employer-owned or confidential material
   before submission.

GitHub requires the `contribution-licence` status to pass before merging into
`main`. The check runs on pull request updates and when comments are posted,
edited, or deleted. To fix a typo in a declaration, post a fresh comment.
The check verifies GitHub's author attribution and reports on the current
pull request head. Use a unique head commit for each open pull request.
The project owner and approved project bots are exempt for their own work on
same-repository pull requests. External authors on those pull requests still
need their own declarations and sign-offs.

The agreement applies prospectively. Earlier contributions require separate
permissions for uses outside their existing licence.
