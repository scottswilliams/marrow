//! The readers the absence gates in `absence_gates.rs` ask their questions of:
//! the source walk, the code-only scans over the shared projection, the
//! declaration-drop reader, and the shared-receiver and propagating-call readers.
//!
//! A reader turns source into findings; a gate asserts about findings. Keeping the
//! two apart is what lets each reader carry its own plant probe beside it — the
//! probe that proves the reader is not blind, without which every absence the gate
//! reports could be the reader seeing nothing.

use std::fs;
use std::path::{Path, PathBuf};

use super::source_projection::{
    is_ident_byte, is_test_only_file, last_code_line, last_production_item, production_code,
    without_literals,
};

pub(crate) fn src_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                walk(&path, files);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    files.sort();
    assert!(!files.is_empty(), "the source tree is scanned");
    files
}

/// Every `(file, line)` at which `needle` appears in this crate's *code* — the shared
/// projection, with every comment, string, and char literal blanked to spaces and byte
/// offsets and line breaks preserved.
///
/// A scan of raw lines is not a scan for a shape: it reports a needle that appears in a doc
/// comment or a message, and a gate that reports what it must ignore gets its needle
/// narrowed until it stops seeing real code. Reading the projection is what makes each
/// assertion below — an absence, an exact count, or a live subject — a statement about
/// code.
///
/// `#[cfg(test)]` items are deliberately kept: these gates are about every type and call
/// shape the crate's sources name, and a shape declared in a test module is still declared.
/// The production-only scans below say so in their own name.
pub(crate) fn occurrences(needle: &str) -> Vec<(PathBuf, usize)> {
    let mut found = Vec::new();
    for path in src_files() {
        let source = fs::read_to_string(&path).expect("read source file");
        for line in scanned_lines(&source, needle) {
            found.push((path.clone(), line));
        }
    }
    found
}

/// The 1-based lines of `source` whose *code* carries `needle`.
pub(crate) fn scanned_lines(source: &str, needle: &str) -> Vec<usize> {
    without_literals(source)
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(needle))
        .map(|(index, _)| index + 1)
        .collect()
}

/// The plant probe for the scan above: a needle planted in prose is invisible to it, and
/// one planted in code is not.
///
/// Both halves matter, and they fail differently. A scan that sees prose reports what it
/// must ignore, and the repair is always to narrow the needle until the scan stops seeing
/// real code. A scan that sees nothing at all passes every absence it is asked about and
/// satisfies every "this gate has a live subject" check with a comment — which is the
/// blindness this probe exists to keep out.
#[test]
pub(crate) fn the_symbol_scan_reads_code_and_not_prose() {
    let sample = r##"
// forbidden_shape in a line comment
/* forbidden_shape in a block /* nested */ comment */
/// forbidden_shape in a doc comment
pub(crate) fn keeper<'a>(text: &'a str) -> char {
    let quoted = "forbidden_shape in a string";
    let raw = r#"forbidden_shape in a raw string"#;
    let message = format!("forbidden_shape: {text}");
    forbidden_shape();
    'x'
}
"##;

    assert_eq!(
        scanned_lines(sample, "forbidden_shape"),
        vec![9],
        "only the call is code; the comments, the literals, and the message are not",
    );
    assert!(
        scanned_lines(sample, "fn keeper").len() == 1,
        "the projection keeps the code around the blanked regions",
    );
}

// ---- Structural scans over production code only.
//
// These scans read the shared `source_projection`: the source with every comment, string,
// char literal, and `#[cfg(test)]` item blanked to spaces, byte offsets and line breaks
// preserved. The projection's plant probes live here, beside its consumers.

/// Every `(file, line)` at which `needle` appears in production code.
pub(crate) fn production_occurrences(needle: &str) -> Vec<(PathBuf, usize)> {
    let mut found = Vec::new();
    for path in src_files() {
        if is_test_only_file(&path) {
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source file");
        let code = production_code(&source);
        for (index, line) in code.lines().enumerate() {
            if line.contains(needle) {
                found.push((path.clone(), index + 1));
            }
        }
    }
    found
}

pub(crate) fn production_code_of(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file);
    production_code(&fs::read_to_string(path).expect("read source file"))
}

/// The production code of a whole module directory, concatenated.
///
/// A module split across sibling files is still one search space: the siblings see
/// their parent's private items, so scanning only `mod.rs` would leave the rest of
/// the module unscanned while still reporting a clean result.
pub(crate) fn production_code_of_module(module: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(module);
    let mut code = String::new();
    let mut scanned = 0usize;
    for path in src_files() {
        if !path.starts_with(&dir) || is_test_only_file(&path) {
            continue;
        }
        code.push_str(&production_code(
            &fs::read_to_string(&path).expect("read source file"),
        ));
        code.push('\n');
        scanned += 1;
    }
    assert!(
        scanned > 0,
        "the `{module}` module has no production source; the scan root moved"
    );
    code
}

/// A source file's path relative to `src`, as the stable key for the inventories
/// below. The bare file name is ambiguous once a crate has subdirectories — this
/// crate has two `durable.rs` and several `mod.rs` — so two audited sites in
/// different modules would key alike and one could be substituted for the other.
pub(crate) fn src_relative(path: &Path) -> String {
    path.strip_prefix(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        .expect("a source path lies under src")
        .to_string_lossy()
        .into_owned()
}

/// The scanner sees code and only code. Each probe is a shape a literal-blind scan would
/// get wrong: a needle hidden in a comment or a string reads as a hit, and a needle in
/// real code beside them must still be found.
#[test]
pub(crate) fn the_production_scanner_reads_code_and_not_prose() {
    let sample = r##"
// forbidden_shape in a line comment
/* forbidden_shape in a block /* nested */ comment */
pub(crate) fn keeper<'a>(text: &'a str) -> char {
    let quoted = "forbidden_shape in a string";
    let raw = r#"forbidden_shape in a raw string"#;
    let byte_raw = br"forbidden_shape and a trailing backslash \";
    let byte_raw_hashed = br#"forbidden_shape with an inner "quote" and a backslash \"#;
    let c_raw = cr"forbidden_shape in a C raw string \";
    let byte_escaped = b"forbidden_shape with an escaped backslash \\";
    let tick = '\'';
    let ticked = ['\'','a', adjacent_call()];
    forbidden_shape();
    'x'
}

#[cfg(test)]
mod tests {
    fn hidden() {
        forbidden_shape();
    }
}

#[cfg(test)]
#[path = "elsewhere.rs"]
mod elsewhere;

pub(crate) fn after(): {}
"##;
    let code = production_code(sample);
    assert_eq!(
        code.matches("forbidden_shape").count(),
        1,
        "exactly the one real call site survives:\n{code}",
    );
    assert!(
        code.contains("fn keeper<'a>(text: &'a str)"),
        "lifetimes are code, not char literals:\n{code}",
    );
    assert_eq!(
        code.matches('\'').count(),
        2,
        "the only quotes the projection keeps are the two lifetime ticks. An escaped-quote \
         literal measured from the backslash rather than past the escape's payload returns \
         3 for the four bytes of `'\\''`, leaving a stray quote that pairs with the next \
         one and blanks the code between them:\n{code}",
    );
    assert!(
        code.contains("adjacent_call()"),
        "the call beside a pair of char literals is code and survives whole:\n{code}",
    );
    assert!(
        code.contains("fn after"),
        "scanning continues past a blanked test module:\n{code}",
    );
    assert!(
        !code.contains("mod tests"),
        "the test module is blanked:\n{code}",
    );
    assert!(
        !code.contains("elsewhere.rs"),
        "an out-of-line test module declaration is blanked:\n{code}",
    );
    assert_eq!(
        code.len(),
        sample.len(),
        "byte offsets are preserved so a reported line is the source's own",
    );
    assert_eq!(
        code.lines().count(),
        sample.lines().count(),
        "line numbering is preserved",
    );
}

/// The projection over the real tree still contains the production shapes it must see,
/// and no longer contains the test-only ones. A scanner that blanked too much would pass
/// every absence gate below while proving nothing.
#[test]
pub(crate) fn the_production_scanner_still_sees_the_real_compiler() {
    let compile = production_code_of("compile.rs");
    for shape in [
        "fn drive(",
        "fn analyze_project(",
        "enum SemanticOutcome",
        "struct Artifacts",
        "fn all_available(",
    ] {
        assert!(
            compile.contains(shape),
            "the projection lost a production shape: {shape}",
        );
    }
    let diag = production_code_of("diag.rs");
    assert!(
        diag.contains("fn absorb("),
        "the projection lost the collector's production surface",
    );
    assert!(
        !diag.contains("fn expect_complete("),
        "a test-only helper must not survive the projection",
    );
}

/// The projection reaches the END of every scanned production file. The sentinels above
/// sit at the top and middle of two files; a blanking bug that runs away — an
/// unterminated literal, an unrecognised raw-string spelling — erases a file's tail
/// instead, and every gate scanning for a shape in that tail then passes because the
/// shape was erased rather than absent. The sentinel is derived per file, so it covers
/// files no list here names and needs no maintenance when a file gains a declaration.
#[test]
pub(crate) fn the_projection_reaches_the_end_of_every_scanned_file() {
    let mut unqualified: Vec<PathBuf> = Vec::new();
    for path in src_files() {
        let source = fs::read_to_string(&path).expect("read source file");
        // Test-only files are covered too. `occurrences` reads every file in the
        // tree through the literal-blanked projection, so a runaway there erases
        // shapes those scans are asked about exactly as one in a production file
        // does; skipping them left the files with the least review least guarded.
        let (code, sentinel) = if is_test_only_file(&path) {
            (without_literals(&source), last_code_line(&source))
        } else {
            (production_code(&source), last_production_item(&source))
        };
        let Some(sentinel) = sentinel else {
            unqualified.push(path);
            continue;
        };
        // Searched in the projection, not the source: a match in the source can land in a
        // region the projection blanks — the same header text inside a test module — and
        // the gate would then be asking about the tail of the test code it deliberately
        // erased. Every byte of the projection outside a blanked region is the source's.
        let offset = code.rfind(&sentinel).unwrap_or_else(|| {
            panic!(
                "the projection lost the tail of {}: the file's last production item \
                 header `{sentinel}` did not survive blanking",
                path.display(),
            )
        });
        assert_eq!(
            &source[offset..offset + sentinel.len()],
            sentinel,
            "the projection moved the tail of {}: `{sentinel}` survived at a byte offset \
             that is not the one it occupies in the source, so a reported line number \
             would not be the source's own",
            path.display(),
        );
    }
    // A file with no qualifying sentinel is skipped, and a skipped file is a file this
    // gate does not cover. No scanned file is skipped today; if one stops qualifying —
    // its last production item gains a string, a comment, or a char literal — the gate
    // says so instead of quietly narrowing to the files that still happen to qualify.
    assert!(
        unqualified.is_empty(),
        "every scanned file must offer a sentinel this gate can follow to its end; \
         these no longer do: {unqualified:?}",
    );
}

/// The plant probe for the sentinel's REACH: it lands after the last item's opening
/// header, not on it.
///
/// A header sentinel is satisfied by a file whose entire tail is blanked, because
/// the header sits before that tail. This probe holds the derivation to a line the
/// header cannot stand in for.
#[test]
pub(crate) fn the_sentinel_lands_past_the_last_item_header() {
    let sample = "fn first() {\n    let early = 1;\n}\n\nimpl Owner {\n    fn last(&self) -> usize {\n        self.retained\n    }\n}\n";
    assert_eq!(
        last_code_line(sample).as_deref(),
        Some("        self.retained"),
        "the sentinel is the last code-bearing line, which lies inside the last \
         item's body — a header sentinel would answer with the header line and \
         leave every byte after it unguarded",
    );
    let truncated =
        "impl Owner {\n    fn last(&self) -> usize {\n        self.retained\n    }\n}\n"
            .split_once('\n')
            .map(|(header, _)| header.to_string())
            .expect("the sample has a header");
    assert_eq!(
        last_code_line(&truncated).as_deref(),
        Some("impl Owner {"),
        "and a file truncated to its header offers only the header, which is what a \
         runaway leaves behind and what the gate above then fails to find at its \
         source offset",
    );
}

/// The plant-probe for the scan above, in every direction it could disable itself:
/// reading literals or comments as code, missing a drop that sits on another line,
/// mistaking a refusal for a drop, mistaking a report-only check for a builder, and
/// finding no declaring block in the real tree at all.
#[test]
pub(crate) fn the_declaration_drop_scan_finds_a_planted_drop_and_only_a_real_one() {
    let planted = r##"
pub(crate) fn build(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        let commentary = "diagnostics.push(row); continue;";
        let raw = r#"diagnostics.push(row); continue;"#;
        // diagnostics.push(row); continue;
        if bad {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckUnsupported.as_str(),
                file,
                span,
                message,
            ));
            continue;
        }
        ledger.declare(key, occurrence)?;
    }
}
"##;
    assert_eq!(
        drop_sites_in(&production_code(planted)),
        vec![(8, "Code::CheckUnsupported".to_string())],
        "the planted drop is found, and the three literal and comment copies of it \
         are not",
    );

    // The two ways a receiver-spelled scan disables itself: rebinding the collector,
    // and handing it to a helper that reports on the block's behalf. Both are the
    // same drop written differently, and both are permanent probes here.
    let aliased = r##"
pub(crate) fn build(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        let sink = &mut *diagnostics;
        if bad {
            sink.push(SourceDiagnostic::at(
                Code::CheckUnsupported.as_str(),
                file,
                span,
                message,
            ));
            continue;
        }
        ledger.declare(key, occurrence)?;
    }
}
"##;
    assert_eq!(
        drop_sites_in(&production_code(aliased)),
        vec![(6, "Code::CheckUnsupported".to_string())],
        "a rebound receiver is the same drop and must be found",
    );

    // The rebinding written `let mut`, which a scan reading the word after `let ` as
    // the bound name loses entirely.
    let aliased_mut = r##"
pub(crate) fn build(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        let mut sink = &mut *diagnostics;
        if bad {
            sink.push(SourceDiagnostic::at(
                Code::CheckUnsupported.as_str(),
                file,
                span,
                message,
            ));
            continue;
        }
        ledger.declare(key, occurrence)?;
    }
}
"##;
    assert_eq!(
        drop_sites_in(&production_code(aliased_mut)),
        vec![(6, "Code::CheckUnsupported".to_string())],
        "a `let mut` rebinding is the same drop and must be found",
    );

    let delegated = r##"
pub(crate) fn build(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        if bad {
            report_the_defect(diagnostics, at, Code::CheckUnsupported.as_str());
            continue;
        }
        ledger.declare(key, occurrence)?;
    }
}
"##;
    assert_eq!(
        drop_sites_in(&production_code(delegated)),
        vec![(5, "Code::CheckUnsupported".to_string())],
        "handing the collector to a helper is the same drop and must be found",
    );

    let coupled = r##"
pub(crate) fn build(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        if bad {
            refuse_first(&mut refusal, diagnostics, at, row);
            continue;
        }
        ledger.declare(key, occurrence)?;
    }
}
"##;
    assert!(
        drop_sites_in(&production_code(coupled)).is_empty(),
        "a coupling constructor retains the cause it reports and is not a drop",
    );

    let refused = r##"
pub(crate) fn build(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        let occurrence = match resolve(item) {
            Ok(value) => DeclarationOccurrence::Accepted(value),
            Err(_) => DeclarationOccurrence::Refused(refuse_row(diagnostics, at, row)),
        };
        ledger.declare(key, occurrence)?;
    }
}
"##;
    assert!(
        drop_sites_in(&production_code(refused)).is_empty(),
        "refusing through the one constructor is not a drop",
    );

    // The three ways a scan keyed on the bare identifier disables itself: reaching
    // the collector through a field of another value, through a field of `self` —
    // a live production spelling — and through an accessor that returns it. All
    // three are the same drop, and all three are permanent probes here.
    let field_of_a_value = r##"
pub(crate) fn build(cx: &mut Context) {
    for item in items {
        if bad {
            cx.diagnostics.push(SourceDiagnostic::at(
                Code::CheckUnsupported.as_str(),
                file,
                span,
                message,
            ));
            continue;
        }
        cx.ledger.declare(key, occurrence)?;
    }
}
"##;
    assert_eq!(
        drop_sites_in(&production_code(field_of_a_value)),
        vec![(5, "Code::CheckUnsupported".to_string())],
        "a collector reached through a field is the same drop and must be found",
    );

    let field_of_self = r##"
pub(crate) fn build(&mut self) {
    for item in items {
        if bad {
            self.diagnostics
                .push(SourceDiagnostic::at(
                    Code::CheckUnsupported.as_str(),
                    file,
                    span,
                    message,
                ));
            continue;
        }
        self.ledger.declare(key, occurrence)?;
    }
}
"##;
    assert_eq!(
        drop_sites_in(&production_code(field_of_self)),
        vec![(5, "Code::CheckUnsupported".to_string())],
        "a collector reached through a field of `self`, across a line break, is the \
         same drop and must be found",
    );

    let accessor = r##"
pub(crate) fn build(&mut self) {
    for item in items {
        if bad {
            self.diagnostics().push(SourceDiagnostic::at(
                Code::CheckUnsupported.as_str(),
                file,
                span,
                message,
            ));
            continue;
        }
        self.ledger.declare(key, occurrence)?;
    }
}
"##;
    assert_eq!(
        drop_sites_in(&production_code(accessor)),
        vec![(5, "Code::CheckUnsupported".to_string())],
        "a collector reached through an accessor is the same drop and must be found",
    );

    // A closure moves the write off the statement list: nothing is pushed at the
    // drop, and the block reports and leaves all the same.
    let captured = r##"
pub(crate) fn build(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        let mut report = |row| diagnostics.push(row);
        if bad {
            report(SourceDiagnostic::at(
                Code::CheckUnsupported.as_str(),
                file,
                span,
                message,
            ));
            continue;
        }
        ledger.declare(key, occurrence)?;
    }
}
"##;
    assert_eq!(
        drop_sites_in(&production_code(captured)),
        vec![(6, "Code::CheckUnsupported".to_string())],
        "a push captured in a closure is the same drop, made where the closure is \
         called",
    );

    // `.push(` on anything else is not a report. A receiver-reading scan that took
    // every push would report the whole tree and be turned off.
    let unrelated_push = r##"
pub(crate) fn build(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        if bad {
            params.push(resolved);
            self.diagnostics_seen.push(name);
            continue;
        }
        ledger.declare(key, occurrence)?;
    }
}
"##;
    assert!(
        drop_sites_in(&production_code(unrelated_push)).is_empty(),
        "a push onto something that is not the collector is not a report",
    );

    // A block that never declares is not a declaration builder, so a report-only
    // check that pushes and continues is not this defect.
    let report_only = r##"
pub(crate) fn reject_duplicates(diagnostics: &mut DiagnosticCollector) {
    for item in items {
        if seen {
            diagnostics.push(row);
            continue;
        }
    }
}
"##;
    assert!(
        drop_sites_in(&production_code(report_only)).is_empty(),
        "a check that declares nothing is not a declaration builder",
    );

    // The scan must reach declaring blocks in the real tree; if every ledger owner
    // were renamed out from under it, it would pass by scanning nothing.
    let blocks = declaring_block_count();
    assert!(
        blocks >= 6,
        "the scan must see the real declaration builders; it found only {blocks}",
    );
}

/// Every production site at which a row is pushed and the enclosing declaring block
/// is left without declaring the key, as `(file name, line, pushed code)`.
pub(crate) fn declaration_drop_sites() -> Vec<(String, usize, String)> {
    let mut found = Vec::new();
    for path in src_files() {
        if is_test_only_file(&path) {
            continue;
        }
        let name = src_relative(&path);
        let source = fs::read_to_string(&path).expect("read source file");
        for (line, code) in drop_sites_in(&production_code(&source)) {
            found.push((name.clone(), line, code));
        }
    }
    found
}

/// How many declaring blocks the scan finds across production code, so the gate can
/// prove it is scanning something.
pub(crate) fn declaring_block_count() -> usize {
    let mut count = 0;
    for path in src_files() {
        if is_test_only_file(&path) {
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source file");
        count += declaring_blocks(&production_code(&source)).len();
    }
    count
}

/// The `(open, close)` byte offsets of every block whose own statements call
/// `declare(` — the blocks that build a namespace.
pub(crate) fn declaring_blocks(code: &str) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut opens: Vec<usize> = Vec::new();
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'{' => opens.push(at),
            b'}' => {
                if let Some(open) = opens.pop()
                    && code[open + 1..at].contains(".declare(")
                {
                    blocks.push((open, at));
                }
            }
            _ => {}
        }
    }
    blocks.sort_unstable();
    blocks
}

/// The constructors that couple a pushed row to the retained cause. A call handing
/// the collector to one of these is the sanctioned refusal, not a drop: the summary
/// it returns is what the block goes on to declare, and a block that discards it
/// still fails this scan through the `declare(` it never reaches.
pub(crate) const COUPLING_CONSTRUCTORS: &[&str] = &[
    "refuse",
    "refuse_row",
    "refuse_first",
    "refuse_covered",
    "refuse_store",
    "refuse_annotation",
    "refuse_at_earlier_stage",
];

/// Every `let` binding in `body`, as `(bound name, offset of the bound value)`.
///
/// An optional `mut` is skipped: `let mut sink = &mut *diagnostics;` binds `sink`,
/// and reading `mut` as the name would lose the alias and disable the scan for
/// exactly the rebinding it is meant to follow.
pub(crate) fn let_bindings(body: &str) -> Vec<(&str, usize)> {
    let mut bindings = Vec::new();
    let mut at = 0usize;
    while let Some(hit) = body[at..].find("let ") {
        let mut start = at + hit + "let ".len();
        at = start;
        if body[start..].starts_with("mut ") {
            start += "mut ".len();
        }
        let rest = &body[start..];
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        if end == 0 {
            continue;
        }
        let tail_at = start + end;
        let trimmed = body[tail_at..].trim_start();
        let Some(value) = trimmed.strip_prefix('=') else {
            continue;
        };
        let value_at = body.len() - value.trim_start().len();
        bindings.push((&rest[..end], value_at));
    }
    bindings
}

/// The names that stand for the diagnostic collector inside one block: its own
/// identifier, every simple rebinding of it, and every closure that writes to it.
///
/// A rebinding is what defeats a receiver-spelled scan — `let sink = &mut
/// *diagnostics; sink.push(row); continue;` is the same drop written differently —
/// so the alias is followed rather than the spelling trusted. A closure moves the
/// write off the statement list entirely: `let mut report = |row|
/// diagnostics.push(row); … report(row); continue;` reports and drops with no push
/// in sight at the drop, so a closure whose body writes to the collector binds its
/// name into this set too.
pub(crate) fn collector_names<'a>(body: &'a str, closures: &[&'a str]) -> Vec<&'a str> {
    let mut names = vec!["diagnostics"];
    names.extend(closures.iter().copied());
    // A collector constructed inside the block is a collector too. Its rows reach a
    // reader as soon as the block hands them on, so a declaring block that writes a row
    // into a locally built terminal and then drops the key fabricates the same absence
    // as one writing to the caller's. Seeding only on the parameter name would let the
    // defect return simply by binding a fresh collector first.
    for (name, value_at) in let_bindings(body) {
        if body[value_at..].starts_with("DiagnosticCollector::new(") && !names.contains(&name) {
            names.push(name);
        }
    }
    for (name, value_at) in let_bindings(body) {
        let value = &body[value_at..];
        for bound in names.clone() {
            for prefix in ["&mut *", "&mut ", "&*", "&", ""] {
                let spelled = format!("{prefix}{bound}");
                if value.starts_with(&spelled)
                    && !value[spelled.len()..]
                        .starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.')
                {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                    break;
                }
            }
        }
    }
    names
}

/// The names bound to a closure whose body writes to the collector, so a call
/// through the name counts as the write it performs.
pub(crate) fn closure_aliases<'a>(body: &'a str, writes: &[usize]) -> Vec<&'a str> {
    let mut aliases = Vec::new();
    for (name, value_at) in let_bindings(body) {
        let Some((start, end)) = closure_extent(body, value_at) else {
            continue;
        };
        if writes.iter().any(|write| (start..end).contains(write)) && !aliases.contains(&name) {
            aliases.push(name);
        }
    }
    aliases
}

/// The byte range of the closure bound at `value_at`, if the bound value is one: its
/// parameter list through its body, to the closing brace of a block body or to the
/// statement's own `;`.
pub(crate) fn closure_extent(body: &str, value_at: usize) -> Option<(usize, usize)> {
    let bytes = body.as_bytes();
    let mut at = value_at;
    if body[at..].starts_with("move ") {
        at += "move ".len();
    }
    if *bytes.get(at)? != b'|' {
        return None;
    }
    at += 1;
    while *bytes.get(at)? != b'|' {
        at += 1;
    }
    at += 1;
    let mut depth = 0i32;
    while at < bytes.len() {
        match bytes[at] {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' if depth == 1 => return Some((value_at, at + 1)),
            b'}' | b')' | b']' => {
                depth -= 1;
                if depth < 0 {
                    return Some((value_at, at));
                }
            }
            b';' if depth == 0 => return Some((value_at, at)),
            _ => {}
        }
        at += 1;
    }
    Some((value_at, bytes.len()))
}

/// Every offset in `body` at which a `.push(` is written on a receiver expression
/// that names the diagnostic collector, reported at the start of that receiver.
///
/// The receiver is read rather than one spelling matched, so a scan keyed on the
/// bare identifier — which sees `diagnostics.push(` and nothing else — is not
/// defeated by reaching the same collector through a field (`cx.diagnostics.push(…)`
/// and `self.diagnostics.push(…)`, a live production spelling) or through an
/// accessor (`self.diagnostics().push(…)`). A `.push(` on anything else — a vector
/// of parameters, of variants, of rows being built — is not a report and is not read
/// here.
///
/// A collector reached under an unrelated identifier, such as a `self.diags()`
/// accessor, is outside this rule: keying on arbitrary accessor names would read
/// every `.push(` in the tree as a report. Naming the collector field or accessor
/// `diagnostics` is what keeps it in reach.
pub(crate) fn receiver_writes(body: &str) -> Vec<usize> {
    let mut writes = Vec::new();
    let mut at = 0usize;
    while let Some(hit) = body[at..].find(".push(") {
        let push = at + hit;
        at = push + 1;
        let start = receiver_start(body, push);
        if names_the_collector(&body[start..push]) {
            writes.push(start);
        }
    }
    writes
}

/// The start offset of the receiver expression whose `.push(` sits at `push`: the
/// call/field/index chain to its left, with bracketed groups crossed whole and a
/// line break inside the chain followed.
pub(crate) fn receiver_start(body: &str, push: usize) -> usize {
    let bytes = body.as_bytes();
    let mut at = push;
    let mut depth = 0i32;
    while at > 0 {
        let byte = bytes[at - 1];
        match byte {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            b'.' | b'?' | b'_' => {}
            _ if byte.is_ascii_alphanumeric() => {}
            // A chain broken across lines is one receiver; anything else to the left
            // of the break ends it.
            _ if byte.is_ascii_whitespace() => {
                let head = body[..at].trim_end();
                if !head.ends_with(|c: char| c.is_alphanumeric() || "_).]".contains(c)) {
                    return at;
                }
                at = head.len() + 1;
            }
            _ => return at,
        }
        at -= 1;
    }
    at
}

/// Whether `receiver` contains `diagnostics` as a whole identifier.
pub(crate) fn names_the_collector(receiver: &str) -> bool {
    let mut at = 0usize;
    while let Some(hit) = receiver[at..].find("diagnostics") {
        let start = at + hit;
        at = start + 1;
        let before = receiver[..start].chars().next_back();
        let after = receiver[start + "diagnostics".len()..].chars().next();
        if !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            return true;
        }
    }
    false
}

/// The callee name of the call whose argument list encloses `at`, if any: the
/// identifier before the nearest unmatched `(` to the left.
pub(crate) fn enclosing_callee(body: &str, at: usize) -> Option<&str> {
    let bytes = body.as_bytes();
    let mut depth = 0i32;
    let mut cursor = at;
    while cursor > 0 {
        cursor -= 1;
        match bytes[cursor] {
            b')' => depth += 1,
            b'(' if depth == 0 => {
                let head = &body[..cursor];
                let start = head
                    .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .map_or(0, |boundary| boundary + 1);
                return Some(&head[start..]);
            }
            b'(' => depth -= 1,
            b'{' | b'}' | b';' => return None,
            _ => {}
        }
    }
    None
}

/// Every offset inside `body` at which the diagnostic collector is written to: a
/// `.push(` on any receiver naming the collector, a `.push(` on a collector name, a
/// call through a closure that writes to it, and a call handing a collector name to
/// a callee that is not one of the coupling constructors.
///
/// Every form is needed, and each is a way one of the others is defeated. A scan for
/// `diagnostics.push(` alone is defeated by rebinding the receiver, by reaching the
/// collector through a field or accessor, and by hiding the push in a closure; a
/// scan for the receiver alone is defeated by handing the collector to a helper that
/// pushes on the block's behalf.
pub(crate) fn collector_writes(body: &str) -> Vec<usize> {
    let mut writes = receiver_writes(body);
    let closures = closure_aliases(body, &writes);
    for name in collector_names(body, &closures) {
        let mut at = 0usize;
        while let Some(hit) = body[at..].find(name) {
            let start = at + hit;
            at = start + 1;
            let before = body[..start].chars().next_back();
            let rest = &body[start + name.len()..];
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                continue;
            }
            if rest.starts_with(".push(") {
                writes.push(start);
                continue;
            }
            // Calling a closure that writes to the collector is that write, made at
            // the call rather than where the closure was bound.
            if rest.starts_with('(') && closures.contains(&name) {
                writes.push(start);
                continue;
            }
            if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.') {
                continue;
            }
            match enclosing_callee(body, start) {
                Some(callee) if !COUPLING_CONSTRUCTORS.contains(&callee) => writes.push(start),
                _ => {}
            }
        }
    }
    writes.sort_unstable();
    writes.dedup();
    writes
}

/// The 1-based line and pushed code of every write to the diagnostic collector
/// inside a declaring block whose own statement list leaves that block — by
/// `continue`, `break`, or `return` — before reaching a `declare(`.
pub(crate) fn drop_sites_in(code: &str) -> Vec<(usize, String)> {
    let mut sites: Vec<(usize, String)> = Vec::new();
    for (open, close) in declaring_blocks(code) {
        let body = &code[open + 1..close];
        for write in collector_writes(body) {
            if leaves_without_declaring(body, write) {
                sites.push((
                    code[..open + 1 + write].lines().count(),
                    pushed_code(&body[write..]),
                ));
            }
        }
    }
    sites.sort_unstable();
    sites.dedup();
    sites
}

/// The `Code::` constant a pushed row names, which is what the allowlist is keyed
/// on: a site that starts reporting a different cause is a different contract and
/// has to be looked at again. `?` when the row is built elsewhere.
pub(crate) fn pushed_code(rest: &str) -> String {
    let window = &rest[..rest.len().min(160)];
    match window.find("Code::") {
        Some(at) => {
            let tail = &window[at..];
            let end = tail
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
                .unwrap_or(tail.len());
            tail[..end].to_string()
        }
        None => "?".to_string(),
    }
}

/// Whether the statement list containing `push` reaches `continue`/`break`/`return`
/// at its own nesting level before any `declare(` at that level.
pub(crate) fn leaves_without_declaring(body: &str, push: usize) -> bool {
    let bytes = body.as_bytes();
    let mut depth = 0i32;
    let mut at = push;
    while at < bytes.len() {
        match bytes[at] {
            b'{' => depth += 1,
            // The end of the statement list this push sits in.
            b'}' if depth == 0 => return false,
            b'}' => depth -= 1,
            _ if depth == 0 => {
                let rest = &body[at..];
                if rest.starts_with(".declare(") {
                    return false;
                }
                for exit in ["continue", "break", "return"] {
                    if rest.starts_with(exit)
                        && !rest[exit.len()..]
                            .starts_with(|c: char| c.is_alphanumeric() || c == '_')
                    {
                        return true;
                    }
                }
            }
            _ => {}
        }
        at += 1;
    }
    false
}

/// Every `fn` in `code` whose receiver is `&self` and whose body mutates through an
/// interior-mutable owner, sorted by name.
///
/// A body is attributed to the nearest preceding declaration, and a receiver is read from
/// the balanced parameter list rather than the declaration line, so a signature broken
/// across lines is classified by what it says and not by where it wrapped.
pub(crate) fn shared_receiver_mutators(code: &str) -> Vec<&str> {
    const MUTATIONS: [&str; 3] = ["borrow_mut()", "try_borrow_mut(", "get_mut()"];
    let bytes = code.as_bytes();
    let mut found: Vec<&str> = Vec::new();
    let mut at = 0usize;
    while let Some(hit) = code[at..].find("fn ") {
        let start = at + hit;
        at = start + 3;
        if start > 0 && is_ident_byte(bytes[start - 1]) {
            continue;
        }
        let rest = &code[start + 3..];
        let name_len = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        if name_len == 0 {
            continue;
        }
        let name = &rest[..name_len];
        let Some(open) = code[start..].find('(').map(|n| start + n) else {
            continue;
        };
        let Some(params_end) = balanced(bytes, open, b'(', b')') else {
            continue;
        };
        let receiver = code[open + 1..params_end]
            .trim_start()
            .split(',')
            .next()
            .unwrap_or_default()
            .trim();
        if !(receiver == "&self" || receiver.starts_with("&self ")) {
            continue;
        }
        let Some(body_open) = code[params_end..].find('{').map(|n| params_end + n) else {
            continue;
        };
        let Some(body_end) = balanced(bytes, body_open, b'{', b'}') else {
            continue;
        };
        // A nested `fn` inside this body owns its own mutations, so the body is read only
        // up to the first nested declaration.
        let body = &code[body_open..body_end];
        let body = match body.find("fn ") {
            Some(nested) => &body[..nested],
            None => body,
        };
        if MUTATIONS.iter().any(|token| body.contains(token)) {
            found.push(name);
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// The offset of the delimiter closing the one that opens at `from`.
pub(crate) fn balanced(bytes: &[u8], from: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in bytes[from..].iter().enumerate() {
        if *byte == open {
            depth += 1;
        } else if *byte == close {
            depth -= 1;
            if depth == 0 {
                return Some(from + offset);
            }
        }
    }
    None
}

/// The receiver reader classifies by the parameter list, not by the declaration line, and
/// attributes a mutation to the body that spells it.
#[test]
pub(crate) fn the_shared_receiver_reader_separates_a_receiver_from_a_line_break() {
    let planted = "impl R {\n\
    fn shared(&self) -> u8 {\n        self.cell.borrow_mut().take()\n    }\n\
    fn exclusive(&mut self) -> u8 {\n        self.cell.get_mut().take()\n    }\n\
    fn wrapped(\n        &self,\n        other: u8,\n    ) -> u8 {\n        self.cell.borrow_mut().set(other)\n    }\n\
    fn reader(&self) -> u8 {\n        self.cell.borrow().get()\n    }\n\
    fn free(cell: &Cell) -> u8 {\n        cell.borrow_mut().take()\n    }\n}\n";
    assert_eq!(
        shared_receiver_mutators(planted),
        vec!["shared", "wrapped"],
        "an exclusive receiver, a shared reader, and a free function are not this family, \
         and a receiver on its own line is still a receiver",
    );
}

/// Every callee in `body` whose call propagates with `?`, by name, sorted and deduplicated.
///
/// The callee is read by walking back from the operator over its balanced argument list, so
/// a call broken across lines is named by what it calls and a `?` that is not a call's own —
/// on a field, a variable, or a `?Sized` bound — contributes no name.
pub(crate) fn propagating_callees(body: &str) -> Vec<String> {
    let bytes = body.as_bytes();
    let mut found: Vec<String> = Vec::new();
    for (at, _) in body.match_indices('?') {
        let mut before = at;
        while before > 0 && bytes[before - 1].is_ascii_whitespace() {
            before -= 1;
        }
        if before == 0 || bytes[before - 1] != b')' {
            continue;
        }
        let mut depth = 0usize;
        let mut cursor = before - 1;
        let open = loop {
            match bytes[cursor] {
                b')' => depth += 1,
                b'(' => {
                    depth -= 1;
                    if depth == 0 {
                        break Some(cursor);
                    }
                }
                _ => {}
            }
            if cursor == 0 {
                break None;
            }
            cursor -= 1;
        };
        let Some(open) = open else {
            continue;
        };
        let mut start = open;
        while start > 0 && is_ident_byte(bytes[start - 1]) {
            start -= 1;
        }
        if start < open {
            found.push(body[start..open].to_string());
        }
    }
    found.sort();
    found.dedup();
    found
}

/// The propagating-call reader names the call a `?` belongs to, across a line break, and
/// reports nothing for a body whose fallible work does not propagate.
///
/// This is the plant probe the staging gate did without. Without it the gate's subject could
/// be empty — a reader that named nothing would make the census `[]`, which is exactly the
/// state the gate exists to refuse, and it would have refused it for the wrong reason.
#[test]
pub(crate) fn the_propagating_call_reader_names_a_planted_exit() {
    let planted = "{\n    stage(site)?;\n    let value = compute(\n        a,\n        b,\n    )?;\n    other(value);\n}";
    assert_eq!(
        propagating_callees(planted),
        vec!["compute".to_string(), "stage".to_string()],
        "a call broken across lines is named by what it calls",
    );

    let none = "{\n    stage(site);\n    let value = compute(a, b);\n    other(value);\n}";
    assert!(
        propagating_callees(none).is_empty(),
        "a body whose calls do not propagate has no exits to name",
    );

    // A `?` that is not a call's own contributes no name, so the census cannot be padded
    // by a character that never leaves the body.
    let not_a_call = "{\n    let value = optional?;\n    let field = holder.slot?;\n}";
    assert!(
        propagating_callees(not_a_call).is_empty(),
        "a `?` on a value rather than a call is not a propagating callee",
    );
}
