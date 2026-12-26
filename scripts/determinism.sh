#!/usr/bin/env bash
#
# determinism.sh — the output of `taint` must be byte-identical in each run and at each thread count.
#
# For every folder of testdata/cgf, and for some sets of more than one repository, it runs `taint` two times with
# one thread and two times with eight threads, and compares the four outputs byte for byte. With BASE it also
# compares them with the output of another binary, for example the last release: use this when a change must not
# change any finding.
#
# Usage:  scripts/determinism.sh
# Env:
#   PC         binary to test                (default: core/target/release/panopticode, built first)
#   BASE       other binary to compare with  (optional)
#   CGF        folder with the test facts    (default: testdata/cgf)
#   CATALOG    catalog file                  (default: catalog.example.toml)
#   THREADS_A  first number of threads       (default 1)
#   THREADS_B  second number of threads      (default 8)
#   NOBUILD=1  do not build
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PC="${PC:-$ROOT/core/target/release/panopticode}"
BASE="${BASE:-}"
CGF="${CGF:-$ROOT/testdata/cgf}"
CATALOG="${CATALOG:-$ROOT/catalog.example.toml}"
THREADS_A="${THREADS_A:-1}"
THREADS_B="${THREADS_B:-8}"
OUT="$(mktemp -d "${TMPDIR:-/tmp}/determinism.XXXXXX")"
FAILED=0
TOTAL=0

die() { echo "determinism.sh: $*" >&2; exit 2; }

if [ "${NOBUILD:-0}" != 1 ]; then
  cargo build --release --manifest-path "$ROOT/core/Cargo.toml" || die "the build failed"
fi
[ -x "$PC" ] || die "no binary at $PC"
[ -z "$BASE" ] || [ -x "$BASE" ] || die "no binary at $BASE"
[ -d "$CGF" ] || die "no test facts at $CGF"
[ -f "$CATALOG" ] || die "no catalog at $CATALOG"

# run <name of the output> <binary> [arguments of taint]
run() {
  "$2" taint --catalog "$CATALOG" "${@:3}" > "$OUT/$1.json" 2> "$OUT/$1.err"
}

# same <output> <output> <text for a difference>
same() {
  cmp -s "$OUT/$1.json" "$OUT/$2.json" && return 0
  echo "  $3:"
  diff "$OUT/$1.json" "$OUT/$2.json" | head -8 | sed 's/^/    /'
  echo "    (all differences: diff $OUT/$1.json $OUT/$2.json)"
  return 1
}

# fixture <name> <folders of testdata/cgf>
fixture() {
  local name="$1" dirs=() d ok=1
  shift
  for d in "$@"; do dirs+=(--cgf "$CGF/$d"); done
  TOTAL=$((TOTAL + 1))
  run "$name-a" "$PC" "${dirs[@]}" --threads "$THREADS_A"
  run "$name-a-again" "$PC" "${dirs[@]}" --threads "$THREADS_A"
  run "$name-b" "$PC" "${dirs[@]}" --threads "$THREADS_B"
  run "$name-b-again" "$PC" "${dirs[@]}" --threads "$THREADS_B"
  same "$name-a" "$name-a-again" "two runs with $THREADS_A thread(s) differ" || ok=0
  same "$name-b" "$name-b-again" "two runs with $THREADS_B thread(s) differ" || ok=0
  same "$name-a" "$name-b" "$THREADS_A and $THREADS_B thread(s) differ" || ok=0
  if [ -n "$BASE" ]; then
    run "$name-base" "$BASE" "${dirs[@]}"
    same "$name-a" "$name-base" "the other binary gives another output" || ok=0
  fi
  if [ "$ok" = 1 ]; then echo "PASS: $name"; else echo "FAIL: $name"; FAILED=$((FAILED + 1)); fi
}

for folder in "$CGF"/*/; do
  fixture "$(basename "$folder")" "$(basename "$folder")"
done
# more than one repository, in both orders: the order of --cgf must not matter for one set
fixture xrepo-fbd federation backend downstream
fixture xrepo-dbf downstream backend federation
fixture xrepo-wfb webapp federation backend

echo
echo "$((TOTAL - FAILED)) of $TOTAL sets are byte-identical"
[ "$FAILED" = 0 ] && rm -rf "$OUT"
exit $((FAILED > 0))
