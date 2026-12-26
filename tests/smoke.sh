#!/usr/bin/env bash
# End-to-end check that an installed `sem` can answer a question about a
# knowledge repo it was never built inside. Exits non-zero on the first
# failure and says which one.
set -uo pipefail
cd "$(dirname "$0")/.."
ROOT="$PWD"
BIN="$ROOT/target/debug"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
fails=0
ok()   { echo "  ok   $1"; }
bad()  { echo "  FAIL $1"; fails=$((fails+1)); }
check() { # check <label> <expected-rc> <cmd...>
  local label="$1" want="$2"; shift 2
  "$@" >/dev/null 2>&1
  local got=$?
  [ "$got" = "$want" ] && ok "$label" || bad "$label (exit $got, wanted $want)"
}
answers() { # answers <facts-dir> <expected-file>
  local out="$TMP/actual"
  "$BIN/sem-ask" "$1" > "$out" 2>/dev/null
  if diff -q "$out" "$2" >/dev/null; then ok "derived answers match golden"; else
    bad "derived answers differ"; diff -u "$2" "$out" | head -20
  fi
}

echo "build"
cargo build --quiet || { echo "  FAIL build"; exit 1; }

echo "setup"
cp -R "$ROOT/examples/knowledge" "$TMP/repo"
rm -rf "$TMP/repo/assets/knowledge-semantic"
check "init refuses a directory with no bundle" 2 "$BIN/sem" init "$TMP"
check "init writes the baseline" 0 "$BIN/sem" init "$TMP/repo"
check "init is idempotent" 0 "$BIN/sem" init "$TMP/repo"

export SEM_KNOWLEDGE_REPO="$TMP/repo"
echo "resolution"
check "where names the resolved artifacts" 0 "$BIN/sem" where
( cd "$TMP" && env -u SEM_KNOWLEDGE_REPO "$BIN/sem" where >/dev/null 2>&1 )
[ $? = 2 ] && ok "a bare binary outside a repo refuses with exit 2" || bad "bare binary should refuse"

echo "facts"
check "extract" 0 "$BIN/sem" extract "$TMP/repo/assets/knowledge" "$TMP/facts"
[ -s "$TMP/facts/edge.tsv" ] && ok "edges were extracted" || bad "no edge rows"

echo "answers"
"$BIN/sem-ask" "$TMP/facts" > "$TMP/derived.tsv" 2>/dev/null
[ -s "$TMP/derived.tsv" ] && ok "derived answers produced" || bad "no derived answers"
check "template answers a concept" 0 "$BIN/sem" ask dependents target=concepts/fact-store --facts "$TMP/facts"
check "unknown template refuses" 2 "$BIN/sem" ask nonsense --facts "$TMP/facts"
check "unknown binding refuses" 2 "$BIN/sem" ask dependents targety=x --facts "$TMP/facts"
check "a missing facts dir refuses" 2 "$BIN/sem" ask dependents target=x --facts "$TMP/nope"
check "a missing bundle dir refuses, without panicking" 2 "$BIN/sem" extract "$TMP/nope" "$TMP/o"

echo "template discovery"
ART="$TMP/repo/assets/knowledge-semantic"
"$BIN/sem" help | grep -q "from core-okf.yaml" && ok "lists the templates the core contract declares" || bad "core templates missing from help"
if "$BIN/sem" help | grep -q "makers-of"; then bad "listed a domain template whose contract is absent"; else ok "omits a template no contract declares"; fi
check "asking an undeclared template refuses" 2 "$BIN/sem" ask makers-of target=x --facts "$TMP/facts"

# A second contract, written here rather than shipped: availability must come
# from the ontology, so a contract this test invents has to change what the
# binary lists.
cat > "$ART/ontology/mini.yaml" <<'YAML'
schema: 1
templates:
  - sections-of
  - not-a-real-template
YAML
printf '  mini:\n    contract: mini.yaml\n    description: A contract invented by the smoke test.\n  ghost:\n    contract: absent.yaml\n    description: A group the index names but the repo does not carry.\n' >> "$ART/ontology/index.yaml"
"$BIN/sem" help | grep -q "from mini.yaml" && ok "a contract added to the index changes what help lists" || bad "the new contract's templates were not listed"
"$BIN/sem" help | grep -q "sections-of" && ok "its template became answerable" || bad "sections-of not listed"
if "$BIN/sem" help | grep -q "absent.yaml"; then bad "listed a contract the repo does not carry"; else ok "skips a group the index names but the repo lacks"; fi
"$BIN/sem" help | grep -q "not-a-real-template" && ok "flags a declared template this build cannot drive" || bad "an undriven template passed silently"
check "a template with no driver still refuses" 2 "$BIN/sem" ask not-a-real-template --facts "$TMP/facts"
rm "$ART/ontology/mini.yaml"

echo "pinning"
# `sem pin` pins the contracts this repo actually carries. A fixed list would
# name files that are not here, and a missing file reports as an unprojectable
# surface — a refusal about a contract nobody declared.
pins=$("$BIN/sem" pin 2>/dev/null | grep -c . || true)
[ "$pins" = 1 ] && ok "pins exactly the one contract present" || bad "pinned $pins contracts, wanted 1"
"$BIN/sem" pin 2>/dev/null | grep -q "ontology/core-okf.yaml" && ok "the pinned contract is core-okf" || bad "core-okf not pinned"
if "$BIN/sem" pin 2>/dev/null | grep -q "ttrpg\|bundle-structure"; then bad "pinned a contract this repo does not carry"; else ok "names no absent contract"; fi

echo "package"
check "the embedded package verifies" 0 "$BIN/sem" package --check

echo "install"
check "staging into a carrier directory" 0 "$BIN/sem" install --dest "$TMP/carrier"
[ -x "$TMP/carrier/sem" ] && ok "the launcher is executable" || bad "no launcher written"

echo "pattern readers"
# Readers are ratified knowledge: a contract declares them, and an undeclared
# one does not run rather than scraping prose on its own authority.
"$BIN/sem" patterns "$TMP/repo/assets/knowledge" "$TMP/pf" 2>"$TMP/pf.err"
grep -q "vocab-v1" "$TMP/pf.err" && ok "ran a reader core-okf ratifies" || bad "a ratified reader did not run"
grep -q "maker-v1, procedure-v1" "$TMP/pf.err" && ok "reported the readers no contract ratifies" || bad "skipped readers were silent"
[ -s "$TMP/pf/vocab.tsv" ] && ok "the ratified reader produced rows" || bad "no vocab rows"
[ ! -s "$TMP/pf/gear_maker.tsv" ] && ok "an unratified reader produced none" || bad "an unratified reader emitted rows"
# Declaring a reader is enough to turn it on, without touching the binary.
cat > "$TMP/repo/assets/knowledge-semantic/ontology/patron.yaml" <<'YAML'
patterns:
  - maker-v1
type_vocabulary:
  - Roles
YAML
printf '  patron:\n    contract: patron.yaml\n    description: A contract invented by the smoke test.\n' >> "$TMP/repo/assets/knowledge-semantic/ontology/index.yaml"
printf -- '- **Scout by Ada Lovelace** — an annotation.\n' >> "$TMP/repo/assets/knowledge/concepts/vocabulary.md"
"$BIN/sem" patterns "$TMP/repo/assets/knowledge" "$TMP/pf2" 2>"$TMP/pf2.err"
[ -s "$TMP/pf2/gear_maker.tsv" ] && ok "declaring a reader turns it on" || bad "a declared reader stayed off"

# And the other half: a pattern id with no reader behind it is drift, not a
# request. Silence here is how a typo becomes a reader that never runs.
cat > "$TMP/repo/assets/knowledge-semantic/ontology/wish.yaml" <<'YAML'
patterns:
  - maker-v9
YAML
printf '  wish:\n    contract: wish.yaml\n    description: An id this build has no reader for.\n' >> "$TMP/repo/assets/knowledge-semantic/ontology/index.yaml"
if "$BIN/sem" patterns "$TMP/repo/assets/knowledge" "$TMP/pf3" >/dev/null 2>"$TMP/pf3.err"; then
    bad "a pattern id with no reader behind it ran anyway"
elif grep -q "maker-v9" "$TMP/pf3.err"; then
    ok "a pattern id with no reader refuses"
else
    bad "the refusal did not name the id"
fi
awk '!/^  wish:/ && !/contract: wish\.yaml/' "$TMP/repo/assets/knowledge-semantic/ontology/index.yaml" > "$TMP/idx.clean" && mv "$TMP/idx.clean" "$TMP/repo/assets/knowledge-semantic/ontology/index.yaml"
rm -f "$TMP/repo/assets/knowledge-semantic/ontology/wish.yaml"

echo "installed shape"
# Every check above runs from inside this checkout with SEM_KNOWLEDGE_REPO
# exported. That is the shape a developer has and a stranger does not: a binary
# installed on PATH has no knowledge bundle three directories above it, and a
# caller's working directory is not necessarily the repo either. These checks
# copy the binaries out, stand somewhere else, and clear the environment.
mkdir -p "$TMP/bin" "$TMP/elsewhere"
for b in sem sem-ask sem-extract sem-patterns; do cp "$BIN/$b" "$TMP/bin/$b"; done
cp -r "$ROOT/examples/knowledge/assets" "$TMP/elsewhere/"
run_outside() { ( cd "$TMP" && env -u SEM_KNOWLEDGE_REPO -u SEM_ARTIFACTS_DIR "$@" ); }
run_outside "$TMP/bin/sem" init "$TMP/elsewhere" >/dev/null 2>&1 \
    && ok "an installed binary initialises a repo it is not standing in" || bad "init failed outside the checkout"
run_outside "$TMP/bin/sem-extract" "$TMP/elsewhere/assets/knowledge" "$TMP/elsewhere/out/facts" >/dev/null 2>&1 \
    && ok "an installed binary extracts the bundle it was named" || bad "extract refused the repo it was pointed at"
[ -n "$(ls "$TMP/elsewhere/out/facts" 2>/dev/null)" ] && ok "that extraction produced files" || bad "the extraction produced nothing"
run_outside "$TMP/bin/sem-patterns" "$TMP/elsewhere/assets/knowledge" "$TMP/elsewhere/out/pf" >/dev/null 2>&1 \
    && ok "an installed binary reads patterns by the bundle it was named" || bad "patterns refused the repo it was pointed at"


echo
[ "$fails" = 0 ] && echo "SMOKE: all checks passed" || echo "SMOKE: $fails check(s) failed"
exit $((fails > 0))
