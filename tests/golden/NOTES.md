# Golden records

`records/` is what `sem ask`, `sem help` and their refusals answer today, captured from one
build so that moving them later is a diff somebody has to justify rather than a claim.

```sh
./tests/golden/capture.sh          # record (re-write records/)
./tests/golden/capture.sh --check  # verify; exits 1 on any drift
SEM_BIN=/path/to/sem ./tests/golden/capture.sh --check   # check an installed build
```

Each case is `id.out`, `id.rc` and `id.err`. Scratch paths are folded to `<tmp>` and `<repo>`
before anything is stored, because a refusal names the directory it looked in and two runs in
two temp dirs would otherwise never agree. The bundle under test is `tests/fixtures/repo`, not
`examples/knowledge`: goldens need rows in every relation, and the quickstart example carries
almost none.

## What the records pin, deliberately

Three answers look wrong enough that someone will want to "fix" them, so they are written
down here as current behaviour rather than as accidents:

- **Self-pairs appear.** `dependents target=concepts/store` lists `concepts/store` beside
  `concepts/api`, because store and api reach each other and the contract's
  `identity_pairs` policy says self-pairs are legitimate entailments of transitive
  reachability: templates may exclude them, rules must not silently. No template excludes them.
- **Citation counts read zero.** `rights-policies` reports `0 concept(s) cite it` for material
  every fixture concept cites. Extraction leaves `cite.dst` verbatim (`../../materials/…`)
  while `source_descriptor.asset_path` normalises to a bundle-relative path, so the join has
  nothing to meet. That is a real gap between two declarations, and closing it moves answers —
  which makes it a change with its own ruling, not a repair smuggled into a refactor.
- **The vocabulary refusal prints four values in two groups**, rights then export, split by
  which declaration each came from. The wording belongs with the question, not in a Rust
  literal beside it.

## Latency baseline (task 1.4)

Measured on `examples/knowledge` — five concepts, five edges, nothing else — with the
four-relation loader this change replaces, median of seven runs each, `target/debug`:

| Operation | Median | Min | Max |
| --- | --- | --- | --- |
| `sem extract examples/knowledge/assets/knowledge <out>` | 6.8 ms | 6.6 ms | 8.2 ms |
| `sem ask dependents target=concepts/fact-store --facts <dir>` | 4.5 ms | 4.4 ms | 5.3 ms |

Both figures are process start-up plus work; the bundle is small enough that most of each
number is the process. The comparison that matters after the loader reads all sixteen
declared relations is against these two, recorded before the code moved. Re-measure with the
same method and write the new pair here rather than quoting it from memory.

## Why the help records moved once during this change

Every recorded answer and refusal reproduced byte for byte through the declarative
migration. Only the ten `help-*` cases changed, and they changed deliberately: `sem help
<question>` used to print a page copied out of the binary, so the contract could move and
the page could stay. It now names where the declaration lives and points at the authoring
doc, because a copied meaning is one that gets left behind. An agent that needs the shape
follows the reference; `sem help` lists availability built from the same declarations, plus
a line reporting drivers implemented here that no contract declares.

## Latency after the migration, measured the same way as the baseline above

Debug build, seven runs each against `examples/knowledge`:

| | before | after | release |
|---|---|---|---|
| `sem extract` | 6.8 ms median | 9.0 ms | 7.1 ms |
| `sem ask dependents …` | 4.5 ms median | 13.2 ms | 6.8 ms |

The question path got slower and the reason is worth writing down rather than
burying. It used to load four relations and evaluate three fixed queries whether or
not they were asked; it now loads every relation the contract declares, derives nine
predicates instead of three, parses each contract strictly before answering, and
checks every reference in the rule program against what is declared. Splitting one
run shows where it sits: swapping the shipped program for a two-rule minimal one moves
the median by about a millisecond, so roughly a tenth of the increase is the rules and
the rest is doing more of the work per run by design.

Two follow-ups are available if this matters to anyone: derive lazily, so an answer
only pays for the predicates it reads; and parse contracts once per process in `sem`
as well, which the listing path already does after being caught re-reading a file once
per row (`sem help` went from 21.7 ms to 6.3 ms on that fix alone). Neither changes an
answer, which is why neither is bundled into this change.

## A performance hypothesis, tested and rejected

The migration left the question path slower, and the obvious suspect was enumerating
every derived predicate before answering. Two builds were compiled — one enumerating
always, one skipping enumeration whenever a question was named — and alternated forty
times each against the same facts so machine drift cancels:

| | median |
|---|---|
| always enumerate | 10.01 ms |
| skip when a question is asked | 9.73 ms |

That is 0.28 ms of a ten millisecond run, so enumeration is not what costs. The
increase sits elsewhere and is by design: sixteen declared relations load and get their
row widths checked where four used to, the contract is parsed strictly before anything
answers, and every reference in the rule program is checked against what is declared.
Those three are the loudness this change bought, so they are the price rather than a
regression to be chased. No change was opened for lazy derivation.

## Quirk two, resolved rather than ruled on

The second oddity above — `rights-policies` reporting zero citers — turned out not to
need a ruling at all. The fixture's own concept pages cited `../../materials/vendor-guide.txt`,
which from `concepts/` points two levels *above* the bundle, so those citations resolved
to nothing and were kept exactly as written: correct provenance behaviour, unjoinable by
construction. The descriptor's copy of the same path was right, because from
`references/sources/` two levels up does land inside the bundle, which is why the mismatch
looked systematic when it was local.

Correcting the fixture's links moved exactly one recorded answer, toward the truth:
`1 asset(s)  2 concept(s) cite it`. Nothing in the tools changed to produce it. And since
a citation that names nothing should never again look like a real zero, extraction now
reports the ones it cannot place inside the bundle, beside its summary. Links carrying a
scheme are citations to material outside any bundle by design and are not reported.

## The first quirk, now characterised — and still yours to decide

`sem ask dependents target=concepts/store` returns `concepts/store` among its answers.
That is not a bug in the closure: the fixture asserts a genuine 2-cycle, because
`concepts/api.md` says the API serves the fact store and `concepts/store.md` says the
store feeds the API. Transitive reach therefore entails each of them reaching itself,
through the other. Ask for the derived relation directly and the self-pairs are there
before any question narrows anything:

```
consumes   concepts/api    concepts/api
consumes   concepts/store  concepts/store
```

So the choice is about what "depends on" should mean when knowledge really does form a
cycle, and three answers are available:

1. **Leave it.** Faithful to what is declared; the cycle is real knowledge and the
   answer says so. Costs a reader a puzzled second look at their own id in the output.
2. **Declare it away.** A field on the question — say `exclude_reflexive: true` — read by
   the generic path, which drops rows whose projected columns all equal the binding.
   Answers get cleaner; the fixture's recorded answers move, and the declaration is where
   anyone can see the ruling was made.
3. **Change the knowledge.** Remove one direction of the cycle. Cleanest output, and it
   throws away the only fixture case proving the closure is transitive rather than one
   hop, which is exactly what these records exist to catch.

Leaving it for now, because option 2 is a semantic ruling rather than an implementation
detail and option 3 would delete coverage while making the tests look tidier.

## Ruled: reach excludes itself, owner-directed 2026-12-28

Option 2 above, with the decision written into the contract rather than the code.
`dependents` now declares `exclude_self: true`, which drops a row only when every column
it renders consists of something the caller already named — so `target=concepts/store`
answers `concepts/api` and nothing else, while the derived closure keeps the self-pairs it
entails, because a cycle in the knowledge is a fact about the knowledge. One-hop questions
are untouched: they never needed the ruling, and suppressing there would hide a real
self-declaration rather than an artefact of closure.

## One record moved when licences were ratified

`refuse-unknown-policy-value` lists the declared vocabulary in its refusal, so ratifying
CC-BY-4.0, MIT and Apache-2.0 lengthened that list — the only record the owner-directed
ratification touched. What matters is that the case still refuses: `witheld`, a
misspelling of `withheld`, is refused exactly as before, because widening what is
recognised must never widen what is accepted by accident. A golden that moves when a
contract changes is the records doing their job; a golden that moves when nothing was
declared would be the tools drifting.
