# Hindsight

Read [the project overview](README.md) and [the contribution workflow](CONTRIBUTING.md) before changing files.

- Check the matching Linear project and ticket, existing work, blockers and handoffs. Use the issue ID and a neutral slug on a feature branch. Commit small changes using Conventional Commits and open a GitHub PR.
- Never put private notes, actual habit definitions, measurements, credentials, exports or identifying details into Git history, public issues, PRs or CI. Use synthetic fixtures. Review every outgoing commit before publishing.
- Keep tools and dependencies pinned, lockfiles committed and automatic updates disabled.
- Use In Review for work awaiting an independent agent. Record the branch, PR, head commit, verification and outstanding questions in Linear. Do not review or merge your own change.
- As reviewer, inspect the latest diff, check privacy, run the relevant tests and record findings against the exact head commit. Only merge if authorised, CI is green and all review requirements are satisfied. Confirm the merge before completing the ticket.
