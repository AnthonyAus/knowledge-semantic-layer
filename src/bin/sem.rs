//! `sem` — the front door. One binary, subcommand-per-noun, wrapping the
//! focused binaries beside it (found next to this executable) and the shell
//! loops (diff.sh / watch.sh at the workspace root). The guarantees inside
//! — sorted-set answers, absence-as-silence, injected clocks, lockfile
//! refusal, goldens — are untouched; this layer only renames the doorways.
use std::process::{Command, ExitCode};

const USAGE: &str = "\
sem — deterministic semantic questions over the OKF bundle

  sem extract  <bundle-dir> [-o OUT]        structure facts -> TSV dir
  sem patterns <bundle-dir> [-o OUT]        content patterns -> vocab/leads
  sem ask      <template> <name>=<value>…   one deductive question
                  --facts DIR               extracted facts to answer from
                  --program FILE            alternate rule program (locked default otherwise)
  sem diff     <facts-dir-A> <facts-dir-B>  semantic delta (exit 3 = delta)
  sem watch    [bundle-dir]                 baseline-diff refresh loop
  sem groups                                  list ontology groups, versions, pinned hashes
  sem pin [--baseline FILE]                   print/verify contract pins (schema + semantic surface)
  sem surface <file>                          print a contract's semantic projection (golden-pinned)
  sem vocab [--check BASELINE]                list vocabulary entries; classify a change additive or meaning
  sem init     [<knowledge-repo>]        place the core-okf baseline in a repo\n  sem package  [--check]               list/verify the shared core-okf package\n  sem install [--dest DIR]                 stage this binary into a carrier directory
  sem where                                what it resolved, and what is missing
\nArtifacts come from SEM_ARTIFACTS_DIR, or SEM_KNOWLEDGE_REPO, or the repo above
this executable / the working directory. `sem init <repo>` writes the baseline.

Exit codes: 0 ok / identical, 2 refused (usage, unknown template/binding,
lock drift), 3 semantic delta. Absence in output means 'not stated', never error.

Templates are not listed here: they are declared by the ontology contracts in
the repo you are pointing at, and `sem help` lists what those can answer.
";

/// The group index, as (group name, contract file). Read by line for the same
/// reason the rest of this file reads YAML by line: the shape is fixed, and a
/// half-understood index should fail where it is read.
fn index_contracts(root: &std::path::Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(root.join("ontology/index.yaml")) else {
        return vec![];
    };
    let mut out: Vec<(String, String)> = vec![];
    let mut in_groups = false;
    let mut current = String::new();
    for line in text.lines() {
        if line.starts_with("groups:") {
            in_groups = true;
            continue;
        }
        if !in_groups {
            continue;
        }
        let body = line.trim();
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') {
            break; // the next top-level key: the index has moved on
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 2 && body.ends_with(':') && !body.contains(": ") {
            current = body.trim_end_matches(':').to_string();
        } else if let Some(c) = body.strip_prefix("contract: ") {
            if !current.is_empty() {
                out.push((current.clone(), c.trim().to_string()));
            }
        }
    }
    out
}

/// The templates one contract declares for itself, read from its own
/// `templates:` list. A contract that declares none answers none: silence here
/// is a statement about the contract, not an omission to be filled in.
fn contract_templates(path: &std::path::Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return vec![];
    };
    let mut out: Vec<String> = vec![];
    let mut in_list = false;
    for line in text.lines() {
        if line.starts_with("templates:") {
            in_list = true;
            continue;
        }
        if !in_list {
            continue;
        }
        let body = line.trim();
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        if let Some(item) = body.strip_prefix("- ") {
            out.push(item.trim().to_string());
        } else if !line.starts_with("  ") {
            break; // a new top-level key ends the list
        }
    }
    out
}

/// How a template's bindings and question render in the help table. This is
/// presentation only — which of these a repo can ask is decided by its
/// contracts, never by this table's length.
fn template_row(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "dependents" => ("target=<concept-id>", "transitive consumers"),
        "direct-consumers" => ("target=<concept-id>", "direct edges only"),
        "governed-of" => ("target=<concept-id>", "who declared governance over it"),
        "governs" => ("target=<concept-id>", "what it declared governance over"),
        "links-of" => ("target=<concept-id>", "knowledge edges and file links, tagged"),
        "health" => ("as-of=<RFC3339>", "stale on or after an injected clock"),
        "rights-policies" => ("(none)", "which rights policies exist here, with counts"),
        "source-rights" => ("source=<id|path>", "the policy one source traces to, and why"),
        "sources-under-policy" => ("policy=<value>", "every source sitting under one policy"),
        "makers-of" => ("target=<concept-id>", "gear cards: item -> maker"),
        "steps-of" => ("target=<concept-id>", "numbered procedure steps"),
        "nodes-of" => ("target=<concept-id>", "typed plot-node roster"),
        "carries-adjective" => ("adjective=<Word>", "who carries this adjective"),
        "limits-of" => ("target=<concept-id>", "declared actor permissions"),
        "roll" => ("target=<id> [connection= [result=]]", "the d6 table a connection rolls"),
        "sections-of" => ("target=<id>", "every heading and its span"),
        "section" => ("target=<id> name=<Heading>", "one section's text verbatim"),
        _ => return None,
    })
}

/// Which templates this repo can ask, and the contract answering each. A group
/// the index names but the repo does not carry answers nothing, so it is
/// skipped rather than listed.
fn declared_templates(root: &std::path::Path) -> (Vec<(String, String)>, Vec<String>) {
    let mut pairs: Vec<(String, String)> = vec![];
    let mut undriven: Vec<String> = vec![];
    for (_group, file) in index_contracts(root) {
        let path = root.join("ontology").join(&file);
        if !path.exists() {
            continue;
        }
        for t in contract_templates(&path) {
            if bindings_for(&t).is_some() && template_row(&t).is_some() {
                pairs.push((t, file.clone()));
            } else {
                undriven.push(format!("{t} (declared by {file})"));
            }
        }
    }
    (pairs, undriven)
}

/// Two failures, deliberately worded differently: a question this repo does not
/// ask, and a question the ontology asks but this build has no driver for.
fn template_verdict(root: &std::path::Path, name: &str) -> Result<String, String> {
    let (pairs, undriven) = declared_templates(root);
    if let Some((_, file)) = pairs.iter().find(|(t, _)| t == name) {
        return Ok(file.clone());
    }
    if undriven.iter().any(|u| u.starts_with(&format!("{name} "))) {
        return Err(format!(
            "'{name}' is declared by a contract here, but this build has no driver for it"
        ));
    }
    Err(format!(
        "'{name}' is not declared by any contract in {} — `sem groups` lists what this repo has, `sem help` what it can answer",
        root.display()
    ))
}

/// The template table, built from the contracts that are actually present.
fn print_templates() {
    match resolve_artifacts_opt() {
        None => {
            println!("Templates: none listed — no ontology resolved.");
            println!("  Set SEM_ARTIFACTS_DIR or SEM_KNOWLEDGE_REPO, or `sem init` in the repo;");
            println!("  `sem where` explains what was looked for.");
        }
        Some((root, _)) => {
            let (pairs, undriven) = declared_templates(&root);
            println!("Templates and their bindings, grouped by the contract that declares them:");
            if pairs.is_empty() {
                println!("  none — no contract here declares any (`sem init` writes the baseline)");
            }
            let mut last = String::new();
            for (name, file) in &pairs {
                if *file != last {
                    println!("  from {file}");
                    last = file.clone();
                }
                let (bindings, question) = template_row(name).unwrap_or(("", ""));
                println!("    {name:<19} {bindings:<32} {question}");
            }
            for u in &undriven {
                println!("  declared but no driver in this build: {u}");
            }
            println!("  A template answers only where its contract is present; elsewhere `sem ask` refuses.");
        }
    }
}

/// Binding names each template accepts (single-binding templates today;
/// the table grows with the registry, not by guessing).
fn bindings_for(template: &str) -> Option<&'static [&'static str]> {
    Some(match template {
        "dependents" | "direct-consumers" | "governed-of" | "governs" | "links-of" | "makers-of" | "steps-of" | "nodes-of" | "limits-of" => &["target"],
        "carries-adjective" => &["adjective"],
        "roll" => &["target", "connection", "result"],
        "health" => &["as-of"],
        "sections-of" => &["target"],
        "rights-policies" => &[],
        "source-rights" => &["source"],
        "sources-under-policy" => &["policy"],
        "section" => &["target", "name"],
        _ => return None,
    })
}

/// Per-template drill-down: what the binding means, what comes back, and a
/// worked example whose answer the golden fixtures pin. Meanings mirror
/// the ontology group contracts (index.yaml + *.yaml) remain the source of truth.
fn detail_for(template: &str) -> Option<&'static str> {
    Some(match template {
        "dependents" => "\
binding   target=<concept-id> — the consumed-to thing you ask about.
answer    concept ids that transitively reach the target along citation
          edges (full closure; see ontology policy closure_depth).
format    one sorted concept-id per line; empty = nobody states dependence.
example   sem ask dependents target=c --facts out/tiny
          -> a, b   (a reaches c only through b: the closure at work)",
        "direct-consumers" => "\
binding   target=<concept-id>.
answer    only the concepts holding a direct edge to the target.
format    one sorted concept-id per line.
contrast  differencing this from dependents shows exactly what one extra
          hop contributes — e.g. on the tiny fixture, direct gives b alone
          while dependents adds a.",
        "governed-of" => "\
binding   target=<concept-id> — the governed thing.
answer    concepts whose x-mkp-governs field resolves here (one hop, by
          construction; governance is declared intent, never inferred
          reachability — that heuristic was measured and rejected).
format    one sorted concept-id per line.",
        "governs" => "\
binding   target=<concept-id> — the governing concept.
answer    what it declares governance over, inverse of governed-of.
format    one sorted concept-id per line.",
        "links-of" => "\
binding   target=<concept-id> — the linking concept.
answer    its outgoing references, tagged by family: edge= knowledge link
          to another concept, file_link= non-concept target (asset, index).
format    '<family><TAB><target>' sorted; keeps the ontology's separation
          of knowledge edges from file-class links visible per answer.",
        "health" => "\
binding   as-of=<RFC3339> (bare dates accepted) — the injected clock; the
          runtime itself never reads the wall clock.
answer    concepts stale at that instant under okf spec semantics:
          now >= stale_after, or a value that does not parse.
format    'STALE<TAB>id<TAB>declared<TAB>past-due|invalid-value'.",
        "makers-of" => "\
binding   target=<concept-id> — the concept carrying gear cards.
answer    '<item><TAB><Maker Name>' pairs from bold-span annotations naming
          a maker; pattern maker-v1, declared by whichever contract ratifies
          it (guard: an item before ' by ' plus exactly two Capitalized Words
          inside **bold**; prose attributions never match).
format    one sorted pair per line; empty = no gear cards stated.",
        "steps-of" => "\
binding   target=<concept-id> — a concept with numbered H2 procedure steps.
answer    step-number and title rows; pattern procedure-v1
          ('## <n>. <title>'; a structural signal unique to the region).
format    '<number><TAB><title>' sorted by number string; empty = none.",
        "nodes-of" => "\
binding   target=<concept-id> — a concept whose sections name instances of a
          typed roster.
answer    '<type><TAB><instance>' rows: every H3 sitting directly beneath an
          H2 whose text is one of the contract's ratified type words; echoes
          of a type word are excluded, which is what zeroes a cross-reference
          matrix that would otherwise match every cell.
format    sorted pairs; empty = no roster stated.",
        "limits-of" => "\
binding   target=<concept-id> — the concept whose declared permissions you want.
answer    '<actor><TAB><subject><TAB><max>' for every x-mkp-limits entry the
          concept declares: what an actor may not exceed, per the owner.
format    one sorted triple per line; empty = nothing declared. Actor-less
          ceilings (e.g. verb ratings) are out of scope by ratification and
          never appear here — they bind no actor, so the relation would be
          claiming what the source does not.
source    declarations, never prose. See the limits-v1 member of whichever
          contract declares it; the actor vocabulary is declared beside it.",
        "rights-policies" => "\
bindings  none — this asks about the collection, so a target here would be wrong.\nanswer    '<rights><TAB><export><TAB><assets><TAB><concepts citing them>'. Every policy actually declared in this bundle, counted off the same facts the joins use. A policy whose material is never cited shows zero citers, which is a fact rather than a failure to find any.\nformat    sorted. Empty output = no concept here declares rights at all, which for an OKF bundle is the normal state, not an error.",

        "source-rights" => "\
bindings  source=<id or path> — either key space works: a descriptor id such as references/sources/manual.source, or an asset path such as references/sources/manual.pdf. The question arrives from whichever side the caller holds.\nanswer    '<descriptor><TAB><asset><TAB><rights><TAB><export><TAB><basis>' — the policy plus the reason behind the packaging decision, the basis being the owner's own recorded words rather than a guess at the licence text.\nformat    exit 2 when the value matches neither descriptor ids nor asset paths; a typo answering empty would be indistinguishable from an unstated fact.",

        "sources-under-policy" => "\
bindings  policy=<value> — a ratified rights value (proprietary-all-rights-reserved, undeclared) or an export decision (permitted, withheld). Both vocabularies are searched, so 'withheld' and 'undeclared' can be asked the same way.\nanswer    '<descriptor><TAB><asset><TAB><rights><TAB><export>' for every source under that policy — the impacted set a withdrawal or licensing change would have to reach.\nformat    empty = nothing declared under it, which is a real answer; an unrecognised value refuses and prints the declared sets.",


"sections-of" => "\
bindings  target=<concept-id> — required. Any concept in the bundle.\\nanswer    one row per heading: '<level><TAB><heading><TAB><start>-<end><TAB><bytes>B'.\\n          An H2 runs to the next H2, an H3 to the next H3 or H2, so a file's\\n          coarse structure and its individual rules are both in the answer and\\n          the caller picks the granularity. Spans are body-relative: the reader\\n          sees the document without its frontmatter, so a span is not a line\\n          number in the file.\\nformat    sorted. Empty = the concept has no headings at all, which is a fact\\n          about the document, not a failure to read it.\\nwhy       the largest concept in a bundle is often opened to read one\\n          section of it. This is the map that makes reading a section\\n          possible instead of reading the whole file.\\nnote      the guard is the heading and nothing else. A '### Worked example'\\n          comes back labelled as such; deciding which prose illustrates and\\n          which prose governs is the inference this layer does not perform.
",
        "section" => "\
bindings  target=<concept-id> — required.\\n          name=<heading> — required, and required rather than optional on\\n            purpose: an absent name would return every section of the file,\\n            which is the document whole, the one thing this template exists to\\n            avoid.\\nanswer    the section's text, verbatim, with the heading excluded. A slice, not\\n          a summary — adjudication depends on a rule's conditions and a row\\n          carries none, so the text comes back as written.\\nformat    unescaped on output; the fact row stores it escaped so a slice needs\\n          no path to the bundle.
",
        "roll" => "\
bindings  target=<concept-id> — required. A concept carrying lookup tables
          beneath its typed roster.
          connection=<Name> — optional. Narrows to one table, matched
            case-insensitively against the H3 that names it.
          result=<1-6> — optional. Narrows to one row of the table.
answer    '<table><TAB><result><TAB><column><TAB><target>'. With target
          alone, every table the concept carries. With all three, the two
          cells of a single row — which is the question asked at the table.
format    sorted quadruples; empty = nothing states a table. Optional
          bindings narrow; an absent one never means an empty answer.
          This is the only template with optional bindings, and the reason
          --arg is named now: with one binding a bare value was unambiguous,
          and with several it would not be.
source    content labels verbatim. The label is the complete answer: a target
          that resolves to no described concept elsewhere is expected, not
          dangling. See the contract declaring connection-roll-v1.",
        "carries-adjective" => "\
binding   adjective=<Word> (case-insensitive) — the trait you lean on.
answer    '<concept-id><TAB><instance>' for the entries carrying it in their
          'Adjectives:' line — the join that makes a trait searchable.
format    one sorted pair per line; empty = nobody states it.",
        _ => return None,
    })
}


/// Inline-map field reader for contract lines like `arity: 2, columns: [a, b]`.
/// Scans for the matching bracket rather than splitting on commas, because the
/// column lists contain commas of their own.
/// Trailing `#` commentary is not part of a value: a comment edit must not
/// move the surface hash, or the projection would be hashing prose after all.

/// The YAML reader. One real parser, so a value is either understood or the
/// file refuses to load — not silently re-read as something else. Every bug
/// this file's own scraping produced (a comment after a section header hiding
/// nine declarations, a closing brace parsed as part of a value, prose hashed
/// into a surface) is a case a parser cannot get wrong in that way.
fn yaml_at(path: &std::path::Path) -> Option<serde_norway::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_norway::from_str::<serde_norway::Value>(&text).ok()
}

/// A mapping value's scalar at `key`, rendered the way the projection prints it.
fn ymap_str(v: &serde_norway::Value, key: &str) -> Option<String> {
    let m = v.as_mapping()?;
    let got = m.get(serde_norway::Value::String(key.into()))?;
    Some(match got {
        serde_norway::Value::String(s) => s.clone(),
        serde_norway::Value::Number(n) => n.to_string(),
        serde_norway::Value::Bool(b) => b.to_string(),
        _ => return None,
    })
}

/// A sequence rendered the way the projection has always printed it: a bare
/// list, comma-and-space joined. Brackets would be a value change, not a reader
/// change, so they stay out.
fn yseq_join(v: &serde_norway::Value) -> String {
    match v.as_sequence() {
        None => String::new(),
        Some(seq) => seq
            .iter()
            .filter_map(|it| match it {
                serde_norway::Value::String(s) => Some(s.clone()),
                serde_norway::Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect::<Vec<String>>()
            .join(", "),
    }
}


/// The `{...}` after a key, for nested declarations on one line.


/// Semantic surface projection: exactly the structured keys a meaning change
/// must move — concept types, relation names with arity and columns, member
/// families with their declaration field and vocabulary. Prose (note, guard,
/// evidence, description, known_blind_spots) is deliberately excluded and stays
/// behind the lock's review gate: a machine cannot classify prose, and claiming
/// otherwise would be the overfitting the ontology warns about.
/// Projects a contract file. The bool says whether the file declares a section
/// (relations/members/concept_types) at all, which lets a caller tell "not a
/// contract" from "a contract this projection has lost" — the difference
/// between an empty result being fine and an empty result being a failure.
fn surface_state(path: &std::path::Path) -> Option<(Vec<String>, bool)> {
    let doc = yaml_at(path)?;
    let mut out: Vec<String> = Vec::new();
    let mut marker = false;
    // The reader's own list of sections it can project. A section named in a
    // contract but absent here is a refusal, not a silent skip — that is the
    // whole point of declaring the projection rather than inferring it.
    let sections = ["concept_types", "relations", "members", "document_sections"];
    for head in sections {
        let Some(v) = doc.as_mapping().and_then(|m| m.get(serde_norway::Value::String(head.into()))) else {
            continue;
        };
        marker = true;
        match head {
            "concept_types" => {
                if let Some(seq) = v.as_sequence() {
                    for item in seq {
                        if let Some(s) = item.as_str() {
                            out.push(format!("concept_type {s}"));
                        }
                    }
                }
            }
            "relations" => {
                if let Some(m) = v.as_mapping() {
                    for (k, body) in m {
                        let name = k.as_str().unwrap_or("");
                        let arity = ymap_str(body, "arity").unwrap_or_default();
                        let columns = body
                            .as_mapping()
                            .and_then(|m| m.get(serde_norway::Value::String("columns".into())))
                            .map(yseq_join)
                            .unwrap_or_default();
                        out.push(format!("relation {name}|arity={arity}|columns={columns}"));
                    }
                }
            }
            "document_sections" => {
                if let Some(m) = v.as_mapping() {
                    for (k, body) in m {
                        let name = k.as_str().unwrap_or("");
                        if let Some(fam) = ymap_str(body, "family") {
                            out.push(format!("document_section {name}|family={fam}"));
                        }
                    }
                }
            }
            _ => {
                if let Some(m) = v.as_mapping() {
                    for (k, body) in m {
                        let name = k.as_str().unwrap_or("");
                        for f in ["family", "declaration", "actor_vocabulary"] {
                            let Some(field) = body.as_mapping().and_then(|m| {
                                m.get(serde_norway::Value::String(f.into()))
                            }) else {
                                continue;
                            };
                            let val = match field {
                                serde_norway::Value::Sequence(_) => {
                                    format!("[{}]", yseq_join(field))
                                }
                                _ => match ymap_str(body, f) {
                                    Some(v) => v,
                                    None => continue,
                                },
                            };
                            out.push(format!("member {name}|{f}={val}"));
                        }
                    }
                }
            }
        }
    }
    out.sort();
    Some((out, marker))
}


/// Whether a POSIX shell is reachable. `diff` and `watch` are still shell
/// scripts; everything that computes a fact is not. Refusing with a name is
/// the difference between a portability problem and a confusing failure.
fn bash_available() -> bool {
    Command::new("bash").arg("--version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok()
}

fn schema_of(path: &std::path::Path) -> String {
    yaml_at(path)
        .and_then(|d| ymap_str(&d, "schema"))
        .unwrap_or_else(|| "-".into())
}

fn surface_hash(root: &std::path::Path, path: &std::path::Path) -> String {
    let proj = match projection_verdict(root, path) {
        Verdict::Ok(lines) => lines.join("\n"),
        Verdict::Missing(m) if !m.is_empty() => return format!("MISSING:{}", m.join("+")),
        Verdict::FamilyMismatch(_, _) => return "FAMILY-MISMATCH".into(),
        Verdict::UnreadableVocab(e) => return format!("VOCAB-LOST:{e}"),
        _ => return "UNPROJECTABLE".into(),
    };
    // An empty projection of a file that declares sections means the reader
    // lost the shape, not that the contract is empty of meaning. Hashing it
    // would pin a constant and never detect anything again.
    if proj.trim().is_empty() {
        return "UNPROJECTABLE".into();
    }
    // Hashed here rather than by shelling out to `shasum`: that binary is a
    // Perl script present on macOS and absent on a minimal Linux image, so a
    // pin file computed by spawning it is a pin file that exists on one
    // platform. `sha2` is already a dependency.
    sha256_hex(proj.as_bytes()).chars().take(12).collect()
}

/// Ontology contracts carrying a schema version. Rules files are pinned by
/// rules.lock alone; only contracts get a version and a surface.

/// What the projection can say about a contract file. A contract declares the
/// sections it must project into (`projection: {requires: [...]}`); the reader
/// verifies that declaration instead of inferring a shape from whatever markup
/// happens to be there. Inference is how a reorganised contract goes unnoticed:
/// it stops matching, yields nothing, and hashes a constant while reporting green.
enum Verdict {
    Ok(Vec<String>),
    /// The declared sections are missing or yielded nothing.
    Missing(Vec<String>),
    /// The declaration is not the ratified union for its family.
    FamilyMismatch(String, String),
    /// The vocabulary file is missing or empty — nothing can be verified.
    UnreadableVocab(String),
    /// A pinned contract with no declaration at all.
    Undeclared,
    Unreadable,
    /// The file is there and is not YAML. Reporting this as "cannot read" sent
    /// a reviewer looking for a missing file that was never missing.
    Unparseable,
}

/// The section vocabulary, loaded from a pinned file rather than hardcoded
/// beside the projection. A vocabulary in the reader is a vocabulary nobody
/// outside the code can point at, and a fourth section shape would stay
/// invisible until someone edited this file's neighbourhood. `ontology/
/// sections.yaml` is that file: it names the sections, the prefix each
/// projects to, and the ratified union each family produces. It is pinned in
/// rules.lock, so editing it without review trips the drift gate.
struct Vocabulary {
    prefixes: Vec<(String, String)>,
    /// (entry name, where its prefix came from). Recorded once, at first
    /// recording, and then held in history: a prefix that appears for the first
    /// time without a source is a prefix nobody can check.
    sources: Vec<(String, String)>,
    /// (successor, retired name, retired meaning). The meaning is carried
    /// inline so the lineage is self-describing; history is the evidence it is
    /// checked against, and a retirement that describes a different meaning
    /// than history recorded is refused rather than believed.
    successions: Vec<(String, String, Option<String>)>,
    families: Vec<(String, Vec<String>)>,
}

fn load_vocabulary(root: &std::path::Path) -> Result<Vocabulary, String> {
    load_vocabulary_from(&root.join("ontology/sections.yaml"))
}

fn load_vocabulary_from(path: &std::path::Path) -> Result<Vocabulary, String> {
    // Missing and unreadable are different states. A repo initialised by
    // `sem init` has no section vocabulary yet, and saying it "does not parse"
    // would send someone to fix a file that was never there.
    if !path.exists() {
        return Err(format!("{} is absent — this repo has not declared a section vocabulary", path.display()));
    }
    let doc = yaml_at(path).ok_or_else(|| format!("{} does not parse as YAML", path.display()))?;
    let mut prefixes = Vec::new();
    let mut sources = Vec::new();
    let mut successions = Vec::new();
    let mut families = Vec::new();

    if let Some(sections) = doc.as_mapping().and_then(|m| {
        m.get(serde_norway::Value::String("sections".into()))
    }).and_then(|s| s.as_mapping())
    {
        for (k, body) in sections {
            let name = k.as_str().unwrap_or("").to_string();
            if name.is_empty() {
                continue;
            }
            if let Some(prefix) = ymap_str(body, "prefix") {
                if !prefix.is_empty() {
                    prefixes.push((name.clone(), prefix));
                }
            }
            if let Some(from) = ymap_str(body, "from") {
                if !from.is_empty() {
                    sources.push((name.clone(), from));
                }
            }
            match body.as_mapping().and_then(|m| {
                m.get(serde_norway::Value::String("retires".into()))
            }) {
                Some(r) if r.is_mapping() => {
                    let rn = ymap_str(&r, "name").unwrap_or_default();
                    let rp = ymap_str(&r, "prefix");
                    if !rn.is_empty() {
                        successions.push((name.clone(), rn, rp));
                    }
                }
                Some(_) => {
                    // A pointer without the retired meaning is not a lineage,
                    // it is a rumour: refuse it.
                    eprintln!(
                        "REFUSED: {name} declares a bare `retires:` — state the retired meaning inline so the lineage is self-describing"
                    );
                    std::process::exit(2);
                }
                None => {}
            }
        }
    }
    if let Some(fams) = doc.as_mapping().and_then(|m| {
        m.get(serde_norway::Value::String("families".into()))
    }).and_then(|s| s.as_mapping())
    {
        for (k, v) in fams {
            let fam = k.as_str().unwrap_or("").to_string();
            let members: Vec<String> = match v.as_sequence() {
                Some(seq) => seq
                    .iter()
                    .filter_map(|i| i.as_str().map(|s| s.to_string()))
                    .collect(),
                None => continue,
            };
            if !fam.is_empty() && !members.is_empty() {
                families.push((fam, members));
            }
        }
    }
    if prefixes.is_empty() || families.is_empty() {
        return Err(format!("{} declares no usable vocabulary", path.display()));
    }
    Ok(Vocabulary { prefixes, sources, successions, families })
}

fn declared_projection(path: &std::path::Path) -> Option<(String, Vec<String>)> {
    let doc = yaml_at(path)?;
    let proj = doc.as_mapping()?.get(serde_norway::Value::String("projection".into()))?;
    let family = ymap_str(proj, "family")?;
    let produces: Vec<String> = proj
        .as_mapping()?
        .get(serde_norway::Value::String("produces".into()))?
        .as_sequence()?
        .iter()
        .filter_map(|i| i.as_str().map(|s| s.to_string()))
        .collect();
    Some((family, produces))
}



fn projection_verdict(root: &std::path::Path, path: &std::path::Path) -> Verdict {
    let vocab = match load_vocabulary(root) {
        Ok(v) => v,
        Err(e) => return Verdict::UnreadableVocab(e),
    };
    match surface_state(path) {
        None if !path.exists() => Verdict::Unreadable,
        None => Verdict::Unparseable,
        Some((lines, _marker)) => {
            let (family, produces) = match declared_projection(path) {
                Some(d) => d,
                None => return Verdict::Unreadable,
            };
            if family.is_empty() || produces.is_empty() {
                return Verdict::Undeclared;
            }
            // The declaration must BE the family's ratified union. A subset is a
            // contract that has stopped declaring sections it still has.
            match vocab.families.iter().find(|(f, _)| f == &family).map(|(_, u)| u.clone()) {
                Some(expected) if expected == produces => {}
                Some(expected) => {
                    return Verdict::FamilyMismatch(
                        expected.join(", "),
                        produces.join(", "),
                    )
                }
                None => {
                    return Verdict::FamilyMismatch(
                        "(no ratified union for this family)".into(),
                        produces.join(", "),
                    )
                }
            }
            let requires = produces;
            let mut missing = Vec::new();
            for want in &requires {
                let prefix = vocab
                .prefixes
                .iter()
                .find(|(k, _)| k == want)
                .map(|(_, p)| p.as_str());
                let yielded = match prefix {
                    Some(p) => lines.iter().any(|l| l.starts_with(p)),
                    // A declared section the reader does not know is a refusal,
                    // not an empty result: the declaration is the contract.
                    None => {
                        missing.push(format!("{want}(unknown-section)"));
                        continue;
                    }
                };
                if !yielded {
                    missing.push(want.clone());
                }
            }
            if missing.is_empty() {
                Verdict::Ok(lines)
            } else {
                Verdict::Missing(missing)
            }
        }
    }
}

/// The projection's own revision. A reader change moves every contract's
/// surface without changing any contract's meaning, and the version check must
/// not read that as an unversioned contract edit — so a deliberate reader change
/// bumps this, which is the "you said so" signal the violation check accepts
/// alongside a contract schema bump.
const PROJECTION_VERSION: u32 = 9;

/// The contracts to pin: every group the index names **and the repo carries**.
/// A fixed list would pin files a repo does not have, and a file that is not
/// there reports as an unprojectable surface — a refusal about a contract
/// nobody declared, which is the loudest possible way to be wrong about a
/// repo's shape.
fn pinned_contracts(root: &std::path::Path) -> Vec<String> {
    index_contracts(root)
        .into_iter()
        .filter_map(|(_group, file)| {
            let path = root.join("ontology").join(&file);
            path.exists().then(|| format!("ontology/{file}"))
        })
        .collect()
}

fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .expect("cannot locate self")
        .parent()
        .expect("exe has no directory")
        .to_path_buf()
}

/// The core-okf package, compiled in. `sem init` writes these bytes into a
/// knowledge repo and checks the manifest's digests against them at runtime,
/// so an installed binary carries its own baseline instead of reading one from
/// a checkout that may not exist.
const PKG_CONTRACT: &str = include_str!("../../package/core-okf/ontology/core-okf.yaml");
const PKG_PROGRAM: &str = include_str!("../../package/core-okf/rules/questions.dl");
const PKG_MANIFEST: &str = include_str!("../../package/core-okf/manifest.yaml");

/// (package-relative path, bytes) for everything the package ships.
fn package_files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("ontology/core-okf.yaml", PKG_CONTRACT),
        ("rules/questions.dl", PKG_PROGRAM),
    ]
}

fn sha256_hex(bytes: &[u8]) -> String {
    let d = <sha2::Sha256 as sha2::Digest>::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file's SHA-256, in-process. Nothing here needs a subprocess, and a pin
/// computed by spawning a platform-specific binary is a pin that only means
/// something on the platform that happens to have it.
fn hash_file(path: &std::path::Path) -> Option<String> {
    Some(sha256_hex(&std::fs::read(path).ok()?))
}

/// The manifest's `files:` map, as (path, pinned digest).
fn manifest_pins(text: &str) -> Vec<(String, String)> {
    serde_norway::from_str::<serde_norway::Value>(text)
        .ok()
        .and_then(|doc| doc.get("files").and_then(|v| v.as_mapping()).cloned())
        .map(|m| m.into_iter().collect::<Vec<(serde_norway::Value, serde_norway::Value)>>())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, v)| {
            Some((
                k.as_str()?.to_string(),
                v.as_str()?.trim().to_string(),
            ))
        })
        .collect()
}

/// Every shipped file digests to what the manifest pins, and every pin has a
/// file. A baseline whose record disagrees with its bytes is not a baseline.
fn verify_package() -> Result<(), String> {
    let pins = manifest_pins(PKG_MANIFEST);
    if pins.is_empty() {
        return Err("the embedded package manifest names no files".to_string());
    }
    for (rel, want) in &pins {
        match package_files().into_iter().find(|(p, _)| p == rel) {
            Some((_, bytes)) => {
                let got = sha256_hex(bytes.as_bytes());
                if &got != want {
                    return Err(format!(
                        "{rel} digests as {got}, the manifest pins {want} — rebuild from a consistent checkout"
                    ));
                }
            }
            None => return Err(format!("the manifest pins {rel}, which the binary does not carry")),
        }
    }
    for (rel, _) in package_files() {
        if !pins.iter().any(|(p, _)| p == rel) {
            return Err(format!("{rel} ships but the manifest does not pin it"));
        }
    }
    Ok(())
}

/// Where the declarative artifacts come from. Three rules, tried in order:
///
/// 1. `SEM_ARTIFACTS_DIR` — a directory holding `ontology/` and `rules/`.
/// 2. `SEM_KNOWLEDGE_REPO` — a knowledge repo; its artifacts sit at
///    `<dir>/assets/knowledge-semantic`.
/// 3. A walk upward from this executable, then from the working directory,
///    for a repo carrying an OKF bundle.
///
/// The environment rules exist because an installed binary has no repo above
/// it: `~/.cargo/bin/sem` walking upward finds a home directory, not a
/// knowledge plane. `sem where` names which rule answered.
fn env_artifacts() -> Option<(std::path::PathBuf, &'static str)> {
    for (var, nested) in [("SEM_ARTIFACTS_DIR", false), ("SEM_KNOWLEDGE_REPO", true)] {
        if let Ok(v) = std::env::var(var) {
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            let p = std::path::PathBuf::from(v);
            return Some((
                if nested { p.join("assets/knowledge-semantic") } else { p },
                var,
            ));
        }
    }
    None
}

/// A directory that carries an OKF bundle, found by walking upward.
fn knowledge_root_at(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut cand = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    for _ in 0..8 {
        if cand.join("assets/knowledge/index.md").exists() {
            return Some(cand);
        }
        match cand.parent() {
            Some(pp) => cand = pp.to_path_buf(),
            None => break,
        }
    }
    None
}

fn resolve_artifacts_opt() -> Option<(std::path::PathBuf, &'static str)> {
    if let Some(pair) = env_artifacts() {
        return Some(pair);
    }
    if let Some(root) = knowledge_root_at(&exe_dir()) {
        return Some((root.join("assets/knowledge-semantic"), "executable path"));
    }
    std::env::current_dir().ok().and_then(|cwd| {
        knowledge_root_at(&cwd).map(|root| (root.join("assets/knowledge-semantic"), "working directory"))
    })
}

fn resolve_artifacts() -> (std::path::PathBuf, &'static str) {
    if let Some(pair) = resolve_artifacts_opt() {
        return pair;
    }
    eprintln!(
        "REFUSED: no ontology found — this binary is not inside a knowledge repo.\n       Point it at one with SEM_ARTIFACTS_DIR=<dir holding ontology/ and rules/>\n       or SEM_KNOWLEDGE_REPO=<repo carrying assets/knowledge>, or run\n       `sem init <knowledge-repo>` inside the repo whose bundle it should read.\n       `sem where` prints what it looked for."
    );
    std::process::exit(2)
}

/// The knowledge repo in play, if any: the environment names it first, then
/// the executable's neighbourhood, then the working directory.
fn knowledge_root() -> Option<std::path::PathBuf> {
    if let Ok(v) = std::env::var("SEM_KNOWLEDGE_REPO") {
        let v = v.trim();
        if !v.is_empty() {
            return Some(std::path::PathBuf::from(v));
        }
    }
    knowledge_root_at(&exe_dir()).or_else(|| std::env::current_dir().ok().as_deref().and_then(knowledge_root_at))
}

/// A helper script shipped beside this binary's source tree.
fn script(name: &str) -> std::path::PathBuf {
    for base in [exe_dir(), std::env::current_dir().unwrap_or_default()] {
        let mut cand = base.clone();
        for _ in 0..8 {
            let p = cand.join("scripts").join(name);
            if p.exists() {
                return p;
            }
            match cand.parent() {
                Some(pp) => cand = pp.to_path_buf(),
                None => break,
            }
        }
    }
    std::path::PathBuf::from(name)
}


/// The knowledge-plane repo root (carrying assets/knowledge), found by walking
/// upward from the tool root — install targets live there, never inside tools/.
/// Initialise the semantic layer in another knowledge repo. The declarative
/// artifacts belong to the knowledge, not to this skill: a copy of the engine
/// answers nothing where there is no ontology and no rule program beside it.
/// This writes the core-okf baseline there and records what was copied, so the
/// two never drift unseen. Domain contracts are deliberately absent — those
/// belong to whoever ratified them, and an initialised repo earns them by
/// declaring one.
/// Initialise the semantic layer in a knowledge repo. The baseline is the
/// package compiled into this binary, so setup works from an installed
/// `sem` with no checkout above it; domain contracts are deliberately absent,
/// because those are local ratifications a repo earns by declaring one.
fn init_target(target_rel: &str) -> ExitCode {
    if let Err(e) = verify_package() {
        eprintln!("REFUSED: {e}");
        return ExitCode::from(2);
    }
    let target = if target_rel.is_empty() {
        match std::env::current_dir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("REFUSED: cannot read the working directory: {e}");
                std::process::exit(2);
            }
        }
    } else {
        std::path::Path::new(target_rel)
            .canonicalize()
            .unwrap_or_else(|e| {
                eprintln!("REFUSED: '{target_rel}' is not a directory that exists: {e}");
                std::process::exit(2);
            })
    };
    if !target.join("assets/knowledge/index.md").exists() {
        eprintln!(
            "REFUSED: '{}' does not look like a knowledge repo (no assets/knowledge/index.md above it)",
            target.display()
        );
        return ExitCode::from(2);
    }
    let art = target.join("assets/knowledge-semantic");

    // Refuse rather than overwrite. An existing contract is someone's ruling;
    // silently replacing it with ours would be the least visible way to lose it.
    let dest_contract = art.join("ontology/core-okf.yaml");
    let mut already = false;
    if dest_contract.exists() {
        let on_disk = std::fs::read(&dest_contract).unwrap_or_default();
        if on_disk == PKG_CONTRACT.as_bytes() {
            already = true;
        } else {
            eprintln!(
                "REFUSED: '{}' already declares a different core-okf contract — reconcile deliberately, do not let setup overwrite a ruling",
                dest_contract.display()
            );
            return ExitCode::from(2);
        }
    }

    let mut written: Vec<String> = vec![];
    std::fs::create_dir_all(art.join("ontology")).expect("cannot create ontology dir");
    std::fs::create_dir_all(art.join("rules")).expect("cannot create rules dir");

    for (rel, bytes) in package_files() {
        let dest = art.join(rel);
        if let Err(e) = std::fs::write(&dest, bytes) {
            eprintln!("REFUSED: cannot write '{}': {e}", dest.display());
            return ExitCode::from(2);
        }
        if !already {
            written.push(format!("{rel} (embedded, digest verified)"));
        }
    }

    // A group index listing contracts this repo does not have would name
    // groups the readers cannot resolve, so initialise core-only and let the
    // repo's owners add theirs.
    let index = "# Ontology group index — written by `sem init` from the core-okf package\n# compiled into sem. Domain contracts are added by their own ratifications\n# and pinned alongside these files.\nschema: 0\ndefault: core-okf\ngroups:\n  core-okf:\n    contract: core-okf.yaml\n    description: Generic OKF structure ontology — concept types, relation families, policies.\n";
    std::fs::write(art.join("ontology/index.yaml"), index).expect("cannot write index.yaml");
    written.push("ontology/index.yaml (generated: core-okf only)".to_string());

    // The lock is pure shasum output, so record it in the same shape:
    // repo-root-relative path plus digest, verifiable by shell.
    let mut lines: Vec<String> = vec![];
    for rel in [
        "assets/knowledge-semantic/ontology/index.yaml",
        "assets/knowledge-semantic/ontology/core-okf.yaml",
        "assets/knowledge-semantic/rules/questions.dl",
    ] {
        let bytes = std::fs::read(target.join(rel)).unwrap_or_default();
        lines.push(format!("{}  {rel}", sha256_hex(&bytes)));
    }
    std::fs::write(art.join("rules.lock"), lines.join("\n") + "\n").expect("cannot write rules.lock");
    written.push("rules.lock (repo-root-relative digests)".to_string());

    if already {
        println!("already initialised: {} matches the embedded package exactly", art.display());
    } else {
        println!("initialised {}", art.display());
    }
    for w in &written {
        println!("  {w}");
    }
    println!("not initialised: domain contracts, the section vocabulary, and rules.pin — each is a local ruling, made here rather than imported.");
    ExitCode::from(0)
}

/// The shared semantic package: one home for core-okf, mounted into this repo
/// rather than copied. Listing it is for pinning; --check is the gate that
/// makes an edited contract or a replaced symlink fail before answers change.
/// The shared package: what this binary carries, and — when a checkout is
/// around — what the tree on disk carries. Both are checked, because the
/// installed bytes and the reviewed bytes are two things that can drift.
fn package_cmd(check: bool) -> ExitCode {
    if let Err(e) = verify_package() {
        eprintln!("REFUSED: embedded package — {e}");
        return ExitCode::from(2);
    }
    let name = manifest_pins(PKG_MANIFEST)
        .iter()
        .count()
        .to_string();
    println!("package core-okf — {} files embedded in this binary", name);
    for (rel, bytes) in package_files() {
        println!("  {rel}  {}", sha256_hex(bytes.as_bytes()));
    }
    if check {
        println!("PACKAGE: core-okf verified — every shipped file digests to its manifest pin");
    }

    // A checkout that carries the package on disk gets the same treatment:
    // reviewed bytes must still match the record.
    for base in [
        std::env::current_dir().unwrap_or_default(),
        exe_dir(),
    ] {
        let mut cand = base.clone();
        for _ in 0..6 {
            let manifest = cand.join("package/core-okf/manifest.yaml");
            if manifest.exists() {
                let text = std::fs::read_to_string(&manifest).unwrap_or_default();
                let pins = manifest_pins(&text);
                let mut bad = 0usize;
                for (rel, want) in pins {
                    let got = std::fs::read(cand.join("package/core-okf").join(&rel))
                        .map(|b| sha256_hex(&b))
                        .unwrap_or_else(|_| "<absent>".to_string());
                    if got != want {
                        eprintln!("REFUSED: package/core-okf/{rel} digests as {got}, the manifest pins {want}");
                        bad += 1;
                    } else if !check {
                        println!("  on disk: package/core-okf/{rel}  {got}");
                    }
                }
                if bad > 0 {
                    return ExitCode::from(2);
                }
                return ExitCode::from(0);
            }
            match cand.parent() {
                Some(pp) => cand = pp.to_path_buf(),
                None => break,
            }
        }
        break;
    }
    ExitCode::from(0)
}



/// Where the declarative artifacts live: the ontology contracts, the rule
/// programs, and their pins. They are data the layer answers *from*, not part
/// of the build, so they sit beside the knowledge they describe rather than
/// inside a tree that also holds Cargo.toml, fixtures and compiled output.
/// Relative paths inside them are unchanged — only the root moved.
fn artifacts_root() -> std::path::PathBuf {
    resolve_artifacts().0
}

fn run(name: &str, args: &[String]) -> ExitCode {
    match Command::new(exe_dir().join(name)).args(args).status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("{name}: {e} — build the workspace first (cargo build --quiet)");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(sub) = argv.first() else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    match sub.as_str() {
        "-h" | "--help" | "help" => {
            if let Some(name) = argv.get(1) {
                // Availability is checked before the drill-down: a page about a
                // question this repo cannot ask is a longer way to say no.
                if let Err(why) = template_verdict(&artifacts_root(), name) {
                    eprintln!("REFUSED: {why}");
                    return ExitCode::from(2);
                }
                match detail_for(name) {
                    Some(d) => {
                        println!("template '{name}'");
                        println!("{d}");
                        println!("declared by: {}", template_verdict(&artifacts_root(), name).unwrap_or_default());
                        ExitCode::SUCCESS
                    }
                    None => {
                        eprintln!("no drill-down for '{name}'");
                        print_templates();
                        ExitCode::from(2)
                    }
                }
            } else {
                print!("{USAGE}");
                print_templates();
                ExitCode::SUCCESS
            }
        }
        "extract" | "patterns" => {
            // passthrough: drop any -o/--out flag tokens, keep positionals
            // (bundle-dir then optional out-dir) in order
            let mut pos: Vec<String> = vec![];
            for a in &argv[1..] {
                if a == "-o" || a == "--out" {
                    continue;
                }
                pos.push(a.clone());
            }
            let bin = if sub == "extract" { "sem-extract" } else { "sem-patterns" };
            run(bin, &pos)
        }
        "ask" => {
            // sem ask <template> name=value … --facts DIR [--program FILE]
            let mut tmpl: Option<String> = None;
            let mut bindings: Vec<(String, String)> = vec![];
            let mut facts: Option<String> = None;
            let mut program: Option<String> = None;
            let rest: Vec<String> = argv[1..].to_vec();
            let mut i = 0;
            while i < rest.len() {
                let a = &rest[i];
                if a == "--facts" {
                    i += 1;
                    facts = rest.get(i).cloned();
                } else if a == "--group" {
                    i += 1;
                    let gname = rest.get(i).cloned().unwrap_or_default();
                    let idx = artifacts_root().join("ontology/index.yaml");
                    let known = std::fs::read_to_string(&idx)
                        .map(|txt| txt.lines().any(|l| l.trim_start().starts_with(&format!("{gname}:"))))
                        .unwrap_or(false);
                    if !known {
                        eprintln!("unknown group '{gname}' — see 'sem groups'");
                        return ExitCode::from(2);
                    }
                    // A group answers under the version that was pinned: on-disk
                    // schema must agree with rules.pin, or the question would be
                    // entailed under a contract nobody reviewed.
                    let root = artifacts_root();
                    let contract = std::fs::read_to_string(root.join("ontology/index.yaml"))
                        .ok()
                        .and_then(|t| {
                            let mut cur: Option<String> = None;
                            let mut found = None;
                            for line in t.lines() {
                                if let Some(r) = line.strip_prefix("  ") {
                                    let r = r.trim_start();
                                    if r.ends_with(':') && !r.contains(": ") {
                                        cur = Some(r.trim_end_matches(':').to_string());
                                    } else if let Some(c) = r.strip_prefix("contract: ") {
                                        if cur.as_deref() == Some(gname.as_str()) {
                                            found = Some(c.trim().to_string());
                                        }
                                    }
                                }
                            }
                            found
                        });
                    if let (Some(contract_name), Some(pin)) = (contract, std::fs::read_to_string(root.join("rules.pin")).ok()) {
                        let on_disk = schema_of(&root.join("ontology").join(&contract_name));
                        let want = format!("ontology/{}", contract_name);
                    let pinned = pin
                        .lines()
                        .filter_map(|l| {
                            // pin line: <sha256> <path> schema=N surface=<hex>
                            let f: Vec<&str> = l.split(' ').collect();
                            f.get(1).map(|p| (*p == want.as_str(), f.get(2).copied().unwrap_or("")))
                        })
                        .find(|(matchp, _)| *matchp)
                        .map(|(_, schema)| schema.trim_start_matches("schema=").to_string())
                        .unwrap_or_default();
                        if !pinned.is_empty() && pinned != on_disk {
                            eprintln!(
                                "REFUSED: group '{gname}' is on schema {on_disk} but rules.pin records {pinned} — re-pin after review (PIN=1 ./run.sh)"
                            );
                            return ExitCode::from(2);
                        }
                    }
                } else if a == "--program" {
                    i += 1;
                    program = rest.get(i).cloned();
                } else if a.contains('=') {
                    let (k, v) = a.split_once('=').unwrap();
                    bindings.push((k.to_string(), v.to_string()));
                } else if tmpl.is_none() {
                    tmpl = Some(a.clone());
                }
                i += 1;
            }
            let tmpl = tmpl.unwrap_or_default();
            // Ask only what this repo's contracts declare. Answering a template
            // whose contract is absent would emit empty rows that read as "not
            // stated" when the truth is "this repo does not ask that question" —
            // and those two must never be confused.
            if let Err(why) = template_verdict(&artifacts_root(), &tmpl) {
                eprintln!("REFUSED: {why}");
                return ExitCode::from(2);
            }
            let allowed = match bindings_for(&tmpl) {
                Some(b) => b,
                None => {
                    eprintln!("unknown template '{tmpl}'");
                    eprint!("{USAGE}");
                    return ExitCode::from(2);
                }
            };
            let facts_dir = match facts {
                Some(f) => f,
                None => {
                    eprintln!("--facts DIR is required (answers come from extracted facts, never from thin air)");
                    return ExitCode::from(2);
                }
            };
            // A template takes as many bindings as it declares. The first name
            // is required and the rest narrow; every name must be one the
            // template declares, so a typo is a refusal rather than a
            // binding that quietly does nothing.
            if allowed.is_empty() && !bindings.is_empty() {
                eprintln!("template '{tmpl}' takes no bindings — it answers about the collection as a whole");
                return ExitCode::from(2);
            }
            if !allowed.is_empty() && bindings.is_empty() {
                eprintln!("template '{tmpl}' needs at least one binding, accepted names: {}", allowed.join(", "));
                return ExitCode::from(2);
            }
            for (name, _) in &bindings {
                if !allowed.contains(&name.as_str()) {
                    eprintln!("binding '{name}' is not accepted by '{tmpl}' (accepted: {})", allowed.join(", "));
                    return ExitCode::from(2);
                }
            }
            // A collection-wide template declares no bindings, so there is no
            // first name to require; indexing allowed[0] here would panic on
            // the one template shape this addition introduces.
            if !allowed.is_empty() && !bindings.iter().any(|(n, _)| n == allowed[0]) {
                eprintln!("template '{tmpl}' requires '{0}' (accepted: {1})", allowed[0], allowed.join(", "));
                return ExitCode::from(2);
            }
            // The rule program travels with the artifacts, not with the caller's
            // working directory: a default of "rules/questions.dl" resolved
            // against cwd, which is exactly the kind of path that survives a
            // move by working and then stops working somewhere else.
            let prog = program.unwrap_or_else(|| {
                artifacts_root()
                    .join("rules/questions.dl")
                    .to_string_lossy()
                    .into_owned()
            });
            let mut fwd = vec![facts_dir, prog, format!("--q"), tmpl];
            for (name, value) in &bindings {
                fwd.push("--arg".to_string());
                fwd.push(format!("{name}={value}"));
            }
            run("sem-ask", &fwd)
        }
        "package" => {
            let check = argv.iter().any(|a| a == "--check");
            return package_cmd(check);
        }
        "init" => {
            let dest = argv.get(1).cloned().unwrap_or_default();
            return init_target(&dest);
        }
        "install" => {
            // Stage this binary and its siblings into a carrier directory:
            // the launcher script stays at the top and every executable it
            // may need lands beside it under bin/<platform>/.
            let mut dest_rel = ".agents/skills/knowledge-semantic-layer/scripts";
            let mut args_it = argv[1..].iter();
            while let Some(a) = args_it.next() {
                if a == "--dest" {
                    if let Some(d) = args_it.next() {
                        dest_rel = d.as_str();
                    }
                }
            }
            let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
                ("macos", "aarch64") => "darwin-arm64",
                ("macos", "x86_64") => "darwin-amd64",
                ("linux", "x86_64") => "linux-amd64",
                ("linux", "aarch64") => "linux-arm64",
                (os, arch) => {
                    eprintln!("no carrier layout for {os}/{arch} — on this platform the installed binaries on PATH are the entry point");
                    return ExitCode::from(1);
                }
            };
            let me = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("sem"));
            let from = me.parent().unwrap_or_else(|| std::path::Path::new(".")).to_path_buf();
            let root = std::env::current_dir().unwrap_or_default();
            let dest = root.join(dest_rel);
            let carrier = dest.join("bin").join(platform);
            if let Err(e) = std::fs::create_dir_all(&carrier) {
                eprintln!("cannot create {}: {e}", carrier.display());
                return ExitCode::from(1);
            }
            let mut copied = vec![];
            for name in ["sem", "sem-ask", "sem-patterns", "sem-extract"] {
                let src = from.join(name);
                match std::fs::copy(&src, carrier.join(name)) {
                    Ok(_) => copied.push(name.to_string()),
                    Err(e) => {
                        eprintln!("cannot copy {}: {e} — it must sit beside this binary", src.display());
                        return ExitCode::from(1);
                    }
                }
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                for name in &copied {
                    std::fs::set_permissions(carrier.join(name), std::fs::Permissions::from_mode(0o755)).ok();
                }
            }
            let launcher = r#"#!/usr/bin/env bash
# Installed front door for the semantic layer.
here="$(cd "$(dirname "$0")" && pwd)"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)  plat=darwin-arm64 ;;
  Darwin-x86_64) plat=darwin-amd64 ;;
  Linux-x86_64)  plat=linux-amd64 ;;
  Linux-aarch64) plat=linux-arm64 ;;
  *) echo "no sem binaries installed for $(uname -s)/$(uname -m)" >&2; exit 1 ;;
esac
bin="$here/bin/$plat/sem"
if [ ! -x "$bin" ]; then
  echo "missing $bin — re-run: sem install --dest $here" >&2
  exit 1
fi
exec "$bin" "$@"
"#;
            let path = dest.join("sem");
            std::fs::write(&path, launcher).expect("write launcher failed");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).ok();
            }
            println!("installed {} (+{} binaries as {platform})", path.display(), copied.len());
            println!("invoke as: {dest_rel}/sem <subcommand> …");
            ExitCode::SUCCESS
        }
"surface" => {
            // Print the semantic projection of one contract file: the golden
            // that pins what the surface hash is actually made of. A file that
            // declares sections but projects to nothing is a refusal, because
            // that is a projection that lost a contract, not an empty contract.
            let args: Vec<String> = argv[1..].to_vec();
            let Some(target) = args.first() else {
                eprintln!("usage: sem surface <contract-file>");
                return ExitCode::from(2);
            };
            let path = std::path::Path::new(target);
            match projection_verdict(&artifacts_root(), path) {
                Verdict::Ok(lines) => {
                    for l in &lines {
                        println!("{l}");
                    }
                    return ExitCode::SUCCESS;
                }
                Verdict::Missing(m) => {
                    eprintln!(
                        "REFUSED: {target} declares sections this projection cannot find: {} — the file's shape and the reader's have drifted apart",
                        m.join(", ")
                    );
                    return ExitCode::from(2);
                }
                Verdict::FamilyMismatch(exp, got) => {
                    eprintln!(
                        "REFUSED: {target} declares produces: [{got}], but its family's ratified union is [{exp}] — amend the union deliberately, or restore the declaration"
                    );
                    return ExitCode::from(2);
                }
                Verdict::UnreadableVocab(e) => {
                    eprintln!("REFUSED: section vocabulary unavailable — {e}");
                    return ExitCode::from(2);
                }
                Verdict::Undeclared => {
                    eprintln!(
                        "REFUSED: {target} declares no projection shape — add `projection: {{requires: [...]}}` so a reorganisation cannot pass as an empty projection"
                    );
                    return ExitCode::from(2);
                }
                Verdict::Unreadable => {
                    eprintln!("cannot read {target}");
                    return ExitCode::from(2);
                }
                Verdict::Unparseable => {
                    eprintln!("REFUSED: {target} is not parseable YAML — a contract that does not parse is not an empty contract");
                    return ExitCode::from(2);
                }
            }
        },
"pin" => {
            // Print the current pin lines for the versioned contracts, or check
            // the working tree against a baseline. A meaning change is any move
            // in the semantic surface; the version must move with it, or the
            // re-pin is refused. Prose-only edits move neither and pass.
            // Two checks, because re-pinning has to stay possible: --check asks
            // "does the tree still match the pin?" (drift), --violations asks
            // "is there a meaning change nobody versioned?" (the refusal).
            let mut mode: Option<String> = None;
            let mut base: Option<String> = None;
            {
                let args: Vec<String> = argv[1..].to_vec();
                let mut it = args.iter();
                while let Some(a) = it.next() {
                    if a == "--baseline" || a == "--check" || a == "--violations" {
                        mode = Some(a.trim_start_matches('-').to_string());
                        base = it.next().cloned();
                    }
                }
            }
            let root = artifacts_root();
            let mut lines: Vec<String> = Vec::new();
            let pinned = pinned_contracts(&root);
            if pinned.is_empty() {
                eprintln!("REFUSED: no contract to pin — the group index in {} names none this repo carries", root.display());
                return ExitCode::from(2);
            }
            for rel in &pinned {
                let path = root.join(rel);
                let hash = hash_file(&path).unwrap_or_else(|| "?".into());
                lines.push(format!(
                    "{} {} schema={} surface={} projection={}",
                    hash,
                    rel,
                    schema_of(&path),
                    surface_hash(&root, &path),
                    PROJECTION_VERSION
                ));
            }
            for l in &lines {
                if let Some(field) = l.split(' ').nth(3) {
                    if field.starts_with("surface=UNPROJECTABLE")
                        || field.starts_with("surface=MISSING:")
                        || field == "surface=FAMILY-MISMATCH"
                    {
                        eprintln!(
                            "REFUSED: a pinned contract does not project into its declared shape ({field}) — no version check on it means anything until the file and the reader agree again"
                        );
                        return ExitCode::from(2);
                    }
                }
            }
            let Some(mode) = mode else {
                for l in &lines {
                    println!("{l}");
                }
                return ExitCode::SUCCESS;
            };
            let violations_only = mode == "violations";
            let base_path = match base {
                Some(b) => b,
                None => {
                    eprintln!("sem pin --{mode} needs a pin file");
                    return ExitCode::from(2);
                }
            };
            let Ok(base_txt) = std::fs::read_to_string(&base_path) else {
                eprintln!("cannot read pin file {base_path}");
                return ExitCode::from(2);
            };
            let mut violations = 0usize;
            let mut drift = 0usize;
            for bl in base_txt.lines() {
                let bl = bl.trim();
                if bl.is_empty() {
                    continue;
                }
                let f: Vec<&str> = bl.split(' ').collect();
                if f.len() < 4 {
                    continue;
                }
                let (b_hash, b_path, b_schema, b_surf) = (f[0], f[1], f[2], f[3]);
                let Some(cur) = lines.iter().find(|l| l.split(' ').nth(1) == Some(b_path)) else { continue };
                let cf: Vec<&str> = cur.split(' ').collect();
                // line shape: <sha256> <path> schema=N surface=<hex>
                let c_proj = cf.get(4).copied().unwrap_or("");
                let b_proj = f.get(4).copied().unwrap_or("");
                let excused = cf[2] != b_schema || (c_proj != b_proj && !c_proj.is_empty());
                if cf[3] != b_surf && !excused {
                    eprintln!(
                        "REFUSED: {b_path} semantic surface moved ({} -> {}) but still reads {} with projection {} unchanged — bump the contract's schema:, bump PROJECTION_VERSION if the reader changed, or revert",
                        b_surf, cf[3], cf[2], b_proj
                    );
                    violations += 1;
                }
                if cf[0] != b_hash || cf[3] != b_surf || cf[2] != b_schema {
                    drift += 1;
                }
            }
            if violations_only {
                if violations > 0 {
                    eprintln!("PIN: {violations} unversioned meaning change(s) — refusing to re-pin");
                    return ExitCode::from(2);
                }
                return ExitCode::SUCCESS;
            }
            if drift > 0 {
                eprintln!("PIN DRIFT: working tree differs from {base_path} — review, then PIN=1 ./run.sh");
                return ExitCode::from(2);
            }
            ExitCode::SUCCESS
        },
"vocab" => {
            // The vocabulary's own review surface. `sem vocab` prints the entry
            // listing; `--check BASELINE` classifies a change against it as
            // ADDITIVE (names only added, existing entries untouched — a new
            // section is a widening, reviewed as one) or MEANING (an entry
            // removed or re-pointed — a vocabulary that answers differently).
            // The distinction is mechanical, so it does not depend on whoever
            // edited the file describing their own intent.
            let args: Vec<String> = argv[1..].to_vec();
            let root = artifacts_root();
            let mut vpath = root.join("ontology/sections.yaml");
            {
                let mut it = args.iter();
                while let Some(a) = it.next() {
                    if a == "--vocab" {
                        if let Some(f) = it.next() {
                            vpath = std::path::PathBuf::from(f);
                        }
                    }
                }
            }
            let vocab_override = if vpath == root.join("ontology/sections.yaml") {
                None
            } else {
                Some(vpath.clone())
            };
            let loaded = match &vocab_override {
                Some(p) => load_vocabulary_from(p),
                None => load_vocabulary(&root),
            };
            let Ok(vocab) = loaded else {
                eprintln!("REFUSED: section vocabulary unavailable");
                return ExitCode::from(2);
            };
            // Third column: the source, when declared. History holds the
            // citation once, at first recording, so a later reader can check
            // where a prefix came from without asking the vocabulary.
            let mut listing: Vec<String> = vocab
                .prefixes
                .iter()
                .map(|(n, pfx)| {
                    let src = vocab
                        .sources
                        .iter()
                        .find(|(sn, _)| sn == n)
                        .map(|(_, c)| c.as_str())
                        .unwrap_or("");
                    format!("{n}\t{pfx}\t{src}")
                })
                .collect();
            listing.sort();
            let Some(flag) = args.first() else {
                for l in &listing {
                    println!("{l}");
                }
                return ExitCode::SUCCESS;
            };
            match flag.as_str() {
                "--record" => {
                    // Append a history block. No wall-clock: the block carries a
                    // sequence and the schema, and the date lives in the bundle
                    // log where it belongs. History stays byte-stable for
                    // identical inputs, which a timestamp would break.
                    let path = root.join("ontology/sections.entries");
                    let prior = std::fs::read_to_string(&path).unwrap_or_default();
                    let blocks = prior.lines().filter(|l| l.starts_with("## ")).count();
                    let schema = {
                        let txt = std::fs::read_to_string(root.join("ontology/sections.yaml")).unwrap_or_default();
                        txt.lines()
                            .find(|l| l.starts_with("schema:"))
                            .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                            .unwrap_or_else(|| "-".into())
                    };
                    use std::io::Write;
                    let mut f = match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                        Ok(f) => f,
                        Err(e) => {
                            eprintln!("cannot append to {}: {e}", path.display());
                            return ExitCode::from(2);
                        }
                    };
                    let _ = writeln!(f, "## {} schema={}", blocks + 1, schema);
                    for l in &listing {
                        let _ = writeln!(f, "{l}");
                    }
                    println!("VOCAB: recorded block {} (schema {schema})", blocks + 1);
                    return ExitCode::SUCCESS;
                }
                "--check" => {}
                _ => {
                    eprintln!("usage: sem vocab | sem vocab --check HISTORY | sem vocab --record");
                    return ExitCode::from(2);
                }
            }
            let Some(base) = args.get(1) else {
                eprintln!("sem vocab --check needs a history file");
                return ExitCode::from(2);
            };
            let Ok(base_txt) = std::fs::read_to_string(base) else {
                eprintln!("cannot read history {base}");
                return ExitCode::from(2);
            };
            // Origin, not last snapshot: the first block that ever named an entry
            // fixes what it meant. Comparing against the most recent block would
            // let a re-point pass simply by being recorded again.
            let mut origin: Vec<(String, String)> = Vec::new();
            let mut names_seen: Vec<String> = Vec::new();
            for line in base_txt.lines() {
                if line.starts_with("## ") || line.starts_with('#') || line.trim().is_empty() {
                    continue;
                }
                let mut it = line.split('\t');
                if let (Some(n), Some(p)) = (it.next(), it.next()) {
                    let (n, p) = (n.to_string(), p.to_string());
                    if !names_seen.contains(&n) {
                        origin.push((n.clone(), p.clone()));
                        names_seen.push(n);
                    }
                }
            }
            // A successor must name something real: an entry in history or a
            // present entry. Declining against nothing is noise, not lineage.
            let mut dangling_successor = Vec::new();
            let mut lying_lineage = Vec::new();
            for (succ, retired, claimed) in &vocab.successions {
                // Both ends must be real: the successor exists now, and the
                // retired entry exists in history or still exists.
                let known = vocab.prefixes.iter().any(|(n, _)| n == succ)
                    && (origin.iter().any(|(n, _)| n == retired)
                        || vocab.prefixes.iter().any(|(n, _)| n == retired));
                // The inline meaning is a claim. History is immutable, so a
                // claim that disagrees with it is the one thing a lineage must
                // not be allowed to do: rewrite what the retired thing meant.
                if let (Some(want), Some((_, had))) = (
                    claimed.as_ref(),
                    origin.iter().find(|(n, _)| n == retired),
                ) {
                    if want != had {
                        lying_lineage.push(format!(
                            "{succ} claims {retired} meant '{had}' but declares '{want}'"
                        ));
                    }
                }
                if !known {
                    dangling_successor.push(format!("{succ} -> {retired}"));
                }
            }
            let mut added = Vec::new();
            let mut removed = Vec::new();
            let mut re_pointed = Vec::new();
            let mut retired_ok = Vec::new();
            for (name, prefix) in &vocab.prefixes {
                let succeeds = vocab
                    .successions
                    .iter()
                    .any(|(_, r, _)| r == name); // this entry retires something else
                match origin.iter().find(|(n, _)| n == name) {
                    None => {
                        if !succeeds {
                            added.push(name.clone());
                        }
                    }
                    Some((_, old)) if old != prefix => {
                        re_pointed.push(format!("{name}: origin '{old}' -> now '{prefix}'"))
                    }
                    _ => {}
                }
            }
            for (name, _) in &origin {
                if vocab.prefixes.iter().any(|(n, _)| n == name) {
                    continue;
                }
                match vocab.successions.iter().find(|(_, r, _)| r == name) {
                    Some((succ, _, _)) => retired_ok.push(format!("{name} retired, {succ} declared")),
                    None => removed.push(name.clone()),
                }
            }
            // First recording requires a source, and the source has to resolve.
            // An entry history has never seen is the moment provenance matters;
            // after that the citation is held in the append-only file itself.
            let mut uncited = Vec::new();
            let mut broken_citation = Vec::new();
            for name in &added {
                let Some(cite) = vocab.sources.iter().find(|(n, _)| n == name).map(|(_, c)| c.clone()) else {
                    uncited.push(name.clone());
                    continue;
                };
                let path_part = cite.split(':').next().unwrap_or("").trim();
                if path_part.is_empty() || !root.join(path_part).exists() {
                    broken_citation.push(format!("{name}: '{cite}' does not resolve"));
                }
            }
            if !uncited.is_empty() {
                eprintln!(
                    "REFUSED: first recording of [{}] carries no source — a prefix appearing for the first time without one is a prefix nobody can check; declare `from: <path>`",
                    uncited.join(", ")
                );
                return ExitCode::from(2);
            }
            if !broken_citation.is_empty() {
                for c in &broken_citation {
                    println!("VOCAB: UNRESOLVED CITATION — {c}");
                }
                eprintln!("REFUSED: a first recording cites something that is not there");
                return ExitCode::from(2);
            }
            let schema_now = {
                let txt = std::fs::read_to_string(vpath.clone()).unwrap_or_default();
                txt.lines()
                    .find(|l| l.starts_with("schema:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_else(|| "-".into())
            };
            let base_schema = base_txt
                .lines()
                .find_map(|l| {
                    l.strip_prefix("## ")
                        .and_then(|r| r.split(' ').find(|f| f.starts_with("schema=")))
                        .map(|f| f.trim_start_matches("schema=").to_string())
                })
                .unwrap_or_default();
            let nblocks = base_txt.lines().filter(|l| l.starts_with("## ")).count();
            // A retirement is not "unchanged": the retired name stops projecting,
            // so answers change even when a successor is declared. It rides the
            // declared path — reported as lineage, still requiring a version bump.
            if added.is_empty()
                && removed.is_empty()
                && re_pointed.is_empty()
                && retired_ok.is_empty()
            {
                println!("VOCAB: unchanged against origin ({nblocks} history blocks)");
                return ExitCode::SUCCESS;
            }
            if !added.is_empty() {
                println!("VOCAB: added [{}]", added.join(", "));
            }
            if !removed.is_empty() {
                println!("VOCAB: REMOVED [{}]", removed.join(", "));
            }
            for r in &retired_ok {
                println!("VOCAB: RETIRED {r}");
            }
            for r in &re_pointed {
                println!("VOCAB: RE-POINTED {r}");
            }
            if !lying_lineage.is_empty() {
                for l in &lying_lineage {
                    println!("VOCAB: LINEAGE DISAGREES WITH HISTORY — {l}");
                }
                eprintln!(
                    "REFUSED: a retirement describes the retired entry differently than history recorded it — the successor may take the slot, not the meaning"
                );
                return ExitCode::from(2);
            }
            if !dangling_successor.is_empty() {
                eprintln!(
                    "REFUSED: a successor declares a retirement against nothing: {} — name an entry that exists or existed",
                    dangling_successor.join(", ")
                );
                return ExitCode::from(2);
            }
            let additive = removed.is_empty() && re_pointed.is_empty() && retired_ok.is_empty();
            if additive {
                println!("VOCAB: ADDITIVE — a widening; re-pin appends a history block");
                return ExitCode::SUCCESS;
            }
            if !base_schema.is_empty() && base_schema == schema_now {
                eprintln!(
                    "REFUSED: the vocabulary answers differently than it ever has{}{}{} but schema is unchanged at {} — bump schema: to say so, or revert",
                    if removed.is_empty() { String::new() } else { format!(" (removed [{}])", removed.join(", ")) },
                    if retired_ok.is_empty() { String::new() } else { format!(" (retired {})", retired_ok.join("; ")) },
                    if re_pointed.is_empty() { String::new() } else { format!(" ({})", re_pointed.join("; ")) },
                    schema_now
                );
                return ExitCode::from(2);
            }
            println!("VOCAB: MEANING CHANGE, declared by schema {base_schema} -> {schema_now}");
            ExitCode::SUCCESS
        },
"groups" => {
            // read the group index; report each group with its contract hash
            let idx = artifacts_root().join("ontology/index.yaml");
            let Ok(text) = std::fs::read_to_string(&idx) else {
                eprintln!("cannot read {}", idx.display());
                return ExitCode::from(1);
            };
            let mut current: Option<String> = None;
            let mut any = false;
            for line in text.lines() {
                if line.starts_with("schema:") {
                    println!("{}", line.trim());
                }
                if line.starts_with("default:") {
                    println!("{}", line.trim());
                }
                let indent2: &str = "  ";
                if let Some(rest) = line.strip_prefix(indent2) {
                    let r = rest.trim_start();
                    if r.ends_with(':') && !r.contains(": ") {
                        current = Some(r.trim_end_matches(':').to_string());
                    } else if let Some(c) = r.strip_prefix("contract: ") {
                        if let Some(name) = current.take() {
                            let path = artifacts_root().join("ontology").join(c.trim());
                            let hash = hash_file(&path).unwrap_or_else(|| "?".into());
                            println!("{}  contract={}  schema={}  sha256={}", name, c.trim(), schema_of(&path), &hash[..12.min(hash.len())]);
                            any = true;
                        }
                    }
                }
            }
            if !any {
                eprintln!("no groups listed in the index");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        "diff" => {
            if !bash_available() {
                eprintln!("REFUSED: `sem diff` needs bash, and none is on PATH. The answers themselves do not — derive each side with `sem ask` and compare the two lists.");
                return ExitCode::from(2);
            }
            let sh = script("diff.sh");
            match Command::new("bash").arg(sh).args(argv[1..].to_vec()).status() {
                Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
                Err(e) => { eprintln!("diff.sh: {e}"); ExitCode::from(1) }
            }
        }
        "watch" => {
            if !bash_available() {
                eprintln!("REFUSED: `sem watch` needs bash, and none is on PATH. Re-running `sem-extract` after an edit is the same observation without the loop.");
                return ExitCode::from(2);
            }
            let sh = script("watch.sh");
            match Command::new("bash").arg(sh).args(argv[1..].to_vec()).status() {
                Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
                Err(e) => { eprintln!("watch.sh: {e}"); ExitCode::from(1) }
            }
        }
        "where" => {
            let (art, src) = resolve_artifacts();
            println!("artifacts: {} ({src})", art.display());
            println!("executable: {}", std::env::current_exe().unwrap_or_default().display());
            match knowledge_root() {
                Some(r) => println!("knowledge repo: {}", r.display()),
                None => println!("knowledge repo: none found"),
            }
            for rel in [
                "ontology/index.yaml",
                "ontology/core-okf.yaml",
                "rules/questions.dl",
                "rules.lock",
            ] {
                let p = art.join(rel);
                println!("  {:<26} {}", rel, if p.exists() { "present" } else { "MISSING" });
            }
            if !art.join("ontology/index.yaml").exists() {
                eprintln!("the artifacts directory holds no group index — run `sem init` in the knowledge repo");
                return ExitCode::from(2);
            }
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("unknown subcommand '{other}'");
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
