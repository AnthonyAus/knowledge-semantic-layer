# core-okf — the shared semantic package

One home for the generic OKF ontology (`ontology/core-okf.yaml`) and the
deductive rule program over it (`rules/questions.dl`).

**How a consumer uses it.** It doesn't link into this package. It installs
`sem` and runs `sem init <knowledge-repo>`, which writes the files compiled
into the binary into that repo's `assets/knowledge-semantic/` and records
digests in a `rules.lock` beside them. A cross-repo symlink would be a broken
checkout waiting to happen; an initialised copy with a digest is not.

**How drift shows.** Two gates, deliberately independent. `sem package --check`
verifies that every file the binary carries digests to what `manifest.yaml`
pins, and that the package on disk (when a checkout is present) agrees.
`sem init` refuses to overwrite a contract that already differs — an existing
ontology is someone's ruling, and setup is not the place to replace one.

**How a version moves.** Bump `schema:` in `core-okf.yaml` for a meaning
change, append a dated block to `history:` here, update the digests, rebuild.
The binary verifies its own embedded bytes against the manifest at run time, so
a mismatch is a build-time mistake that surfaces on first use rather than in an
answer.

**What is not here.** Domain contracts, section vocabularies, and pin files
with schema and semantic-surface hashes. Those are local ratifications: a repo
earns them by declaring them, and `sem init` says so out loud when it skips
them.
