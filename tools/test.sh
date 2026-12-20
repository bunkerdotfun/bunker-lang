#!/usr/bin/env bash
# Everything: the compiler's tests, the runtime's tests, every example built for both targets,
# then the examples run in Mollusk. Prints a short summary; exits non-zero on any failure and
# then shows the failing step's full output.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo-build-sbf >/dev/null; then
  for d in /opt/solana-*/solana-release/bin "$HOME/.local/share/solana/install/active_release/bin"; do
    [ -x "$d/cargo-build-sbf" ] && export PATH="$d:$PATH" && break
  done
fi

log=$(mktemp)
trap 'rm -f "$log"' EXIT

# step <filter> <command...>: runs the command, prints the lines matching <filter>, and on failure
# prints everything and stops.
step() {
  local filter=$1
  shift
  if "$@" >"$log" 2>&1; then
    grep -E "$filter" "$log" || true
  else
    cat "$log"
    echo "FAILED: $*" >&2
    exit 1
  fi
}

echo "== bunkerc"
step '^$' cargo build --release -q
step '^test result: .* [1-9][0-9]* passed' cargo test --release -q

echo "== bunker-rt"
step '^test result: .* [1-9][0-9]* passed' cargo test --release -q --manifest-path runtime/bunker-rt/Cargo.toml

echo "== examples"
for f in examples/*.bunker examplescode/*.bunker; do
  for t in edgenet mainnet; do
    step 'bytes sha256|warning' target/release/bunkerc build "$f" --target "$t"
  done
done

echo "== VM tests (Mollusk)"
RUST_LOG=error step 'CU$|^test result: .* [1-9][0-9]* passed' cargo test --release --manifest-path tests/vm/Cargo.toml -- --nocapture --test-threads 1

echo "== refused programs"
for f in tests/bad/*.bunker; do
  if target/release/bunkerc check "$f" >"$log" 2>&1; then
    echo "FAILED: $f compiled, but it breaks a rule" >&2
    exit 1
  fi
  grep -E 'error:' "$log"
done

echo "all passed"
