//! Early tooling — OKF structure extraction into canonical TSV facts.
//! Shape A per Decision "Semantic layer ships shape A". Resolution goes
//! through okf's own resolver (spike #2): concept targets and genuinely
//! missing targets become edges — missing ones are what `dangling` catches;
//! asset/index/log links (LinkTarget::File) are counted, never edges;
//! external links never reach us because the loader excludes them.
use okf::{Bundle, LinkTarget};
use std::collections::BTreeSet;
use std::{fs, path::Path};

/// Actor permissions DECLARED in frontmatter (`x-mkp-limits` by default),
/// entries shaped "<actor>|<subject>|<max>". Declarations are the only source;
/// nothing here is inferred from prose. The prose-detection route was grilled
/// and rejected before this relation was ratified: it held its traps, but the
/// rows carried no subject and the guard needed six constants fitted to five
/// observations. Receipts belong beside the ratification, in the repo that
/// made it.
///
/// Which frontmatter key carries the declarations, and which actors are
/// ratified, is DECLARED IN THE CONTRACT — the `limits-v1` member's
/// `declaration:` and `actor_vocabulary:` keys — in whichever contract the
/// group index lists, and read at run time rather than restated here. A repo
/// with no such contract produces no rows for the family at all.
///
/// Actor-less ceilings are out of scope by the same reasoning that produced
/// the vocabulary: a ceiling that binds no actor would make the relation claim
/// what the source does not. A vocabulary that cannot be violated is not a
/// vocabulary, so an unratified actor is a refusal, never a silent drop.


/// Where this executable sits, so a build tree can find its own tool root.

fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// Walk upward from `start` looking for the bundle marker. Canonicalising
/// first matters: `Path::parent` strips components lexically, so an
/// unnormalised "../.." walks down instead of up and never reaches the root.
fn repo_root_near(start: &std::path::Path) -> Option<std::path::PathBuf> {
    let joined = start.join("../..");
    let mut cand = joined.canonicalize().unwrap_or(joined);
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

/// Where the declarative artifacts live. The environment answers first, so a
/// binary installed on PATH reads the repo the caller pointed it at rather
/// than the directory tree it happens to sit in; the walk upward from this
/// executable stays as the in-repo default.
fn artifacts_dir(bundle: &std::path::Path) -> std::path::PathBuf {
    for (var, nested) in [("SEM_ARTIFACTS_DIR", false), ("SEM_KNOWLEDGE_REPO", true)] {
        if let Ok(v) = std::env::var(var) {
            let v = v.trim();
            if v.is_empty() { continue; }
            let p = std::path::PathBuf::from(v);
            return if nested { p.join("assets/knowledge-semantic") } else { p };
        }
    }
    // The bundle the caller named is the strongest statement of which repo
    // they mean, so it is asked before anything about where this binary or
    // this shell happens to be. An installed `sem-extract` used to walk up
    // from its own executable alone and refuse every repo on the machine:
    // there is no knowledge bundle three directories above ~/.cargo/bin.
    if let Some(root) = repo_root_near(bundle) {
        return root.join("assets/knowledge-semantic");
    }
    if let Ok(cwd) = std::env::current_dir() {
        if let Some(root) = repo_root_near(&cwd) {
            return root.join("assets/knowledge-semantic");
        }
    }
    eprintln!(
        "REFUSED: no knowledge repo found — neither '{}' nor the working directory nor {} has assets/knowledge/index.md above it.\n  Point the tool at one: export SEM_KNOWLEDGE_REPO=/path/to/repo",
        bundle.display(), exe_dir().display()
    );
    std::process::exit(2);
}

/// Parse a pinned contract once. Every reader below works from this document,
/// so a missing or unparseable file is one refusal rather than several.
fn contract_doc(contract: &std::path::Path) -> serde_norway::Value {
    let refuse = |msg: String| -> ! {
        eprintln!("REFUSED: {}: {msg}", contract.display());
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(contract)
        .unwrap_or_else(|_| refuse(format!("cannot read the contract")));
    serde_norway::from_str::<serde_norway::Value>(&text)
        .unwrap_or_else(|e| refuse(format!("does not parse as YAML: {e}")))
}

/// Walk a mapping by keys, returning the node found or nothing.
fn walk<'a>(doc: &'a serde_norway::Value, keys: &[&str]) -> Option<&'a serde_norway::Value> {
    let mut cur = doc;
    for k in keys {
        cur = cur.as_mapping()?.get(serde_norway::Value::String((*k).into()))?;
    }
    Some(cur)
}

fn scalar(node: &serde_norway::Value) -> Option<String> {
    match node {
        serde_norway::Value::String(s) => Some(s.clone()),
        serde_norway::Value::Number(n) => Some(n.to_string()),
        serde_norway::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A ratified family's declaration settings, read from the pinned contract
/// rather than from code. Fail closed on every failure below: a fallback would
/// recreate the duplication this reading exists to remove.
struct DeclaredFamily {
    key: String,
    actors: Vec<String>,
    /// False when no contract declares this family at all.
    declared: bool,
}

fn declared_family(doc: &serde_norway::Value, contract: &std::path::Path, member: &str) -> DeclaredFamily {
    let refuse = |msg: String| -> ! {
        eprintln!("REFUSED: {}: {msg}", contract.display());
        std::process::exit(2);
    };
    let key = walk(doc, &["members", member, "declaration"])
        .and_then(scalar)
        .unwrap_or_else(|| refuse(format!("member '{member}' declares no `declaration:` key")));
    let vocab_node = walk(doc, &["members", member, "actor_vocabulary"])
        .unwrap_or_else(|| refuse(format!("member '{member}' declares no `actor_vocabulary:`")));
    let actors = vocab_node
        .as_sequence()
        .map(|seq| {
            seq.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect::<Vec<String>>()
        })
        .unwrap_or_else(|| refuse(format!("'{member}'.actor_vocabulary is not a list")));
    if actors.is_empty() {
        refuse(format!("'{member}'.actor_vocabulary is empty — a vocabulary that cannot be violated is not a vocabulary"));
    }
    DeclaredFamily { key, actors, declared: true }
}

/// A relation whose rows are PRODUCED FROM DECLARED FRONTMATTER rather than
/// hand-written code: core-okf carries an `emit:` stanza per relation, ratified
/// 2026-12-22. Column order comes from the contract's `columns:` list, which is
/// what answers depend on and what the projection pins.
struct EmitSpec {
    kind: String,
    family: String,
    columns: Vec<String>,
    requires: String,
    path_field: Option<String>,
    /// (column, source): source is `concept-id`, the path field, or a frontmatter key.
    sources: Vec<(String, String)>,
    /// (frontmatter key, ratified values) — outside the set is a refusal.
    vocabularies: Vec<(String, Vec<String>)>,
}

fn emit_specs(doc: &serde_norway::Value) -> Vec<EmitSpec> {
    let mut out = Vec::new();
    let Some(relations) = walk(doc, &["relations"]).and_then(|v| v.as_mapping()) else {
        return out;
    };
    for (name, body) in relations {
        let Some(family) = name.as_str() else { continue };
        let Some(emit) = body.as_mapping().and_then(|m| {
            m.get(serde_norway::Value::String("emit".into()))
        }) else { continue };
        let kind = walk(emit, &["kind"]).and_then(scalar).unwrap_or_default();
        if kind != "declaration" && kind != "provenance" {
            eprintln!("REFUSED: relation '{family}' declares emit kind '{kind}', which this reader does not implement");
            std::process::exit(2);
        }

        let columns = walk(body, &["columns"])
            .and_then(|v| v.as_sequence())
            .map(|seq| seq.iter().filter_map(scalar).collect::<Vec<String>>())
            .unwrap_or_default();
        let requires = walk(emit, &["requires"]).and_then(scalar).unwrap_or_default();
        let needs_gate = kind == "declaration";
        if columns.is_empty() || (needs_gate && requires.is_empty()) {
            eprintln!(
                "REFUSED: relation '{family}' has an incomplete emit stanza ({}required)",
                if needs_gate { "needs requires and columns" } else { "needs columns" }
            );
            std::process::exit(2);
        }
        let mut sources = Vec::new();
        if let Some(map) = walk(emit, &["columns"]).and_then(|v| v.as_mapping()) {
            for (col, src) in map {
                if let (Some(c), Some(v)) = (col.as_str(), scalar(src)) {
                    sources.push((c.to_string(), v));
                }
            }
        }
        let mut vocabularies = Vec::new();
        if let Some(map) = walk(emit, &["vocabulary"]).and_then(|v| v.as_mapping()) {
            for (key, allowed) in map {
                if let (Some(k), Some(seq)) = (key.as_str(), allowed.as_sequence()) {
                    let vals = seq.iter().filter_map(scalar).collect::<Vec<String>>();
                    if vals.is_empty() {
                        eprintln!("REFUSED: relation '{family}' ratifies an empty set for '{k}'");
                        std::process::exit(2);
                    }
                    vocabularies.push((k.to_string(), vals));
                }
            }
        }
        out.push(EmitSpec {
            kind,
            family: family.to_string(),
            columns,
            requires,
            path_field: walk(emit, &["path_field"]).and_then(scalar),
            sources,
            vocabularies,
        });
    }
    out
}

/// Build one row from declarations only. Err carries the reason a descriptor is
/// unusable; nothing here substitutes a default, because a fail-closed relation
/// that fills its own hole is not fail-closed.
fn emit_row(
    spec: &EmitSpec,
    cid: &str,
    concept_id: &okf::ConceptId,
    fm: &okf::Frontmatter,
    bundle: &Bundle,
    bundle_root: &std::path::Path,
) -> Result<Vec<String>, String> {
    let mut cells = Vec::with_capacity(spec.columns.len());
    for col in &spec.columns {
        let src = spec
            .sources
            .iter()
            .find(|(c, _)| c == col)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| col.clone());
        let value = if src == "concept-id" {
            cid.to_string()
        } else if spec.path_field.as_deref() == Some(src.as_str()) {
            let raw = fm
                .get(src.as_str())
                .and_then(|v| v.as_display_string())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if raw.is_empty() {
                return Err(format!("column '{col}' has no {} value", src));
            }
            match bundle.resolve_path(concept_id, &raw) {
                okf::PathResolution::Found(target) | okf::PathResolution::Fallback(target) => {
                    // The resolver answers relative to however the bundle was
                    // named on the command line, which for `../../assets/...`
                    // is not a bundle-root-relative path at all. Canonicalise
                    // before trimming, or every row carries the invocation's
                    // working directory as data.
                    let canon = target.canonicalize().unwrap_or_else(|_| target.clone());
                    canon.strip_prefix(bundle_root).unwrap_or(canon.as_path()).to_string_lossy().to_string()
                }
                _ => return Err(format!("column '{col}' resolves nowhere in the bundle: '{raw}'")),
            }
        } else {
            fm.get(src.as_str())
                .and_then(|v| v.as_display_string())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_default()
        };
        if value.is_empty() {
            return Err(format!("column '{col}' has no value for source '{src}'"));
        }
        if let Some((_, allowed)) = spec.vocabularies.iter().find(|(k, _)| *k == src) {
            if !allowed.iter().any(|a| *a == value) {
                return Err(format!(
                    "'{src}' is '{value}', which is not in the ratified set {:?}",
                    allowed
                ));
            }
        }
        cells.push(value);
    }
    Ok(cells)
}

/// What a citation points at: a bundle-root-relative path when the material is
/// in this bundle — so it joins to `source_descriptor.asset_path` — and the
/// resource exactly as written when it is an external URL or a scope
/// descriptor. Truncating either case would quietly delete provenance.
fn resolve_material(
    bundle: &Bundle,
    bundle_root: &std::path::Path,
    concept_id: &okf::ConceptId,
    raw: &str,
    unreachable: &mut Vec<String>,
) -> String {
    match bundle.resolve_path(concept_id, raw) {
        okf::PathResolution::Found(target) | okf::PathResolution::Fallback(target) => {
            let canon = target.canonicalize().unwrap_or_else(|_| target.clone());
            canon.strip_prefix(bundle_root).unwrap_or(canon.as_path()).to_string_lossy().to_string()
        }
        // Kept exactly as written, because provenance is never truncated — but a
        // target that names nothing inside the bundle cannot join to anything, so
        // every count built on it reads zero while looking like a real answer. Say
        // so. A citation pointing at a document this bundle does not carry is a
        // fact about the citation, not a failure to extract it.
        _ => {
            // A link with a scheme names something outside any bundle on purpose and
            // needs no warning; one without a scheme was meant to name a file here.
            if !raw.contains("://") {
                unreachable.push(format!("{}: '{}'", sid(concept_id), raw));
            }
            raw.to_string()
        }
    }
}

fn sid(id: &okf::ConceptId) -> String {
    id.segments().join("/")
}

/// The contract that declares the limits family, found through the group
/// index rather than named here. A family belongs to whichever repo ratified
/// it, so the binary cannot know its filename — it can only ask which of the
/// contracts this repo carries declares the member.
fn limits_contract(artifacts: &std::path::Path) -> Option<std::path::PathBuf> {
    let text = std::fs::read_to_string(artifacts.join("index.yaml")).ok()?;
    let mut found: Option<std::path::PathBuf> = None;
    for line in text.lines() {
        if found.is_some() {
            break;
        }
        let Some(c) = line.trim_start().strip_prefix("contract: ") else {
            continue;
        };
        let path = artifacts.join(c.trim());
        let Ok(txt) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(doc) = serde_norway::from_str::<serde_norway::Value>(&txt) else {
            continue;
        };
        if walk(&doc, &["members", "limits-v1"]).is_some() {
            found = Some(path);
        }
    }
    found
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: sem-extract <bundle-dir> <out-dir>");
        std::process::exit(2);
    }
    // A missing bundle directory is a deployment fact, not a crash: name it
    // and refuse rather than unwinding a panic out of the parser.
    if !std::path::Path::new(&args[1]).is_dir() {
        eprintln!("REFUSED: '{}' is not a bundle directory — nothing to extract", args[1]);
        std::process::exit(2);
    }
    // A directory that exists but is not a readable bundle is still a caller-visible
    // fact: naming it beats unwinding out of the parser with a message about Option.
    let bundle = match Bundle::load(&std::path::PathBuf::from(&args[1])) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("REFUSED: '{}' cannot be read as an OKF bundle: {e}", args[1]);
            std::process::exit(2);
        }
    };
    // Which frontmatter key carries declarations, which actors are ratified,
    // and which relations are produced at all: contract data pinned in
    // rules.lock, so an unreviewed edit there shows before any row moves.
    let artifacts = artifacts_dir(std::path::Path::new(&args[1])).join("ontology");
    // A domain family is optional in exactly one sense: a repo that never
    // declared the contract simply does not produce the family. A repo that
    // declared it and misnamed a key still refuses — the file's absence is
    // the difference, not the emptiness of the output.
    let tech = limits_contract(&artifacts);
    let limits_cfg = match &tech {
        Some(path) => declared_family(&contract_doc(path), path, "limits-v1"),
        None => DeclaredFamily { key: String::new(), actors: vec![], declared: false },
    };
    let specs = emit_specs(&contract_doc(&artifacts.join("core-okf.yaml")));
    // Citations whose target names nothing inside this bundle. Collected rather than
    // dropped, and reported beside the summary below: kept verbatim means unjoinable
    // means every count over them reads zero while looking like a real answer.
    let mut unreachable: Vec<String> = vec![];

    let mut emitted: std::collections::HashMap<String, BTreeSet<String>> =
        specs.iter().map(|sp| (sp.family.clone(), BTreeSet::new())).collect();
    let provenance_indices: Vec<usize> = specs
        .iter()
        .enumerate()
        .filter(|(_, sp)| sp.kind == "provenance")
        .map(|(i, _)| i)
        .collect();
    let bundle_root = Path::new(&args[1])
        .canonicalize()
        .unwrap_or_else(|_| std::path::PathBuf::from(&args[1]));
    let out = Path::new(&args[2]);
    if let Err(e) = fs::create_dir_all(out) {
        eprintln!("REFUSED: cannot create '{}': {e}", out.display());
        std::process::exit(2);
    }

    let mut concept = BTreeSet::new();
    let mut conceptid = BTreeSet::new();
    let mut edge = BTreeSet::new();
    let mut ancestry = BTreeSet::new();
    let mut tag = BTreeSet::new();
    let mut supersede = BTreeSet::new();
    let mut file_link = BTreeSet::new();
    let mut stale_after = BTreeSet::new();
    let mut govern = BTreeSet::new();
    let mut govern_unresolved = 0usize;
    let mut limit = BTreeSet::new();

    for c in bundle.concepts() {
        let cid = sid(&c.id);
        let fm = &c.document.frontmatter;
        let ty = fm.type_().map(|s| s.into_owned()).unwrap_or_default();
        let title = c.display_title();
        let status = c.status().as_str().to_string();
        let tier = c.trust_tier().as_str().to_string();
        concept.insert(format!("{cid}\t{ty}\t{title}\t{status}\t{tier}"));
        conceptid.insert(cid.clone());

        for (i, _) in c.id.directory().iter().enumerate() {
            ancestry.insert(format!("{cid}\t{}", c.id.directory()[..=i].join("/")));
        }
        for t in fm.tags() {
            tag.insert(format!("{cid}\t{t}"));
        }
        for rl in bundle.links_from(&c.id) {
            match rl.resolution {
                LinkTarget::Concept | LinkTarget::Missing => {
                    edge.insert(format!("{cid}\t{}", sid(&rl.target)));
                }
                LinkTarget::File => {
                    file_link.insert(format!("{cid}\t{}", sid(&rl.target)));
                }
            }
        }
        if let Some(v) = fm.get("x-mkp-governs") {
            // Reserved repo namespace (validator I203): custom fields live
            // under x-mkp-*. Accepts a scalar or a list of path values.
            // Our authoring field is not a spec path-field name, so okf's
            // path-edge index does not carry it; resolve each through okf's
            // own resolver anyway — same contract, different field.
            let mut raws: Vec<String> = Vec::new();
            if let Some(s) = v.as_display_string() {
                raws.push(s);
            }
            for item in v.as_list() {
                if let Some(s) = item.as_display_string() {
                    raws.push(s);
                }
            }
            for raw in raws {
                let mut emitted_for_raw = false;
                if let okf::PathResolution::Found(path) | okf::PathResolution::Fallback(path) =
                    bundle.resolve_path(&c.id, &raw)
                {
                    // resolve_path answers relative to how the bundle was
                    // loaded (possibly cwd-relative); make segments
                    // bundle-root-relative explicitly.
                    let rel = path.strip_prefix(&args[1]).unwrap_or(path.as_path());
                    let mut segs: Vec<String> =
                        rel.iter().map(|s| s.to_string_lossy().to_string()).collect();
                    if let Some(last) = segs.last() {
                        if let Some(stripped) = last.strip_suffix(".md") {
                            *segs.last_mut().unwrap() = stripped.to_string();
                        }
                    }
                    if let Ok(target) = okf::ConceptId::new(segs) {
                        if bundle.get(&target).is_some() {
                            govern.insert(format!("{cid}\t{}", sid(&target)));
                            emitted_for_raw = true;
                        }
                    }
                }
                if !emitted_for_raw {
                    govern_unresolved += 1;
                }
            }
        }
        if let Some(v) = fm.get(limits_cfg.key.as_str()).filter(|_| limits_cfg.declared) {
            // Declared permissions (limits-v1): key and vocabulary read from
            // the contract above. Shape is checked here so a bad declaration
            // can never reach a fact file.
            let mut raws: Vec<String> = Vec::new();
            if let Some(s) = v.as_display_string() {
                raws.push(s);
            }
            for item in v.as_list() {
                if let Some(s) = item.as_display_string() {
                    raws.push(s);
                }
            }
            for raw in raws {
                let parts: Vec<&str> = raw.split('|').map(|p| p.trim()).collect();
                let refuse = |msg: &str| {
                    eprintln!(
                        "REFUSED: {} on {cid}: {msg} — expected \"<actor>|<subject>|<max>\" with actor in {:?}",
                        limits_cfg.key, limits_cfg.actors
                    );
                    std::process::exit(2);
                };
                if parts.len() != 3 {
                    refuse("entry does not have three |-separated parts");
                }
                let (actor, subject, max) = (parts[0], parts[1], parts[2]);
                if actor.is_empty() || subject.is_empty() {
                    refuse("empty actor or subject");
                }
                if !limits_cfg.actors.iter().any(|a| a == actor) {
                    refuse(&format!("actor '{actor}' is not in the ratified vocabulary"));
                }
                match max.parse::<u32>() {
                    Ok(0) => refuse("max must be a positive integer"),
                    Err(_) => refuse(&format!("max '{max}' is not an integer")),
                    _ => {}
                }
                limit.insert(format!("{cid}\t{actor}\t{subject}\t{max}"));
            }
        }
        for &pi in &provenance_indices {
            let spec = &specs[pi];
            for resolved in bundle.sources_of(&c.id) {
                let raw = match resolved.source.resource.as_deref() {
                    Some(r) if !r.trim().is_empty() => r.trim().to_string(),
                    _ => continue, // a scope descriptor with no resource names nothing to cite
                };
                let cells = spec
                    .columns
                    .iter()
                    .map(|col| {
                        let src = spec
                            .sources
                            .iter()
                            .find(|(c, _)| c == col)
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| col.clone());
                        if src == "concept-id" {
                            cid.clone()
                        } else {
                            resolve_material(&bundle, &bundle_root, &c.id, &raw, &mut unreachable)
                        }
                    })
                    .collect::<Vec<String>>();
                emitted
                    .get_mut(&spec.family)
                    .expect("family registered")
                    .insert(cells.join("\t"));
            }
        }
        for spec in &specs {
            let declared = fm
                .get(spec.requires.as_str())
                .map(|v| {
                    v.as_display_string().map(|s| !s.trim().is_empty()).unwrap_or(false)
                        || !v.as_list().is_empty()
                })
                .unwrap_or(false);
            if !declared {
                continue;
            }
            match emit_row(spec, &cid, &c.id, fm, &bundle, &bundle_root) {
                Ok(cells) => {
                    emitted
                        .get_mut(&spec.family)
                        .expect("family registered")
                        .insert(cells.join("\t"));
                }
                Err(reason) => {
                    eprintln!(
                        "REFUSED: {} on {cid}: {reason} — declarations must be complete and ratified",
                        spec.requires
                    );
                    std::process::exit(2);
                }
            }
        }
        if let Some(raw) = fm.get("stale_after").and_then(|v| v.as_display_string()) {
            stale_after.insert(format!("{cid}\t{raw}"));
        }
        if let Some(target) = bundle.superseded_by(&c.id) {
            supersede.insert(format!("{cid}\t{}", sid(target)));
        }
    }

    for (name, rows) in [
        ("concept", &concept),
        ("conceptid", &conceptid),
        ("edge", &edge),
        ("ancestry", &ancestry),
        ("tag", &tag),
        ("supersede", &supersede),
        ("file_link", &file_link),
        ("stale_after", &stale_after),
        ("govern", &govern),
        ("limit", &limit),
    ] {
        let body: String = rows.iter().map(|r| format!("{r}\n")).collect();
        fs::write(out.join(format!("{name}.tsv")), body).expect("write failed");
    }
    let mut emitted_total = 0usize;
    for spec in &specs {
        let rows = emitted.get(&spec.family).expect("family registered");
        emitted_total += rows.len();
        let body: String = rows.iter().map(|r| format!("{r}\n")).collect();
        fs::write(out.join(format!("{}.tsv", spec.family)), body).expect("write failed");
    }
    eprintln!(
        "extracted: {} concepts, {} edges, {} ancestry, {} tags, {} supersessions, {} file links (kept out of edge), {} stale_after declarations, {} governs, {} limits, {} configured-family rows",
        concept.len(), edge.len(), ancestry.len(), tag.len(), supersede.len(), file_link.len(), stale_after.len(), govern.len(), limit.len(), emitted_total
    );
    if !unreachable.is_empty() {
        eprintln!(
            "NOTE: {} citation(s) name material this bundle does not carry, so they are kept as written and cannot join to any asset:",
            unreachable.len()
        );
        for line in unreachable.iter().take(5) {
            eprintln!("       {line}");
        }
        if unreachable.len() > 5 {
            eprintln!("       … and {} more", unreachable.len() - 5);
        }
    }
    if govern_unresolved > 0 {
        eprintln!(
            "WARNING: {} governs declaration(s) resolved to nothing usable — path fields must name full filenames of concepts",
            govern_unresolved
        );
    }
}
