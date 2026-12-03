#!/usr/bin/env python3
"""Unit tests for scripts/check-contribution-license.py."""
from __future__ import annotations

import runpy
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

CHECKER = runpy.run_path(
    str(Path(__file__).with_name("check-contribution-license.py"))
)
DECLARATION = CHECKER["DECLARATION"]
OWNER = "metaneutrons"


def user(login: str) -> dict[str, str]:
    return {"login": login, "type": "Bot" if login.endswith("[bot]") else "User"}


def commit(
    login: str,
    *,
    email: str | None = None,
    trailers: str = "",
    sha: str = "0123456789abcdef",
) -> dict:
    email = email or f"{login}@example.org"
    return {
        "sha": sha,
        "author": user(login),
        "commit": {
            "author": {"name": login, "email": email},
            "message": "fix: exercise checker\n\n" + trailers,
        },
    }


def acceptance(
    login: str,
    *,
    edited: bool = False,
) -> dict[str, object]:
    body = DECLARATION
    return {
        "user": user(login),
        "body": body,
        "created_at": "2026-12-03T14:00:00Z",
        "updated_at": "2026-12-03T14:00:01Z" if edited else "2026-12-03T14:00:00Z",
    }


def pr(
    opener: str,
    commits: list[dict],
    *,
    body: str = "",
    count: int | None = None,
    internal: bool = False,
) -> dict:
    return {
        "user": user(opener),
        "commits": len(commits) if count is None else count,
        "body_html": "",
        "body": body,
        "head": {
            "repo": {"id": 1 if internal else 2},
            "sha": commits[-1]["sha"] if commits else None,
        },
        "base": {"repo": {"id": 1}},
    }


def check(pull, commits, comments, coauthors=None):
    return CHECKER["check"](pull, commits, comments, lambda _: coauthors or {})


class ContributionLicenceTests(unittest.TestCase):
    def test_external_author_needs_authenticated_acceptance_and_signoff(self) -> None:
        c = commit("alice", trailers="Signed-off-by: alice <alice@example.org>")
        self.assertEqual(
            check(
                pr("alice", [c]), [c], [acceptance("alice")]
            ),
            [],
        )

    def test_edit_or_description_cannot_substitute_for_acceptance(self) -> None:
        c = commit("alice", trailers="Signed-off-by: alice <alice@example.org>")
        body = "- [x] " + DECLARATION
        problems = check(pr("alice", [c], body=body), [c], [])
        self.assertTrue(any("unedited CLA comment" in problem for problem in problems))

        problems = check(
            pr("alice", [c]), [c], [acceptance("alice", edited=True)]
        )
        self.assertTrue(any("unedited CLA comment" in problem for problem in problems))

    def test_every_human_commit_author_needs_a_matching_signoff(self) -> None:
        c = commit("alice")
        problems = check(
            pr("alice", [c]), [c], [acceptance("alice")]
        )
        self.assertTrue(any("Signed-off-by" in problem for problem in problems))

    def test_mixed_trailer_block_checks_coauthor_and_signoff(self) -> None:
        c = commit(
            "alice",
            trailers=(
                "Co-authored-by: Bob <bob@example.org>\n"
                "Signed-off-by: alice <alice@example.org>"
            ),
        )
        comments = [
            acceptance("alice"),
            acceptance("bob-account"),
        ]
        problems = check(pr("alice", [c]), [c], comments)
        self.assertTrue(any("co-author Signed-off-by" in problem for problem in problems))

        c["commit"]["message"] += "\nSigned-off-by: Bob <bob@example.org>"
        resolved = {"bob@example.org": "bob-account"}
        self.assertEqual(check(pr("alice", [c]), [c], comments, resolved), [])
        impostor_comments = [acceptance("alice"), acceptance("different-account")]
        self.assertTrue(check(pr("alice", [c]), [c], impostor_comments, resolved))

    def test_coauthor_identity_is_not_exempt_by_name(self) -> None:
        c = commit(
            "alice",
            trailers=(
                "Co-authored-by: Alice Bot <bot@example.org>\n"
                "Signed-off-by: alice <alice@example.org>"
            ),
        )
        problems = check(
            pr("alice", [c]), [c], [acceptance("alice")]
        )
        self.assertTrue(any("GitHub co-author" in problem for problem in problems))

    def test_trailers_inside_code_are_not_signoffs(self) -> None:
        c = commit("alice")
        fence = chr(96) * 3
        c["commit"]["message"] = (
            "fix: exercise checker\n\n" + fence + "\n"
            "Signed-off-by: alice <alice@example.org>\n" + fence
        )
        problems = check(
            pr("alice", [c]), [c], [acceptance("alice")]
        )
        self.assertTrue(any("Signed-off-by" in problem for problem in problems))

    def test_incomplete_commit_api_fails_closed(self) -> None:
        c = commit(
            "alice", trailers="Signed-off-by: alice <alice@example.org>"
        )
        problems = check(
            pr("alice", [c], count=2), [c], [acceptance("alice")]
        )
        self.assertTrue(any("complete commit list" in problem for problem in problems))

    def test_project_bot_is_explicitly_exempt_but_humans_are_not(self) -> None:
        maintainer_commit = commit(
            OWNER, trailers="Signed-off-by: maintainer <metaneutrons@example.org>"
        )
        self.assertTrue(
            check(pr(OWNER, [maintainer_commit]), [maintainer_commit], [])
        )

        self.assertEqual(
            check(pr(OWNER, [maintainer_commit], internal=True), [maintainer_commit], []),
            [],
        )
        bot_commit = commit("dependabot[bot]")
        bot_pr = pr("dependabot[bot]", [bot_commit], internal=True)
        self.assertEqual(check(bot_pr, [bot_commit], []), [])
        self.assertTrue(check(pr("alice", [bot_commit]), [bot_commit], [acceptance("alice")]))
        release_commits = [bot_commit, maintainer_commit]
        self.assertEqual(
            check(pr("dependabot[bot]", release_commits, internal=True), release_commits, []),
            [],
        )
        unknown_bot = commit("other[bot]")
        self.assertTrue(check(pr("other[bot]", [unknown_bot]), [unknown_bot], []))

    def test_external_opener_must_accept_even_when_only_commit_author_signed(self):
        c = commit("alice", trailers="Signed-off-by: alice <alice@example.org>")
        self.assertTrue(check(pr("bob", [c]), [c], [acceptance("alice")]))
        self.assertEqual(check(pr("bob", [c]), [c], [acceptance("alice"), acceptance("bob")]), [])

    def test_status_uses_current_head_without_waiting_for_a_test_merge(self):
        c = commit("alice", trailers="Signed-off-by: alice <alice@example.org>")
        pull = pr("alice", [c])
        pull["number"] = 1
        pull["state"] = "open"
        pull["base"]["ref"] = "main"
        pull["merge_commit_sha"] = None
        published = []
        responses = {
            "repos/owner/repo/pulls/1/commits?per_page=100": [c],
            "repos/owner/repo/pulls?state=open&base=main&per_page=100": [pull],
            "repos/owner/repo/issues/1/comments?per_page=100": [acceptance("alice")],
        }
        run = CHECKER["run"]
        with patch.dict(run.__globals__, {
            "api": lambda _: pull,
            "pages": responses.__getitem__,
            "publish": lambda _, sha, state, description: published.append((sha, state)),
        }):
            self.assertEqual(run("owner/repo", 1), 0)
        self.assertEqual(published, [(c["sha"], "pending"), (c["sha"], "success")])

    def test_v1_comment_does_not_accept_v2(self):
        c = commit("alice", trailers="Signed-off-by: alice <alice@example.org>")
        old = acceptance("alice")
        old["body"] = (
            "I accept CONTRIBUTION-LICENSE v1 for my contribution to this pull request, "
            "including Fabian Schmieder's right to use, relicense, and sublicense it "
            "without copyleft."
        )
        self.assertTrue(check(pr("alice", [c]), [c], [old]))
        self.assertEqual(check(pr("alice", [c]), [c], [old, acceptance("alice")]), [])

    def test_v2_status_cannot_reuse_a_v1_success(self):
        publish = CHECKER["publish"]
        api_mock = Mock()
        with (
            patch.dict(publish.__globals__, {"api": api_mock}),
            patch.dict("os.environ", {"GITHUB_RUN_ID": "1"}),
        ):
            publish("owner/repo", "head", "success", "Verified")
        self.assertIn("context=contribution-licence/v2", api_mock.call_args.args)


if __name__ == "__main__":
    unittest.main()
