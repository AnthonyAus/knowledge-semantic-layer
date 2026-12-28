# Routed group: ontology authoring

Routed section of the `knowledge-semantic-layer` skill — load this file when a
task grows the semantic layer's contracts beyond generic OKF structure (new
domain relations, ontology groups, versioning of extracted ontologies). The
parent SKILL.md owns the machine; this group owns how the machine's contracts
grow. Same determinism guardrails apply to every artifact produced here —
authoring sessions may reason over prose freely, but nothing reaches runtime
without passing through checked-in, golden-pinned code.

## Verbs

- **Discover** → sample the target region (okf concepts plus existing pattern output; never whole-bundle grep alone). Propose candidate relations, each backed by file-and-line citations, as a draft proposal document under `assets/knowledge/research/`. Candidates are claims, never facts: discovery produces proposals only. Name rejected candidates too — a written rejection is as valuable as an acceptance.
- **Grill** → for each surviving candidate, one at a time: state guard constants explicitly in code with their evidence comment; build trap examples that must not match; hunt counterexamples across the entire region; pin both sides in goldens; then audit real output (sample rows, count, prove the rule drops exactly what it should — the `leads-v1→v2` standard). A relation that cannot survive this dies in writing.
- **Ratify** → survivors go to the owner as decisions, like governed-by option 2 was. Ratified relations get ontology entries in their group file; the bundle log records the approval. Tooling never promotes its own proposals.
- **Group & version** → domain relations live in their own group contract (`ontology/<group>.yaml`), never mixed into `core-okf.yaml`. Every group carries a `schema:` version bumped on meaning change; `rules.lock` pins all group files so unreviewed edits trip the drift gate identically everywhere. Facts need no group tag — concept-id prefixes carry provenance — but queries bind to groups explicitly.
- **Enable** → only ratified, grilled relations reach the surface: the contract's own declaration under
  `queries:` (which is what makes `sem help` list it and `sem ask` accept it), its bindings, the relation it rides on,
  golden invocations, and the group index. Counterparts ship together or not at all; partial enablement is a bug
  report waiting to happen. A name listed with nothing declared behind it is reported as having no driver, so a
  promise nobody can keep is visible rather than silent.

## Guardrails

- **Evidence before rules.** No guard constant without a cited observation behind it; no template without a golden; no group without ratification.
- **Stable text or wait.** Tune guards against regions that have stopped moving; an actively-edited region makes precision claims unreliable (recorded lesson: candidate counts drifted mid-session while the region was still being written).
- **Pattern ids are immutable history.** Meaning changes get new ids (`vocab-v2`, never silent `vocab-v1` edits). Old rows stay attributable forever.
- **Bundle hygiene applies.** Proposals, decisions, and log entries follow the knowledge skill's conventions; the conformance gate ends every session clean.

## Done means

An authoring session ends only when: proposals carry citations, grills carry receipts (traps, counters, audits), ratified relations appear in their group with schema bumps, locks verify after review, and the next candidate — or an explicit "region exhausted" — is named.

## Declaring a question

One contract, one place. Availability and meaning are declared together under `queries:`, so
there is no second copy of a question anywhere in a binary for it to drift away from.

```yaml
queries:
  dependents:
    backing: predicate            # predicate | reader
    from: consumes                # the relation the answer comes from (predicate only)
    reader: stale-after-v1        # the named TSV reader (reader only)
    summary: transitive consumers  # one line, shown beside the question in `sem help`
    bindings:                     # absent, or {}, when the question takes nothing
      target:
        kind: required            # required | clock | vocabulary | narrowing
        type: concept-id          # what the caller types in; never substituted into text
        matches: [2]              # columns of the answer's relation this value compares against
    project: [1]                  # argument positions rendered, in order; default is every column
    exclude_self: true            # an answer may not consist only of what the caller named
    format: "{1}\t{2} asset(s)"  # rendering when the columns need words around them
    on_empty: refuse              # refuse | empty — what an answer with no rows means
    empty_message: "..."          # the refusal wording, when on_empty is refuse
    help: |-                      # prose for whoever reads the file; pages point here, they do not copy it
```

- `exclude_self` answers a question reach raises on its own: when knowledge cycles, the
  closure really does entail each thing reaching itself, so the derivation stays faithful
  and the *question* decides whether that counts. Only a row made entirely of what the
  caller already named is dropped; anything else in it is still an answer.

- `kind` is the contract between the declaration and the asking: `required` must be supplied,
  `clock` is a timestamp compared inside the program rather than parsed by eye, `vocabulary`
  refuses anything its declared vocabularies do not carry (`label` plus `vocabularies` say
  which), and `narrowing` refines an answer without choosing it.
- Bindings arrive as typed constants. Nothing is ever spliced into query text, so a value
  containing a tab or a quote is matched as one opaque string instead of splitting the question.
- A declaration whose shape contradicts itself refuses by name — unknown binding kind,
  `matches` naming something that is not a column, projection onto nothing. Silence about a
  malformed declaration would be the same failure mode as silence about missing facts.

### Handing a question to code

`backing: predicate` says an answer is a query. `backing: reader` says a build answers it
with code, and `reader:` names which one — the versioned id, so a contract can ask for the
reader it means rather than whichever one happens to be installed:

```yaml
  health:
    backing: reader
    reader: stale-after-v1
    summary: "stale on or after an injected clock"
    bindings:
      as-of: {kind: clock, type: RFC3339}
```

Two things follow from the contract owning this, rather than the binary. A question asked
without a binding the declaration marks required refuses there, so a half-asked question
fails the same way whichever path answers it. And a reader this build does not carry
refuses *by name* — "backed by reader 'nowhere-v1', which this build does not implement" —
because calling it an unknown question would be false: the question is declared, the code is
absent. That is the difference between a repo that has not declared something and one that
declared something nobody has built.
