#!/usr/bin/env bash
# The day-to-day maintenance loop: extract a bundle, diff its derived
# entailments against the last baseline, then re-baseline. Deliberate refresh
# only — no timer and no wall-clock anywhere.
#   scripts/watch.sh <bundle-dir>
# Exit: 0 no semantic change, 3 delta present, 1 usage/build error.
set -uo pipefail
cd "$(dirname "$0")/.."
BUNDLE="${1:-}"
[ -n "$BUNDLE" ] && [ -d "$BUNDLE" ] || { echo "usage: scripts/watch.sh <bundle-dir>" >&2; exit 1; }
cargo build --quiet || exit 1
BIN=target/debug
KEY="out/watchbase-$(printf '%s' "$(cd "$BUNDLE" && pwd)" | shasum | awk '{print $1}' | cut -c1-8)"
rm -rf out/watch out/watch.prev
cp -r "$KEY" out/watch.prev 2>/dev/null
"$BIN/sem-extract" "$BUNDLE" out/watch >/dev/null 2>&1 || { echo "extraction failed" >&2; exit 1; }
HASH=$(cat out/watch/*.tsv | sort | shasum -a 256 | awk '{print $1}')
PREV_HASH=""
[ -f "$KEY/facts.sha256" ] && PREV_HASH=$(cat "$KEY/facts.sha256")
delta=""
if [ -d out/watch.prev ]; then
  "$BIN/sem-ask" out/watch.prev | sort > out/watch.prev.answers
  "$BIN/sem-ask" out/watch | sort > out/watch.answers
  delta=$(comm -3 out/watch.prev.answers out/watch.answers)
  if [ -n "$delta" ]; then
    echo "--- entailments lost since last watch:"
    echo "$delta" | awk '!/^\t/ {print "- " $0}' | head -15
    echo "--- entailments gained:"
    echo "$delta" | awk '/^\t/ {sub(/^\t/, ""); print "+ " $0}' | head -15
    a=$(wc -l < out/watch.prev.answers | tr -d ' '); b=$(wc -l < out/watch.answers | tr -d ' ')
    n=$(echo "$delta" | wc -l | tr -d ' ')
    echo "... $n differing rows (previous: $a, now: $b)"
  elif [ -n "$PREV_HASH" ] && [ "$PREV_HASH" != "$HASH" ]; then
    echo "CONTENT CHANGED (facts hash ${PREV_HASH:0:12} -> ${HASH:0:12}); derived entailments unchanged"
  else
    echo "QUIET (identical facts hash ${HASH:0:12}; $(wc -l < out/watch.answers | tr -d ' ') derived rows)"
  fi
else
  echo "(first watch: seeding baseline — $(wc -l < <("$BIN/sem-ask" out/watch) | tr -d ' ') derived rows; facts hash ${HASH:0:12})"
fi
rm -rf "$KEY" && cp -r out/watch "$KEY"
echo "$HASH" > "$KEY/facts.sha256"
if [ -n "${delta:-}" ]; then exit 3; else exit 0; fi
