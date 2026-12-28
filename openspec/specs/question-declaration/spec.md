# question-declaration Specification

## Purpose

Defines what a knowledge repo may state about a question it offers — availability, bindings
and their kinds, output shape, drill-down prose and the kind of driver backing it — and how
those statements are validated, reported and refused when they cannot be honoured.

## Requirements

### Requirement: Availability is decided by declaration

`sem ask` SHALL refuse a question no resolved contract declares, with exit 2 and a reason
naming where contracts were looked for. It MUST NOT return an empty answer for a question
the repo does not ask.

#### Scenario: Undeclared question

- **WHEN** `sem ask makers-of target=x --facts DIR` is run in a repo whose contracts declare
  no `makers-of`
- **THEN** the run refuses with exit 2 stating the question is not declared by any contract
  here, printing no answer

### Requirement: Accepted bindings come from the declaration

Each declared question SHALL state the bindings it accepts. A binding name outside that list
MUST refuse; an omitted required binding MUST refuse; an omitted narrowing binding narrows
nothing; a question declaring no bindings refuses when handed any.

#### Scenario: Misspelled binding

- **WHEN** `sem ask dependents targety=x` is run
- **THEN** the run refuses with exit 2 naming the accepted bindings, rather than reporting a
  missing `target`

#### Scenario: Required binding omitted

- **WHEN** a question declaring one required binding is asked with none
- **THEN** the run refuses with exit 2 naming the binding it needs

#### Scenario: Narrowing binding omitted

- **GIVEN** a question declaring a required `target` and an optional narrowing binding
- **WHEN** only `target` is passed
- **THEN** the answer covers the whole collection for that `target` rather than returning
  nothing

### Requirement: A clock binding is injected, never read from the wall clock

A question declaring a clock binding SHALL take its time only from the caller's value, and
MUST refuse when that value is absent or unusable. No answer path reads the current time.

#### Scenario: Time-sensitive question asked without a clock

- **WHEN** a question declaring `as-of` is asked with no `as-of`
- **THEN** the run refuses with exit 2 naming the binding, and reads no wall clock

#### Scenario: Unusable clock value

- **WHEN** the `as-of` value does not parse as a date or timestamp
- **THEN** the run refuses with exit 2 quoting the offending value and the accepted forms,
  printing no answer

### Requirement: Vocabulary-gated bindings validate against the declared set

Where a question gates a binding on a vocabulary the contract declares, a value outside that
set MUST refuse with exit 2 and print the declared values. The allowed set is read from the
contract, so adding a value needs no rebuild.

#### Scenario: Unknown value for a gated binding

- **WHEN** a rights question is asked with `policy=witheld`
- **THEN** the run refuses with exit 2 naming the declared policies, including
  `withheld`, and prints no answer

#### Scenario: Declared vocabulary grows

- **GIVEN** a contract adding a value to a declared vocabulary
- **WHEN** that value is used as the binding value
- **THEN** the answer proceeds, with no change to the binaries

### Requirement: Output shape is declared per question

Each declared question SHALL state how its answer renders: which projected columns appear,
in what order, and whether extra literal or computed fields accompany them. Rendering follows
that statement alone.

#### Scenario: Answer shape follows the declaration

- **WHEN** a declared question answers successfully
- **THEN** each line carries exactly the columns its declaration names, ordered and deduplicated
  as declared, with no formatting decision left in the binary

### Requirement: Driver kind is declared, and an unhonoured declaration refuses

A declared question SHALL state whether it is backed by a derived predicate or by a named
reader. When the build implements no such driver, `sem ask` and `sem help` MUST refuse with
exit 2 saying the question is declared but has no driver here, distinguishing that from a
question no contract declares.

#### Scenario: Declared question with no driver in this build

- **WHEN** a contract declares a question the build implements no driver for
- **THEN** both the help listing and the ask refuse with a reason naming the declaring
  contract, worded differently from an undeclared question

### Requirement: Drill-down prose lives with the declaration

`sem help <question>` SHALL print the explanation supplied by the declaring contract. Where a
declaration supplies none, the command SHALL still list the question with its bindings rather
than failing.

#### Scenario: Help for a declared question

- **WHEN** `sem help dependents` is run in a repo whose contract supplies drill-down prose
- **THEN** the printed bindings, worked example and answer description come from that
  declaration, and the declaring contract is named

#### Scenario: Declaration without prose

- **WHEN** `sem help <question>` is run for a question whose declaration omits prose
- **THEN** the question is listed with its bindings and exits 0 rather than refusing

### Requirement: Drivers with no declaring contract are reported

The tools SHALL report, alongside templates-without-drivers, drivers implemented without any
resolved contract declaring them, so a compiled-in question nobody asks is visible rather
than silent. Asking such a question remains a refusal.

#### Scenario: Orphan driver

- **GIVEN** a build implementing a reader for a question no resolved contract declares
- **WHEN** `sem help` is run
- **THEN** the question appears under a heading saying no contract here declares it, and
  asking it still refuses with exit 2

### Requirement: Declarations are validated before any answer runs

A declaration naming a relation, column, predicate or binding the fact surface or the build
cannot honour MUST refuse before producing output, naming the declaration at fault.

#### Scenario: Declaration names an unknown column

- **GIVEN** a contract declaring a question projected onto a column its relation does not have
- **WHEN** the question is asked
- **THEN** the run refuses with exit 2 naming the relation, the column and what it has, with
  no answer printed
