# Proposal

## Why

`sem ask` can only answer the questions its Rust source names. Availability was already
made declarative — a contract's `templates:` list decides what `sem help` shows and what
`sem ask` refuses — but everything behind that name is still compiled in: which files a
template reads, how many columns they have, which values it compares, how the answer is
shaped. Adding a question therefore means editing three binaries in four places and
shipping a new build, which is exactly what "the binary knows how to drive a template; it
does not decide which ones exist" was meant to prevent. Eight drivers today
(`roll`, `section`, `sections-of`, `makers-of`, `steps-of`, `nodes-of`,
`carries-adjective`, `limits-of`) are compiled into the generic binary while no shipped
contract declares them: dead weight here, and proof that a domain repo cannot grow the
question set on its own.

The gap between declaration and driver is also where answers go quietly wrong. The engine
loads four relations while the shipped ontology declares sixteen, so `cite`, `limit`,
`govern`, `source_rights` and the rest are invisible to rule text: a positive atom over
one of them derives nothing and reports nothing, because datafox matches an unknown
relation against empty with no diagnostic. The arity lint catches negated atoms over
unloaded relations and nothing else. Meanwhile `sources-under-policy` hard-codes four
policy strings in Rust that `core-okf.yaml` already declares under
`emit.vocabulary`. A generic layer put on top of that would trade compile-time errors for
runtime silence, so loudness lands first and in this change.

## What Changes

- **Ontology-driven fact surface.** The question path reads `relations:` from the resolved
  contract instead of a hand-written load list, loading every declared relation at its
  declared arity and refusing when a fact file disagrees. References in rule or query text
  to a relation absent from the fact surface refuse loudly rather than evaluating
  vacuously; the existing negation lint becomes one case of that rule.
- **Full-arity answers.** Derived rows are no longer flattened through two variables, so an
  n-ary predicate can back a question.
- **Templates as declarations.** A contract may state, per question, its bindings (name and
  kind: required, narrowing, injected clock, vocabulary-gated), its output shape, its
  drill-down prose, and whether a driver backs it as a derived predicate or a named reader.
  Bindings, help-table rows and drill-down text leave the binaries; one home per fact.
- **A `queries:` stanza.** A question backed by a predicate says which predicate and how to
  render it. Caller values bind as typed constants through the query AST, never by text
  substitution. Joins, aggregates, tagged unions and comparisons stay in reviewed rule text.
- **Declarations validated before they run.** An unknown relation, column, binding or arity
  in a declaration is a refusal naming the line, in the same register as the existing
  refusals. Drivers with no declaring contract are reported symmetrically with templates
  that have no driver.
- **Vocabulary read from the contract.** Rights policies and other declared sets come from
  `emit.vocabulary`, not from a literal in the driver.
- **BREAKING** none intended: the nine templates `core-okf` declares keep their current
  answers, checked against the golden fixtures in `tests/smoke.sh`. Any template whose
  answer would move is either held as a named reader or called out in the proposal review.

Recorded scope decision (raised, not answered by the owner): the loudness fixes above and
the declarative spine ship together, because the spine is only safe once silence is
impossible. Moving the eight orphan drivers into domain contracts is *not* in this change;
it needs somewhere for a domain contract to live, and that is a separate ruling.

## Capabilities

### New Capabilities

- `question-declaration`: what a contract may say about a question it offers — availability,
  bindings and their kinds, output shape, drill-down, backing kind (predicate or reader) —
  and how those declarations are validated and reported, including the reverse direction
  where a driver exists with no declaring contract.
- `question-execution`: how a declared question becomes an answer — binding caller values as
  typed constants, evaluating over facts plus derived rules, projecting by declared column
  rather than position, rendering, ordering, and keeping "not entailed", "not asked" and
  "malformed input" distinguishable on stdout, stderr and exit code.
- `fact-surface-load`: how the declared relations become the store the engine sees — every
  declared relation loaded at its declared arity, fact files checked against that record,
  and any reference to something outside the surface refused instead of silently empty.

### Modified Capabilities

None. `openspec/specs/` is empty: this repo has strong behavioural conventions but no specs
yet, so all three capabilities are new. The ontology and rule program stay owned by
`package/core-okf/`; these specs describe tool behaviour, not that ownership.

## Impact

- `src/bin/sem-ask.rs` — the loader, the arity lint, the fixed three-query array and the
  19-arm template match (~350 lines) largely give way to a renderer.
- `src/bin/sem.rs` — `bindings_for`, `template_row` and `detail_for` (233 lines of tables
  and prose) become reads of the declaration; ask-path validation moves onto it.
- `package/core-okf/ontology/core-okf.yaml` — gains a `queries:`/bindings stanza per
  question; schema bump and a dated `history:` block in `package/core-okf/manifest.yaml`,
  with digests updated and re-pinned.
- `tests/smoke.sh` — golden answers for the nine declared templates, plus new refusal cases
  for unloaded references, malformed declarations and orphan drivers.
- No new dependencies: `datafox 0.9` already carries ground constants, comparison and text
  builtins, head aggregates and stratified negation, verified directly against the crate
  before this proposal was written. `okf` stays the date authority if `health` ever moves
  off its reader.
- Downstream risk worth naming: once a contract can author a question, an unreviewed
  declaration produces an answer that *looks* deductive. Validation is therefore part of the
  capability, not a nicety, and rule text stays the place meaning is reviewed.
