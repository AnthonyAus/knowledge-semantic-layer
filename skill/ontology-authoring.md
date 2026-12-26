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
- **Enable** → only ratified, grilled relations reach the surface: the contract's own `templates:` list (which is what makes `sem help` list it and `sem ask` accept it), the template's bindings and drill-down in the binary, golden invocations, and the group index. Counterparts ship together or not at all; partial enablement is a bug report waiting to happen.

## Guardrails

- **Evidence before rules.** No guard constant without a cited observation behind it; no template without a golden; no group without ratification.
- **Stable text or wait.** Tune guards against regions that have stopped moving; an actively-edited region makes precision claims unreliable (recorded lesson: candidate counts drifted mid-session while the region was still being written).
- **Pattern ids are immutable history.** Meaning changes get new ids (`vocab-v2`, never silent `vocab-v1` edits). Old rows stay attributable forever.
- **Bundle hygiene applies.** Proposals, decisions, and log entries follow the knowledge skill's conventions; the conformance gate ends every session clean.

## Done means

An authoring session ends only when: proposals carry citations, grills carry receipts (traps, counters, audits), ratified relations appear in their group with schema bumps, locks verify after review, and the next candidate — or an explicit "region exhausted" — is named.
