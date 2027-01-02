#!/usr/bin/env bash
# Run from the repository root. Never echo suspicious data into public logs.
set -euo pipefail

# Bash case globs match slashes. Match the directory first, then the basename.
public_path() {
    local path="$1" name="${1##*/}"
    case "$path" in
        .gitignore|README.md|AGENTS.md|CONTRIBUTING.md|.github/pull_request_template.md|\
        .github/workflows/ci.yml|scripts/check-repository.sh|scripts/start.sh|scripts/household-pilot.sh|\
        Dockerfile|.dockerignore|compose.yaml|compose.uploads.yaml|.github/workflows/compose.yml|\
        .github/workflows/backend.yml|.github/workflows/frontend.yml|\
        backend/Cargo.toml|backend/Cargo.lock|backend/rust-toolchain.toml|\
        frontend/.node-version|frontend/.npmrc|frontend/package.json|frontend/package-lock.json|\
        frontend/tsconfig.json|frontend/index.html|frontend/svelte.config.js|\
        frontend/vite.config.ts|frontend/eslint.config.js) return 0 ;;
    esac
    case "${path%/*}" in
        backend/src|backend/tests) [[ "$name" == [a-zA-Z0-9_]*.rs ]] ;;
        backend/migrations) [[ "$name" == [0-9]*_*.sql ]] ;;
        frontend/src|frontend/src/lib) [[ "$name" =~ ^[a-zA-Z0-9_].*\.(svelte|ts|css)$ ]] ;;
        frontend/tests) [[ "$name" == [a-zA-Z0-9_]*.ts ]] ;;
        *) return 1 ;;
    esac
}

check_tree() {
    local tree="$1" entry status path
    git ls-tree -rz "$tree" > "$listing"
    while IFS= read -r -d '' entry; do
        [[ "$entry" == "100644 blob "* || "$entry" == "100755 blob "* ]] || {
            echo "Unexpected symlink or submodule." >&2
            exit 1
        }
        path="${entry#*$'\t'}"
        public_path "$path" || {
            echo "Unreviewed tracked path. Inspect the tree locally." >&2
            exit 1
        }
        if [[ "$path" == frontend/.npmrc ]]; then
            # This project file may set installation policy only. Credentials stay local.
            git show "$tree:$path" | awk '
                !/^(save-exact=true|ignore-scripts=true|[[:space:]]*)$/ { exit 1 }
            ' || { echo "Unexpected npm configuration." >&2; exit 1; }
        fi
    done < "$listing"

    # Check binary content as text too. A non-match has exit code 1.
    if git grep -a -q -E -e '(/[h]ome/|/[U]sers/)[^/[:space:]]+/' \
        -e '-----BEGIN ([A-Z0-9 ]+ )?PRIVATE KEY-----' \
        -e '(github_pat_|gh[pousr]_)[A-Za-z0-9_]{20,}' \
        -e 'SQLite format [3]' "$tree" --; then
        echo "Possible private material. Inspect the tree locally." >&2
        exit 1
    else
        status=$?
        [[ $status == 1 ]] || exit "$status"
    fi
}

listing=$(mktemp)
trap 'rm -f "$listing"' EXIT
index=$(git write-tree)
check_tree "$index"
git diff --cached --check >/dev/null || { echo "Check staged changes for whitespace errors." >&2; exit 1; }
if [[ $# == 1 ]]; then
    base=$(git rev-parse --verify --end-of-options "$1^{commit}")
    commits=$(git rev-list "$base..HEAD")
    for commit in $commits; do
        check_tree "$commit"
    done
    git diff --check "$base...HEAD" >/dev/null || { echo "Check PR whitespace." >&2; exit 1; }
fi
for path in README.md AGENTS.md CONTRIBUTING.md .gitignore .github/pull_request_template.md .github/workflows/ci.yml scripts/check-repository.sh; do
    git cat-file -e "$index:$path" || exit 1
done
echo "Repository checks passed."
