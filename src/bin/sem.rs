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
/// Writing to a closed pipe is not a fault: `sem help | grep -m1 x` closes stdout the
/// moment it has what it came for, and a process that answers that with a panic leaves
/// the caller holding a traceback instead of its answer. A writer that hits a broken
/// pipe stops writing and leaves quietly, which is what every other command-line tool
/// does. Anything else is reported as itself.
macro_rules! emit {
    ($($arg:tt)*) => {{
        use std::io::Write;
        match writeln!(std::io::stdout(), $($arg)*) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {
                // Nothing left to write to, and no reason to make noise about it.
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("REFUSED: cannot write to stdout: {e}");
                std::process::exit(2);
            }
        }
    }};
}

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
/// What one contract declares, and which of those declarations carry a statement.
///
/// A bare `templates:` entry is a name promised ahead of any meaning; a key under
/// `queries:` is the name and its meaning together. Both are read so a contract can
/// still declare ahead of implementation — but only that way round. Reading a file we
/// cannot parse is reported rather than skipped silently: a listing command must not be
/// the place where a broken declaration disappears.
fn contract_questions(path: &std::path::Path) -> (Vec<String>, std::collections::HashMap<String, serde_norway::Value>) {
    let mut names: Vec<String> = vec![];
    let mut stated: std::collections::HashMap<String, serde_norway::Value> = std::collections::HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return (names, stated);
    };
    let doc = match serde_norway::from_str::<serde_norway::Value>(&text) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("NOTE: '{}' could not be parsed as YAML ({e}) — nothing here counts as declared", path.display());
            return (names, stated);
        }
    };
    let Some(map) = doc.as_mapping() else { return (names, stated) };
    let get = |k: &str| map.get(serde_norway::Value::String(k.into()));
    if let Some(serde_norway::Value::Sequence(list)) = get("templates") {
        for item in list {
            if let Some(s) = item.as_str() {
                names.push(s.to_string());
            }
        }
    }
    if let Some(Some(qs)) = get("queries").map(|q| q.as_mapping()) {
        for (k, v) in qs {
            let Some(name) = k.as_str() else { continue };
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
            stated.insert(name.to_string(), v.clone());
        }
    }
    (names, stated)
}

/// Questions this build implements in code rather than from a declaration. Their
/// existence is a fact about the binary, so it cannot come from a contract: the
/// contract decides whether offering them is *allowed*, never whether the code is here.
/// Reported wherever they are implemented without being declared, because a question
/// nobody asks is invisible otherwise.
#[path = "../shared/readers.rs"]
mod readers;
/// Every question declared anywhere under `root`, with the contract that declares it,
/// plus the statements those contracts supply. Absent groups answer nothing and are
/// skipped rather than listed.
fn declared_questions(root: &std::path::Path) -> (Vec<(String, String)>, std::collections::HashMap<String, serde_norway::Value>) {
    let mut pairs: Vec<(String, String)> = vec![];
    let mut all_stated: std::collections::HashMap<String, serde_norway::Value> = std::collections::HashMap::new();
    for (_group, file) in index_contracts(root) {
        let path = root.join("ontology").join(&file);
        if !path.exists() {
            continue;
        }
        let (names, stated) = contract_questions(&path);
        for n in names {
            if !pairs.iter().any(|(seen, _)| seen == &n) {
                pairs.push((n, file.clone()));
            }
        }
        for (name, decl) in stated {
            all_stated.entry(name).or_insert(decl);
        }
    }
    (pairs, all_stated)
}

/// Whether a declaration is coherent enough to mean anything. Names and shapes come
/// from the contract; what refuses is only what contradicts itself, so a typo in a
/// field is a refusal naming the field instead of a quietly different question.
fn validate_declaration(name: &str, decl: &serde_norway::Value) -> Result<(), String> {
    let field = |k: &str| decl.as_mapping().and_then(|m| m.get(serde_norway::Value::String(k.into()))).cloned();
    let backing = match field("backing").and_then(|v| v.as_str().map(str::to_string)) {
        Some(b) => b,
        None => return Err(format!("'{name}' declares no `backing` (predicate or reader)")),
    };
    if backing != "predicate" && backing != "reader" {
        return Err(format!("'{name}' has backing '{backing}', which is neither predicate nor reader"));
    }
    let need = if backing == "predicate" { "from" } else { "reader" };
    match field(need).and_then(|v| v.as_str().map(str::to_string)) {
        Some(s) if !s.trim().is_empty() => {}
        _ => return Err(format!("'{name}' declares backing '{backing}' but no `{need}` saying what backs it")),
    }
    if let Some(v) = field("summary") {
        if v.as_str().is_none() {
            return Err(format!("'{name}' has a non-text `summary`"));
        }
    }
    if let Some(bindings) = field("bindings") {
      if let Some(bmap) = bindings.as_mapping() {
        for (bk, bv) in bmap {
            let bname = bk.as_str().unwrap_or("?");
            let kind = bv.as_mapping().and_then(|m| m.get(serde_norway::Value::String("kind".into())))
                .and_then(|v| v.as_str()).unwrap_or("").to_string();
            if !["required", "clock", "vocabulary", "narrowing"].contains(&kind.as_str()) {
                return Err(format!("'{name}' binding '{bname}' has kind '{kind}', which is not required, clock, vocabulary or narrowing"));
            }
            if kind == "vocabulary" {
                let has_label = bv.as_mapping().map(|m| m.get(serde_norway::Value::String("label".into())).is_some()).unwrap_or(false);
                let has_vocab = bv.as_mapping().map(|m| m.get(serde_norway::Value::String("vocabularies".into())).is_some()).unwrap_or(false);
                if !has_label || !has_vocab {
                    return Err(format!("'{name}' binding '{bname}' gates on a vocabulary but names neither its label nor its vocabularies"));
                }
            }
            if let Some(Some(seq)) = bv.as_mapping().and_then(|m| m.get(serde_norway::Value::String("matches".into()))).map(|v| v.as_sequence().cloned()) {
                for pos in seq {
                    let ok = pos.as_i64().map(|i| i >= 1).unwrap_or(false);
                    if !ok {
                        return Err(format!("'{name}' binding '{bname}' matches on position {pos:?}, which is not a column number from 1"));
                    }
                }
            }
        }
      }
    }
    if let Some(seq) = field("project").and_then(|v| v.as_sequence().cloned()) {
        if seq.is_empty() {
            return Err(format!("'{name}' projects onto no columns at all"));
        }
        for c in &seq {
            if !c.as_i64().map(|i| i >= 1).unwrap_or(false) {
                return Err(format!("'{name}' projects onto column {c:?}, which is not a column number from 1"));
            }
        }
    }
    if let Some(v) = field("on_empty") {
        let policy = v.as_str().unwrap_or("");
        if policy != "refuse" && policy != "empty" {
            return Err(format!("'{name}' says on_empty '{policy}', which is neither refuse nor empty"));
        }
    }
    Ok(())
}

/// How a question's bindings render in the help table, built from its declaration
/// rather than from a table in this file: `<name>=<type>` per binding, `(none)` when
/// the question takes nothing.
fn binding_column(decl: Option<&serde_norway::Value>) -> String {
    let Some(map) = decl.and_then(|d| d.as_mapping()) else { return "(none declared)".to_string() };
    let Some(bindings) = map.get(serde_norway::Value::String("bindings".into())) else { return "(none)".to_string() };
    let Some(bmap) = bindings.as_mapping() else { return "(none)".to_string() };
    if bmap.is_empty() {
        return "(none)".to_string();
    }
    let mut parts: Vec<String> = vec![];
    for (k, v) in bmap {
        let name = k.as_str().unwrap_or("?");
        let ty = v.as_mapping()
            .and_then(|m| m.get(serde_norway::Value::String("type".into())))
            .and_then(|t| t.as_str())
            .unwrap_or("value");
        parts.push(format!("{name}=<{ty}>"));
    }
    parts.join(" ")
}

/// Which questions this repo can ask, and the contract answering each.
fn declared_templates(root: &std::path::Path) -> (Vec<(String, String)>, Vec<String>) {
    let (pairs, stated) = declared_questions(root);
    let mut undriven: Vec<String> = vec![];
    for (name, file) in &pairs {
        match stated.get(name) {
            Some(decl) => {
                if let Err(why) = validate_declaration(name, decl) {
                    undriven.push(format!("{name} (declared by {file}: {why})"));
                }
            }
            // A name with no statement behind it is a promise, not a question.
            None => undriven.push(format!("{name} (declared by {file})")),
        }
    }
    (pairs, undriven)
}

/// Where a question's availability comes from: the contract declaring it.
fn template_verdict(root: &std::path::Path, name: &str) -> Result<String, String> {
    let (pairs, _) = declared_questions(root);
    if let Some((_, file)) = pairs.iter().find(|(t, _)| t == name) {
        return Ok(file.clone());
    }
    Err(format!(
        "'{name}' is not declared by any contract in {} — `sem groups` lists what this repo has, `sem help` what it can answer",
        root.display()
    ))
}

/// One question's page. It deliberately does not restate the meaning: the pointer is
/// to the declaration itself, so there is exactly one place a contract can be changed
/// and no page here that can drift away from it.
fn print_question(root: &std::path::Path, name: &str, file: &str) {
    let (_, stated) = declared_questions(root);
    let decl = stated.get(name);
    emit!("question '{name}'");
    emit!("declared by: {file}");
    emit!("  bindings    {}", binding_column(decl));
    if let Some(summary) = decl.and_then(|d| d.as_mapping()).and_then(|m| m.get(serde_norway::Value::String("summary".into()))).and_then(|v| v.as_str()) {
        emit!("  summary     {summary}");
    }
    if let Some(map) = decl.and_then(|d| d.as_mapping()) {
        let backing = map.get(serde_norway::Value::String("backing".into())).and_then(|v| v.as_str()).unwrap_or("");
        let source = if backing == "predicate" { "from" } else { "reader" };
        if let Some(s) = map.get(serde_norway::Value::String(source.into())).and_then(|v| v.as_str()) {
            emit!("  answer      {backing} '{s}', declared beside the rest of it");
        }
    }
    emit!();
    emit!("This page names where the meaning lives rather than restating it, so a contract");
    emit!("stays the only place an answer can be changed. Read queries.{name} in");
    emit!("{}/ontology/{file}; `sem groups` lists what this repo carries, and", root.display());
    emit!("skill/ontology-authoring.md explains those fields. Where a contract has not ratified");
    emit!("what a question needs, the refusal says which part is missing — never a guess here.");
}

/// The binding names one question declares, in declaration order. Order carries
/// weight here: the first name is the one the question cannot be asked without,
/// which is how a required binding stayed distinguishable from a narrowing one
/// before kinds existed. A declaration states its kinds now, so this reads them.
fn declared_bindings(decl: &serde_norway::Value) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let Some(map) = decl.as_mapping() else { return out };
    let Some(bindings) = map.get(serde_norway::Value::String("bindings".into())) else { return out };
    let Some(bmap) = bindings.as_mapping() else { return out };
    for (k, _) in bmap {
        if let Some(name) = k.as_str() {
            out.push(name.to_string());
        }
    }
    out
}

fn print_templates() {
    match resolve_artifacts_opt() {
        None => {
            emit!("Templates: none listed — no ontology resolved.");
            emit!("  Set SEM_ARTIFACTS_DIR or SEM_KNOWLEDGE_REPO, or `sem init` in the repo;");
            emit!("  `sem where` explains what was looked for.");
        }
        Some((root, _)) => {
            let (pairs, undriven) = declared_templates(&root);
            emit!("Templates and their bindings, grouped by the contract that declares them:");
            if pairs.is_empty() {
                emit!("  none — no contract here declares any (`sem init` writes the baseline)");
            }
            let (_, stated) = declared_questions(&root);
            let mut last = String::new();
            for (name, file) in &pairs {
                if *file != last {
                    emit!("  from {file}");
                    last = file.clone();
                }
                let row = stated.get(name).and_then(|d| d.as_mapping())
                    .and_then(|m| m.get(serde_norway::Value::String("summary".into())))
                    .and_then(|v| v.as_str()).unwrap_or("");
                emit!("    {name:<19} {:<32} {row}", binding_column(stated.get(name)));
            }
            // Drivers implemented here whose names no contract offers: visible, because a
            // capability nobody asks about is a capability that rots unseen.
            // Sorted, so the report reads the same whatever order the registry happens
            // to list them in: a list whose order depends on a file's arrangement is a
            // list that changes records for no reason anyone can point at.
            let mut orphan: Vec<&str> = readers::READERS.iter()
                .copied()
                .filter(|c| !stated.contains_key(*c))
                .collect();
            orphan.sort();
            if !orphan.is_empty() {
                emit!("  implemented in this build but declared by no contract here: {}", orphan.join(", "));
                emit!("  Those refuse until a contract declares them; declaring one is an enablement act.");
            }
            for u in &undriven {
                emit!("  declared but no driver in this build: {u}");
            }
            emit!("  A template answers only where its contract is present; elsewhere `sem ask` refuses.");
            emit!("  Each row is the declaration beside it: `sem help <question>` points at where that lives.");
        }
    }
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
        emit!("already initialised: {} matches the embedded package exactly", art.display());
    } else {
        emit!("initialised {}", art.display());
    }
    for w in &written {
        emit!("  {w}");
    }
    emit!("not initialised: domain contracts, the section vocabulary, and rules.pin — each is a local ruling, made here rather than imported.");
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
    emit!("package core-okf — {} files embedded in this binary", name);
    for (rel, bytes) in package_files() {
        emit!("  {rel}  {}", sha256_hex(bytes.as_bytes()));
    }
    if check {
        emit!("PACKAGE: core-okf verified — every shipped file digests to its manifest pin");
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
                        emit!("  on disk: package/core-okf/{rel}  {got}");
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
                match template_verdict(&artifacts_root(), name) {
                    Ok(file) => {
                        // The page names where the meaning lives rather than copying it out:
                        // a copied meaning is one that can be left behind.
                        print_question(&artifacts_root(), name, &file);
                        ExitCode::SUCCESS
                    }
                    Err(why) => {
                        eprintln!("REFUSED: {why}");
                        print_templates();
                        ExitCode::from(2)
                    }
                }
            } else {
                emit!("{USAGE}");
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
            // Read the contracts once: the refusal wording and the statement it points
            // at come from the same read, so a caller never pays twice for one file.
            let root = artifacts_root();
            let (declared_here, stated) = declared_questions(&root);
            if !declared_here.iter().any(|(name, _)| name == &tmpl) {
                eprintln!(
                    "REFUSED: '{tmpl}' is not declared by any contract in {} — `sem groups` lists what this repo has, `sem help` what it can answer",
                    root.display()
                );
                return ExitCode::from(2);
            }
            let Some(decl) = stated.get(&tmpl) else {
                eprintln!("'{tmpl}' has no statement to answer from — a contract must declare what asking it means");
                return ExitCode::from(2);
            };
            if let Err(why) = validate_declaration(&tmpl, decl) {
                eprintln!("REFUSED: {why}");
                return ExitCode::from(2);
            }
            let allowed = declared_bindings(decl);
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
                if !allowed.iter().any(|a| a == name) {
                    eprintln!("binding '{name}' is not accepted by '{tmpl}' (accepted: {})", allowed.join(", "));
                    return ExitCode::from(2);
                }
            }
            // A collection-wide template declares no bindings, so there is no
            // first name to require; indexing allowed[0] here would panic on
            // the one template shape this addition introduces.
            if !allowed.is_empty() && !bindings.iter().any(|(n, _)| n == &allowed[0]) {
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
            emit!("installed {} (+{} binaries as {platform})", path.display(), copied.len());
            emit!("invoke as: {dest_rel}/sem <subcommand> …");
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
                        emit!("{l}");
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
                    emit!("{l}");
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
                    emit!("{l}");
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
                    emit!("VOCAB: recorded block {} (schema {schema})", blocks + 1);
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
                    emit!("VOCAB: UNRESOLVED CITATION — {c}");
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
                emit!("VOCAB: unchanged against origin ({nblocks} history blocks)");
                return ExitCode::SUCCESS;
            }
            if !added.is_empty() {
                emit!("VOCAB: added [{}]", added.join(", "));
            }
            if !removed.is_empty() {
                emit!("VOCAB: REMOVED [{}]", removed.join(", "));
            }
            for r in &retired_ok {
                emit!("VOCAB: RETIRED {r}");
            }
            for r in &re_pointed {
                emit!("VOCAB: RE-POINTED {r}");
            }
            if !lying_lineage.is_empty() {
                for l in &lying_lineage {
                    emit!("VOCAB: LINEAGE DISAGREES WITH HISTORY — {l}");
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
                emit!("VOCAB: ADDITIVE — a widening; re-pin appends a history block");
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
            emit!("VOCAB: MEANING CHANGE, declared by schema {base_schema} -> {schema_now}");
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
                    emit!("{}", line.trim());
                }
                if line.starts_with("default:") {
                    emit!("{}", line.trim());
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
                            emit!("{}  contract={}  schema={}  sha256={}", name, c.trim(), schema_of(&path), &hash[..12.min(hash.len())]);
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
            emit!("artifacts: {} ({src})", art.display());
            emit!("executable: {}", std::env::current_exe().unwrap_or_default().display());
            match knowledge_root() {
                Some(r) => emit!("knowledge repo: {}", r.display()),
                None => emit!("knowledge repo: none found"),
            }
            for rel in [
                "ontology/index.yaml",
                "ontology/core-okf.yaml",
                "rules/questions.dl",
                "rules.lock",
            ] {
                let p = art.join(rel);
                emit!("  {:<26} {}", rel, if p.exists() { "present" } else { "MISSING" });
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
