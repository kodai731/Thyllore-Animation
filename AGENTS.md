# Privacy

Never write personal information or any text that could identify someone,
alone or in combination with other details, to any file. This applies to
AGENTS.md itself, source code, comments, documentation, configuration,
logs, generated files, and temporary files, including files outside the
repository and files ignored by Git.

Omit local filesystem paths, usernames, real names, email addresses,
hostnames, device and account identifiers, network addresses, and secrets.
Use repository-relative paths and generic placeholders. Redact sensitive
details before saving command output or posting review comments.

# GitHub PR comments

Sandboxed `gh` can return HTTP 401 or report an invalid
token because it cannot access the OS keyring. For GitHub CLI requests,
use `exec_command` with `sandbox_permissions: "require_escalated"` and a
specific justification from the first call. Check `gh auth status` there
before suggesting a new login. Never print or copy the token.

When the user asks for inline comments:

1. Get the current commit with `gh pr view NUMBER --json headRefOid --jq .headRefOid`.
   Check the PR diff for the target lines and check existing comments with
   `gh api --paginate 'repos/{owner}/{repo}/pulls/NUMBER/comments?per_page=100'`.
2. Replace the placeholders below. Use the repository-relative path and
   the new file's line number in the diff. Add one object per comment.

   ```sh
   gh api --method POST 'repos/{owner}/{repo}/pulls/NUMBER/reviews' \
     --input - --jq '[.state, .html_url]' <<'JSON'
   {
     "commit_id": "HEAD_SHA",
     "event": "COMMENT",
     "comments": [
       {"path": "src/example.rs", "line": 42, "side": "RIGHT", "body": "COMMENT_TEXT"}
     ]
   }
   JSON
   ```

3. Confirm the response says `COMMENTED` and share the review URL. If the
   result is unclear, check existing comments before retrying to avoid duplicates.
