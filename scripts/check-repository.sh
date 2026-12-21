#!/usr/bin/env bash
# Run from the repository root. Never echo suspicious data into public logs.
set -euo pipefail

check_tree() {
    local tree="$1" entry status
    git ls-tree -rz "$tree" > "$listing"
    while IFS= read -r -d '' entry; do
        [[ "$entry" == "100644 blob "* || "$entry" == "100755 blob "* ]] || {
            echo "Unexpected symlink or submodule." >&2
            exit 1
        }
        case "${entry#*$'\t'}" in
            .gitignore|README.md|AGENTS.md|CONTRIBUTING.md|.github/pull_request_template.md|\
            .github/workflows/ci.yml|scripts/check-repository.sh) ;;
            *) echo "Unreviewed tracked path. Inspect the tree locally." >&2; exit 1 ;;
        esac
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
