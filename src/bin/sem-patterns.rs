//! Early tooling — Phase 2 content extraction, patterns v0.
//! Deterministic readers only; no LLM ever runs here (authoring-time help is
//! a separate discipline). Every emitted row carries its producing pattern id
//! as the last column, so facts stay traceable to the reviewed reader that
//! produced them. Guard thresholds below are reviewed constants; they will
//! overfit something eventually — the ontology names that risk on purpose.
use okf::Bundle;
use std::collections::BTreeSet;
use std::{fs, path::{Path, PathBuf}};


fn sid(id: &okf::ConceptId) -> String {
    id.segments().join("/")
}

/// vocab-v1: one non-heading, non-footnote line that splits into many short
/// comma-separated parts reads as an enumeration, not prose. Guards: at least
/// 7 parts (6 commas) and every part at most 4 words.
fn vocab_line_ok(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.contains("[^") {
        return None;
    }
    let parts: Vec<String> = trimmed.split(',').map(|p| p.trim().to_string()).collect();
    if parts.len() < 7 {
        return None;
    }
    if parts.iter().any(|p| p.is_empty() || p.split_whitespace().count() > 4) {
        return None;
    }
    Some(parts)
}

/// leads-v2: bullet lines opening with a bold span, `- **Scout** — …`.
/// Tightened from v1 after auditing real output: sentence-like bold spans ran
/// to 6-8 words while every observed entity lead stayed at four or fewer.
/// Cap at 5 words: drops exactly the prose spans that were found, keeps every
/// named entity.
/// Hypothetical longer entity names would be lost — same trade as vocab guards,
/// recorded rather than hidden. Changing meaning changes the pattern id.
fn lead_of(line: &str) -> Option<String> {
    let t = line.trim_start();
    if !t.starts_with("- **") && !t.starts_with("* **") {
        return None;
    }
    let after = &t[t.find("**")? + 2..];
    let end = after.find("**")?;
    let lead = &after[..end];
    if lead.is_empty() || lead.split_whitespace().count() > 5 {
        None
    } else {
        Some(lead.to_string())
    }
}

/// maker-v1: an annotation whose BOLD SPAN ends with
/// "<item> by <Capitalized Word> <Capitalized Word>". The guard was corrected
/// once, by audit: an earlier draft counted nine region-wide "X by Maker"
/// hits, and re-audit showed most were prose attribution ("novels by some
/// author") rather than annotations. The bold-span requirement is what
/// separates the two. Lowercase inline annotations stay deliberately
/// unmatched until their shape is stable enough to write a guard for.
fn maker_of(line: &str) -> Option<(String, String)> {
    fn cap_word(w: &str) -> bool {
        let mut chars = w.chars().filter(|c| c.is_alphabetic());
        match chars.next() {
            Some(first) if first.is_uppercase() => {}
            _ => return false,
        }
        w.chars().skip(1).all(|c| !c.is_alphabetic() || c.is_lowercase())
    }
    let span = {
        let rest = line.split("**").nth(1)?;
        rest.split("**").next().unwrap_or("")
    };
    let words: Vec<&str> = span.split_whitespace().collect();
    for i in 1..words.len().saturating_sub(2) {
        if words[i] == "by" && cap_word(words[i + 1]) && cap_word(words[i + 2]) {
            let item = words[i - 1].trim_end_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
            if !item.is_empty()
                && item.chars().all(|c| c.is_alphabetic())
            {
                let maker = format!(
                    "{} {}",
                    words[i + 1].trim_end_matches(|c: char| !c.is_alphabetic()),
                    words[i + 2].trim_end_matches(|c: char| !c.is_alphabetic())
                );
                return Some((item, maker));
            }
        }
    }
    None
}

/// roster-v1: an H3 directly beneath an H2 whose text is one of the
/// contract's ratified type words names a real instance — unless its title
/// echoes one of those words, which is what zeroes a cross-reference matrix
/// (36 naive hits -> 0) while keeping every true name.
///
/// The type words are declared by the contract, not held here: a vocabulary
/// in the reader is a vocabulary nobody outside the code can point at, and
/// this one was ratified for a single body of knowledge.
fn is_instance_heading(line: &str, types: &[String]) -> Option<String> {
    let title = line.strip_prefix("### ")?.trim().to_string();
    if title.is_empty() || types.iter().any(|t| *t == title) {
        return None;
    }
    Some(title)
}

/// adjectives-v1: lines shaped 'Adjectives: A, B, C ...' bind their list to
/// the instance tracked above them (empty owner string outside any H3). Only
/// the segment before the middot separator counts.
fn adjectives_of(line: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix("Adjectives: ")?;
    let seg = rest.split('\u{00b7}').next()?;
    let parts: Vec<String> = seg
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\''))
        .map(|s| s.to_string())
        .collect();
    (!parts.is_empty()).then_some(parts)
}

/// connection-roll-v1: the lookup tables a roster entry carries. Guard: a
/// table whose header cell is exactly `1d6`, inside an H2 whose text is a
/// ratified type word, beneath an H3 that names the entry.
///
/// The header cell is the signature, not the shape: the region this was
/// ratified for is table-dense, so binding on table shape alone matched every
/// table in it. A worked example sitting under a heading with no H3 is
/// excluded, because it names no entry to bind to. A returned label is a
/// complete answer, so a target that resolves to nothing described elsewhere
/// is not a defect.
fn roll_header(line: &str) -> bool {
    line.starts_with("| 1d6 |")
}

/// Table chrome: the `| --- | --- |` rule under a header. It is not a result
/// row, and treating it as one ends the table before any data row — which is
/// how the first version of this pattern emitted zero rows from a fixture that
/// contained two.
fn is_table_separator(line: &str) -> bool {
    line.starts_with('|') && line.chars().all(|c| c == '|' || c == '-' || c == ':' || c == ' ')
}

/// A result row: `| <1-6> | <un-connected> | <connected> |`. Anything else
/// ends the table. Column labels are the two names the rule text uses; the
/// header cell itself carries "Un-connected"/"Connected" with the same order
/// in all 24 tables at ratification time.
fn roll_row(line: &str) -> Option<(String, String, String)> {
    if !line.starts_with('|') {
        return None;
    }
    let cells: Vec<&str> = line.trim().trim_matches('|').split('|').map(|c| c.trim()).collect();
    if cells.len() != 3 {
        return None;
    }
    let n = cells[0];
    if n.len() != 1 || !n.chars().all(|c| c.is_ascii_digit()) || n == "0" {
        return None;
    }
    Some((n.to_string(), cells[1].to_string(), cells[2].to_string()))
}

/// procedure-v1: H2 headings shaped '## <number>. <title>'. Chosen because
/// numbered H2s were unambiguous in the region where this was ratified — no
/// other file used them, so the shape is a signal rather than a guess. A
/// region that numbers headings for other reasons would need a tighter guard.
fn step_of(line: &str) -> Option<(String, String)> {
    let h = line.strip_prefix("## ")?;
    let num: String = h.chars().take_while(|c| c.is_ascii_digit()).collect();
    if num.is_empty() {
        return None;
    }
    let rest = h[num.len()..].strip_prefix(". ")?;
    let title = rest.trim();
    (!title.is_empty()).then_some((num, title.to_string()))
}

/// document_section (section-v1): a heading and the text beneath it.
///
/// The guard is the heading, and nothing else. An H2 runs to the next H2; an H3
/// runs to the next H3 or H2. Both levels are reported, so a caller that wants
/// coarse sections takes the H2 rows and a caller that wants one rule takes the
/// H3 row whose text is only that rule. Overlap between the two is a property of
/// the document, not a defect in the reading.
///
/// No judgement about what a section *is*. A '### Worked example' comes back
/// with that heading attached, because deciding which prose illustrates and
/// which prose governs is exactly the inference this layer does not perform.
fn heading_span(lines: &[&str], i: usize, level: usize) -> (usize, usize) {
    let mut end = lines.len();
    for (j, l) in lines.iter().enumerate().skip(i + 1) {
        if let Some(h) = heading_level(l) {
            if h <= level {
                end = j;
                break;
            }
        }
    }
    (i + 1, end)
}

/// 1-3 for '## '/'### '/'# '; None for anything else, including a '#' inside
/// prose or a code fence. Deliberately narrow: a heading is declared structure,
/// and a reader that guesses at headings invents the document it reads.
fn heading_level(line: &str) -> Option<usize> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    if rest.starts_with(' ') {
        Some(hashes)
    } else {
        None
    }
}

/// Escapes so a section's text can ride in a tab-separated row and come back
/// out unchanged. Round-trips: unescape(escape(t)) == t.
fn escape_text(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for ch in t.chars() {
        match ch {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => {}
            _ => o.push(ch),
        }
    }
    o
}

/// Where the declarative artifacts live. The environment answers first, so an
/// installed binary reads the repo the caller pointed it at; the walk upward
/// stays as the in-repo default.
fn artifacts_dir(bundle: &Path) -> PathBuf {
    for (var, nested) in [("SEM_ARTIFACTS_DIR", false), ("SEM_KNOWLEDGE_REPO", true)] {
        if let Ok(v) = std::env::var(var) {
            let v = v.trim();
            if !v.is_empty() {
                let p = PathBuf::from(v);
                return if nested { p.join("assets/knowledge-semantic") } else { p };
            }
        }
    }
    // The bundle the caller named says which repo they mean; the binary's
    // own location says nothing about it.
    if let Some(root) = repo_root_near(bundle) {
        return root.join("assets/knowledge-semantic");
    }
    let mut cand = exe_dir().join("../..");
    cand = cand.canonicalize().unwrap_or(cand);
    for _ in 0..8 {
        if cand.join("assets/knowledge/index.md").exists() {
            return cand.join("assets/knowledge-semantic");
        }
        match cand.parent() {
            Some(pp) => cand = pp.to_path_buf(),
            None => break,
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let mut cand = cwd;
        for _ in 0..8 {
            if cand.join("assets/knowledge/index.md").exists() {
                return cand.join("assets/knowledge-semantic");
            }
            match cand.parent() {
                Some(pp) => cand = pp.to_path_buf(),
                None => break,
            }
        }
    }
    eprintln!(
        "REFUSED: no ontology found — content readers are ratified knowledge, not free-running\n       prose scraping. Point at a repo with SEM_ARTIFACTS_DIR or SEM_KNOWLEDGE_REPO,\n       or run `sem init` in one."
    );
    std::process::exit(2)
}

/// Walk upward from `start` looking for the bundle marker.
fn repo_root_near(start: &Path) -> Option<PathBuf> {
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

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Every contract the group index names and the repo carries.
fn present_contracts(root: &Path) -> Vec<PathBuf> {
    let Ok(text) = fs::read_to_string(root.join("ontology/index.yaml")) else {
        return vec![];
    };
    let mut out: Vec<PathBuf> = vec![];
    let mut in_groups = false;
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
            break;
        }
        if let Some(c) = body.strip_prefix("contract: ") {
            let path = root.join("ontology").join(c.trim());
            if path.exists() {
                out.push(path);
            }
        }
    }
    out
}

/// A top-level list in a contract, read by line: `- item` under `key:`.
fn contract_list(path: &Path, key: &str) -> Vec<String> {
    let Ok(text) = fs::read_to_string(path) else {
        return vec![];
    };
    let mut out: Vec<String> = vec![];
    let mut in_list = false;
    for line in text.lines() {
        if line.starts_with(&format!("{key}:")) {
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
            break;
        }
    }
    out
}

/// The pattern ids this repo has ratified, read from the contracts it carries.
/// A reader with no declaration does not run: emitting rows for a shape nobody
/// ratified is the extractor making claims about prose, which is exactly the
/// thing the layer exists to avoid.
fn ratified_patterns(root: &Path) -> std::collections::HashSet<String> {
    present_contracts(root)
        .iter()
        .flat_map(|p| contract_list(p, "patterns"))
        .collect()
}

/// The type words the roster and roll readers bind to. Ratified vocabulary
/// belongs in the contract beside the pattern that uses it, not in the reader:
/// a vocabulary in the code is a vocabulary nobody outside it can point at.
fn type_vocabulary(root: &Path) -> Vec<String> {
    for path in present_contracts(root) {
        let words = contract_list(&path, "type_vocabulary");
        if !words.is_empty() {
            return words;
        }
    }
    vec![]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Missing arguments are a caller's mistake, not an impossible world: say what was
    // wanted and leave with the code every other refusal uses. A traceback would make
    // a scripting error look like a crash worth reporting.
    if args.is_empty() {
        eprintln!("REFUSED: usage: sem-patterns <bundle-dir> [out-dir] — no bundle named");
        std::process::exit(2);
    }
    if args.len() < 2 {
        eprintln!("REFUSED: usage: sem-patterns <bundle-dir> [out-dir] — no output directory named");
        std::process::exit(2);
    }
    let bundle_dir = Path::new(&args[0]);
    let out = Path::new(&args[1]);
    if let Err(e) = fs::create_dir_all(out) {
        eprintln!("REFUSED: cannot create '{}': {e}", out.display());
        std::process::exit(2);
    }
    if !bundle_dir.is_dir() {
        eprintln!("REFUSED: '{}' is not a bundle directory — nothing to read", bundle_dir.display());
        std::process::exit(2);
    }
    let root = artifacts_dir(bundle_dir);
    let ratified = ratified_patterns(&root);
    // The other half of the gate. Templates refuse when a contract names one
    // this build cannot serve; a pattern id named by a contract and read by no
    // one was previously ignored in silence, which is how a typo becomes a
    // reader that never runs and nobody notices.
    const READERS: [&str; 8] = [
        "vocab-v1", "leads-v2", "maker-v1", "procedure-v1",
        "roster-v1", "adjectives-v1", "connection-roll-v1", "section-v1",
    ];
    let mut unknown: Vec<(String, String)> = Vec::new();
    for path in present_contracts(&root) {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        for id in contract_list(&path, "patterns") {
            if !READERS.contains(&id.as_str()) {
                unknown.push((id, name.clone()));
            }
        }
    }
    if !unknown.is_empty() {
        eprintln!("REFUSED: pattern id(s) declared by a contract but read by no reader in this build:");
        for (id, owner) in &unknown {
            eprintln!("    {id}   declared by {owner}");
        }
        eprintln!("  A contract naming a reader that does not exist is not a request; it is drift.");
        eprintln!("  Either add the reader, or remove the id.");
        std::process::exit(2);
    }

    let on = |id: &str| ratified.contains(id);
    // The roster and roll readers bind to ratified type words. A repo that
    // ratified those readers without the vocabulary would bind to nothing, and
    // a binding to nothing is not a roster — refuse rather than emit an empty
    // family that looks like a finding.
    let needs_types = on("roster-v1") || on("connection-roll-v1");
    let types = if needs_types { type_vocabulary(&root) } else { vec![] };
    if needs_types && types.is_empty() {
        eprintln!(
            "REFUSED: a contract ratifies the roster/roll readers but no contract declares `type_vocabulary:` — the readers would bind to nothing"
        );
        std::process::exit(2);
    }
    let types: Option<Vec<String>> = if needs_types { Some(types) } else { None };
    let skipped: Vec<&str> = ["vocab-v1", "leads-v2", "maker-v1", "procedure-v1", "roster-v1", "adjectives-v1", "connection-roll-v1", "section-v1"]
        .into_iter()
        .filter(|id| !on(id))
        .collect();

    let bundle = Bundle::load(bundle_dir).expect("bundle load failed");

    let mut vocab = BTreeSet::new();
    let mut leads = BTreeSet::new();
    let mut makers = BTreeSet::new();
    let mut steps = BTreeSet::new();
    let mut nodes = BTreeSet::new();
    let mut adjs = BTreeSet::new();
    let mut rolls = BTreeSet::new();
    let mut sections = BTreeSet::new();
    for c in bundle.concepts() {
        let cid = sid(&c.id);
        let mut cur_type: Option<String> = None;
        let mut cur_inst: Option<String> = None;
        let mut in_roll = false;
        let body_lines: Vec<&str> = c.document.body.lines().collect();
        for (li, line) in body_lines.iter().enumerate() {
            if on("vocab-v1") { if let Some(parts) = vocab_line_ok(line) {
                for p in parts {
                    vocab.insert(format!("{cid}\t{p}\tvocab-v1"));
                }
            } }
            if on("leads-v2") { if let Some(lead) = lead_of(line) {
                leads.insert(format!("{cid}\t{lead}\tleads-v2"));
            } }
            if on("maker-v1") { if let Some((item, mk)) = maker_of(line) {
                makers.insert(format!("{cid}\t{item}\t{mk}\tmaker-v1"));
            } }
            if on("procedure-v1") { if let Some((n, title)) = step_of(line) {
                steps.insert(format!("{cid}\t{n}\t{title}\tprocedure-v1"));
            } }
            // roster + adjectives share one heading tracker per concept:
            // cur_type tracks the open type section, cur_inst the last real
            // instance under it (cleared by any other heading).
            if let Some(h2) = line.strip_prefix("## ") {
                let h2t = h2.trim().to_string();
                let known = types.as_deref().unwrap_or(&[]).iter().any(|t| *t == h2t);
                cur_type = if known { Some(h2t) } else { None };
                cur_inst = None;
            } else if line.starts_with("### ") {
                cur_inst = match (&cur_type, is_instance_heading(line, types.as_deref().unwrap_or(&[]))) {
                    (Some(_), Some(title)) => Some(title),
                    _ => None,
                };
                if on("roster-v1") {
                    if let (Some(tp), Some(inst)) = (cur_type.clone(), cur_inst.clone()) {
                        nodes.insert(format!("{cid}\t{tp}\t{inst}\troster-v1"));
                    }
                }
            } else if line.starts_with('#') {
                cur_type = None;
                cur_inst = None;
            }
            // connection-roll: the header opens a table, rows follow until the
            // table ends. cur_type is set only for an H2 whose text is a
            // ratified type word, so a lookup table anywhere else in a document
            // cannot bind to an entry.
            if roll_header(line) {
                in_roll = cur_type.as_deref() == Some("Connections") && cur_inst.is_some();
                continue;
            }
            if in_roll {
                if is_table_separator(line) {
                    continue;
                }
                match roll_row(line) {
                    Some((n, unconnected, connected)) => {
                        let conn = cur_inst.clone().unwrap_or_default();
                        rolls.insert(format!("{cid}\t{conn}\t{n}\tun-connected\t{unconnected}"));
                        rolls.insert(format!("{cid}\t{conn}\t{n}\tconnected\t{connected}"));
                    }
                    None => in_roll = false,
                }
                continue;
            }
            if on("section-v1") { if let Some(hl) = heading_level(line) {
                if hl >= 2 {
                    let (start, end) = heading_span(&body_lines, li, hl);
                    let text = body_lines[start..end].join("\n");
                    let bytes = text.len();
                    let heading = line[hl..].trim().to_string();
                    sections.insert(format!(
                        "{cid}\t{hl}\t{heading}\t{}\t{}\t{}\t{}",
                        start + 1,
                        end,
                        bytes,
                        escape_text(&text)
                    ));
                }
            } }
            if on("adjectives-v1") { if let Some(parts) = adjectives_of(line) {
                let owner = cur_inst.clone().unwrap_or_default();
                for a in parts {
                    adjs.insert(format!("{cid}\t{owner}\t{a}\tadjectives-v1"));
                }
            } }
        }
    }

    for (name, rows) in [("vocab", &vocab), ("leads", &leads), ("gear_maker", &makers), ("procedure_step", &steps), ("plot_node", &nodes), ("node_adjective", &adjs), ("connection_roll", &rolls), ("document_section", &sections)] {
        let body: String = rows.iter().map(|r| format!("{r}\n")).collect();
        fs::write(out.join(format!("{name}.tsv")), body).expect("write failed");
    }
    if !skipped.is_empty() {
        eprintln!("readers not ratified here (no contract declares them): {}", skipped.join(", "));
    }
    eprintln!(
        "patterns: {} vocab rows (vocab-v1), {} lead rows (leads-v2), {} maker rows (maker-v1), {} step rows (procedure-v1), {} node rows (roster-v1), {} adjective rows (adjectives-v1), {} connection-roll rows (connection-roll-v1), {} section rows (section-v1)",
        vocab.len(),
        leads.len(),
        makers.len(),
        steps.len(),
        nodes.len(),
        adjs.len(),
        rolls.len(),
        sections.len()
    );
}
