#!/usr/bin/env bash
# Semantic delta between two extracted facts directories: derived-answer sets
# only, never rankings.
#   scripts/diff.sh <facts-dir-A> <facts-dir-B>
# Entailments present in A but not B print "- "; B-only rows print "+ ".
# Exit: 0 identical, 3 delta present, 1 usage/build error.
set -uo pipefail
cd "$(dirname "$0")/.."
[ -d "${1:-}" ] && [ -d "${2:-}" ] || { echo "usage: scripts/diff.sh <facts-dir-A> <facts-dir-B>" >&2; exit 1; }
cargo build --quiet || exit 1
BIN=target/debug
A="$1"; B="$2"
"$BIN/sem-ask" "$A" | sort > "$A.answers" || exit 1
"$BIN/sem-ask" "$B" | sort > "$B.answers" || exit 1
delta=$(comm -3 "$A.answers" "$B.answers")
if [ -z "$delta" ]; then
  echo "IDENTICAL ($(wc -l < "$A.answers" | tr -d ' ') derived rows)"
  rm -f "$A.answers" "$B.answers"
  exit 0
fi
echo "--- removed from A-side entailments:"
echo "$delta" | awk '!/^\t/ {print "- " $0}' | head -20
echo "--- added on B-side:"
echo "$delta" | awk '/^\t/ {sub(/^\t/, ""); print "+ " $0}' | head -20
a=$(wc -l < "$A.answers" | tr -d ' '); b=$(wc -l < "$B.answers" | tr -d ' ')
n=$(echo "$delta" | wc -l | tr -d ' ')
echo "... $n differing rows (A total: $a, B total: $b)"
exit 3
