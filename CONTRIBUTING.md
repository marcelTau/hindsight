# Contributing to Hindsight

## Before the first push

Keep the checkout separate from private planning notes. Store runtime data, settings, exports, backups and logs outside it. Habit definitions are user data, including the names alone. Never derive fixtures or sample defaults from a real journal.

Use a public-safe Git author name and a GitHub no-reply address. Inspect author and committer fields, messages, file paths and the full diff of every outgoing commit. Check the branch name, PR text, screenshots, logs and artifacts too. Deleting a file in a later commit leaves the original in history.

Stage individual paths. Run `git diff --cached --check`, read `git diff --cached` and run `bash scripts/check-repository.sh` before committing. Before publishing, run the check with the base commit as its argument to inspect every outgoing tree. The check limits paths and flags common private material. It cannot judge whether a sentence or a new habit name is personal. Review changes manually before any push.

## Work and review

1. Claim a ticket. Use a short branch such as `feat/ABC-123-calendar` and small [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) such as `feat(calendar): select a date`.
2. Open a PR into the default branch. Use the issue ID in the branch and PR title. Keep all public descriptions generic. Link the PR in the tracker and move the ticket to **In Review**.
3. A different reviewer checks the latest commit, runs tests, inspects privacy and dependency changes, and records the reviewed commit ID. Changes return to **In Progress** for another pass. Any new commit needs a fresh review.
4. The reviewer merges only after the current checks pass and all findings are resolved. Use a Conventional Commit title for a squash merge. Record the merge and verification in the ticket before marking it **Done**.

## Checks

CI and local development run the same repository check. Expand the reviewed paths with each new source area. The first application PR must add pinned toolchains and lockfiles along with formatting, lint, build and regression tests for the components it introduces. Include a failing regression case for each bug fix where practical.

Keep dependency and tool versions exact. Pin actions by full commit ID. Review upgrades manually and keep automatic updates disabled. Never run unreviewed install hooks or put real data in CI.

## Component ownership

Start separate branches from the current remote default branch. Each implementation owner adds their own read-only CI workflow, pinned tools, locked dependencies and tests alongside the first component change.

| Owner | Source and tests | Configuration and CI |
| --- | --- | --- |
| Backend | Rust files directly in `backend/src/` and `backend/tests/`. Numbered migrations such as `backend/migrations/001_init.sql`. | `backend/Cargo.toml`, `backend/Cargo.lock`, `backend/rust-toolchain.toml` and `.github/workflows/backend.yml` |
| Frontend | Svelte, TypeScript and CSS files directly in `frontend/src/` and `frontend/src/lib/`. TypeScript in `frontend/tests/`. | `frontend/` contains the exact npm manifest, lockfile, index and tool configs listed in `.gitignore`. Use `.github/workflows/frontend.yml`. |

Keep `frontend/.npmrc` limited to `save-exact=true` and `ignore-scripts=true`. Keep credentials outside the checkout. Use safe, invented examples even inside source files and SQL migrations. Never put real settings or records in fixtures.

For a new path or layout, coordinate a shared change to `.gitignore`, `scripts/check-repository.sh` and the synthetic tests in `.github/workflows/ci.yml` first. Do not force-add an ignored path.
