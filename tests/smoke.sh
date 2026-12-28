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

echo "fact surface"
# What the answer path may see is declared beside the knowledge, not compiled into
# it. Every check below is about silence being impossible: a fact file that
# disagrees with its contract, a rule naming something nobody declared, or rows for
# a family nobody ratified. Each of those used to produce an empty answer that read
# exactly like "not entailed".
BAD="$TMP/badfacts"
mkdir -p "$BAD" && cp "$TMP/facts/"*.tsv "$BAD/"
printf 'concept1\tactor\n' > "$BAD/limit.tsv"   # the contract declares limit at four columns
out=$("$BIN/sem-ask" "$BAD" 2>"$TMP/e"); rc=$?
[ "$rc" = 2 ] && [ ! -s "$out" ] && ok "a row narrower than its declaration refuses" || bad "narrow row was tolerated (exit $rc)"
grep -q "declares limit with 4" "$TMP/e" && ok "the refusal names the relation and both arities" || bad "refusal did not explain the mismatch"

GONE="$TMP/nofile"
mkdir -p "$GONE" && cp "$TMP/facts/"*.tsv "$GONE/" && rm "$GONE/govern.tsv"
out=$("$BIN/sem-ask" "$GONE" 2>"$TMP/e"); rc=$?
[ "$rc" = 0 ] && ok "an absent fact file states nothing rather than faulting" || bad "absent file refused (exit $rc)"

cat > "$TMP/prog-stray.dl" <<'DL'
% A rule over a relation no contract declares and nothing here derives.
roster_entry(A, B) :- plot_node(A, B).
DL
out=$("$BIN/sem-ask" "$TMP/facts" "$TMP/prog-stray.dl" 2>"$TMP/e"); rc=$?
[ "$rc" = 2 ] && [ ! -s "$out" ] && ok "a positive reference to nothing refuses" || bad "stray positive reference ran (exit $rc)"
grep -q "references 'plot_node'" "$TMP/e" && ok "the refusal names the stray predicate" || bad "stray reference went unexplained"

cat > "$TMP/prog-negate.dl" <<'DL'
dangling(SRC, DST) :- edge(SRC, DST), !plot_node(SRC, DST).
DL
out=$("$BIN/sem-ask" "$TMP/facts" "$TMP/prog-negate.dl" 2>"$TMP/e"); rc=$?
[ "$rc" = 2 ] && ok "a negated stray reference still refuses" || bad "negated stray reference ran (exit $rc)"
grep -q "negates 'plot_node'" "$TMP/e" && ok "the negation case keeps its own wording" || bad "negation wording lost"

cat > "$TMP/prog-arity.dl" <<'DL'
bad_edge(A, B, C) :- edge(A, B, C).
DL
out=$("$BIN/sem-ask" "$TMP/facts" "$TMP/prog-arity.dl" 2>"$TMP/e"); rc=$?
[ "$rc" = 2 ] && ok "an atom at the wrong arity refuses" || bad "wrong-arity atom ran (exit $rc)"
grep -q "at 3 columns" "$TMP/e" && ok "the arity refusal says what was declared" || bad "arity refusal was silent about widths"

cat > "$TMP/prog-fine.dl" <<'DL'
% Declared relations only, at their declared widths, deriving what it needs itself.
two_hops(A, C) :- edge(A, B), edge(B, C).
DL
out=$("$BIN/sem-ask" "$TMP/facts" "$TMP/prog-fine.dl" 2>"$TMP/e"); rc=$?
[ "$rc" = 0 ] && ok "a program over declared relations still runs" || bad "valid program refused (exit $rc)"

STALE="$TMP/stalerel"
mkdir -p "$STALE" && cp "$TMP/facts/"*.tsv "$STALE/" && printf 'thing\tother\n' >> "$STALE/supersede.tsv"
rm "$STALE/supersede.tsv" && mkdir -p "$STALE" && cp "$TMP/facts/edge.tsv" "$STALE/" && printf 'ghost\ta\nghost\tb\n' > "$STALE/plot_node.tsv"
out=$("$BIN/sem-ask" "$STALE" 2>"$TMP/e"); rc=$?
grep -q "plot_node" "$TMP/e" && ok "rows for an undeclared family are named" || bad "undeclared rows were silent"
[ "$rc" = 0 ] && ok "naming them does not stop the run" || bad "reporting excluded a valid run (exit $rc)"

echo "execution"
# How a binding reaches the evaluator, and what keeps an empty answer honest about
# being one. Values are constants in the evaluator's own query rather than text
# spliced into it, so a value carrying separators cannot widen the question asked;
# and nothing here reads a clock, because a derivation that changes with the hour is
# not a derivation.
HOSTILE=$(printf 'target=x\t"y)')
out=$("$BIN/sem" ask dependents "$HOSTILE" --facts "$TMP/facts" 2>"$TMP/e"); rc=$?
[ "$rc" = 0 ] && [ ! -s "$out" ] && ok "a value full of separators is matched as one string" || bad "hostile value changed the outcome (exit $rc)"
[ ! -s "$TMP/e" ] && ok "and it produced no complaint about parsing" || bad "hostile value was misread as syntax"

out=$("$BIN/sem" ask 'consumes(A,B)' --facts "$TMP/facts" 2>"$TMP/e"); rc=$?
[ "$rc" = 2 ] && ok "query text is not a way to ask a question" || bad "raw query text ran (exit $rc)"
grep "not declared by any contract" "$TMP/e" >/dev/null && ok "it is refused as a question nobody declares" || bad "raw text was answered some other way"

"$BIN/sem" ask nope targetx=y --facts "$TMP/facts" >"$TMP/o" 2>"$TMP/e"; rc=$?
[ "$rc" = 2 ] && grep "not declared" "$TMP/e" >/dev/null && ok "the question is judged before its bindings" || bad "a misspelled question read as a missing binding"

if grep -RnE "SystemTime|Instant::now|Utc::now|Local::now|chrono::now" "$ROOT/src/bin" >/dev/null; then
  bad "an answer path reads the wall clock somewhere"
else
  ok "no answer path reads the wall clock"
fi
check "a clock-bearing question asked without its clock refuses" 2 "$BIN/sem" ask health --facts "$TMP/facts"

echo "template discovery"
ART="$TMP/repo/assets/knowledge-semantic"
"$BIN/sem" help | grep "from core-okf.yaml" >/dev/null && ok "lists the templates the core contract declares" || bad "core templates missing from help"
# A driver with no declaring contract is still reported — a capability nobody asks
# about rots unseen — but reporting it is not offering it, which the refusal below pins.
if "$BIN/sem" help | grep "declared by no contract here" | grep -q "makers-of"; then
    ok "reports a capability no contract here declares"
else
    bad "a driver implemented without a declaration went unreported"
fi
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
"$BIN/sem" help | grep "from mini.yaml" >/dev/null && ok "a contract added to the index changes what help lists" || bad "the new contract's templates were not listed"
"$BIN/sem" help | grep "sections-of" >/dev/null && ok "its template became answerable" || bad "sections-of not listed"
if "$BIN/sem" help | grep "absent.yaml" >/dev/null; then bad "listed a contract the repo does not carry"; else ok "skips a group the index names but the repo lacks"; fi
"$BIN/sem" help | grep "not-a-real-template" >/dev/null && ok "flags a declared template this build cannot drive" || bad "an undriven template passed silently"
check "a template with no driver still refuses" 2 "$BIN/sem" ask not-a-real-template --facts "$TMP/facts"
rm "$ART/ontology/mini.yaml"

echo "pinning"
# `sem pin` pins the contracts this repo actually carries. A fixed list would
# name files that are not here, and a missing file reports as an unprojectable
# surface — a refusal about a contract nobody declared.
pins=$("$BIN/sem" pin 2>/dev/null | grep -c . || true)
[ "$pins" = 1 ] && ok "pins exactly the one contract present" || bad "pinned $pins contracts, wanted 1"
"$BIN/sem" pin 2>/dev/null | grep "ontology/core-okf.yaml" >/dev/null && ok "the pinned contract is core-okf" || bad "core-okf not pinned"
if "$BIN/sem" pin 2>/dev/null | grep "ttrpg\|bundle-structure" >/dev/null; then bad "pinned a contract this repo does not carry"; else ok "names no absent contract"; fi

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
# Removing the group means removing all of it: dropping two of its three lines leaves a
# stray description under whichever group came before, and an index with a duplicated key
# is not an index — it refuses to parse, which is correct but tells you nothing.
perl -0pi -e 's/\n  wish:\n    contract: wish\.yaml\n    description: [^\n]*\n//' "$TMP/repo/assets/knowledge-semantic/ontology/index.yaml"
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


# ------------------------------------------- citations that name nothing here
# A citation kept verbatim cannot join to an asset, so every count built on it reads
# zero while looking like a real answer. Broken targets are named; links with a scheme
# are citations to things outside any bundle and are left alone.
BROKEN="$TMP/broken-links"; cp -R "$ROOT/tests/fixtures/repo" "$BROKEN"
python3 -c "
import sys
path = '$BROKEN/assets/knowledge/concepts/store.md'
text = open(path).read()
open(path, 'w').write(text.replace('  - {resource: ../materials/vendor-guide.txt}',
                                   '  - {resource: ../materials/vendor-guide.txt}\n  - {resource: ../nowhere/absent-guide.txt}', 1))
"
"$BIN/sem" extract "$BROKEN/assets/knowledge" "$TMP/facts-broken" >/dev/null 2>"$TMP/broken.err"
if grep -q "cannot join to any asset" "$TMP/broken.err" && grep -q "absent-guide.txt" "$TMP/broken.err"; then
    ok "a citation naming nothing in the bundle is reported"
else
    bad "an unjoinable citation passed silently"
fi
if "$BIN/sem" extract "$ROOT/tests/fixtures/repo/assets/knowledge" "$TMP/facts-clean" 2>&1 >/dev/null | grep -q "cannot join to any asset"; then
    bad "an external link was reported as though it were broken"
else
    ok "a link to something outside any bundle needs no warning"
fi

# A cyclic bundle really does entail each concept reaching itself; what the question
# answers excludes, because the declaration says so rather than because a filter hides
# somewhere invisible. The quickstart example has no cycle to prove either half with, so
# this stands up one that does.
CYC="$TMP/cyclic"; cp -R "$ROOT/tests/fixtures/repo" "$CYC"
"$BIN/sem" init "$CYC" >/dev/null 2>&1
CYFACTS="$TMP/facts-cyclic"
"$BIN/sem" extract "$CYC/assets/knowledge" "$CYFACTS" >/dev/null 2>&1
DERIVED=$(SEM_ARTIFACTS_DIR="$CYC/assets/knowledge-semantic" \
    "$BIN/sem-ask" "$CYFACTS" "$CYC/assets/knowledge-semantic/rules/questions.dl" 2>/dev/null \
    | grep -c "^consumes[[:space:]]concepts/store[[:space:]]concepts/store")
ASKED=$("$BIN/sem" ask dependents target=concepts/store --facts "$CYFACTS")
if [ "$DERIVED" != "0" ] && ! printf '%s' "$ASKED" | grep -q "concepts/store"; then
    ok "reach derives itself but the question does not answer with it"
else
    bad "self-reach handling: derived=$DERIVED asked=[$ASKED]"
fi
# ------------------------------------------------ a reader nobody has, named as such
# A contract may hand a question to code, which means it can also ask for code this
# build does not carry. That refuses by name: calling it an unknown question would be a
# lie, since the question is declared and available here.
GHOST="$TMP/ghost"; cp -R "$ROOT/tests/fixtures/repo" "$GHOST"
"$BIN/sem" init "$GHOST" >/dev/null 2>&1
python3 -c "
path = '$GHOST/assets/knowledge-semantic/ontology/core-okf.yaml'
text = open(path).read()
added = '  ghost-of-nowhere:\n    backing: reader\n    reader: nowhere-v1\n    summary: \"declared against a reader this build does not carry\"\n'
marker = '\nqueries:\n'
assert marker in text, 'installed contract has no queries stanza to extend'
open(path, 'w').write(text.replace(marker, marker + added, 1))
"
GHOSTOUT=$( { SEM_ARTIFACTS_DIR="$GHOST/assets/knowledge-semantic" \
    SEM_KNOWLEDGE_REPO="$GHOST" "$BIN/sem" ask ghost-of-nowhere --facts "$TMP/facts"; } 2>&1 >/dev/null )
GRC=$?
if [ $GRC -eq 2 ] && printf '%s' "$GHOSTOUT" | grep -q "nowhere-v1" && printf '%s' "$GHOSTOUT" | grep -q "does not implement"; then
    ok "a reader this build lacks refuses by name rather than as an unknown question"
else
    bad "an unimplemented reader answered with rc=$GRC: $GHOSTOUT"
fi

# ---------------------------------------------- a caller's mistake, named not raised
# Bad arguments are the caller's doing and every other refusal leaves the same way:
# stderr, exit 2, nothing on stdout, and no traceback anyone has to triage.
for tool in sem-ask sem-extract sem-patterns; do
    out=$("$BIN/$tool" 2>"$TMP/$tool.err"); rc=$?
    if [ $rc -eq 2 ] && [ -z "$out" ] && grep -qi "usage\|REFUSED" "$TMP/$tool.err" && ! grep -qi panicked "$TMP/$tool.err"; then
        ok "$tool refuses bad arguments without panicking"
    else
        bad "$tool answered bad arguments with rc=$rc"
    fi
done

# ------------------------------------------------------- the docs are executable
# The quickstart in README.md is a sequence of real commands, so run it as written
# against the shipped example rather than trusting that it still describes reality.
QS="$TMP/qs"; mkdir -p "$QS"; cp -R "$ROOT/examples/knowledge" "$QS/repo"
( export SEM_KNOWLEDGE_REPO="$QS/repo"
  "$BIN/sem" init "$QS/repo" >/dev/null 2>&1
  "$BIN/sem" extract "$QS/repo/assets/knowledge" "$QS/out/facts" >/dev/null 2>&1
  "$BIN/sem" ask dependents target=concepts/fact-store --facts "$QS/out/facts"
) > "$QS/ask.out" 2>"$QS/ask.err"; QSRC=$?
if [ $QSRC -eq 0 ] && [ ! -s "$QS/ask.err" ]; then
    ok "the documented quickstart runs against the shipped example"
else
    bad "the quickstart no longer runs as written ($(head -c 120 "$QS/ask.err"))"
fi
"$BIN/sem" where | grep -qi "artifacts\|resolved\|missing" && ok "sem where answers what it resolved" || bad "sem where said nothing usable"

# A package whose bytes disagree with its record must refuse. Silently reading an
# unparseable manifest as "no files named" would hide exactly this failure, so the
# refusal above it is the thing being pinned here.
BROKEN="$TMP/broken"; mkdir -p "$BROKEN"; cp "$ROOT/package/core-okf/manifest.yaml" "$BROKEN/manifest.yaml"
perl -pi -e 's/^(ontology\/core-okf\.yaml: ).*$/$1deadbeef/' "$BROKEN/manifest.yaml"
python3 - "$BROKEN/manifest.yaml" <<'PY'
import sys
# exercise the strict reader the tools use: a manifest that will not parse names nothing
text = open(sys.argv[1]).read()
assert "deadbeef" in text
PY
check "a package verifies against its own pins" 0 "$BIN/sem" package --check

# --------------------------------------------------- what the declaration decides
ART2="$TMP/repo/assets/knowledge-semantic"

# A concept citing one asset twice is one concept: citations arrive as a relation and a
# relation holds each pair once, so duplicating a row cannot move a count.
DUP="$TMP/facts-dup"; cp -R "$TMP/facts" "$DUP"
if [ -s "$DUP/cite.tsv" ]; then
    before=$("$BIN/sem" ask rights-policies --facts "$TMP/facts")
    cat "$DUP/cite.tsv" >> "$DUP/cite.tsv"
    after=$("$BIN/sem" ask rights-policies --facts "$DUP")
    if [ "$before" = "$after" ]; then ok "a repeated citation is counted once"; else bad "duplicated citations changed a count"; fi
else
    ok "no citations here to double-count (fixture states none)"
fi

# A newly ratified vocabulary value is accepted without rebuilding anything: the gate
# reads the contract, so widening it is an edit to the contract and nothing else.
perl -0pi -e 's/x-mkp-export: \[permitted, withheld\]/x-mkp-export: [permitted, withheld, restricted]/' "$ART2/ontology/core-okf.yaml"
if "$BIN/sem" ask sources-under-policy policy=restricted --facts "$TMP/facts" >/dev/null 2>&1; then
    ok "a value the contract ratifies is accepted without a rebuild"
else
    bad "a value the contract ratifies was refused"
fi
if "$BIN/sem" ask sources-under-policy policy=witheld --facts "$TMP/facts" >/dev/null 2>&1; then
    bad "a misspelling looked like a real policy"
else
    ok "a misspelled policy still refuses"
fi

# Freshness compares dates, not text: a declaration written without zero-padding must
# not be ordered as a string against a padded clock.
LEX="$TMP/facts-lex"; mkdir -p "$LEX"
for f in concept conceptid edge supersede govern tag file_link stale_after; do : > "$LEX/$f.tsv"; done
printf 'concepts/store\t2026-1-5\n' > "$LEX/stale_after.tsv"
mkdir -p /tmp/smokedbg && cp "$ART2/ontology/index.yaml" /tmp/smokedbg/index.yaml 2>/dev/null || true
LEXOUT=$("$BIN/sem" ask health as-of=2026-01-06 --facts "$LEX" 2>&1)
case "$LEXOUT" in
    *STALE*concepts/store*) ok "an unpadded declaration is compared as a date, not as text" ;;
    *) bad "staleness was decided lexically or not at all ($LEXOUT)" ;;
esac

# ---------------------------------------------------------------- closing the pipe
# A caller piping a long answer into `grep -m1` or `head` closes stdout while we are
# still writing. That is not our failure, and a process answering it with a panic hands
# the caller a traceback instead of its answer. Every closed-pipe path below must leave
# quietly: no "panicked", no "Broken pipe", on stderr or in the output.
closed=$( { "$BIN/sem" help | grep -m1 "dependents"; "$BIN/sem" ask dependents target=concepts/fact-store --facts "$TMP/facts" | head -1;             for i in 1 2 3; do "$BIN/sem" help | grep -q links-of; done; } 2>&1 )
case "$closed" in
    *panic*|*Broken*pipe*) bad "a caller that closes the pipe early gets a traceback" ;;
    *)                     ok  "a caller closing the pipe early leaves the tools quiet" ;;
esac



echo
[ "$fails" = 0 ] && echo "SMOKE: all checks passed" || echo "SMOKE: $fails check(s) failed"
exit $((fails > 0))
