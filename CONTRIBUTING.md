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

You license your new contributions to everyone under
[Apache-2.0](LICENSES/Apache-2.0.txt) and retain your copyright. Apache-2.0
allows reuse under its terms, including in proprietary products. The project
as a whole is distributed under [GPL-3.0-only](LICENSE).

Read the full [English Contribution Licence](CONTRIBUTION-LICENSE.md) and the
[German version](CONTRIBUTION-LICENSE.de.md) before submitting code.

1. As an external pull request author, commit author, or named co-author,
   post the exact declaration as an unedited top-level comment from your own
   GitHub account after the agreement has been published.

   `I accept CONTRIBUTION-LICENSE v2 and license my contribution to this pull request under Apache-2.0.`

2. Sign off on every commit containing your material using `git commit -s`.
   Every named co-author adds a matching `Signed-off-by:` trailer. Use an
   email address GitHub links to your account for the commit or co-author
   trailer. If the check reports an unlinked author, correct the attribution
   and push again.
3. Identify third-party and AI-assisted material, including applicable sources
   and licences. Obtain permission for employer-owned or confidential material
   before submission.

GitHub requires the `contribution-licence/v2` status to pass before merging into
`main`. The check runs on pull request updates and when comments are posted,
edited, or deleted. To fix a typo in a declaration, post a fresh comment.
The check verifies GitHub's author attribution and reports on the current
pull request head. Use a unique head commit for each open pull request.
The project owner and approved project bots are exempt for their own work on
same-repository pull requests. External authors on those pull requests still
need their own declarations and sign-offs.

Version 2 applies prospectively. Earlier grants retain their terms. If your
pull request was already open when version 2 was published, post the new
declaration before merge. For historical terms, see
[Contribution Licence v1](LICENSES/CONTRIBUTION-LICENSE-v1.md).

For distributions that include Apache-2.0 contributions, include the
[Apache-2.0 licence text](LICENSES/Apache-2.0.txt) and preserve applicable
notices as required by section 4.
