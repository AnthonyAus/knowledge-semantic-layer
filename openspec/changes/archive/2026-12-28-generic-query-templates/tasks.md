# Tasks

## 1. Goldens before anything moves

- [x] 1.1 Capture the current answer for every question `core-okf` declares (stdout, exit code, stderr) into checked-in fixtures under `tests/golden/`, driven from `examples/knowledge`; verify by re-running the capture and confirming zero diffs against a second run of the same build.
- [x] 1.2 Capture the current refusals too — undeclared template, misspelled binding, missing required binding, missing facts dir, malformed clock, out-of-vocabulary policy — with their exact wording; verify each fixture records exit 2 and an empty stdout.
- [x] 1.3 Record rendered `sem help` output for every declared question, including each drill-down block; verify the recorded help mentions every question the shipped contract declares and nothing else.
- [x] 1.4 Measure extraction and question latency on `examples/knowledge` with the current four-relation loader and note the numbers beside the fixtures; verify the note states both figures and the bundle it came from, so step 2 has a baseline to be judged against.

## 2. Loudness: the fact surface stops being guessable

- [x] 2.1 Parse `relations:` from the resolved contract with `serde_norway` instead of the hand-written load list and `LOADED_ARITY` constant, and load every declared relation at its declared arity; verify `grep -n LOADED_ARITY src/bin` is empty and that a question still answers for the three built-ins unchanged.
- [x] 2.2 Refuse a fact file whose row width disagrees with the declared column count, naming relation, declared arity and observed arity; verify with a fixture whose `limit` file carries a short row, expecting exit 2 and empty stdout.
- [x] 2.3 Treat an absent fact file for a declared relation as "no facts stated", not as a fault; verify a declared-but-absent relation yields an empty answer with exit 0.
- [x] 2.4 Add the static reference check over the parsed program: subtract declared relations and the program's own heads from every predicate referenced positively, negatively or in an aggregate, and refuse the residue; verify one fixture per case — positive over an unloaded relation, negation over an unknown relation (today's lint case), an all-declared program that must pass, and an aggregate over an unloaded relation.
- [x] 2.5 Report on stderr any rows present in the fact directory for a relation no resolved contract declares, and refuse a question referencing them; verify with a stale-relation fixture holding rows for an undeclared family.
- [x] 2.6 Re-run the step 1 goldens; verify every captured answer and refusal is byte-identical, proving loudness landed without moving a single answer.

## 3. Execution: typed bindings and full-arity answers

- [x] 3.1 Replace the two-variable row flattening with rows carrying every projected value, deduplicated as whole tuples and ordered by the declared projection; verify a question over a four-column relation returns all four values per line.
- [x] 3.2 Bind caller values as typed constants through the evaluator rather than query text, and read answers back by variable name; verify a binding containing tab, quote and parenthesis is matched as one opaque value with no parse error and no inferred second question.
- [x] 3.3 Make the failure order explicit — question name, then bindings, then declaration validity, then evaluation; verify a misspelled question never reports a missing binding, and that neither ordering case prints partial output.
- [x] 3.4 Remove the raw `--q` text surface so an argument can only name a declared question; verify passing a literal query is refused as an unknown question rather than evaluated.
- [x] 3.5 Verify no answer-path step reads the wall clock: grep for time sources across both binaries and confirm the only clock in an answer comes from a caller-supplied binding; verify a time-sensitive question without its clock refuses with exit 2.

## 4. Declarations: what a contract may say about a question

- [x] 4.1 Add the `queries:` stanza to a contract — bindings with kinds (required, narrowing, clock, vocabulary-gated), projected columns, render shape, drill-down prose, backing kind — and parse the whole contract with `serde_norway`, replacing the line scanner; verify the parser rejects a stanza with an indented nesting case that breaks today's scanner.
- [x] 4.2 Validate a declaration before any answer runs: unknown relation, unknown column, unknown predicate, unknown binding; verify each refuses with exit 2 naming the relation/column/what it has, printing no answer.
- [x] 4.3 Serve bindings and help from the declaration, deleting `bindings_for`, `template_row` and `detail_for` in the same commit as their last consumer; verify `sem help <question>` reproduces the step 1 help fixtures exactly, and that a declaration without prose still lists the question and exits 0.
- [x] 4.4 Report drivers implemented without any resolved contract declaring them, alongside templates-without-drivers; verify the listing names the eight currently orphaned drivers and that asking one still refuses with exit 2.
- [x] 4.5 Document the stanza where contract authors already look — `package/core-okf/PACKAGE.md` plus comments in `core-okf.yaml` — and verify the documented example parses and answers when pasted into the fixture repo.

## 5. Migrating the nine declared questions

- [x] 5.1 Express the join-shaped questions (`dependents`, `direct-consumers`, `governs`, `governed-of`, `links-of`) as predicates over declared relations, with `links-of` tagged through a helper fact rather than an unbound constant; verify each matches its golden byte for byte.
- [x] 5.2 Give `rights-policies` a de-duplicated citation relation feeding a head aggregate, preserving distinct-citer counts; verify the golden counts match and that a concept citing one asset twice is counted once.
- [x] 5.3 Move value gating onto declared vocabularies, deleting the four hard-coded policy strings; verify `policy=witheld` refuses listing declared policies, and that adding a fifth value to the fixture contract is accepted without rebuilding.
- [x] 5.4 Declare `health` as reader-backed and keep its strict date parse and invalid-value surfacing; verify both golden health answers reproduce, including the malformed-date row, and that lexical comparison is provably not what decides freshness.
- [x] 5.5 Confirm the two questions traced through source descriptors behave identically under the declarative path; verify goldens for both, including the refusal when a value matches neither descriptor id nor asset path.
- [x] 5.6 For each migrated question, record where meaning now lives (rule text, declaration, or named reader) in a line of the rule program's comments; verify every migrated question has such a line and none says "see the old arm".

## 6. Contract version, docs and integration

- [x] 6.1 Bump the contract schema, append a dated block to `package/core-okf/manifest.yaml` history explaining the declaration addition, refresh digests and re-pin; verify `sem package --check` passes and that a deliberately corrupted digest fails it.
- [x] 6.2 Update `README.md` and `skill/SKILL.md`: availability comes from the contract and so does meaning; drop the claim that the binary owns usage lines, bindings and drill-down; verify the documented quickstart runs verbatim against `examples/knowledge`.
- [x] 6.3 Run the whole suite from installed binaries, not just from `target`, since the resolution rules differ; verify `tests/smoke.sh` is fully green including the refusals it asserts.
- [x] 6.4 Re-measure load and question latency from step 1.4 and record the delta beside the fixtures; verify the number is written down and that any regression is either fixed or justified in the commit message rather than left unstated.
- [x] 6.5 Run the full suite end to end after the last migration and confirm zero differences against the step 1 goldens other than the newly added refusal cases.

## Workflow follow-up

- Review the proposal and design before applying: the scope decision recorded in `proposal.md` (loudness and spine in one change) was assumed, not confirmed by the owner.
- Decide separately where domain contracts live, which unblocks moving the eight orphan drivers out of the generic binary.
- Archive the change once its requirements are satisfied and the goldens are green.
