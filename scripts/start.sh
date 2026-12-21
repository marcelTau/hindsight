#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -gt 1 || ( $# -eq 1 && $1 != --build-only ) ]]; then
  echo "Usage: bash scripts/start.sh [--build-only]" >&2
  exit 2
fi

(
  cd backend
  test -s Cargo.lock
  rustc --version | grep '^rustc 1\.96\.0 '
  cargo --version | grep '^cargo 1\.96\.0 '
)
(
  cd frontend
  test -s package-lock.json
  if [[ $(node --version) != "v$(cat .node-version)" ]]; then
    echo "Expected Node $(cat .node-version)" >&2
    exit 1
  fi
  # Prefer the npm shipped beside Node when another npm shadows it on PATH.
  node_bin=$(dirname "$(command -v node)")
  if [[ -x "$node_bin/npm" ]]; then
    export PATH="$node_bin:$PATH"
  fi
  if [[ $(npm --version) != 10.9.9 ]]; then
    echo "Expected npm 10.9.9" >&2
    exit 1
  fi
  npm ci --ignore-scripts
  npm run build
)
cd backend
cargo build --locked
if [[ $# -eq 0 ]]; then
  exec cargo run --locked
fi
