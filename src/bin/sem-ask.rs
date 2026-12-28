//! PROTOTYPE spike — datafox-embedded deductive answers over extracted facts. Throwaway.
use datafox::{
    Atom, DatafoxClient, DatafoxConfig, FactColumn, InMemoryStorage, Layered, Query, Term, Value,
    evaluate, parse_program,
};
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path};



/// Where the declarative artifacts live: the directory holding `rules/` and
/// `ontology/`. One installation carries both, so everything downstream resolves
/// against this single place rather than rediscovering it twice.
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

fn artifacts_root(rules_path: Option<&str>) -> std::path::PathBuf {
    // An explicit program path names the file; what the rest of this file needs is
    // the directory holding it, so the contract beside it can be read too.
    let above_rules = |file: &Path| -> std::path::PathBuf {
        file.parent()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."))
    };
    if let Some(p) = rules_path {
        return above_rules(Path::new(p));
    }
    // The environment first: an installed binary has no artifacts above it, and
    // the caller who set SEM_ARTIFACTS_DIR or SEM_KNOWLEDGE_REPO has already said
    // which repo to read.
    for (var, nested) in [("SEM_ARTIFACTS_DIR", false), ("SEM_KNOWLEDGE_REPO", true)] {
        if let Ok(v) = std::env::var(var) {
            let v = v.trim();
            if v.is_empty() { continue; }
            let base = std::path::PathBuf::from(v);
            let base = if nested { base.join("assets/knowledge-semantic") } else { base };
            let p = base.join("rules/questions.dl");
            if p.exists() { return above_rules(&p); }
        }
    }
    // Then upward from this executable and from the working directory, for a
    // checkout whose binaries sit in target/debug. Mirrored logic with `sem`,
    // because the two ship as separate executables; if they disagree, the suite's
    // "registry surfaces agree" check is the place that should say so.
    let mut starts: Vec<std::path::PathBuf> = vec![];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() { starts.push(dir.to_path_buf()); }
    }
    if let Ok(cwd) = std::env::current_dir() { starts.push(cwd); }
    for cand in starts {
        let mut walk = cand;
        for _ in 0..6 {
            let p = walk.join("assets/knowledge-semantic/rules/questions.dl");
            if p.exists() { return above_rules(&p); }
            match walk.parent() { Some(pp) => walk = pp.to_path_buf(), None => break }
        }
    }
    // A refusal, not a panic: this fires whenever the binaries run somewhere the
    // declarative artifacts do not sit above them, which is a deployable state
    // rather than a bug in the program. Naming the path it wanted is the whole of
    // a useful message.
    eprintln!(
        "REFUSED: cannot locate the rule program above this executable — the declarative artifacts must sit above it at assets/knowledge-semantic/rules/questions.dl (in this repo, run `sem install` after cloning)"
    );
    std::process::exit(2);
}

/// The fact surface a contract declares: relation name to column count. Read from
/// the bytes extraction wrote those facts from, so a question cannot evaluate over
/// a different world than the extractor described — which is how four of sixteen
/// declared relations ever became invisible.
fn declared_surface(root: &Path) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    let Ok(entries) = fs::read_dir(root.join("ontology")) else { return out };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("yaml"))
        .collect();
    files.sort();
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else { continue };
        let doc = serde_norway::from_str::<serde_norway::Value>(&text).unwrap_or_else(|e| {
            eprintln!("REFUSED: {} does not parse as YAML: {e}", file.display());
            std::process::exit(2);
        });
        let Some(relations) = doc.as_mapping().and_then(|m| {
            m.get(serde_norway::Value::String("relations".into()))
        }) else { continue };
        let Some(pairs) = relations.as_mapping() else { continue };
        for (name, body) in pairs {
            let key = match name.as_str() { Some(s) => s.to_string(), None => continue };
            if key.is_empty() { continue; }
            let arity = body
                .as_mapping()
                .and_then(|m| m.get(serde_norway::Value::String("arity".into())))
                .and_then(|v| match v {
                    serde_norway::Value::Number(n) => n.as_i64().map(|i| i as usize),
                    serde_norway::Value::String(s) => s.parse().ok(),
                    _ => None,
                });
            match arity {
                Some(a) if a > 0 => { out.insert(key, a); }
                _ => {
                    eprintln!("REFUSED: {} declares relation '{}' with no usable arity", file.display(), key);
                    std::process::exit(2);
                }
            }
        }
    }
    out
}

/// Load every declared relation at the column count its contract declares.
///
/// Three outcomes, deliberately different: an absent or empty fact file states
/// nothing and is not a fault; a row whose width disagrees with the declaration
/// is a refusal, because it means the facts and the contract describe different
/// worlds and any answer between them would be invented.
fn load_surface(storage: &mut InMemoryStorage, dir: &Path, surface: &BTreeMap<String, usize>) {
    let mut names: Vec<&String> = surface.keys().collect();
    names.sort();
    for rel in names {
        let want = surface[rel];
        let path = dir.join(format!("{rel}.tsv"));
        let Ok(text) = fs::read_to_string(&path) else { continue };
        for (n, line) in text.lines().enumerate() {
            if line.is_empty() { continue; }
            let got = line.split('\t').count();
            if got != want {
                eprintln!(
                    "REFUSED: {} line {} holds {got} columns, but the contract declares {rel} with {want}",
                    path.display(),
                    n + 1
                );
                std::process::exit(2);
            }
        }
        // An empty file still registers: "nothing stated about this relation" has to
        // mean empty, not "unbound", or a rule reading it would answer from elsewhere.
        storage
            .load_facts(rel, &vec![FactColumn::Symbol; want], text.as_bytes())
            .unwrap_or_else(|e| {
                eprintln!("REFUSED: cannot load {rel}: {e}");
                std::process::exit(2);
            });
    }
}

/// Fact files sitting in the directory whose relation no contract declares. Rows
/// for them exist — an earlier extraction wrote them — but nothing here ratified
/// the family, so evaluating over them would be answering a question nobody asked
/// about this repo. They are named rather than trusted, and a question referring
/// to one is refused above as a stray reference.
fn undeclared_fact_files(dir: &Path, surface: &BTreeMap<String, usize>) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<String> = vec![];
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("tsv") { continue; }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(|s| s.to_string()) else { continue };
        if surface.contains_key(&stem) { continue; }
        let rows = fs::read_to_string(&path)
            .map(|t| t.lines().filter(|l| !l.is_empty()).count())
            .unwrap_or(0);
        if rows > 0 { out.push(format!("{stem} ({rows} row(s))")); }
    }
    out.sort();
    out
}

/// Every predicate the program touches that nothing declares and nothing derives.
///
/// This has to be static. datafox answers a query over a relation nobody loaded
/// with zero rows and no diagnostic, so the failure is silent by construction: a
/// typo'd or unloaded name produces an empty answer that reads exactly like
/// "not entailed". Checking after evaluation cannot see it either, so the walk
/// happens before anything runs. Negation is one case among them, not a special
/// one — it was the only case guarded before, which is why a positive reference
/// to `govern` derived nothing while the lint stayed quiet.
/// Predicates the engine itself understands, taken from datafox 0.9's prelude and
/// its aggregates: `count(A)` in a body is a builtin call, not a relation someone
/// forgot to declare. Listing them here keeps the reference check aimed at facts
/// instead of at arithmetic — an unknown *relation* must still refuse loudly, which
/// is the whole reason this check exists.
const ENGINE_PREDICATES: &[&str] = &[
    "!=", "<", "<=", "=", ">", ">=",
    "after", "before", "contains", "endsWith", "matchesRegex", "notContains",
    "notEndsWith", "notMatchesRegex", "notStartsWith", "startsWith",
    "eq", "gt", "gte", "lt", "lte",
    "count", "max", "min", "sum",
];

fn stray_references(
    program: &datafox::Program,
    surface: &BTreeMap<String, usize>,
) -> Vec<(String, bool, Option<usize>)> {
    let mut derived: BTreeSet<String> = BTreeSet::new();
    for rule in &program.rules {
        derived.insert(rule.head.predicate.clone());
    }
    for fact in &program.facts {
        derived.insert(fact.predicate.clone());
    }
    let mut out: Vec<(String, bool, Option<usize>)> = vec![];
    let mut note = |name: String, negated: bool, arity: Option<usize>| {
        if !out.iter().any(|(n, _, _)| *n == name) {
            out.push((name, negated, arity));
        }
    };
    for rule in &program.rules {
        for clause in &rule.body {
            match clause {
                datafox::Clause::Atom(atom) => {
                    if !derived.contains(&atom.predicate)
                        && !surface.contains_key(&atom.predicate)
                        && !ENGINE_PREDICATES.contains(&atom.predicate.as_str())
                    {
                        note(atom.predicate.clone(), false, Some(atom.args.len()));
                    } else if let Some(want) = surface.get(&atom.predicate) {
                        if *want != atom.args.len() {
                            note(atom.predicate.clone(), false, Some(atom.args.len()));
                        }
                    }
                }
                datafox::Clause::Negated(atom) => {
                    if !derived.contains(&atom.predicate)
                        && !surface.contains_key(&atom.predicate)
                        && !ENGINE_PREDICATES.contains(&atom.predicate.as_str())
                    {
                        note(atom.predicate.clone(), true, Some(atom.args.len()));
                    } else if let Some(want) = surface.get(&atom.predicate) {
                        if *want != atom.args.len() {
                            note(atom.predicate.clone(), true, Some(atom.args.len()));
                        }
                    }
                }
                datafox::Clause::Builtin { .. } => {}
            }
        }
    }
    for query in &program.queries {
        for clause in query.clauses() {
            let atom = match clause {
                datafox::Clause::Atom(a) | datafox::Clause::Negated(a) => a,
                datafox::Clause::Builtin { .. } => continue,
            };
            if !derived.contains(&atom.predicate) && !surface.contains_key(&atom.predicate) {
                note(atom.predicate.clone(), false, Some(atom.args.len()));
            } else if let Some(want) = surface.get(&atom.predicate) {
                if *want != atom.args.len() {
                    note(atom.predicate.clone(), false, Some(atom.args.len()));
                }
            }
        }
    }
    out
}

fn fact_rows(dir: &Path, name: &str) -> Vec<[String; 2]> {
    let Ok(text) = std::fs::read_to_string(dir.join(format!("{name}.tsv"))) else {
        return vec![];
    };
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut c = l.splitn(2, '\t');
            [
                c.next().unwrap_or("").to_string(),
                c.next().unwrap_or("").to_string(),
            ]
        })
        .collect()
}

/// A required binding: absent means the question was not fully asked, which is
/// a refusal rather than an empty answer. "Not stated" and "not asked" are
/// different failures and only one of them deserves an empty result.
/// The reader a declaration names, or nothing when none does. The name a question is
/// asked by and the thing that answers it are allowed to differ, because a contract may
/// prefer to call a question what it finds out rather than what reads it.
/// Everything a caller could have asked instead: what the contracts here declare,
/// joined with the readers this build carries. Listing only one of the two is how a
/// refusal comes to describe a smaller tool than the one that answered — the declared
/// questions were the majority and the list never mentioned them.
fn answerable_names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = vec![];
    for (file, doc) in contract_docs(root) {
        let Some(queries) = doc.as_mapping()
            .and_then(|m| m.get(serde_norway::Value::String("queries".into())))
            .and_then(|q| q.as_mapping())
        else { continue };
        for (k, _) in queries {
            if let Some(n) = k.as_str() {
                if !names.iter().any(|seen| seen == n) { names.push(n.to_string()); }
            }
        }
        let _ = file;
    }
    for r in CODE_DRIVERS {
        if !names.iter().any(|seen| seen == r) { names.push((*r).to_string()); }
    }
    names.sort();
    names
}

fn declared_reader(root: &Path, name: &str) -> Option<String> {
    let (_file, decl) = declaration_for(root, name)?;
    decl.as_mapping()?
        .get(serde_norway::Value::String("reader".into()))
        .and_then(|v| v.as_str()).map(str::to_string)
}

/// What a declaration asks for before a reader runs. A narrowing binding is the one
/// thing that may be absent, because absence narrows rather than hides an answer; the
/// rest must be present, since a question asked without them is a refusal, not a blank.
fn declared_required_bindings(root: &Path, name: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let Some((_file, decl)) = declaration_for(root, name) else { return out };
    let Some(bmap) = decl.as_mapping()
        .and_then(|m| m.get(serde_norway::Value::String("bindings".into())))
        .and_then(|v| v.as_mapping())
    else { return out };
    for (k, v) in bmap {
        let Some(bname) = k.as_str() else { continue };
        let kind = v.as_mapping()
            .and_then(|m| m.get(serde_norway::Value::String("kind".into())))
            .and_then(|v| v.as_str()).unwrap_or("required");
        if kind != "narrowing" {
            out.push(bname.to_string());
        }
    }
    out
}

fn binding(b: &std::collections::BTreeMap<String, String>, name: &str) -> String {
    match b.get(name) {
        Some(v) => v.clone(),
        None => {
            eprintln!("template needs a '{name}' binding (pass --arg {name}=…)");
            std::process::exit(2);
        }
    }
}

/// An optional binding: absent narrows nothing.
fn optional_binding(b: &std::collections::BTreeMap<String, String>, name: &str) -> String {
    b.get(name).cloned().unwrap_or_default()
}

/// Answer one predicate with caller values bound in named positions. A value enters
/// as a constant term in the evaluator's own query, never as text spliced into query
/// source: escaping belongs to one parser, and this layer refuses whenever the
/// question asked might not be the question answered. Positions are one-based, the
/// way a person counts columns rather than the way an array does.
fn bound_answers<S: datafox::FactStore + ?Sized>(
    client: &DatafoxClient<'_, S>,
    pred: &str,
    arity: usize,
    binds: &[(usize, &str)],
) -> Vec<Vec<String>> {
    let mut args: Vec<Term> = vec![];
    for i in 1..=arity {
        match binds.iter().find(|(pos, _)| *pos == i) {
            Some((_, value)) => args.push(Term::constant(Value::string(*value))),
            None => args.push(Term::variable(format!("c{}", i)).expect("variable name")),
        }
    }
    let atom = Atom::new(pred, args).unwrap_or_else(|e| {
        eprintln!("REFUSED: cannot build the query for '{pred}': {e}");
        std::process::exit(2);
    });
    let answers = client.eval(&Query::single(atom)).unwrap_or_else(|e| {
        eprintln!("REFUSED: cannot evaluate '{pred}': {e}");
        std::process::exit(2);
    });
    let mut out: Vec<Vec<String>> = vec![];
    for answer in answers {
        let mut vals: Vec<String> = vec![];
        for i in 1..=arity {
            let name = format!("c{i}");
            // A position we pinned ourselves is known without asking: the engine keeps
            // what we supplied rather than echoing it back, so reading every column from
            // the answer alone would leave holes exactly where the question was aimed.
            if let Some((_, value)) = binds.iter().find(|(pos, _)| *pos == i) {
                vals.push((*value).to_string());
                continue;
            }
            let text = match answer.lookup(&name) {
                Some(val) => match val.as_str() {
                    Some(text) => text.to_string(),
                    None => val.to_string().trim_matches('"').to_string(),
                },
                None => String::new(),
            };
            vals.push(text);
        }
        out.push(vals);
    }
    out.sort();
    out.dedup();
    out
}

/// Every contract under a repo's ontology directory, parsed once per process. Reading
/// the same file for each question, each gated vocabulary and each relation was three
/// reads of one document, which is fine until it is the slowest thing in the command.
fn contract_docs(root: &Path) -> &'static Vec<(String, serde_norway::Value)> {
    static DOCS: std::sync::OnceLock<Vec<(String, serde_norway::Value)>> = std::sync::OnceLock::new();
    DOCS.get_or_init(|| {
        let mut out: Vec<(String, serde_norway::Value)> = vec![];
        let Ok(entries) = std::fs::read_dir(root.join("ontology")) else { return out };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("yaml") { continue; }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Ok(doc) = serde_norway::from_str::<serde_norway::Value>(&text) else { continue };
            out.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), doc));
        }
        out
    })
}

/// The declaration one question is described by, read from whichever contract states
/// it. Availability and meaning arrive together, so nothing here has to guess whether
/// a name it happens to recognise is a name this repo is allowed to ask.
fn declaration_for(root: &Path, name: &str) -> Option<(String, serde_norway::Value)> {
    for (file, doc) in contract_docs(root) {
        let Some(queries) = doc.as_mapping().and_then(|m| m.get(serde_norway::Value::String("queries".into()))) else { continue };
        if let Some(decl) = queries.as_mapping().and_then(|q| q.get(serde_norway::Value::String(name.into()))) {
            return Some((file.clone(), decl.clone()));
        }
    }
    None
}

/// The values one emitted key ratifies, wherever a contract declares it. Reading
/// vocabularies off the contract rather than out of a literal list beside the code
/// means a newly ratified value changes what may be asked without a rebuild.
fn emit_vocabulary(root: &Path, key: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (_file, doc) in contract_docs(root) {
        let Some(relations) = doc.as_mapping().and_then(|m| m.get(serde_norway::Value::String("relations".into()))) else { continue };
        let Some(rmap) = relations.as_mapping() else { continue };
        for (_rel, spec) in rmap {
            let Some(vocab) = spec.as_mapping().and_then(|s| s.get(serde_norway::Value::String("emit".into())))
                .and_then(|e| e.as_mapping()).and_then(|e| e.get(serde_norway::Value::String("vocabulary".into()))) else { continue };
            if let Some(vals) = vocab.as_mapping().and_then(|v| v.get(serde_norway::Value::String(key.into()))).and_then(|v| v.as_sequence()) {
                for val in vals {
                    if let Some(s) = val.as_str() { out.push(s.to_string()); }
                }
            }
        }
    }
    out
}

/// Answer one question entirely from its declaration. Returns false when nothing is
/// declared for it, or when it names a reader: interpreting timestamps against a
/// caller's clock is computation, not something a data contract can state.
/// Labels shown beside a gated binding's declared vocabularies when a value is not
/// among them. They name the groups the contract lists, in that order, so the sentence
/// reads like the declaration instead of an unordered bag of permitted strings.
fn vocab_labels(groups: &[(String, Vec<String>)]) -> Vec<String> {
    groups.iter().map(|(name, values)| format!("{name}: {}", values.join(", "))).collect()
}

fn answer_declared<S>(
    name: &str,
    root: &Path,
    binds: &std::collections::BTreeMap<String, String>,
    client: &DatafoxClient<'_, S>,
    surface: &BTreeMap<String, usize>,
    derived: &BTreeMap<String, usize>,
) -> bool
where
    S: datafox::FactStore + ?Sized,
{
    let Some((_file, decl)) = declaration_for(root, name) else { return false };
    let Some(map) = decl.as_mapping() else { return false };
    let field = |k: &str| map.get(serde_norway::Value::String(k.into())).cloned();
    let text = |k: &str| field(k).and_then(|v| v.as_str().map(str::to_string));
    // A question a contract backs with a reader is answered by code this binary
    // implements, but the contract still owns what it accepts: the bindings are checked
    // here, so a half-asked question fails the same way whichever path answers it, and a
    // reader nobody implements refuses by name rather than as an unknown question.
    let backing = text("backing").unwrap_or_default();
    if backing == "reader" {
        let reader = match text("reader") {
            Some(r) => r,
            None => {
                eprintln!("REFUSED: '{name}' declares backing reader but no `reader` naming what backs it");
                std::process::exit(2);
            }
        };
        // A contract may name its reader after what it finds out rather than after the
        // code that reads it, so the question's own name counts as implemented too; what
        // is refused is a reader nobody here has, named however it is spelled.
        if !CODE_DRIVERS.contains(&reader.as_str()) && !CODE_DRIVERS.contains(&name) {
            eprintln!(
                "REFUSED: '{name}' is backed by reader '{reader}', which this build does not implement — implemented here: {}",
                CODE_DRIVERS.join(", ")
            );
            std::process::exit(2);
        }
        for required in declared_required_bindings(&root, name) {
            let _ = binding(binds, &required);
        }
        return false;
    }
    if backing != "predicate" {
        eprintln!(
            "REFUSED: '{name}' declares backing '{backing}', which is neither predicate nor reader"
        );
        std::process::exit(2);
    }
    let from = match text("from") {
        Some(f) => f,
        None => {
            eprintln!("REFUSED: '{name}' declares backing predicate but no `from` relation");
            std::process::exit(2);
        }
    };
    let arity = match surface.get(&from).or_else(|| derived.get(&from)) {
        Some(a) => *a,
        None => {
            eprintln!(
                "REFUSED: '{name}' rides on relation '{from}', which no contract here declares — known relations: {}",
                surface.keys().cloned().collect::<Vec<_>>().join(", ")
            );
            std::process::exit(2);
        }
    };

    // What the question accepts, in the order it declares it, so the first thing wrong
    // is the first thing named rather than whichever key hashed first.
    let mut binding_maps: Vec<(String, Option<serde_norway::Value>)> = vec![];
    if let Some(bmap) = field("bindings") {
        if let Some(pairs) = bmap.as_mapping() {
            for (k, v) in pairs {
                binding_maps.push((k.as_str().unwrap_or("?").to_string(), Some(v.clone())));
            }
        }
    }
    for given in binds.keys() {
        if !binding_maps.iter().any(|(n, _)| n == given) {
            eprintln!(
                "REFUSED: binding '{given}' is not accepted by '{name}' (accepted: {})",
                binding_maps.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
            );
            std::process::exit(2);
        }
    }

    // One list of candidate column choices per declared binding.
    let mut options: Vec<Vec<(usize, String)>> = vec![];
    for (bname, bval) in &binding_maps {
        let Some(value) = binds.get(bname) else {
            eprintln!("REFUSED: '{name}' needs '{bname}'");
            std::process::exit(2);
        };
        let kind = bval.as_ref().and_then(|v| v.as_mapping())
            .and_then(|m| m.get(serde_norway::Value::String("kind".into()))).and_then(|t| t.as_str()).unwrap_or("required");
        let matches: Vec<usize> = bval.as_ref().and_then(|v| v.as_mapping())
            .and_then(|m| m.get(serde_norway::Value::String("matches".into())))
            .and_then(|seq| seq.as_sequence().cloned()).unwrap_or_default()
            .iter().filter_map(|p| p.as_i64().map(|i| i as usize)).collect();
        if kind == "vocabulary" {
            let label = bval.as_ref().and_then(|v| v.as_mapping())
                .and_then(|m| m.get(serde_norway::Value::String("label".into()))).and_then(|v| v.as_str()).unwrap_or("value");
            let mut groups: Vec<(String, Vec<String>)> = vec![];
            if let Some(seq) = bval.as_ref().and_then(|v| v.as_mapping())
                .and_then(|m| m.get(serde_norway::Value::String("vocabularies".into())))
                .and_then(|q| q.as_sequence().cloned())
            {
                for group in &seq {
                    let name = group.as_mapping().and_then(|g| g.get(serde_norway::Value::String("name".into())))
                        .and_then(|n| n.as_str()).unwrap_or("values").to_string();
                    let keys = group.as_mapping().and_then(|g| g.get(serde_norway::Value::String("keys".into())))
                        .and_then(|ks| ks.as_sequence().cloned()).unwrap_or_default();
                    let values: Vec<String> = keys.iter().filter_map(|k| k.as_str())
                        .flat_map(|key| emit_vocabulary(root, key)).collect();
                    groups.push((name, values));
                }
            }
            let admitted: Vec<String> = groups.iter().flat_map(|(_, v)| v.clone()).collect();
            if !admitted.contains(value) {
                // Grouped and named as the declaration orders them, so the refusal reads
            // like the contract rather than like an unordered set of strings.
            let listed = vocab_labels(&groups).join(", ");
                eprintln!("unknown {label} '{value}' — declared vocabularies are {listed}");
                std::process::exit(2);
            }
        }
        // Several columns is an *or*: the value is compared against each in turn and
        // the answers joined, because asking by descriptor id and asking by asset path
        // are two ways of asking one question, not a single row that must satisfy both.
        if matches.is_empty() {
            options.push(vec![(1usize, value.clone())]);
        } else {
            let mut opts: Vec<(usize, String)> = vec![];
            for pos in matches {
                if pos < 1 || pos > arity {
                    eprintln!("REFUSED: '{name}' matches '{bname}' on column {pos}, but '{from}' has {arity}");
                    std::process::exit(2);
                }
                opts.push((pos, value.clone()));
            }
            options.push(opts);
        }
    }

    // Every combination of choices is asked in turn and the results pooled: with one
    // gated binding — every question here — that is one query per way of matching.
    let mut rows: Vec<Vec<String>> = vec![];
    let mut combos: Vec<Vec<usize>> = {
        let sizes: Vec<usize> = options.iter().map(|o| o.len()).collect();
        let total: usize = sizes.iter().product::<usize>().max(if sizes.is_empty() { 1 } else { 0 });
        (0..total.max(1))
            .map(|n| {
                let mut idx = vec![0usize; sizes.len()];
                let mut rest = n;
                for i in (0..sizes.len()).rev() {
                    idx[i] = rest % sizes[i];
                    rest /= sizes[i];
                }
                idx
            })
            .collect()
    };
    if options.is_empty() {
        combos.push(vec![]);
    }
    for combo in combos {
        let mut positions: Vec<(usize, &str)> = vec![];
        for (i, opts) in options.iter().enumerate() {
            if let Some((pos, val)) = opts.get(combo[i]) {
                positions.push((*pos, val.as_str()));
            }
        }
        rows.extend(bound_answers(client, &from, arity, &positions));
    }
    rows.sort();
    rows.dedup();
    let project: Vec<usize> = field("project").and_then(|p| p.as_sequence().cloned()).unwrap_or_default()
        .iter().filter_map(|c| c.as_i64().map(|i| i as usize)).collect();
    for col in &project {
        if *col < 1 || *col > arity {
            eprintln!("REFUSED: '{name}' projects onto column {col}, but '{from}' has {arity}");
            std::process::exit(2);
        }
    }
    let format = text("format");
    // Whether an answer may name the thing asked about. Reach really does entail it when
    // knowledge forms a cycle, so the closure stays faithful and the *question* decides
    // whether reaching itself is part of what was asked — declared beside the rest of
    // it, so anyone reading the contract can see the ruling was made on purpose.
    let exclude_self = field("exclude_self").and_then(|v| v.as_bool()).unwrap_or(false);
    let asked: Vec<&str> = binds.values().map(|v| v.as_str()).collect();
    let mut lines: BTreeSet<String> = BTreeSet::new();
    for row in &rows {
        let rendered = match (&format, project.is_empty()) {
            (Some(fmt), _) => {
                let mut line = fmt.clone();
                for c in 1..=arity {
                    let placeholder = format!("{{{c}}}");
                    if line.contains(&placeholder) {
                        line = line.replace(&placeholder, row.get(c - 1).cloned().unwrap_or_default().as_str());
                    }
                }
                line
            }
            (_, true) => row.join("\t"),
            (_, false) => project.iter().map(|c| row.get(c - 1).cloned().unwrap_or_default()).collect::<Vec<_>>().join("\t"),
        };
        if exclude_self {
            // Only a row made entirely of what the caller already named is dropped: a
            // line carrying anything else is an answer even when one column repeats.
            let cols: Vec<String> = match &format {
                Some(_) => (1..=arity).map(|c| row.get(c - 1).cloned().unwrap_or_default()).collect(),
                None => {
                    let idx: Vec<usize> = if project.is_empty() { (1..=arity).collect() } else { project.clone() };
                    idx.iter().map(|c| row.get(c - 1).cloned().unwrap_or_default()).collect()
                }
            };
            if !cols.is_empty() && cols.iter().all(|v| asked.contains(&v.as_str())) {
                continue;
            }
        }
        lines.insert(rendered);
    }
    if lines.is_empty() {
        if text("on_empty").as_deref() == Some("refuse") {
            let message = text("empty_message").unwrap_or_else(|| format!("no answer for '{name}'"));
            let want = binds.values().next().cloned().unwrap_or_default();
            eprintln!("REFUSED: {}", message.replace("{value}", &want));
            std::process::exit(2);
        }
        return true;
    }
    for line in &lines {
        emit!("{line}");
    }
    true
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut pos: Vec<String> = vec![];
    let mut q_name: Option<String> = None;
    // Named bindings. `--arg` is repeatable and takes `name=value`; a bare
    // value is refused, because with more than one binding a value without a
    // name is ambiguous and guessing which binding it meant is how a question
    // starts answering something other than what was asked.
    let mut q_binds: std::collections::BTreeMap<String, String> = Default::default();
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--q" => {
                i += 1;
                q_name = Some(argv[i].clone());
            }
            "--arg" => {
                i += 1;
                let pair = argv[i].clone();
                match pair.split_once('=') {
                    Some((n, v)) => {
                        q_binds.insert(n.trim().to_string(), v.to_string());
                    }
                    None => {
                        eprintln!("--arg needs name=value (bindings are named now that a template can take more than one)");
                        std::process::exit(2);
                    }
                }
            }
            other => pos.push(other.to_string()),
        }
        i += 1;
    }
    let usage = "usage: sem-ask <facts-dir> [rules.dl] [--q TEMPLATE] [--arg NAME=VALUE]…";
    // No facts directory named is a mistake by the caller, and every other refusal in
    // this tool leaves the same way: stderr, exit 2, nothing on stdout.
    let Some(first) = pos.first() else {
        eprintln!("REFUSED: {usage}");
        std::process::exit(2);
    };
    let dir = Path::new(first);
    if !dir.is_dir() {
        eprintln!("facts directory '{}' not found — extract or install paths first", dir.display());
        std::process::exit(2);
    }
    // The rule program lives with the declarative artifacts, not with the working
    // directory: a default of "rules/questions.dl" resolved against cwd is exactly
    // the kind of path that survives a move by working and then stops working
    // somewhere else. A caller may also hand over one specific file, which is how
    // an experiment or a suite points at a program that is not the shipped one — so
    // the argument is taken as the program when it looks like one, and only walked
    // up to the artifacts otherwise. The artifacts root is what the rest of this
    // file works from, because the facts' declared shape sits beside the rules.
    // Naming a program does not name where the contract lives: someone experimenting
    // in /tmp hands over a file with no ontology beside it, and reading the declared
    // surface from that directory would refuse for want of facts nobody misplaced.
    // So a program beside the shipped rules sets the root, and any other takes the
    // usual resolution while still running the program it was given.
    let (artifacts, rules_file) = match pos.get(1) {
        Some(p) if p.ends_with(".dl") => {
            let file = std::path::PathBuf::from(p);
            let beside = file.parent().and_then(|d| d.parent()).map(|d| d.join("ontology"));
            let root = match beside {
                Some(o) if o.is_dir() => file
                    .parent()
                    .and_then(|d| d.parent())
                    .map(|d| d.to_path_buf())
                    .unwrap_or_default(),
                _ => artifacts_root(None),
            };
            (root, file)
        }
        _ => {
            let root = artifacts_root(None);
            let file = root.join("rules/questions.dl");
            (root, file)
        }
    };
    let program_src = std::fs::read_to_string(&rules_file)
        .unwrap_or_else(|e| {
            eprintln!("REFUSED: cannot read rules {}: {e}", rules_file.display());
            std::process::exit(2);
        });
    let surface = declared_surface(&artifacts);
    if surface.is_empty() {
        eprintln!(
            "REFUSED: no relation declared under {} — a question needs a fact surface to answer over",
            artifacts.join("ontology").display()
        );
        std::process::exit(2);
    }
    let program = parse_program(&program_src)
        .unwrap_or_else(|e| {
            eprintln!("REFUSED: rule program {} does not parse: {e}", rules_file.display());
            std::process::exit(2);
        });
    // Silence check before anything runs: every predicate the program touches must
    // be one a contract declares or the program itself derives, at the arity it
    // declares. An unknown name would otherwise answer empty, which reads as
    // "not entailed" rather than "this program names something that does not exist".
    let strays = stray_references(&program, &surface);
    if !strays.is_empty() {
        let mut names: Vec<&String> = surface.keys().collect();
        names.sort();
        let declared_list: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        let declared_list = declared_list.join(", ");
        for (name, negated, arity) in &strays {
            let polarity = if *negated { "negates" } else { "references" };
            let (detail_text, declared_list_arg) = match (arity, surface.get(name)) {
                (Some(got), Some(want)) => (format!(" at {got} columns, where the contract declares {want}"), String::new()),
                _ => (String::new(), format!("; declared relations are {declared_list}")),
            };
            eprintln!("REFUSED: rule program {polarity} '{name}'{detail_text} — no contract derives it{declared_list_arg}");
        }
        std::process::exit(2);
    }
    let mut storage = InMemoryStorage::new();
    load_surface(&mut storage, dir, &surface);
    // Named, not swallowed: a family extracted once and unratified since still sits
    // on disk, and silence would let a reader assume it counted for something.
    for extra in undeclared_fact_files(dir, &surface) {
        eprintln!("NOTE: fact rows for '{extra}', which no contract here declares — excluded from every answer");
    }

    let derived = evaluate(&program, &storage, None).expect("evaluate failed");
    let layered = Layered::new(&storage, &derived);
    let client = DatafoxClient::new(DatafoxConfig::new(&layered)).expect("client init failed");

    // Every relation the program derives, at the arity its own rules give it. There
    // is no list of queries here: a rule that derives something makes it answerable,
    // and a template narrowing it is a declaration's business, not this file's. Rows
    // carry every column rather than being flattened through two variables, because
    // a question over a four-column relation was otherwise unrepresentable.
    let mut derived_arities: BTreeMap<String, usize> = BTreeMap::new();
    for rule in &program.rules {
        let arity = rule.head.args.len();
        derived_arities
            .entry(rule.head.predicate.clone())
            .and_modify(|a| {
                if *a != arity {
                    eprintln!("REFUSED: rule program derives '{}' at both {a} and {arity} columns", rule.head.predicate);
                    std::process::exit(2);
                }
            })
            .or_insert(arity);
    }
    let mut names: Vec<&String> = derived_arities.keys().collect();
    names.sort();
    let mut rows: BTreeSet<(String, Vec<String>)> = BTreeSet::new();
    for name in names {
        let arity = derived_arities[name];
        let vars: Vec<Term> = (0..arity)
            .map(|i| Term::variable(format!("c{i}")).expect("variable name"))
            .collect();
        let atom = Atom::new(name.clone(), vars).expect("predicate name");
        let answers = client
            .eval(&Query::single(atom))
            .unwrap_or_else(|e| {
                eprintln!("REFUSED: cannot evaluate derived '{name}': {e}");
                std::process::exit(2);
            });
        for answer in answers {
            let mut vals: Vec<String> = vec![];
            for i in 0..arity {
                let v = format!("c{i}");
                let text = match answer.lookup(&v) {
                    Some(val) => match val.as_str() {
                        Some(s) => s.to_string(),
                        None => val.to_string().trim_matches('"').to_string(),
                    },
                    None => String::new(),
                };
                vals.push(text);
            }
            rows.insert((name.clone(), vals));
        }
    }

    // A question whose meaning a contract states is answered from that statement:
    // bindings become constants, columns come from the declaration, and nothing here
    // keeps a private table that could disagree with the contract beside it.
    if let Some(name) = q_name.as_deref() {
        if answer_declared(name, &artifacts_root(None), &q_binds, &client, &surface, &derived_arities) {
            return;
        }
    }

    match q_name.as_deref() {
        None => {
            // Nothing asked: every relation the program derives, at its own arity.
            for (pred, vals) in &rows {
                let mut line = pred.clone();
                for v in vals {
                    line.push('\t');
                    line.push_str(v);
                }
                emit!("{line}");
            }
        }
        Some(name) => {
            // Availability was settled above: anything a contract declares is answered
            // from its declaration. What is left is the code this binary implements
            // itself, which runs only where a contract has claimed the name.
            // Which reader answers, which is not always the name asked: a contract may
            // name a question after what it answers rather than after the code that
            // reads for it, and the declaration is where that choice is written down.
            let declared_id = declared_reader(&artifacts_root(None), name);
            let reader = match (&declared_id, name) {
                (Some(id), _) if CODE_DRIVERS.contains(&id.as_str()) => id.clone(),
                (_, asked) => asked.to_string(),
            };
            if !CODE_DRIVERS.contains(&reader.as_str()) {
                eprintln!("unknown template '{name}' (have: {})", answerable_names(&artifacts_root(None)).join(", "));
                std::process::exit(2);
            }
            // The one binding every code-backed question here narrows on.
            let target = optional_binding(&q_binds, "target");
            let required = {
                let stated = declared_required_bindings(&artifacts_root(None), name);
                if stated.is_empty() { required_binding(&reader).map(str::to_string) } else { stated.into_iter().next() }
            };
            match required {
                Some(binding_name) => { let _ = binding(&q_binds, &binding_name); }
                None if !q_binds.is_empty() => {
                    eprintln!("template '{name}' takes no bindings — it answers about the collection as a whole");
                    std::process::exit(2);
                }
                None => {}
            }
            let mut out: BTreeSet<String> = BTreeSet::new();
            match reader.as_str() {
                "health" => {
                    let as_of_src = binding(&q_binds, "as-of");
                    let as_of = okf::date::DateTime::parse_rfc3339(&as_of_src).unwrap_or_else(|| {
                        eprintln!("unusable as-of '{as_of_src}' — accepted forms: 2026-12-21 or 2026-12-21T00:00:00Z");
                        std::process::exit(2);
                    });
                    for r in fact_rows(dir, "stale_after") {
                        match okf::date::DateTime::parse_rfc3339(&r[1]) {
                            Some(dt) if as_of >= dt => {
                                out.insert(format!("STALE\t{}\t{}\tpast-due", r[0], r[1]));
                            }
                            Some(_) => {}
                            None => {
                                out.insert(format!("STALE\t{}\t{}\tinvalid-value", r[0], r[1]));
                            }
                        }
                    }
                }
                "makers-of" | "steps-of" => {
                    // content-family views over ratified content patterns
                    let fam = if name == "makers-of" { "gear_maker" } else { "procedure_step" };
                    for r in fact_rows(dir, fam) {
                        if r[0] == target {
                            let tail: Vec<String> = r.iter().skip(1).take(2).cloned().collect();
                            out.insert(tail.join("\t"));
                        }
                    }
                }
                "nodes-of" => {
                    // ratified domain family: plot-node roster entries (roster-v1)
                    for r in fact_rows(dir, "plot_node") {
                        if r[0] == target {
                            let tail: Vec<String> = r.iter().skip(1).take(2).cloned().collect();
                            out.insert(tail.join("\t"));
                        }
                    }
                }
                "sections-of" | "section" => {
                    // section-v1 (document_section): a heading and the text under
                    // it. Seven columns, so this reads raw TSV lines the way roll
                    // does. The text rides in the row, already escaped, which is
                    // why a slice needs no path to the bundle: the answer comes
                    // from the facts, not from re-reading the file.
                    // `name` is required for a slice, and only for a slice. An
                    // absent name there would return every section of the file,
                    // which is the whole document — the one thing this template
                    // exists to avoid. sections-of lists spans, so it narrows on
                    // target alone.
                    let want = if name == "section" { binding(&q_binds, "name") } else { String::new() };
                    if let Ok(text) = std::fs::read_to_string(dir.join("document_section.tsv")) {
                        for line in text.lines().filter(|l| !l.is_empty()) {
                            let f: Vec<&str> = line.split('\t').collect();
                            if f.len() < 7 || f[0] != target {
                                continue;
                            }
                            if name == "sections-of" {
                                out.insert(format!("{}\t{}\t{}-{}\t{}B", f[1], f[2], f[3], f[4], f[5]));
                            } else if want == f[2] {
                                let mut decoded = String::new();
                                let mut it = f[6].chars();
                                while let Some(c) = it.next() {
                                    if c != '\\' {
                                        decoded.push(c);
                                        continue;
                                    }
                                    match it.next() {
                                        Some('n') => decoded.push('\n'),
                                        Some('t') => decoded.push('\t'),
                                        Some('\\') => decoded.push('\\'),
                                        Some(other) => {
                                            decoded.push('\\');
                                            decoded.push(other);
                                        }
                                        None => decoded.push('\\'),
                                    }
                                }
                                out.insert(decoded);
                            }
                        }
                    }
                }
                "limits-of" => {
                    // declared permissions (limits-v1). limit.tsv carries four
                    // columns (concept_id, actor, subject, max), so this reads
                    // raw TSV lines the way carries-adjective does rather than
                    // the two-column fact_rows helper.
                    if let Ok(text) = std::fs::read_to_string(dir.join("limit.tsv")) {
                        for line in text.lines().filter(|l| !l.is_empty()) {
                            let f: Vec<&str> = line.split('\t').collect();
                            if f.len() >= 4 && f[0] == target {
                                out.insert(format!("{}\t{}\t{}", f[1], f[2], f[3]));
                            }
                        }
                    }
                }
                "roll" => {
                    // connection-roll-v1: the d6 table a connection carries.
                    // Five columns, so this reads raw TSV lines the way
                    // limits-of does rather than the two-column helper.
                    //
                    // The only template with optional bindings, and the reason
                    // bindings are named: target alone gives the whole table,
                    // and connection/result narrow it to a single roll. Absent
                    // narrows nothing; it never means "empty".
                    let want_conn = optional_binding(&q_binds, "connection");
                    let want_result = optional_binding(&q_binds, "result");
                    if let Ok(text) = std::fs::read_to_string(dir.join("connection_roll.tsv")) {
                        for line in text.lines().filter(|l| !l.is_empty()) {
                            let f: Vec<&str> = line.split('\t').collect();
                            if f.len() < 5 || f[0] != target {
                                continue;
                            }
                            if !want_conn.is_empty() && !f[1].eq_ignore_ascii_case(&want_conn) {
                                continue;
                            }
                            if !want_result.is_empty() && f[2] != want_result {
                                continue;
                            }
                            out.insert(format!("{}\t{}\t{}\t{}", f[1], f[2], f[3], f[4]));
                        }
                    }
                }
                "carries-adjective" => {
                    // reverse query: which instances carry this adjective (adjectives-v1).
                    // node_adjective carries three logical columns, so this family
                    // reads raw TSV lines instead of the two-column fact_rows helper.
                    let want = binding(&q_binds, "adjective");
                    if let Ok(text) = std::fs::read_to_string(dir.join("node_adjective.tsv")) {
                        for line in text.lines().filter(|l| !l.is_empty()) {
                            let f: Vec<&str> = line.split('\t').collect();
                            if f.len() >= 3 && f[2].eq_ignore_ascii_case(&want) {
                                out.insert(format!("{}\t{}", f[0], f[1]));
                            }
                        }
                    }
                }
                other => {
                    // A name nothing declares and this build does not implement: say so
                    // by listing what it does have, rather than answering with nothing.
                    eprintln!("unknown template '{other}' (have: {})", answerable_names(&artifacts_root(None)).join(", "));
                    std::process::exit(2);
                }
            }
            for o in &out {
                emit!("{o}");
            }
        }
    }
}

/// The questions this binary implements itself, without a declaration behind them.
/// Availability comes from contracts, so these refuse until one claims the name, and
/// the front door reports the list wherever no contract does. They stay because moving
/// them into a domain contract needs somewhere for that contract to live — a decision
/// of its own, not part of making the generic path generic.
/// Questions answered by reading files directly rather than from a declaration: the
/// eight domain-shaped drivers above, plus `health`, whose comparison of a declared
/// staleness against a caller's clock is computation no contract can state.
const CODE_DRIVERS: [&str; 9] = [
    "makers-of", "steps-of", "nodes-of", "carries-adjective", "limits-of", "roll",
    "sections-of", "section", "health",
];

fn required_binding(template: &str) -> Option<&'static str> {
    match template {
        "health" => Some("as-of"),
        "carries-adjective" => Some("adjective"),
        _ => Some("target"),
    }
}
