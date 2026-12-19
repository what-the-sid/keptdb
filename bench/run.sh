#!/bin/sh
# Run every measurement quoted in the README and keep the raw output.
#
#   sh bench/run.sh            everything (downloads about 1 GB of models on first use)
#   sh bench/run.sh --offline  only what needs no download
#
# Output goes to bench/results/<date>/. Numbers depend on the machine; the
# file machine.txt records which one.
set -eu
cd "$(dirname "$0")/.."
out="bench/results/$(date +%Y-%m-%d)"
mkdir -p "$out"
extract_feature=gliner
[ "$(uname -s)" = Darwin ] && extract_feature=accelerate

{
  echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "os: $(uname -srm)"
  echo "cpu: $(sysctl -n machdep.cpu.brand_string 2>/dev/null || grep -m1 'model name' /proc/cpuinfo 2>/dev/null || echo unknown)"
  echo "rustc: $(rustc --version)"
  echo "keptdb: $(grep -m1 '^version' Cargo.toml)"
} > "$out/machine.txt"

echo "1/6 tests"
cargo test --workspace > "$out/tests.txt" 2>&1 || { echo "tests failed, see $out/tests.txt"; exit 1; }

echo "2/6 write speed"
cargo build --release -q -p keptdb-cli
rm -f "$out"/bench-*.db*
{ target/release/keptdb "$out/bench-full.db" bench 2000; target/release/keptdb "$out/bench-fast.db" bench 2000 --fast; } > "$out/write-speed.txt" 2>&1
rm -f "$out"/bench-*.db*

echo "3/6 vector scan speed"
cargo test --release -p keptdb-search scan_speed -- --ignored --nocapture > "$out/scan-speed.txt" 2>&1

if [ "${1:-}" = "--offline" ]; then
  echo "skipped: retrieval, attribute matching, messages (they need models)"
  exit 0
fi

echo "    agent sessions through the server"
cargo build --release -q -p keptdb-mcp --features model2vec
{ echo "== with the embedding model"; python3 bench/mcp_session.py target/release/keptdb-mcp --model minishlab/potion-base-8M; echo "== keyword only"; python3 bench/mcp_session.py target/release/keptdb-mcp; } > "$out/agent-sessions.txt" 2>&1

echo "4/6 retrieval check"
cargo test --release -p keptdb-search --features model2vec --test quality -- --ignored --nocapture > "$out/retrieval.txt" 2>&1

echo "5/6 attribute matching"
cargo test --release -p keptdb-search --features model2vec --test attributes -- --ignored --nocapture > "$out/attribute-matching.txt" 2>&1

echo "6/6 messages into facts (about three minutes)"
KEPTDB_DUMP="$PWD/$out/messages-extracted.txt" cargo test --release -p keptdb-extract --features "$extract_feature" --test passages -- --ignored --nocapture > "$out/messages.txt" 2>&1

# Keep this machine's folder names out of the saved output.
for f in "$out"/*.txt; do
  sed "s#$PWD#.#g" "$f" > "$f.tmp" && mv "$f.tmp" "$f"
done

echo "done: $out"
