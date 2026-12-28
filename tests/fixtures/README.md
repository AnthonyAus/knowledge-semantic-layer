# Golden fixtures

`repo/` is a knowledge repo in the shape `sem init` wants — the bundle sits at
`assets/knowledge/` — and carries rows in every relation `core-okf` declares, which the
quickstart example deliberately does not. `tests/golden/capture.sh` initialises a copy of it
in a temp dir, extracts, and records every answer, refusal and help page as a golden.

Nothing here is documentation to read for how the tool behaves. It exists so that "the
answers did not move" is a diff rather than an opinion.
