# Design

## Context

See `proposal.md` — Why. State that shapes the approach, beyond what the proposal lists:

- Availability was already split off: `contract_templates()` reads each contract's
  `templates:` list, and `sem help` / `sem ask` consult it. Everything else — bindings,
  rendering, which files a question reads, which comparisons it makes — is compiled in.
- The answer path loads four relations (`concept`, `conceptid`, `edge`, `supersede`) while
  the shipped contract declares sixteen. `LOADED_ARITY` names six, so `file_link` and
  `govern` are treated as loadable by the lint without ever being loaded.
- Three fixed queries (`consumes`, `dangling`, `cycle`) are evaluated on every run, and their
  rows are flattened through exactly two variables into `pred\tv0\tv1`.
- `--q <query text>` cannot reach the parser: the registry validates the argument as a
  template name first, and when a name is accepted the text is ignored.
- `datafox 0.9` was probed directly against the same version this crate pins. Confirmed
  working: ground constants inside atom positions, `=`/`startsWith`/`matchesRegex` in query
  bodies, head aggregates grouped by the head's other terms (`count(CONCEPT)` reproduced the
  policy-count shape), stratified negation isolating malformed values, and tagged unions
  across differently shaped relations. Confirmed hazards: a query over a relation nobody
  loaded returns zero rows with no diagnostic, and string ordering lets `not-a-date` satisfy
  `after(_, "2026-01-01")`. Head variables must be bound by a positive atom, so a tag value
  needs a helper fact rather than `TAG = "edge"` in a body.
- `sem-extract` already parses the contract with `serde_norway` and drives emission from the
  `emit:` stanza. That is the precedent for this change: production became declarative and
  reading stayed procedural.

## Goals / Non-Goals

**Goals:**

- One place decides what a question means: the contract's declaration plus the reviewed rule
  program. Adding a question is a declaration edit, not a rebuild, whenever the shapes involved
  are expressible as joins, projections, aggregation or closure over declared relations.
- Silence becomes impossible: nothing outside the declared fact surface can be referenced, and
  nothing unhonoured runs halfway.
- The nine questions `core-okf` declares reproduce their current answers exactly.

**Non-Goals:**

- No new query language. If the shapes a repo wants are not expressible over declared
  relations, they get a named reader — deliberately narrower than inventing an algebra.
- No typed-timestamp work at extraction. Staying out of it keeps the pinned semantic surface
  still; it is why `health` remains a reader here.
- Not moving the eight orphan drivers into domain contracts, and not deciding where a domain
  contract lives.
- No change to how facts are produced, except that they are now checked against the declared
  record rather than trusted.

## Decisions

### D1 — Questions are derived predicates plus a renderer, not a template algebra

A declaration names a predicate and how to render it; the binary binds caller values, evaluates
the rule program, and formats. Alternatives considered: (a) a mini relational-algebra stanza in
the contract with filters, joins and formatting primitives — covers strictly more shapes, costs
a second language plus a validator roughly the size of what it replaces, and puts meaning back
outside reviewed rule text; (b) leave drivers in Rust and merely gate them harder — cheap, but
preserves the rebuild-per-question and the eight orphan drivers stay orphaned forever. Route D1
was chosen because the engine already carries the semantics that matter, so the new code is a
renderer rather than a query planner.

### D2 — The loader is driven by `relations:`, parsed with `serde_norway`

Every declared relation is loaded at its declared arity and column count. A missing fact file
contributes nothing ("not stated"); a row whose width disagrees with the record refuses.
Alternatives: keep a load list per binary (rejected: it is the bug), or infer arities from the
files themselves (rejected: inference is how a two-column accident becomes the contract).

### D3 — Reference checking is static, over the program's own AST

After parsing, walk the program for every predicate referenced positively, negatively or in an
aggregate; subtract declared relations and the heads the program itself defines. Anything left
refuses, naming the reference. This subsumes today's negation-only lint. It has to be static
because the engine reports an unloaded relation as empty rather than as an error, so a runtime
check cannot see the problem. Alternative considered: require every relation to appear in a
loaded-set manifest — rejected as duplication that would drift from the ontology it describes.

### D4 — Bindings enter as typed constants, never as text

Caller values become constant terms in the evaluator's query, not substrings of query source.
Probing confirmed a value containing tab, quote and parenthesis stays one opaque value, and that
answers are read back by variable name. Alternative considered: quote-and-interpolate into query
text — rejected outright; escaping is a property of one parser, and this layer's refusals depend
on the question asked being the question answered.

### D5 — Answers keep full arity

The two-variable flattening goes away: rows carry every projected column, deduplicated as a
whole tuple and ordered by the declared projection. Consequence worth recording: sorting is over
value sequences, so a declaration that projects numbers must say so, or lexicographic order is
what it gets.

### D6 — Declarations are parsed properly, in the same file as the relations

A `queries:` stanza sits beside `templates:` in each contract, and the whole contract is read
with `serde_norway` rather than the current line scanner — the scanner already breaks on nested
shapes and would have to grow syntax rules for indentation. Alternative considered: one file per
question. Rejected: the repo's rule is one home per fact, and a question's availability, bindings
and shape belong with the contract that ratifies it. Digests pin the file as they do today, so a
changed declaration is a re-pin event, not a silent edit.

### D7 — Readers stay, but they are declared and narrow

A declaration states its backing. Eight questions today read raw fact rows positionally; after
this change those shapes either become predicates over declared relations or name a reader
explicitly. `health` names a reader in this change, because moving it into rules would need typed
timestamps and the strict-parse/invalid-value distinction it surfaces today.

### D8 — Declared vocabularies are the only vocabularies

Value gating reads `emit.vocabulary` from the contract. `sources-under-policy` currently repeats
those four strings in Rust; that literal goes away with the arm it lives in.

### D9 — Distinct counting stays honest

`rights-policies` collapses citing concepts to a set today. A naive head aggregate counts rows,
so the program derives a de-duplicated citation relation first and aggregates over that. Parity
with current output is the test, not plausibility.

### D10 — Failure order is name, then bindings, then declaration validity, then evaluation

Already half-implemented: checking the registry before bindings stopped every typo answering
"needs a 'target' binding". Make the order explicit so a misspelled question never reads as a
missing binding, and an invalid declaration never produces partial output.

### D11 — The raw-query surface is removed, not widened

`--q` accepts a template name today; after this change it disappears rather than becoming an
arbitrary query hook. An escape hatch that evaluates caller-supplied rule text would bypass the
declaration gate that gives refusals their meaning, and the engine offers no way to say which
relations that text may touch. Anyone needing that today can write it as a declared question.

## Risks / Trade-offs

- [A contract can author a question whose answer looks deductive] → Validation refuses
  unresolvable references before running (D3); rule text stays the reviewed home of meaning
  (D1); digests make an unreviewed declaration a visible drift; golden parity is the merge gate.
- [Static reference checking rejects something legal, such as a program of pure facts] →
  Subtraction is against declared relations *and* program heads, so derived predicates resolve;
  the fixture suite gains a case per failure mode plus one all-declared program that must pass.
- [Presentation moving into YAML hides help regressions] → Fixtures assert rendered help for
  every declared question, not only exit codes, so a lost prose block fails the suite.
- [Loading sixteen relations instead of four costs time and memory] → Bundles here are small,
  but measure on `examples/knowledge` before and after and record the number; a regression is
  realisable only by loading relation families nobody asks about, which D3 also narrows.
- [Schema and digest churn: schema bump plus re-pin invalidates earlier initialisations] →
  `sem package --check` and `init`'s refusal-on-difference already make drift loud; the upgrade
  instruction belongs in the manifest history block, not in someone's terminal.
- [Two engines serving one contract drift apart] → Unchanged by this change, and worth saying:
  the shared rule dialect comment promises parity checks catch it, so any predicate added here
  gets the matching oracle treatment or the promise thins further.

## Migration Plan

1. Capture golden outputs and refusals for the nine declared questions from the current build,
   committed as fixtures before any code moves. Without these, "preserves answers" is unfalsifiable.
2. Land D2/D3/D5 (loader from the record, static reference checking, full-arity rows). Nothing
   user-visible changes yet; the point is that silence stops being possible before anything
   depends on it.
3. Land D6 declarations for the nine questions plus D4/D10 execution. Both binaries read the
   declaration; the hard-coded tables are deleted in the same commit as their last consumer, so
   no window has two homes for a fact.
4. Migrate questions one at a time against the goldens, each its own commit. A question whose
   answer would move stops there for a ruling rather than shipping re-shaped.
5. Update `package/core-okf`: schema bump, dated history block, refreshed digests, re-pin. Run
   `sem package --check`, then the fixture suite, then the installed-binary path in it.
6. Docs: README's template section and the skill both claim availability comes from the
   contract; extend them to say meaning does too, and drop the "binary owns the usage line,
   bindings and drill-down" sentence, which stops being true.

Rollback is `git revert` of the offending commit plus a re-pin. No on-disk state is rewritten by
the change beyond the contract's own digest record, and a refused re-pin is louder than a
silent one.

## Open Questions

- Where a domain contract lives, and therefore whether the eight orphan drivers move out of the
  generic binary. Deferred by the proposal's scope; answering it later changes no requirement here,
  because drivers-without-contract are reported either way.
- Whether `leads`/`vocab`-shaped questions want depth-limited variants once bounded traversal is
  asked for. The contract's `closure_depth` policy already says templates own filtering, so this
  lands as declarations rather than rule changes.
