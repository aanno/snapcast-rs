#!/usr/bin/env python3
"""Check CLA declarations and publish a status on the verified pull request head."""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import time

CONTEXT = "contribution-licence"
DECLARATION = (
    "I accept CONTRIBUTION-LICENSE v1 for my contribution to this pull request, "
    "including Fabian Schmieder's right to use, relicense, and sublicense it "
    "without copyleft."
)
OWNER = "metaneutrons"
PROJECT_BOTS = {
    "dependabot[bot]",
    "github-actions[bot]",
    "metaneutrons-release-please[bot]",
}
IDENTITY = re.compile(r"([^<>\n]+?)\s*<([^<>\s]+)>")
AUTHOR_QUERY = """
query ($owner: String!, $repo: String!, $sha: String!) {
  repository(owner: $owner, name: $repo) {
    object(expression: $sha) {
      ... on Commit {
        authors(first: 100) {
          totalCount
          nodes { email user { login } }
        }
      }
    }
  }
}
"""


def api(*args):
    return json.loads(subprocess.check_output(["gh", "api", *args], text=True))


def pages(path):
    return [item for page in api(path, "--paginate", "--slurp") for item in page]


def login(user):
    return (user or {}).get("login", "").casefold()


def exempt(user, pr):
    if (pr["head"].get("repo") or {}).get("id") != pr["base"]["repo"]["id"]:
        return False

    account = login(user)
    opener = login(pr["user"])
    if opener != OWNER and opener not in PROJECT_BOTS:
        return False
    return account == OWNER or ((user or {}).get("type") == "Bot" and account in PROJECT_BOTS)


def acceptance_logins(comments):
    accepted = set()
    for comment in comments:
        timestamp = comment.get("created_at")
        user = comment.get("user") or {}
        if user.get("type") != "User" or not timestamp or timestamp != comment.get("updated_at"):
            continue
        if comment["body"].replace("\r\n", "\n").strip() == DECLARATION:
            accepted.add(login(user))
    return accepted


def trailers(message):
    parts = re.split(r"\n[ \t]*\n", message.rstrip())
    if len(parts) < 2:
        return
    lines = parts[-1].splitlines()
    if not all(re.match(r"^[A-Za-z0-9-]+:", line) for line in lines):
        return
    for line in lines:
        key, _, value = line.partition(":")
        if key.casefold() in {"signed-off-by", "co-authored-by"}:
            identity = IDENTITY.fullmatch(value.strip())
            if not identity:
                raise ValueError(f"Malformed {key} trailer")
            yield key.casefold(), identity[2].casefold()


def coauthor_logins(repo, sha):
    owner, name = repo.split("/")
    data = api(
        "graphql", "-f", f"query={AUTHOR_QUERY}",
        "-f", f"owner={owner}", "-f", f"repo={name}", "-f", f"sha={sha}",
    )
    authors = data["data"]["repository"]["object"]["authors"]
    nodes = authors["nodes"]
    if authors["totalCount"] != len(nodes):
        raise ValueError("GitHub did not return every co-author")
    return {author["email"].casefold(): login(author["user"]) for author in nodes[1:]}


def check_commit(commit, pr, accepted, resolve_coauthors):
    sha = commit["sha"]
    author = commit["author"]
    data = commit["commit"]
    entries = list(trailers(data["message"]))
    signed = {email for key, email in entries if key == "signed-off-by"}
    coauthors = {email for key, email in entries if key == "co-authored-by"}
    if not exempt(author, pr):
        if not login(author) or login(author) not in accepted:
            yield f"Commit {sha[:8]} needs an unedited CLA comment from its GitHub author."
        if data["author"]["email"].casefold() not in signed:
            yield f"Commit {sha[:8]} needs a matching author Signed-off-by trailer."
    if coauthors:
        accounts = resolve_coauthors(sha)
        for email in sorted(coauthors):
            if email not in signed:
                yield f"Commit {sha[:8]} needs a matching co-author Signed-off-by trailer."
            if accounts.get(email) not in accepted:
                yield f"Commit {sha[:8]} needs an unedited CLA comment from each GitHub co-author."


def check(pr, commits, comments, resolve_coauthors):
    if len(commits) != pr["commits"] or not commits or commits[-1]["sha"] != pr["head"]["sha"]:
        return ["The complete commit list for the current pull request head is required."]

    accepted = acceptance_logins(comments)
    opener = pr["user"]
    problems = []
    if not exempt(opener, pr) and (not login(opener) or login(opener) not in accepted):
        problems.append("The pull request author must post the unedited CLA comment.")
    for commit in commits:
        problems.extend(check_commit(commit, pr, accepted, resolve_coauthors))
    return problems


def merge_candidate(repo, pr_path):
    # GitHub regenerates the test merge commit asynchronously after a push.
    for _ in range(10):
        pr = api(pr_path)
        if pr["state"] != "open" or pr["base"]["ref"] != "main":
            return None, None
        sha = pr["merge_commit_sha"]
        if pr["mergeable"] is False:
            return None, None
        if pr["mergeable"] and sha:
            parents = api(f"repos/{repo}/git/commits/{sha}")["parents"]
            # The pull request's base SHA can still describe the original base.
            base_sha = api(f"repos/{repo}/git/ref/heads/main")["object"]["sha"]
            if [parent["sha"] for parent in parents] == [base_sha, pr["head"]["sha"]]:
                return pr, sha
        time.sleep(2)
    raise ValueError("GitHub did not return a current test merge commit")


def publish(repo, sha, state, description):
    run_id = os.environ["GITHUB_RUN_ID"]
    api(
        f"repos/{repo}/statuses/{sha}", "--method", "POST",
        "-f", f"state={state}", "-f", f"context={CONTEXT}",
        "-f", f"description={description}",
        "-f", f"target_url=https://github.com/{repo}/actions/runs/{run_id}",
    )


def run(repo, number):
    pr_path = f"repos/{repo}/pulls/{number}"
    comments_path = f"repos/{repo}/issues/{number}/comments?per_page=100"
    pr, sha = merge_candidate(repo, pr_path)
    if not sha:
        print("No merge candidate for an open pull request targeting main.")
        return 0
    head_sha = pr["head"]["sha"]
    publish(repo, head_sha, "pending", "Checking the contribution licence.")
    try:
        comments = pages(comments_path)
        commits = pages(f"{pr_path}/commits?per_page=100")
        problems = check(pr, commits, comments, lambda commit: coauthor_logins(repo, commit))
        if not problems:
            open_pulls = pages(f"repos/{repo}/pulls?state=open&base=main&per_page=100")
            if [entry["number"] for entry in open_pulls if entry["head"]["sha"] == head_sha] != [number]:
                problems.append("Use a unique head commit for this pull request.")
            current, current_sha = merge_candidate(repo, pr_path)
            if current_sha != sha or current["head"]["sha"] != pr["head"]["sha"]:
                problems.append("The merge candidate changed during the check.")
            if acceptance_logins(comments) != acceptance_logins(pages(comments_path)):
                problems.append("The CLA declarations changed during the check.")
        if problems:
            for problem in problems:
                print(f"::error::{problem}")
            publish(repo, head_sha, "failure", "Contribution licence check failed. See CONTRIBUTING.md.")
            return 1
        publish(repo, head_sha, "success", "Contribution licence requirements satisfied.")
        return 0
    except Exception:
        publish(repo, head_sha, "error", "Could not verify the contribution licence.")
        raise


if __name__ == "__main__":
    raise SystemExit(run(sys.argv[1], int(sys.argv[2])))
