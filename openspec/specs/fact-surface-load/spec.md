# fact-surface-load Specification

## Purpose

Defines the store a question is evaluated over: the relations the resolved contract
declares, loaded at the arity and column count it records, so that nothing referenced from
a question can be silently empty because nobody thought to load it.

## Requirements

### Requirement: The evaluated relation set comes from the contract

The question path SHALL evaluate over exactly the relations the resolved contract declares,
each at the arity and column names that contract records. No relation set is compiled into
the answer path.

#### Scenario: Declared relation is evaluated

- **GIVEN** a resolved contract declaring a relation `cite` with arity 2
- **WHEN** a question is answered against a fact directory holding `cite` rows
- **THEN** the answer path sees those rows without any per-relation step in the binary

#### Scenario: Declared relation with no rows states nothing

- **GIVEN** a resolved contract declaring a relation whose fact file is absent
- **WHEN** a question over that relation is asked
- **THEN** the relation contributes no facts and the question answers empty with exit 0,
  because absence of a fact is "not stated", not a fault

### Requirement: Fact files are checked against the declared record

A fact file whose rows do not carry the declared column count MUST be refused, naming the
relation, the declared count and the observed count. Exit code 2.

#### Scenario: Row width disagrees with the declaration

- **GIVEN** a fact directory whose `limit` file holds a 3-column row while the contract
  declares `limit` with arity 4
- **WHEN** a question is answered
- **THEN** the run refuses with exit 2 naming the relation, the declared arity and the
  observed arity, and prints no answer

### Requirement: References outside the fact surface are refused

Rule or query text MAY reference only relations that some resolved contract declares,
relations the program itself derives, or both. A reference to anything else MUST refuse
rather than evaluate against nothing. This covers positive, negated and aggregate
references alike.

#### Scenario: Positive reference to an unloaded relation

- **GIVEN** rule text containing `governs(A, B) :- govern(A, B).` while no resolved contract
  declares `govern`
- **WHEN** the question is answered
- **THEN** the run refuses with exit 2 naming `govern` and listing the relations that do
  exist, instead of returning an empty answer

#### Scenario: Negated reference over an unknown relation

- **GIVEN** rule text negating a relation no contract declares
- **WHEN** the question is answered
- **THEN** the run refuses with exit 2, retaining today's vacuous-negation guard as one case
  of this rule

### Requirement: Program-derived predicates join the surface

A predicate defined by the rule program itself SHALL be a valid reference target once its
own stratum allows it, independently of whether any contract declares a relation of that
name.

#### Scenario: Question over a derived predicate

- **GIVEN** rule text deriving `depends_on/2` from a declared relation
- **WHEN** a question references `depends_on`
- **THEN** the question evaluates over the derivation with no further declaration

### Requirement: Rows for undeclared relations are named, not trusted

When the fact directory holds rows for a relation no resolved contract declares, the answer
path MUST report that on stderr and MUST NOT let a question depend on those rows.

#### Scenario: Stale relation left behind by an earlier extraction

- **GIVEN** a fact directory containing `connection_roll` rows while no resolved contract
  declares `connection_roll`
- **WHEN** any question is answered
- **THEN** stderr names the undeclared relation, and a question referencing it refuses with
  exit 2
