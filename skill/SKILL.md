---
name: knowledge-semantic-layer
description: Deterministic semantic questions over an OKF knowledge bundle — extract typed facts from Markdown plus frontmatter, then answer by entailment over Datalog rules instead of ranked search. Use when a question needs a guarantee rather than a ranking (what depends on X, who governs Y, what is stale as of a given date, which sources sit under one policy), when a knowledge repo needs the semantic baseline initialised, when a bundle edit needs a semantic diff against the last extraction, or when growing the ontology contracts themselves — that last case routes to the bundled ontology-authoring group. Not a replacement for full-text or semantic search: it answers deductive questions only, and answers nothing where the knowledge does not state it.
---

# Semantic layer

`sem` answers questions about a knowledge bundle **by entailment**. It extracts
typed facts from the bundle's Markdown and frontmatter, then derives answers
from a Datalog rule program. An answer either follows from what is written down
or it does not: there is no score, no ranking, and no model in the answer path.

Two properties to hold onto, because they change how you use it:

- **Empty output means "not stated", never "error" and never "nothing found".**
  Report absence as absence.
- **The clock is an argument.** Time enters only through an explicit
  `--arg` (see `health`). Never read the wall clock to decide what is stale.

## Install and setup

```
cargo install --git https://github.com/AnthonyAus/knowledge-semantic-layer --locked
```

Then, in the knowledge repo you are working on:

```
sem init                       # write the core-okf baseline into this repo
sem where                      # confirm what resolved, and what is missing
```

`sem init` refuses a repo that already declares a different core-okf contract —
an existing ontology is someone's ruling; setup is not the place to replace one.
It writes the generic baseline only. Domain contracts are not imported, because
they belong to whoever ratified them.

The binary finds its ontology by three rules, in order: `SEM_ARTIFACTS_DIR`
(a directory holding `ontology/` and `rules/`), `SEM_KNOWLEDGE_REPO` (a repo
carrying `assets/knowledge-semantic`), then a walk upward from the executable
and the working directory. Set the variable when working across repos; run
`sem where` when you are not sure which repo is in play. **Check `sem where`
before believing an answer** — a stale `SEM_ARTIFACTS_DIR` in the environment is
the quietest way to answer the wrong question.

## Verbs

- **Answer deductively** → extract once, then ask.

  ```
  sem extract <bundle-dir> out/facts
  sem ask dependents target=<concept-id> --facts out/facts
  ```

  Re-extract after every bundle edit; the answers are only as fresh as the
  facts. `sem help <template>` gives the binding's meaning, the output format,
  and a worked example.

- **Maintain after edits** → `scripts/watch.sh <bundle-dir>` extracts, diffs
  derived entailments against the last baseline, and re-baselines. Exit 0 = no
  semantic change, 3 = delta. `sem diff <factsA> <factsB>` compares two
  extractions deliberately. Both are exit-coded so they compose in scripts.

- **Set up a new knowledge repo** → `sem init <repo>`, then add that repo's own
  domain contracts by declaring them. Do not copy contracts between repos to
  save the step; each is a ratification, not a template.

- **Grow the contracts** → routed group: [ontology authoring](ontology-authoring.md).
  Load it when the task is discovering candidate relations, grilling them
  against traps, ratifying survivors into a versioned group, or enabling them
  as templates. Five verbs (Discover → Grill → Ratify → Group & version →
  Enable) live entirely in that file.

## Questions

**Run `sem help` and use what it lists.** Questions are declared by the ontology
contracts in the repo you are pointing at, and both the list and what asking one
means are read from those contracts at run time: the binary evaluates a
declaration, and decides nothing about what may be asked or what it returns.

Typically present from the shipped core-okf contract: `dependents`,
`direct-consumers`, `links-of`, `governed-of` / `governs`, `health`,
`rights-policies`, `source-rights`, `sources-under-policy`. Domain contracts
add their own (procedure steps, rosters, rolls, sections), and a repo without
those contracts simply does not list them.

Three things follow, and each one saves you from a wrong answer:

- A template that is not listed **cannot be asked here**. `sem ask` refuses it
  with exit 2 and names the artifacts directory it read.
- A refusal is not an empty answer. "This repo does not ask that question" and
  "the bundle does not state it" are different claims; only the second is data.
- If you expect a template and it is missing, that is an authoring task — the
  repo has not ratified the contract that would carry it. Route to
  [ontology authoring](ontology-authoring.md); do not work around it.

## Exit codes

`0` ok or identical · `2` refused (usage, unknown template or binding, missing
artifacts, lock drift) · `3` semantic delta. A refusal that names the missing
artifact is a deployment fact; report it as such rather than retrying.

## Guardrails

- **Determinism or nothing.** Wall-clock reads, ranking, or model calls inside
  an answer path violate the design. Flag it; do not polish it.
- **One home per fact.** The ontology lives in the knowledge repo beside the
  bundle, pinned by digests. Editing a contract means editing it there and
  re-pinning after review — never working around a drift gate.
- **Absence is data.** "No rows" is an answer about the bundle, not a failure
  of the tool. Do not fill a gap by inferring from prose; if the knowledge does
  not state it, say so.
- **Manual derivation is allowed but labelled.** If you reason over the Markdown
  yourself, mark the result "manual derivation, not engine-checked".
- **Complement, never compete.** Retrieval and search stay the default for
  finding things. This layer owns deductive questions only.
- **Research rots.** Before quoting version numbers or capability claims
  anywhere durable, refetch the primary source.

## Done means

An extension session ends only when the new behaviour has a golden or a smoke
check, the gates verify green after review, and the next single question is
named. "Works on my fixture" is not done; "the fixtures disagree and here is
why" is.
