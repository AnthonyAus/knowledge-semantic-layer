# knowledge-semantic-layer

Deterministic semantic questions over an OKF (Open Knowledge Format)
knowledge bundle: a tree of Markdown files whose frontmatter declares concepts
and the relations between them. `sem` extracts typed facts from a bundle's Markdown and
frontmatter, then answers questions by **entailment** over Datalog rules —
either the answer follows from what is written down, or it does not. No
ranking, no relevance score, no wall clock inside an answer path.

```
$ sem ask dependents target=concepts/fact-store --facts out/facts
concepts/answer-api
concepts/fact-store
concepts/ingest
decisions/ship-deductive
```

Empty output is a legitimate *not entailed*, never an error.

## Install

```
cargo install --git https://github.com/AnthonyAus/knowledge-semantic-layer --locked
```

That puts four binaries on your PATH: `sem` (the front door), plus `sem-extract`,
`sem-ask` and `sem-patterns`, which `sem` shells out to. You need a Rust
toolchain (1.88 or newer — the floor is set by `datafox`); everything else is
crates.io.

Prebuilt release assets are not published. If you would rather not compile, say
so in an issue — the alternative is a `cargo-dist` matrix and an `install.sh`.

## Quickstart

```
# 1. Give a knowledge repo the baseline ontology and rule program.
sem init path/to/knowledge-repo

# 2. Point the tools at it (or just cd into it).
export SEM_KNOWLEDGE_REPO=$PWD/path/to/knowledge-repo

# 3. Extract, then ask.
sem extract path/to/knowledge-repo/assets/knowledge out/facts
sem ask dependents target=concepts/fact-store --facts out/facts
sem where        # what it resolved, and what is missing
```

`examples/knowledge` is a four-concept bundle you can run all of the above
against.

### How it finds the ontology

Four rules, tried in order. The last two exist because an installed binary has
no repository above it, and the caller's working directory is not necessarily
the repo either.

1. `SEM_ARTIFACTS_DIR` — a directory holding `ontology/` and `rules/`.
2. `SEM_KNOWLEDGE_REPO` — a knowledge repo; its artifacts sit at
   `<dir>/assets/knowledge-semantic`.
3. A walk upward from the bundle directory you named on the command line, for a
   repo carrying `assets/knowledge/index.md`. The path you asked to read is the
   strongest statement of which repo you mean.
4. The same walk from the executable, then from the working directory — the
   in-repo default, for a checkout where the binaries live in `target/debug`.

Nothing found is a refusal that names the variables, not a panic and not an
empty answer.

## Commands

| Command | Does |
| --- | --- |
| `sem init [<repo>]` | Write the core-okf baseline into a knowledge repo. Refuses a repo that already declares a different contract. |
| `sem extract <bundle> [-o OUT]` | Structure facts to a directory of TSV. |
| `sem patterns <bundle> [-o OUT]` | Content-pattern rows (vocabulary, leads). |
| `sem ask <template> <binding>=<value>… --facts DIR` | One deductive question. |
| `sem diff <factsA> <factsB>` | Semantic delta between two extractions (exit 3 = delta). |
| `sem watch [<bundle>]` | Extract, diff against the last baseline, re-baseline. |
| `sem groups` | List ontology groups, schema versions and pinned hashes. |
| `sem pin` / `sem surface` / `sem vocab` | Contract pinning and vocabulary change classification. |
| `sem package [--check]` | Verify the embedded core-okf package against its manifest. |
| `sem install [--dest DIR]` | Stage this binary and its siblings into a carrier directory. |
| `sem where` | Print the resolved artifacts directory and what rule chose it. |

### Questions come from the ontology, not from the build

`sem help` lists only the questions the contracts **in the repo you are pointing
at** declare, and so does what asking one means. A contract states both together
under `queries:`:

```yaml
# package/core-okf/ontology/core-okf.yaml
queries:
  dependents:
    backing: predicate      # or reader, for a question that reads files itself
    from: consumes          # the relation the answer comes from
    summary: transitive consumers
    bindings:
      target: {kind: required, type: concept-id, matches: [2]}
    project: [1]
```

The binary reads that and nothing else about the question: no table of names,
bindings or usage lines survives beside it, so a contract cannot be contradicted
by a binary that happens to know more. `templates:` is still read for questions
declared ahead of any statement about them; those are reported as having no
driver rather than offered. Field by field, in
[`skill/ontology-authoring.md`](skill/ontology-authoring.md).

Add a contract to `ontology/index.yaml` and its templates appear; remove the
contract and they disappear from `sem help` and start refusing in `sem ask`.
Nothing about that is compiled in — `tests/smoke.sh` proves it by writing a
contract on the fly and watching the table change.

A template whose contract is absent is a **refusal**, not an empty answer.
Empty rows would read as "the bundle does not state this"; a refusal says "this
repo does not ask that question". Those two must never be confused.

Exit codes are stable: **0** ok or identical, **2** refused (usage, unknown
template or binding, missing artifacts, lock drift), **3** semantic delta.

### The pinning commands need the full artifact set

`sem pin`, `sem pin --check` and `sem pin --violations` project each contract
against the repo's **section vocabulary** (`ontology/sections.yaml`), which
`sem init` does not write — a vocabulary is a local ratification, like a domain
contract. In a freshly initialised repo the surface therefore reads
`VOCAB-LOST:… sections.yaml is absent`, which is an honest report of a missing
input rather than a hash of meaning.

`sem init`, `sem extract`, `sem patterns`, `sem ask`, `sem help`, `sem groups`,
`sem diff`, `sem watch`, `sem where` and `sem package` all work on the
initialized baseline alone. Drift-gating your own contracts is open work: it
needs the vocabulary to be optional in the projection *by declaration*, not by
accident, and that is a decision about what a surface hash means in a repo that
has not ratified one.

## What ships, and what doesn't

The binary carries the **generic** ontology and rule program. It does not
carry any domain *contract*: the relations, actor vocabularies and questions a
particular body of knowledge has ratified stay in that repo's
`assets/knowledge-semantic/`. The binary evaluates what a declaration points at;
it does not decide what may be asked, nor what asking it means. Those are the
contract's calls, made in the repo whose knowledge it is. Where a capability is
implemented here that no contract declares — a handful of domain-shaped drivers
waiting on somewhere for their contract to live — `sem help` says so rather than
letting it sit unclaimed.

Readers are gated the same way templates are. A contract declares the content
readers it ratifies:

```yaml
patterns:
  - vocab-v1
  - leads-v2
```

`sem-patterns` runs a reader only where some contract in the repo declares it,
names the ones it skipped on stderr, and refuses outright when no ontology can
be resolved — prose scraping is not something the extractor does on its own
authority. The vocabulary the roster and roll readers bind to is declared beside
them (`type_vocabulary:`), so a ratified type list is something a repo can point
at rather than a constant buried in a binary.

That split is the point. What answers a question is the ontology beside the
knowledge, not the workspace that happened to build the reader.

## Development

```
cargo build && ./tests/smoke.sh      # end-to-end: init, extract, answer, refuse
scripts/watch.sh <bundle-dir>        # baseline-diff loop, exit 3 on delta
scripts/diff.sh <factsA> <factsB>    # compare two extractions
```

`tests/smoke.sh` is the contract with your installation: it initialises a
knowledge repo in a temp dir, answers from binaries that were never built
inside it, and checks that the refusals refuse.

## Layout

```
src/bin/          sem.rs (front door), sem-extract.rs, sem-ask.rs, sem-patterns.rs
package/core-okf/ the shared contract and rule program, compiled into the binary
skill/            the agent-facing skill (SKILL.md + routed ontology-authoring group)
examples/         a four-concept knowledge repo
scripts/          watch.sh, diff.sh
tests/            smoke.sh
```

One package, four binaries: `cargo install -p sem` would otherwise ship a
launcher with nothing to launch.

## Skill

`skill/SKILL.md` is written for an agent operating this tool in someone else's
repository, and `skill/ontology-authoring.md` is the group it routes to when the
task is growing contracts rather than operating them.

The directory name is the skill's name, so copy it *as* that name:

```
mkdir -p .agents/skills/knowledge-semantic-layer
cp skill/SKILL.md skill/ontology-authoring.md .agents/skills/knowledge-semantic-layer/
```

The skill describes the installed tool, not this checkout: it tells the agent to
run `sem help` and read what comes back, rather than assuming a template list.

## Portability

Every command that computes a fact is Rust: `extract`, `ask`, `help`, `patterns`,
`init`, `package`, `pin`, `where`. Digests are computed in-process, so a pin file
means the same thing on a Linux image as on a laptop.

`sem diff` and `sem watch` are still shell scripts. They refuse with exit 2 when
no bash is on PATH rather than failing obscurely, and both say what to run
instead.

## License

MIT — see [LICENSE](LICENSE).

This tool depends on, and implements, the Open Knowledge Format. The `okf` crate
is Apache-2.0; [NOTICE](NOTICE) carries the attribution that license requires.

| crate | license | what it is |
| --- | --- | --- |
| `okf` | Apache-2.0 | the Open Knowledge Format: the bundle format and its validator |
| `datafox` | MIT | the Datalog engine behind `questions.dl` |
| `serde_norway` | MIT or Apache-2.0 | YAML |
| `sha2` | MIT or Apache-2.0 | digests for the pin files |

No git or path dependencies, and no build scripts: `cargo install --git <url>
--locked` builds from the lockfile alone.
