# question-execution Specification

## Purpose

Defines how a declared question becomes an answer: caller values bound as data rather than
syntax, answers projected by declared column at full arity, and "not entailed" kept clearly
apart from "not asked" and from "malformed input".

## Requirements

### Requirement: Caller values bind as data, never as syntax

Binding values SHALL be supplied to the evaluator as typed constants. A value containing
separators, quotes or rule-program characters MUST be matched as one value and MUST NOT alter
the question asked or change what it means to answer.

#### Scenario: Hostile binding value

- **GIVEN** a concept id whose text contains a tab, a quote and a closing parenthesis
- **WHEN** that id is passed as a binding value
- **THEN** the question evaluates with the value treated as one opaque string and returns
  either its real matches or nothing, with no parse error and no second question inferred

#### Scenario: Value that matches nothing

- **WHEN** a binding value names something absent from the fact surface
- **THEN** the run exits 0 with no lines, because absence of entailment is an answer

### Requirement: Answers carry every projected column

An answer line SHALL carry each column its declaration projects, so a question backed by a
relation of any arity is representable. Lines are deduplicated and ordered as the declaration
states.

#### Scenario: Question over a four-column relation

- **WHEN** a declared question projecting four columns answers with rows present
- **THEN** every line carries all four values in the declared order, none truncated

#### Scenario: Repeated derivations collapse

- **GIVEN** two rules deriving the same answer tuple
- **WHEN** the question answers
- **THEN** the tuple appears once, and ordering is stable across runs

### Requirement: Empty output means not entailed

When nothing entails the question, the run SHALL exit 0 printing nothing, on both the front
door and the answering binary.

#### Scenario: No derivation holds

- **WHEN** a declared question is asked whose facts state nothing relevant
- **THEN** stdout is empty and the exit code is 0

### Requirement: Refusals are distinguishable from empties

Any unusable input — missing required binding, unparseable clock, value outside a declared
vocabulary, unhonoured declaration, undeclared relation reference — MUST exit non-zero with a
reason on stderr and nothing on stdout.

#### Scenario: Malformed input alongside a valid alternative

- **WHEN** a gated question is asked with a malformed value while well-formed values exist
- **THEN** stdout is empty, exit code is 2, and stderr states the reason and the accepted set

### Requirement: Time enters only through an injected value

No step of extraction, derivation, projection or rendering SHALL read the current time. A
time-sensitive question takes its clock from the caller, and comparisons use the declared date
authority rather than lexical text order.

#### Scenario: Same bundle, different clocks

- **GIVEN** a bundle with one concept stale since a fixed date
- **WHEN** the health question is asked once with an earlier clock and once with a later one
- **THEN** the first answers nothing and the second lists the concept, with no dependence on
  when the run happened

#### Scenario: Value that looks like a date but is malformed

- **GIVEN** a fact stating `not-a-date` where a timestamp belongs
- **WHEN** the health question is asked
- **THEN** that row is surfaced as invalid rather than passing the comparison by textual
  accident, and remains distinguishable from a genuinely fresh row

### Requirement: Meaning stays in reviewed rule text

Joins, transitive closure, aggregation, tagging and negation SHALL be expressed in the rule
program the repo reviews, not synthesised by the answer path from a question's name. A
program that cannot be stratified MUST refuse.

#### Scenario: Stratification failure

- **GIVEN** rule text where a predicate negates or aggregates over something depending on it
- **WHEN** a question is answered
- **THEN** the run refuses with exit 2 quoting the program's complaint, printing no answer

### Requirement: Migration preserves existing answers

The questions `core-okf` declares today SHALL keep their answers after this change: identical
output for identical inputs against the golden fixtures, including every existing refusal.

#### Scenario: Golden parity after migration

- **WHEN** the fixture suite runs against the migrated binaries
- **THEN** every previously recorded answer and refusal reproduces byte for byte, with new
  refusal cases added alongside rather than replacing old ones

#### Scenario: A question whose answer would move

- **GIVEN** a declared question whose answer under the declarative path would differ from its
  current output
- **THEN** the difference is named before merge, and the question is either held as a named
  reader or changed deliberately with a recorded ruling, never silently re-shaped
