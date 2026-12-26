//! PROTOTYPE spike — datafox-embedded deductive answers over extracted facts. Throwaway.
use datafox::{
    DatafoxClient, DatafoxConfig, FactColumn, InMemoryStorage, Layered, evaluate, parse_program,
};
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path};



/// Arity lint (spike #1 consequence): a negated atom whose relation is not
/// loaded — or loaded at a different arity — evaluates vacuously in datafox.
/// Fail loudly instead. Comment-hidden atoms are a known blind spot.
const LOADED_ARITY: [(&str, usize); 6] = [("concept", 5), ("conceptid", 1), ("edge", 2), ("supersede", 2), ("file_link", 2), ("govern", 2)];

fn strip_comments(src: &str) -> String {
    // datafox comments run from % to end of line. Our restricted grammar has
    // no string literals in program text, so cutting at the first % per line
    // cannot misfire. Linting only executable text: a commented-out atom
    // never evaluates, so flagging it would reject valid programs.
    src.lines()
        .map(|l| match l.find('%') {
            Some(i) => &l[..i],
            None => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn lint_negations(program: &str) {
    let bytes = program.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'!' && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_') {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let name = &program[start..j];
            if j < bytes.len() && bytes[j] == b'(' {
                let (mut depth, mut commas, mut k) = (0i32, 0usize, j);
                while k < bytes.len() {
                    match bytes[k] {
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        b',' if depth == 1 => commas += 1,
                        _ => {}
                    }
                    k += 1;
                }
                let arity = commas + 1;
                match LOADED_ARITY.iter().find(|(n, _)| *n == name) {
                    Some((_, a)) if *a != arity => {
                        eprintln!("LINT: negated atom {name}/{arity} mismatches loaded arity {a} — would evaluate vacuously");
                        std::process::exit(2);
                    }
                    Some(_) => {}
                    None => {
                        eprintln!("LINT: negated atom {name} references a relation neither loaded nor derived here — vacuous-negation hazard");
                        std::process::exit(2);
                    }
                }
            }
        }
        i += 1;
    }
}

fn load(storage: &mut InMemoryStorage, dir: &Path, rel: &str, cols: usize) {
    let p = dir.join(format!("{rel}.tsv"));
    let Ok(bytes) = fs::read(&p) else { return };
    if bytes.is_empty() {
        return;
    }
    storage
        .load_facts(rel, &vec![FactColumn::Symbol; cols], &bytes)
        .expect("fact load failed");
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
    let dir = Path::new(pos.first().expect(usage));
    if !dir.is_dir() {
        eprintln!("facts directory '{}' not found — extract or install paths first", dir.display());
        std::process::exit(2);
    }
    let rules_path = pos
        .get(1)
        .cloned()
        // The rule program lives with the declarative artifacts, not with the
        // working directory. `sem ask` passes it explicitly; a direct call here
        // resolves it the same way `sem` does, by walking up from the binary to
        // the repo that owns assets/knowledge-semantic. Mirrored logic, because
        // the two ship as separate executables — if they disagree, the suite's
        // "registry surfaces agree" check is the place that should say so.
        .unwrap_or_else(|| {
            // The environment first: an installed binary has no artifacts
            // above it, and the caller who set SEM_ARTIFACTS_DIR or
            // SEM_KNOWLEDGE_REPO has already said which repo to read.
            for (var, nested) in [("SEM_ARTIFACTS_DIR", false), ("SEM_KNOWLEDGE_REPO", true)] {
                if let Ok(v) = std::env::var(var) {
                    let v = v.trim();
                    if v.is_empty() { continue; }
                    let base = std::path::PathBuf::from(v);
                    let base = if nested { base.join("assets/knowledge-semantic") } else { base };
                    let p = base.join("rules/questions.dl");
                    if p.exists() { return p.to_string_lossy().into_owned(); }
                }
            }
            let mut cand = std::env::current_exe()
                .expect("current exe")
                .parent()
                .expect("exe dir")
                .to_path_buf();
            for _ in 0..6 {
                let p = cand.join("assets/knowledge-semantic/rules/questions.dl");
                if p.exists() {
                    return p.to_string_lossy().into_owned();
                }
                match cand.parent() {
                    Some(pp) => cand = pp.to_path_buf(),
                    None => break,
                }
            }
            if let Ok(cwd) = std::env::current_dir() {
                let mut cand = cwd;
                for _ in 0..6 {
                    let p = cand.join("assets/knowledge-semantic/rules/questions.dl");
                    if p.exists() { return p.to_string_lossy().into_owned(); }
                    match cand.parent() { Some(pp) => cand = pp.to_path_buf(), None => break }
                }
            }
            // A refusal, not a panic: this fires whenever the binaries are
            // run somewhere the declarative artifacts do not sit above them,
            // which is a deployable state rather than a bug in the program.
            // Naming the path it wanted is the whole of a useful message.
            eprintln!(
                "REFUSED: cannot locate the rule program above this executable — the declarative artifacts must sit above it at assets/knowledge-semantic/rules/questions.dl (in this repo, run `sem install` after cloning)"
            );
            std::process::exit(2);
        });
    let program_src = std::fs::read_to_string(&rules_path)
        .unwrap_or_else(|e| {
            eprintln!("REFUSED: cannot read rules {rules_path}: {e}");
            std::process::exit(2);
        });
    let mut storage = InMemoryStorage::new();
    load(&mut storage, dir, "concept", 5);
    load(&mut storage, dir, "conceptid", 1);
    load(&mut storage, dir, "edge", 2);
    load(&mut storage, dir, "supersede", 2);

    lint_negations(&strip_comments(&program_src));
    let program = parse_program(&program_src).expect("program parse failed");
    let derived = evaluate(&program, &storage, None).expect("evaluate failed");
    let layered = Layered::new(&storage, &derived);
    let client = DatafoxClient::new(DatafoxConfig::new(&layered)).expect("client init failed");

    let queries = [
        ("consumes", "consumes(FROM, TO)", ["FROM", "TO"]),
        ("dangling", "dangling(SRC, DST)", ["SRC", "DST"]),
        ("cycle", "cycle(A, B)", ["A", "B"]),
    ];
    let mut rows: BTreeSet<String> = BTreeSet::new();
    for (pred, q, vars) in queries {
        let query = datafox::parse_query(q).unwrap_or_else(|e| panic!("query {q}: {e}"));
        let answers = client.eval(&query).unwrap_or_else(|e| panic!("eval {q}: {e}"));
        for answer in answers {
            let vals: Vec<String> = vars
                .iter()
                .map(|v| {
                    answer
                        .lookup(v)
                        .map(|val| val.to_string().trim_matches('"').to_string())
                        .unwrap_or_default()
                })
                .collect();
            rows.insert(format!("{pred}\t{}\t{}", vals[0], vals[1]));
        }
    }

    match q_name.as_deref() {
        None => {
            for r in &rows {
                println!("{r}");
            }
        }
        Some(name) => {
            // Each template requires its own primary binding; asking for one template's
// binding while running another would refuse the right question for the wrong
// reason. Absent-then-narrow is checked per template, not globally.
/// The registry, in one place: an unknown template must say what exists, and
/// it can only do that if the name is checked before the bindings are. Checking
/// bindings first made every typo answer "needs a 'target' binding", which is
/// true of a valid template and useless for a misspelled one.
const TEMPLATES: [&str; 17] = [
    "dependents", "direct-consumers", "governed-of", "governs", "links-of", "health",
    "makers-of", "steps-of", "nodes-of", "carries-adjective", "limits-of", "roll",
    "sections-of", "section", "rights-policies", "source-rights", "sources-under-policy",
];

/// Which binding each template requires. An absent one is a refusal, and a
/// template that needs none says so by being empty rather than by borrowing
/// 'target' — asking a whole-collection question should not demand a target.
fn required_binding(template: &str) -> Option<&'static str> {
    match template {
        "health" => Some("as-of"),
        "carries-adjective" => Some("adjective"),
        "source-rights" => Some("source"),
        "sources-under-policy" => Some("policy"),
        "rights-policies" => None,
        _ => Some("target"),
    }
}

let required = required_binding(q_name.as_deref().unwrap_or(""));
if !TEMPLATES.contains(&q_name.as_deref().unwrap_or("")) {
    eprintln!(
        "unknown template '{}' (have: {})",
        q_name.as_deref().unwrap_or(""),
        TEMPLATES.join(", ")
    );
    std::process::exit(2);
}
match required {
    Some(name) => { let _ = binding(&q_binds, name); }
    None if !q_binds.is_empty() => {
        eprintln!("template '{}' takes no bindings — it answers about the collection as a whole; pass --arg to nothing", q_name.as_deref().unwrap_or(""));
        std::process::exit(2);
    }
    None => {}
}
let target = optional_binding(&q_binds, "target");
            let mut out: BTreeSet<String> = BTreeSet::new();
            match name {
                "dependents" => {
                    for r in &rows {
                        let c: Vec<&str> = r.split('\t').collect();
                        if c[0] == "consumes" && c[2] == target {
                            out.insert(c[1].to_string());
                        }
                    }
                }
                "direct-consumers" => {
                    for r in fact_rows(dir, "edge") {
                        if r[1] == target {
                            out.insert(r[0].clone());
                        }
                    }
                }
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
                "governed-of" | "governs" => {
                    let want_src = name == "governs";
                    for r in fact_rows(dir, "govern") {
                        if (want_src && r[0] == target) || (!want_src && r[1] == target) {
                            out.insert(if want_src { r[1].clone() } else { r[0].clone() });
                        }
                    }
                }
                "links-of" => {
                    for f in ["edge", "file_link"] {
                        for r in fact_rows(dir, f) {
                            if r[0] == target {
                                out.insert(format!("{f}\t{}", r[1]));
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
                "rights-policies" => {
                    // What right policies this collection actually declares, with a
                    // number beside each: how much material the policy covers, and
                    // how many concepts cite that material. Counts come from the
                    // same facts the joins use, so a row can be re-derived rather
                    // than trusted.
                    let mut rows = Vec::new();
                    if let Ok(text) = std::fs::read_to_string(dir.join("source_rights.tsv")) {
                        for line in text.lines().filter(|l| !l.is_empty()) {
                            let f: Vec<&str> = line.split('\t').collect();
                            if f.len() >= 3 { rows.push((f[0].to_string(), f[1].to_string(), f[2].to_string())); }
                        }
                    }
                    let cites = fact_rows(dir, "cite");
                    let mut count: BTreeMap<(String, String), (usize, BTreeSet<String>)> = BTreeMap::new();
                    for (asset, rights, decision) in &rows {
                        let entry = count.entry((rights.clone(), decision.clone())).or_insert((0, BTreeSet::new()));
                        entry.0 += 1;
                        for row in &cites {
                            if &row[1] == asset { entry.1.insert(row[0].clone()); }
                        }
                    }
                    for ((rights, decision), (n, citers)) in count {
                        out.insert(format!("{rights}\t{decision}\t{n} asset(s)\t{} concept(s) cite it", citers.len()));
                    }
                }
                "source-rights" => {
                    // Trace one source to the policy it carries and why. Accepts either
                    // key space — a descriptor id or an asset path — because the
                    // question arrives from whichever side the caller holds. A value
                    // matching neither refuses rather than answering empty: silence
                    // for a typo is indistinguishable from silence for an unstated
                    // fact, and those are different answers.
                    let want = binding(&q_binds, "source");
                    let descriptors = if let Ok(text) = std::fs::read_to_string(dir.join("source_descriptor.tsv")) {
                        text.lines().filter(|l| !l.is_empty()).map(|l| {
                            let mut it = l.split('\t');
                            (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string())
                        }).collect::<Vec<(String, String)>>()
                    } else { vec![] };
                    let mut hits = Vec::new();
                    for line in std::fs::read_to_string(dir.join("source_rights.tsv")).unwrap_or_default().lines().filter(|l| !l.is_empty()) {
                        let f: Vec<&str> = line.split('\t').collect();
                        if f.len() < 4 { continue; }
                        let holder = descriptors.iter().find(|(_, asset)| asset == f[0]).map(|(id, _)| id.clone()).unwrap_or_else(|| "-".to_string());
                        if f[0] == want || holder == want {
                            hits.push(format!("{holder}\t{}\t{}\t{}\t{}", f[0], f[1], f[2], f[3]));
                        }
                    }
                    if hits.is_empty() {
                        eprintln!("no right facts for '{want}' — matched neither a descriptor id nor an asset path in this bundle");
                        std::process::exit(2);
                    }
                    for h in hits { out.insert(h); }
                }
                "sources-under-policy" => {
                    // The inverse of source-rights: everything sitting under one
                    // policy. A recognised value with no material under it returns
                    // nothing and means nothing — that is a real answer. An
                    // unrecognised value refuses and prints the declared set,
                    // because 'withheld' misspelled must not look like 'permitted'.
                    let want = binding(&q_binds, "policy");
                    let known = ["proprietary-all-rights-reserved", "undeclared", "permitted", "withheld"];
                    if !known.contains(&want.as_str()) {
                        eprintln!("unknown right policy '{want}' — declared vocabularies are rights: {}, export: {}", known[..2].join(", "), known[2..].join(", "));
                        std::process::exit(2);
                    }
                    let descriptors = if let Ok(text) = std::fs::read_to_string(dir.join("source_descriptor.tsv")) {
                        text.lines().filter(|l| !l.is_empty()).map(|l| {
                            let mut it = l.split('\t');
                            (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string())
                        }).collect::<Vec<(String, String)>>()
                    } else { vec![] };
                    for line in std::fs::read_to_string(dir.join("source_rights.tsv")).unwrap_or_default().lines().filter(|l| !l.is_empty()) {
                        let f: Vec<&str> = line.split('\t').collect();
                        if f.len() < 3 || (f[1] != want && f[2] != want) { continue; }
                        let holder = descriptors.iter().find(|(_, asset)| asset == f[0]).map(|(id, _)| id.clone()).unwrap_or_else(|| "-".to_string());
                        out.insert(format!("{}\t{}\t{}\t{}", holder, f[0], f[1], f[2]));
                    }
                }
                other => {
                    eprintln!("unknown template '{other}' (have: {})", TEMPLATES.join(", "));
                    std::process::exit(2);
                }
            }
            for o in &out {
                println!("{o}");
            }
        }
    }
}
