#!/bin/bash
# The gate every change has to pass. Run on the host:
#   scripts/check.sh          tests (three times, to catch flaky ones) and lint for Linux and macOS
#   scripts/check.sh bench    also builds a release binary and measures it
set -uo pipefail
cd "$(dirname "$0")/.."
docker compose run --rm -T dev bash -s -- "${1:-}" <<'IN'
fail=0
step() { local name=$1; shift; if out=$("$@" 2>&1); then echo "ok    $name"; else echo "FAIL  $name"; echo "$out" | tail -60; fail=1; fi; }
# Edits made outside the container during a build can leave cargo thinking nothing changed.
touch src/main.rs
for i in 1 2 3; do step "tests, run $i" cargo test; done
step "lint, Linux" cargo clippy --all-targets -- -D warnings
step "lint, macOS" cargo clippy --target aarch64-apple-darwin --all-targets -- -D warnings
echo "crates in the Mac build: $(cargo tree --target aarch64-apple-darwin -e normal --prefix none --format '{p}' | sed 's/ (\*)//' | sort -u | wc -l)"
if [[ $1 == bench && $fail == 0 ]]; then
  step "release build" cargo build --release
  [[ $fail == 0 ]] && KUBBUR=/target/release/kubbur bash scripts/shot.sh scripts/bench.sh
fi
exit $fail
IN
