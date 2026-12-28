#!/usr/bin/env bash
# Golden capture for `sem ask`, `sem help` and their refusals.
#
#   ./tests/golden/capture.sh          record every case into tests/golden/records/
#   ./tests/golden/capture.sh --check  re-run and diff against the records, exit 1 on drift
#
# Every case names what it is proving, not just what it runs: an answer that moves during
# the declarative migration shows up here as a diff rather than as a surprise in review.
# Nothing here is time-dependent except the clocks passed in as bindings, which are
# literals precisely so the same bundle answers the same way tomorrow.
set -uo pipefail
cd "$(dirname "$0")/../.."
ROOT="$PWD"
SEM="${SEM_BIN:-$ROOT/target/debug/sem}"
REC="$ROOT/tests/golden/records"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
CHECK=0
[ "${1:-}" = "--check" ] && CHECK=1

# The repo under test is the fixture bundle, not the quickstart example: goldens need
# rows in every relation, and the example deliberately carries almost none.
cp -R "$ROOT/tests/fixtures/repo" "$TMP/repo"
rm -rf "$TMP/repo/assets/knowledge-semantic"
"$SEM" init "$TMP/repo" >/dev/null 2>&1
export SEM_KNOWLEDGE_REPO="$TMP/repo"
FACTS="$TMP/facts"
"$SEM" extract "$TMP/repo/assets/knowledge" "$FACTS" >/dev/null 2>&1

# id|what it proves|argv after `sem`
CASES=(
  "answer-dependents|who consumes the fact store, transitively|ask dependents target=concepts/store --facts $FACTS"
  "answer-dependents-decision|consumers of a decision, through the closure|ask dependents target=decisions/ship-deductive --facts $FACTS"
  "answer-direct-consumers|one hop only, where dependents closes|ask direct-consumers target=concepts/store --facts $FACTS"
  "answer-governs|what one concept declared governance over|ask governs target=concepts/store --facts $FACTS"
  "answer-governed-of|who declared governance over a concept|ask governed-of target=decisions/ship-deductive --facts $FACTS"
  "answer-links-of|edges and file links together, tagged|ask links-of target=concepts/store --facts $FACTS"
  "answer-health-stale|stale against a clock past the declaration|ask health as-of=2026-12-31 --facts $FACTS"
  "answer-health-fresh|not yet stale, so nothing is entailed|ask health as-of=2026-01-01 --facts $FACTS"
  "answer-rights-policies|which policies exist here and how much they cover|ask rights-policies --facts $FACTS"
  "answer-source-rights-by-id|a descriptor traced to its terms|ask source-rights source=references/sources/vendor.source --facts $FACTS"
  "answer-source-rights-by-path|the same terms reached from the asset side|ask source-rights source=materials/vendor-guide.txt --facts $FACTS"
  "answer-under-policy-withheld|everything sitting under one export decision|ask sources-under-policy policy=withheld --facts $FACTS"
  "answer-under-policy-rights|the same walk along the rights vocabulary|ask sources-under-policy policy=proprietary-all-rights-reserved --facts $FACTS"
  "refuse-undeclared-template|a question no contract here declares|ask makers-of target=concepts/store --facts $FACTS"
  "refuse-unknown-template|a name nothing declares, anywhere|ask nonsense --facts $FACTS"
  "refuse-misspelled-binding|a typo is a refusal, not a missing binding|ask dependents targety=concepts/store --facts $FACTS"
  "refuse-missing-required-binding|the question was never fully asked|ask dependents --facts $FACTS"
  "refuse-extra-binding-on-none|a collection-wide question takes nothing|ask rights-policies target=x --facts $FACTS"
  "refuse-missing-facts-dir|answers come from extracted facts, never thin air|ask dependents target=concepts/store --facts $TMP/absent"
  "refuse-malformed-clock|an unusable as-of names itself|ask health as-of=yesterday --facts $FACTS"
  "refuse-unknown-policy-value|misspelling withheld must not look like permitting|ask sources-under-policy policy=witheld --facts $FACTS"
  "help-table|every declared question and its bindings|help"
  "help-each-question|drill-down for each declared question|__EACH_HELP__"
)

# A refusal names the directory it looked in, which for a run in a temp dir is
# different every time. Both scratch roots are folded to a name before anything is
# stored, so two captures of one build agree byte for byte.
tidy() { sed -e "s|$TMP|<tmp>|g" -e "s|$ROOT|<repo>|g"; }

record() { # record <id> <cmd...>
  local id="$1"; shift
  local out="$TMP/out" err="$TMP/err" rc
  "$@" >"$out" 2>"$err"
  rc=$?
  tidy <"$out" >"$TMP/out.tidy" && mv "$TMP/out.tidy" "$out"
  tidy <"$err" >"$TMP/err.tidy" && mv "$TMP/err.tidy" "$err"
  if [ "$CHECK" = 1 ]; then
    local want_rc="$REC/$id.rc" bad=0
    [ -f "$want_rc" ] || { echo "  DRIFT $id: no record to compare against"; return 1; }
    cmp -s "$want_rc" <(echo "$rc") || { echo "  DRIFT $id: exit $(cat "$want_rc") -> $rc"; bad=1; }
    cmp -s "$out" "$REC/$id.out" || { echo "  DRIFT $id: stdout changed"; diff -u "$REC/$id.out" "$out" | head -12; bad=1; }
    cmp -s "$err" "$REC/$id.err" || { echo "  DRIFT $id: stderr changed"; diff -u "$REC/$id.err" "$err" | head -12; bad=1; }
    [ "$bad" = 0 ] || return 1
    return 0
  fi
  printf '%s\n' "$rc" > "$REC/$id.rc"
  cp "$out" "$REC/$id.out"
  cp "$err" "$REC/$id.err"
}

drifts=0
total=0
for case in "${CASES[@]}"; do
  id="${case%%|*}"; rest="${case#*|}"; what="${rest%%|*}"; cmd="${rest#*|}"
  total=$((total+1))
  read -r -a argv <<< "$cmd"
  if [ "$cmd" = "__EACH_HELP__" ]; then
    # One record per declared question, so losing a drill-down names the question.
    for q in $("$SEM" help 2>/dev/null | awk '/^    [a-z]/ {print $1}' | sort); do
      total=$((total+1))
      if ! record "help-$q" "$SEM" help "$q"; then drifts=$((drifts+1)); fi
      ok_line="help $q"
    done
    continue
  fi
  if ! record "$id" "$SEM" "${argv[@]}"; then drifts=$((drifts+1)); fi
done

if [ "$CHECK" = 1 ]; then
  extra=$(comm -13 <(ls "$REC" | sed 's/\.[a-z]*$//' | sort -u) \
                   <(printf '%s\n' "${CASES[@]}" | cut -d'|' -f1 | sort -u) || true)
  echo "GOLDEN: checked $total cases against $REC"
  [ "$drifts" = 0 ] || { echo "GOLDEN: $drifts case(s) drifted"; exit 1; }
  echo "GOLDEN: no drift"
else
  echo "GOLDEN: recorded $total cases into $REC"
fi
