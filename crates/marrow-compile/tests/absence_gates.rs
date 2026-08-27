//! Narrow exact-symbol absence gates over `marrow-compile/src`: the shapes the
//! bounded-diagnostic design deletes must not reappear. Each scan matches an
//! exact type or call shape, never a spelling proxy.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "common/source_projection.rs"]
mod source_projection;
use source_projection::{is_ident_byte, is_test_only_file, production_code, without_literals};

#[path = "absence_gates/readers.rs"]
mod readers;
use readers::{
    declaration_drop_sites, occurrences, production_code_of, production_code_of_module,
    production_occurrences, propagating_callees, shared_receiver_mutators, src_files, src_relative,
};

/// A5: no collection of un-absorbed `ParsedSource` values can exist because the
/// type is never named — the drive destructures the parse result immediately,
/// absorbing its diagnostics terminal and retaining only the AST and the
/// logical broken status.
#[test]
fn parsed_source_is_never_named_in_the_compiler() {
    let found = occurrences("ParsedSource");
    assert!(
        found.is_empty(),
        "ParsedSource must not be named (A5 un-absorbed-set absence): {found:?}"
    );
}

/// Every production diagnostic producer writes through the one bounded
/// collector; no raw mutable diagnostic vector parameter survives.
#[test]
fn no_mutable_source_diagnostic_vector_exists() {
    let found = occurrences("&mut Vec<SourceDiagnostic");
    assert!(
        found.is_empty(),
        "&mut Vec<SourceDiagnostic> must not exist: {found:?}"
    );
}

/// The collector has no raw-vector merge: syntax terminals enter through
/// `absorb_syntax`, finished compiler terminals through `absorb`.
///
/// The shapes scanned for are ones that can exist. The needle this replaced —
/// `extend(Vec<SourceDiagnostic` — is a byte sequence no compiling Rust can carry:
/// a call site writes the value and not the type, a turbofish spells `Vec::<`, and
/// a bound spells `Extend<` with a capital E. It was green on every possible tree,
/// so the property above had no enforcement artifact at all.
#[test]
fn no_raw_source_diagnostic_vector_extend_exists() {
    // The collector's own surface, censused. Scanning CALL SITES by receiver
    // spelling asked the wrong question: an inherent `extend` reached through any
    // binding this list does not name — `sink.extend(rows)`, or a receiver written
    // across two lines — is the same raw merge and matched none of the spellings.
    // A method the collector does not have cannot be called by any spelling.
    let methods = collector_methods();
    assert_eq!(
        methods,
        vec![
            "new",
            "push",
            "absorb",
            "absorb_syntax",
            "finish",
            "admit",
            "absorb_limited",
        ],
        "the collector's method surface changed; syntax terminals enter through \
         `absorb_syntax` and finished terminals through `absorb`, and a merge that \
         takes a raw vector is the shape this gate deletes"
    );
    let traits = occurrences("Extend<SourceDiagnostic");
    assert!(
        traits.is_empty(),
        "a diagnostic sink gained the `Extend` trait, which is a raw-vector merge \
         written through the trait door instead of an inherent one: {traits:?}"
    );
}

/// The method names declared in the one `impl DiagnosticCollector` block, in
/// declaration order.
fn collector_methods() -> Vec<String> {
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("diag.rs"),
    )
    .expect("read the collector owner");
    let code = production_code(&source);
    let at = code
        .find("impl DiagnosticCollector {")
        .expect("the collector's inherent block is declared, so this census has a subject");
    balanced_block(&code[at..])
        .lines()
        .filter_map(declared_method_name)
        .collect()
}

/// The name a line declares as a method, if it declares one.
fn declared_method_name(line: &str) -> Option<String> {
    let text = line.trim();
    let rest = text
        .strip_prefix("pub(crate) fn ")
        .or_else(|| text.strip_prefix("pub fn "))
        .or_else(|| text.strip_prefix("fn "))?;
    let end = rest
        .find(|character: char| !is_ident_byte(character as u8))
        .unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

/// The text between the first `{` in `code` and the `}` that closes it.
fn balanced_block(code: &str) -> &str {
    let bytes = code.as_bytes();
    let open = code.find('{').expect("a block opens");
    let mut depth = 0usize;
    for (index, byte) in bytes.iter().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return &code[open + 1..index];
                }
            }
            _ => {}
        }
    }
    panic!("the block does not close");
}

/// The plant probe for the surface census: an inherent `extend` added to the block
/// is seen however its receiver is later spelled, and a nested block does not end
/// the census early.
#[test]
fn the_surface_census_sees_an_added_merge_whatever_calls_it() {
    let planted = "impl DiagnosticCollector {\n    pub(crate) fn push(&mut self) {\n        if true {\n            return;\n        }\n    }\n    fn extend(&mut self, rows: Vec<SourceDiagnostic>) {}\n}\n";
    let names: Vec<String> = balanced_block(planted)
        .lines()
        .filter_map(declared_method_name)
        .collect();
    assert_eq!(
        names,
        vec!["push".to_string(), "extend".to_string()],
        "the census reads past a nested block and sees the added merge",
    );
}

/// Every declaration that retains a diagnostic row is enumerated here WITH what
/// drains it.
///
/// The scan matches the SHAPE — a variant declaration whose payload list carries the
/// row type — rather than one spelling of it. Spelling `Pending(SourceDiagnostic)`
/// saw the instantiation limit's slot and was blind to the generation budget's,
/// which is a two-field variant holding the same row across the same distance; the
/// gate reported "exactly one" while eight declarations and three live cross-owner
/// slots existed. Keyed on the declaration text rather than a line number, so the
/// list survives the files around it moving.
///
/// Two are the collector's own row sources, and two are terminals a stage hands its
/// caller — both outside the class this gate bounds. Two hold a row from its
/// construction to the caller that pushes it at the same site. The last two are the
/// class that matters: a located row held across whole later owners.
#[test]
fn every_row_retaining_declaration_is_enumerated_with_its_drain() {
    let found: Vec<(String, String)> = row_retaining_variants()
        .into_iter()
        .map(|(path, _, text)| (src_relative(&path), text))
        .collect();
    let expected = [
        // The compile failure terminal, and a phase stop's staged terminal: final
        // outputs, drained by the caller that receives them.
        ("compile.rs", "Diagnostics(NonEmptySourceDiagnostics),"),
        ("compile.rs", "Diagnostics(Vec<SourceDiagnostic>),"),
        // The collector's own row sources, drained by its `admit`.
        ("diag.rs", "One(SourceDiagnostic),"),
        ("diag.rs", "Many(Vec<SourceDiagnostic>),"),
        // A key-scalar refusal's own row and a member refusal's own row: each is
        // built and pushed at one site, so neither outlives its caller.
        ("durable/key_scalars.rs", "Row(Box<SourceDiagnostic>),"),
        ("types/build.rs", "Row(SourceDiagnostic),"),
        // The two that are held ACROSS owners. The budget's located crossing lives
        // in two slots — the terminal class and the continued class — drained by
        // `take_located` for the crossing that located it and by
        // `merge_generation_crossing` for whatever is still pending at a publishing
        // seam. The instantiation limit's located row is drained by
        // `take_generic_diagnostics` at the stage that reports.
        (
            "types/generation.rs",
            "Pending(GenerationKind, SourceDiagnostic),",
        ),
        ("types/mod.rs", "Pending(SourceDiagnostic),"),
    ];
    let expected: Vec<(String, String)> = expected
        .into_iter()
        .map(|(file, text)| (file.to_string(), text.to_string()))
        .collect();
    assert_eq!(
        found, expected,
        "a new declaration retaining a diagnostic row must be enumerated above with \
         what drains it, and added here deliberately",
    );
}

/// Every variant declaration in production code whose payload list retains a
/// `SourceDiagnostic`, as `(file, line, the declaration)`.
///
/// A variant declaration, not a construction: a construction spells the enum's path
/// with `::`, and the payload of a match arm is a binding rather than a retention.
fn row_retaining_variants() -> Vec<(PathBuf, usize, String)> {
    let mut found = Vec::new();
    for path in src_files() {
        if is_test_only_file(&path) {
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source file");
        for (index, line) in production_code(&source).lines().enumerate() {
            let text = line.trim();
            let Some(open) = text.find('(') else { continue };
            let name = &text[..open];
            if name.is_empty()
                || !name.starts_with(|first: char| first.is_ascii_uppercase())
                || !name.bytes().all(is_ident_byte)
                || !text.contains("SourceDiagnostic")
                || text.contains("::")
            {
                continue;
            }
            found.push((path.clone(), index + 1, text.to_string()));
        }
    }
    found.sort();
    found
}

/// The plant probe for the retention scan: it sees a one-field variant and a
/// two-field one, and does not mistake a construction or a match arm for either.
#[test]
fn the_retention_scan_sees_every_payload_shape() {
    let planted = "\nenum Slot {\n    Held(SourceDiagnostic),\n    Kept(GenerationKind, SourceDiagnostic),\n    Open,\n}\n";
    let shapes: Vec<&str> = planted
        .lines()
        .map(str::trim)
        .filter(|text| {
            text.find('(').is_some_and(|open| {
                let name = &text[..open];
                !name.is_empty()
                    && name.starts_with(|first: char| first.is_ascii_uppercase())
                    && name.bytes().all(is_ident_byte)
                    && text.contains("SourceDiagnostic")
                    && !text.contains("::")
            })
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            "Held(SourceDiagnostic),",
            "Kept(GenerationKind, SourceDiagnostic),",
        ],
        "both payload shapes are retentions; spelling one of them is how the second \
         went uncounted",
    );
}

/// Cross-crate recurrence: the compiler never re-collects raw syntax rows. A
/// syntax terminal enters only through the consuming `absorb_syntax` bridge, so
/// the syntax row type is never held in a vector here.
#[test]
fn no_raw_syntax_diagnostic_vector_exists() {
    let found = occurrences("Vec<Diagnostic>");
    assert!(
        found.is_empty(),
        "Vec<Diagnostic> must not exist in the compiler; absorb the syntax terminal: {found:?}"
    );
}

/// `SourceDiagnostic` declares exactly the two private fields the crate's
/// `compile_fail` privacy doctests name. A `compile_fail` block that names a
/// field which no longer exists still "passes" — it fails to compile for the
/// wrong reason — so the declared field set is pinned here: renaming or adding
/// a field fails this gate and forces the doctests to be rewritten with it.
#[test]
fn source_diagnostic_fields_stay_private() {
    let diag = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("diag.rs"),
    )
    .expect("read the diagnostic owner");
    // Through the shared projection: the split anchor is a declaration, and a doc
    // comment or message carrying that text would otherwise answer for one.
    let diag = without_literals(&diag);
    let body = diag
        .split_once("pub struct SourceDiagnostic {")
        .expect("the public diagnostic type is declared")
        .1;
    // The declaration ends at the first line that is exactly the closing brace, so a
    // doc comment or attribute containing `}` cannot truncate the field list and let a
    // newly added public field pass unseen.
    let fields: Vec<&str> = body
        .lines()
        .map(str::trim)
        .take_while(|line| *line != "}")
        .filter(|line| !line.is_empty() && !line.starts_with("//") && !line.starts_with("#["))
        .map(|line| {
            line.split_once(':')
                .expect("a struct field declares a type")
                .0
        })
        .collect();
    assert_eq!(
        fields,
        ["file", "payload"],
        "the privacy doctests in lib.rs name these exact fields; update them together"
    );

    // The doctests are the enforcement; this gate only pins the names they must use,
    // so assert they actually name each declared field rather than trusting the note.
    // Raw source, deliberately: the doctests being pinned LIVE in doc comments, and
    // the shared projection blanks those. This is the one shape in the suite whose
    // subject is prose.
    let lib = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("lib.rs"),
    )
    .expect("read the crate root");
    let doctests = lib
        .split_once("pub mod source_diagnostic_privacy_doctests {")
        .expect("the privacy doctest module is declared")
        .1;
    for field in fields {
        assert!(
            doctests.contains(&format!("diagnostic.{field}")),
            "the privacy doctests must read `diagnostic.{field}`, or a renamed field \
             silently loses its compile_fail proof"
        );
    }
}

/// The collector is one concrete private type: no generic collector or the
/// retired generic counter family reappears.
///
/// Read through the shared projection, like every other scan in this suite. Reading
/// raw source made both halves lie in opposite directions: the live-subject half
/// was satisfied by any doc comment or diagnostic message naming the type, so after
/// a rename the "update this scan" guard kept passing while the two needles scanned
/// for a concept the crate no longer had — and the absence half fired on the
/// forbidden name written in a comment.
#[test]
fn the_collector_is_concrete_not_generic() {
    let mut declarations: Vec<(String, bool)> = Vec::new();
    for path in src_files() {
        let source = fs::read_to_string(&path).expect("read source file");
        // Production code, not every declaration the sources name: read through the
        // literal-blanked projection alone, a `#[cfg(test)]` decoy satisfied the
        // live subject, so the "if it was renamed, update this scan" guard kept
        // passing over a production tree that no longer had the type.
        let code = production_code(&source);
        for generic in struct_declarations(&code, "DiagnosticCollector") {
            declarations.push((src_relative(&path), generic));
        }
        assert!(
            !code.contains("BoundedDiagnosticCounter"),
            "{} names the retired generic counter family",
            path.display()
        );
    }
    assert_eq!(
        declarations,
        vec![("diag.rs".to_string(), false)],
        "the collector is declared exactly once in production code, and concretely: \
         a generic parameter list on it is the shape this gate deletes"
    );
}

/// For every production declaration of `struct <name>`, whether a generic parameter
/// list follows the name.
///
/// The tokens after the name are read through the projection, whose comments are
/// blanked to spaces, so `struct DiagnosticCollector /* gap */ <T>` reads as the
/// generic declaration it is. A substring test for `DiagnosticCollector<` sees the
/// name and the `<` as non-adjacent and calls it concrete.
fn struct_declarations(code: &str, name: &str) -> Vec<bool> {
    let needle = format!("struct {name}");
    code.match_indices(&needle)
        .filter(|(at, _)| {
            code.as_bytes()
                .get(at + needle.len())
                .is_none_or(|byte| !is_ident_byte(*byte))
        })
        .map(|(at, _)| code[at + needle.len()..].trim_start().starts_with('<'))
        .collect()
}

/// The plant probe for the declaration reader, in both directions: a generic
/// parameter list separated from the name by a comment is generic, and a longer
/// name that merely starts with the same text is not this declaration at all.
#[test]
fn the_struct_declaration_reader_sees_a_separated_generic_list() {
    let separated = production_code("struct DiagnosticCollector /* gap */ <T> {}\n");
    assert_eq!(
        struct_declarations(&separated, "DiagnosticCollector"),
        vec![true],
        "a comment between the name and its generic list does not make it concrete",
    );
    assert_eq!(
        struct_declarations("struct DiagnosticCollector {}\n", "DiagnosticCollector"),
        vec![false],
        "and the concrete declaration reads as concrete",
    );
    assert!(
        struct_declarations(
            "struct DiagnosticCollectorState<T> {}\n",
            "DiagnosticCollector"
        )
        .is_empty(),
        "a longer name is a different declaration",
    );
    let test_only = production_code("#[cfg(test)]\nstruct DiagnosticCollector;\n");
    assert!(
        struct_declarations(&test_only, "DiagnosticCollector").is_empty(),
        "a test-only declaration is not the production subject: satisfying the live \
         subject with one is how the rename guard kept passing over a production \
         tree that no longer had the type",
    );
}

// --- Bounded analysis facts: the retention shapes this design deletes ---

/// No snapshot field retains a parse tree. The completion and active-call queries
/// re-parse exactly one already-admitted file's already-retained bytes per query, so
/// the retired per-module tree carrier does not reappear and the snapshot's retained
/// field set stays exactly the accounted one.
///
/// The retained-bytes accounting destructures these same fields exhaustively, so a new
/// field is already a build error there; this gate names the set a reader can check
/// against the exported retention term without reading the accounting.
#[test]
fn no_parse_tree_is_retained_for_a_query() {
    let found = occurrences("CompletionModule");
    assert!(
        found.is_empty(),
        "the retired per-module tree carrier must not exist: {found:?}"
    );

    let analysis = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("analysis.rs"),
    )
    .expect("read the analysis fact owner");
    let analysis = without_literals(&analysis);
    let body = analysis
        .split_once("pub struct AnalysisSnapshot {")
        .expect("the snapshot type is declared")
        .1;
    let fields: Vec<&str> = body
        .lines()
        .map(str::trim)
        .take_while(|line| *line != "}")
        .filter(|line| !line.is_empty() && !line.starts_with("//") && !line.starts_with("#["))
        .map(|line| {
            line.split_once(':')
                .expect("a struct field declares a type")
                .0
        })
        .collect();
    assert_eq!(
        fields,
        [
            "input",
            "revision",
            "diagnostics",
            "hover_facts",
            "broken_files",
            "dependency_gaps",
            "document_symbols",
            "symbol_bounded_files",
        ],
        "a new retained snapshot field changes the exported retention term; \
         update the accounting and this gate together"
    );
}

/// The hover fact — the family this row's staging defect belonged to — is not nameable
/// outside the ledger's own module, so a producer-owned carrier for it is a build error
/// rather than a scan finding.
///
/// `HoverFact` is module-private, not `pub(crate)`. Neither `hover_facts: Vec<HoverFact>`
/// on a lowering struct nor `&mut Vec<HoverFact>` on a helper can be written anywhere
/// else in the crate, which is the property the deleted staging violated: it made one
/// body's live fact set a function of the body's length rather than of the snapshot
/// ceiling. This gate keeps the declaration at that visibility.
#[test]
fn the_hover_fact_is_not_nameable_outside_the_ledger() {
    let widened: Vec<(PathBuf, usize)> = occurrences("pub(crate) struct HoverFact")
        .into_iter()
        .chain(occurrences("pub struct HoverFact"))
        .collect();
    assert!(
        widened.is_empty(),
        "widening `HoverFact` past its module lets a producer declare a carrier for it \
         again: {widened:?}"
    );
    assert_eq!(
        occurrences("struct HoverFact").len(),
        1,
        "expected exactly one `HoverFact` declaration; if it moved, move this gate"
    );
}

/// The fact families whose types stay public or crate-visible cannot be closed by
/// visibility, so they are closed by owner: no field or parameter carrying one of them
/// in bulk is declared outside `analysis.rs`, which is where the ledger and its one
/// bounded document-symbol outline live.
///
/// This is a scan over the shapes it names, not a proof about every possible carrier — a
/// producer that wrapped a fact in a struct of its own would pass it. The hover family,
/// which is the one this row's defect belonged to, is closed structurally instead, by
/// `the_hover_fact_is_not_nameable_outside_the_ledger`.
#[test]
fn no_fact_carrier_outside_the_ledger_exists() {
    for forbidden in [
        "&mut Vec<crate::analysis::HoverFact",
        "&mut Vec<(FileIdentity, SourceSpan)>",
        "Vec<(SourceSpan, Box<str>",
    ] {
        let found = occurrences(forbidden);
        assert!(
            found.is_empty(),
            "editor facts must flow through the scoped sink: `{forbidden}` at {found:?}"
        );
    }
    for carrier in ["Vec<DeclSymbol", "Vec<(FileRef, FactSpan)"] {
        let found: Vec<(PathBuf, usize)> = occurrences(carrier)
            .into_iter()
            // The ledger's own module is the analysis module and its fact child: the bulk
            // carriers moved to `analysis/facts.rs` with the ledger they belong to, and the
            // outline carrier stays with the projection that builds it.
            .filter(|(path, _)| {
                !matches!(
                    src_relative(path).as_str(),
                    "analysis.rs" | "analysis/facts.rs"
                )
            })
            .collect();
        assert!(
            found.is_empty(),
            "only the ledger's own module carries editor facts in bulk: `{carrier}` at \
             {found:?}"
        );
    }
}

/// The fact ledger is one concrete private owner, structurally the sibling of the
/// diagnostic collector: no generic collector shape and no second diagnostic owner.
#[test]
fn the_fact_ledger_is_one_concrete_owner() {
    let mut declared = false;
    for path in src_files() {
        let source = fs::read_to_string(&path).expect("read source file");
        let code = without_literals(&source);
        declared |= code.contains("struct AnalysisFactCollector");
        for forbidden in ["AnalysisFactCollector<", "AnalysisDiagnosticCollector"] {
            assert!(
                !code.contains(forbidden),
                "{} declares a forbidden collector shape: `{forbidden}`",
                path.display()
            );
        }
    }
    assert!(
        declared,
        "expected the concrete analysis fact ledger; if it was renamed, update this scan"
    );
}

/// The retired attempt/receipt/epoch fact-transaction vocabulary does not reappear. A
/// snapshot bound crossing refuses the whole snapshot and drops every fact together;
/// there is no partial publication to unwind, so no transaction protocol exists to
/// unwind it.
#[test]
fn no_fact_transaction_protocol_vocabulary_exists() {
    for forbidden in [
        "FactAttempt",
        "FactReceipt",
        "FactEpoch",
        "FactTransaction",
        "TerminalToken",
        "DriveOwner",
    ] {
        let found = occurrences(forbidden);
        assert!(
            found.is_empty(),
            "the retired attempt/receipt protocol must not reappear: `{forbidden}` at {found:?}"
        );
    }
}

/// The compact fact coordinate is derived and owned here: it is an index into the
/// snapshot's own input module order, never a second file-identity family and never
/// an edge into the project owner's identity type.
#[test]
fn no_shadow_file_identity_family_exists() {
    for forbidden in ["ProjectFileId", "FileIdentityTable", "FileIdTable"] {
        let found = occurrences(forbidden);
        assert!(
            found.is_empty(),
            "no shadow file-ID family may exist: `{forbidden}` at {found:?}"
        );
    }
}

/// The compact fact coordinates declare exactly the private field the crate's
/// `compile_fail` privacy doctests rely on. A tuple newtype with a private field
/// cannot be constructed or destructured outside the crate; pinning the declaration
/// here keeps the doctests from passing for the wrong reason after a rename.
#[test]
fn fact_coordinates_declare_private_fields() {
    let analysis = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("analysis.rs"),
    )
    .expect("read the analysis fact owner");
    let analysis = without_literals(&analysis);
    let declaration = "pub(crate) struct FileRef(u16);";
    assert!(
        analysis.contains(declaration),
        "expected the compact coordinate declaration `{declaration}`"
    );
}

/// The public definition fact declares exactly the private fields the crate's coordinate
/// privacy doctests name, so a rename cannot leave a `compile_fail` block passing for the
/// wrong reason.
#[test]
fn definition_fact_fields_stay_private() {
    let analysis = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("analysis.rs"),
    )
    .expect("read the analysis fact owner");
    let analysis = without_literals(&analysis);
    let body = analysis
        .split_once("pub struct Definition {")
        .expect("the public definition fact is declared")
        .1;
    let fields: Vec<&str> = body
        .lines()
        .map(str::trim)
        .take_while(|line| *line != "}")
        .filter(|line| !line.is_empty() && !line.starts_with("//") && !line.starts_with("#["))
        .map(|line| {
            line.split_once(':')
                .expect("a struct field declares a type")
                .0
        })
        .collect();
    assert_eq!(fields, ["file", "name_span", "declaration_range"]);

    // Raw source, deliberately: the doctests being pinned live in doc comments,
    // which the shared projection blanks.
    let lib = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("lib.rs"),
    )
    .expect("read the crate root");
    let doctests = lib
        .split_once("pub mod fact_coordinate_privacy_doctests {")
        .expect("the coordinate privacy doctest module is declared")
        .1;
    assert!(doctests.contains("definition.file"));
}

/// The image is produced at exactly one place. `CheckedProgram::encode` is the only
/// caller of `ImageDraft::encode`, and `Driven::into_built` is the only caller of that —
/// so the production projection is the single point at which an image-policy verdict can
/// be taken, and no analysis or tooling path can reach one.
#[test]
fn the_image_is_encoded_at_exactly_one_call_site() {
    let draft_calls = production_occurrences("draft.encode()");
    assert_eq!(
        draft_calls.len(),
        1,
        "ImageDraft::encode has exactly one production call site: {draft_calls:?}",
    );
    let all_calls = production_occurrences(".encode()");
    assert_eq!(
        all_calls.len(),
        2,
        "only the draft call and the checked program's wrapper may encode: {all_calls:?}",
    );
    assert!(
        production_occurrences("ImageDraft::encode").is_empty(),
        "the encoder is reached through the draft, not by an explicit path",
    );
}

/// No phase runs on the strength of an empty diagnostic set. Each continued phase takes
/// its own typed prerequisite, so the only `diagnostics.is_empty()` left in the compiler
/// driver is the non-empty diagnostic set's own constructor guard — and the collector's
/// `is_empty` is test-only, so a production caller cannot reintroduce the pattern at all.
#[test]
fn no_phase_runs_on_an_empty_diagnostic_set() {
    let found = production_occurrences("diagnostics.is_empty()");
    assert_eq!(
        found.len(),
        1,
        "only NonEmptySourceDiagnostics may ask whether a row set is empty: {found:?}",
    );
    let diag = production_code_of("diag.rs");
    assert_eq!(
        diag.matches("fn is_empty(&self) -> bool").count(),
        1,
        "diag.rs declares two logical-emptiness readers — the finished terminal's and \
         the collector's — and exactly the terminal's may be production code; the \
         collector's stays behind cfg(test), which the projection blanks",
    );
}

/// The `debug_assert` sites this crate deliberately keeps, each as its exact statement
/// text. Every one was audited and each is annotated at its line with why the two
/// profiles cannot disagree about it: the guarded condition is unreachable inside a
/// bound the crate already enforces, the write it precedes is idempotent, or nothing
/// downstream reads the value it compares.
///
/// The list is a multiset compared exactly in both directions, so a new site fails and
/// so does a removed one. It pins the statement rather than a per-file count, because a
/// count licenses a *quantity*: deleting one audited guard and adding an unaudited one
/// in the same file substituted silently under a count and does not under this. The
/// statement text is also stable under the line movement that pinning line numbers
/// would churn on.
const PROFILE_GUARD_ALLOWLIST: &[(&str, &str)] = &[
    ("analysis.rs", "debug_assert!("),
    ("analysis/facts.rs", "debug_assert!("),
    // The admission directory's six. Four are pure reads of state both profiles
    // hold — the kind a reservation is written against, that a winner's settlement
    // slot is still `Pending`, and that its binding slot is still vacant. The two
    // `reserved_once` sites read a value the *unconditional* statement above them
    // produced, so the reservation is written in both profiles and only the
    // complaint is conditional.
    ("types/admission.rs", "debug_assert!("),
    ("types/admission.rs", "debug_assert!("),
    ("types/admission.rs", "debug_assert!("),
    ("types/admission.rs", "debug_assert!("),
    (
        "types/admission.rs",
        "debug_assert!(reserved_once,                                          );",
    ),
    (
        "types/admission.rs",
        "debug_assert!(reserved_once,                                          );",
    ),
    (
        "types/metadata.rs",
        "debug_assert!(scratch.seen_rows[index]);",
    ),
    (
        "types/metadata.rs",
        "debug_assert!(scratch.tasks.is_empty());",
    ),
    ("types/mod.rs", "debug_assert_eq!(*active, 1);"),
    ("types/mod.rs", "debug_assert_eq!(*active, 1);"),
    (
        "types/mod.rs",
        "debug_assert_eq!(collections.len(), cache_index);",
    ),
    (
        "types/mod.rs",
        "debug_assert_eq!(id.index() as usize, cache_index);",
    ),
    (
        "types/render.rs",
        "debug_assert_eq!(removed, Some(DisplayNode::Collection(index)));",
    ),
    (
        "types/render.rs",
        "debug_assert_eq!(removed, Some(DisplayNode::Row(row)));",
    ),
    ("types/render.rs", "debug_assert_eq!(removed, Some(node));"),
    ("types/render.rs", "debug_assert_eq!(removed, Some(node));"),
];

/// A profile-dependent guard makes the release build disagree with the debug build about
/// what the compiler proved. None may decide an outcome anywhere in this crate.
///
/// The gate was once scoped to the driver files by name, which said nothing about the
/// checker and analysis owners where every such guard in the crate actually lives. It
/// reads the whole production inventory instead, so a guard added to a file no list here
/// names is a failure rather than a review miss.
#[test]
fn no_profile_dependent_guard_decides_a_compiler_outcome() {
    // A conditional-compilation form has no audited use at all: unlike `debug_assert`,
    // it changes which code exists rather than which checks run.
    for shape in ["cfg!(debug_assertions)", "#[cfg(debug_assertions)]"] {
        let found = production_occurrences(shape);
        assert!(
            found.is_empty(),
            "a profile-dependent guard must not decide a compiler outcome: {shape} at \
             {found:?}",
        );
    }

    let mut found: Vec<(String, String)> = Vec::new();
    for path in src_files() {
        if is_test_only_file(&path) {
            continue;
        }
        let source = fs::read_to_string(&path).expect("read source file");
        let code = production_code(&source);
        let name = path
            .strip_prefix(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
            .expect("a source under this crate's src")
            .to_string_lossy()
            .into_owned();
        for line in code.lines() {
            if line.contains("debug_assert") {
                found.push((name.clone(), line.trim().to_string()));
            }
        }
    }
    found.sort();
    let mut expected: Vec<(String, String)> = PROFILE_GUARD_ALLOWLIST
        .iter()
        .map(|(file, statement)| ((*file).to_string(), (*statement).to_string()))
        .collect();
    expected.sort();
    assert_eq!(
        found, expected,
        "the audited `debug_assert` sites changed. A new one needs the audit the \
         allowlist records — that the two profiles cannot disagree about it — and a \
         removed one needs its entry dropped so this list keeps saying what is actually \
         there",
    );
}

/// The row derives no pending-diagnostic representation and mints no per-artifact cause
/// carrier. The substrate exports no receipt, terminal token, epoch, or candidate key,
/// and this row does not invent one.
#[test]
fn no_attempt_or_receipt_vocabulary_exists() {
    for shape in [
        "attempt",
        "Attempt",
        "receipt",
        "Receipt",
        "epoch",
        "Epoch",
        "candidate_key",
        "CandidateKey",
        "terminal_token",
        "TerminalToken",
    ] {
        let found = production_occurrences(shape);
        assert!(
            found.is_empty(),
            "no per-artifact cause carrier vocabulary may exist: {shape} at {found:?}",
        );
    }
}

/// The durable build reaches a resource only through its `StoreRow` binding, so the
/// second, declaration-side lookup by name and the invariant its disagreement raised
/// are deleted rather than left unreachable.
///
/// The invariant existed because two owners answered "which resource is this store
/// over" — the type registry by name, and the declaration list by name again — and
/// nothing stopped them disagreeing. Carrying `Accepted(ResourceDeclId)` on the row
/// makes the disagreement unrepresentable: a store reaches a record only through a row
/// that already holds the declaration it was built from. Leaving the variant in place
/// would let a later edit reintroduce the second lookup and have somewhere to report
/// it, which is how a structural fix decays back into a runtime check.
///
/// The scan covers this crate's whole source, test modules included, so the two test
/// mappers that named the variant cannot keep it alive either.
#[test]
fn the_durable_resource_disagreement_has_no_invariant_to_report() {
    for deleted in [
        "DurableResourceMissing",
        "records.by_name(&store.resource)",
        "decl.name == store.resource",
    ] {
        let found = occurrences(deleted);
        assert!(
            found.is_empty(),
            "`{deleted}` is replaced by the typed `StoreRow` binding and must not \
             exist: {found:?}",
        );
    }
    // The live subject: the binding that replaced them is present, so the absences
    // above are the absences of a displaced shape and not of a crate that stopped
    // building durable graphs.
    assert!(
        !production_occurrences("StoreResourceBinding::Accepted").is_empty(),
        "the typed store binding must be the live subject of this gate",
    );
}

/// A durable key column's ledger anchor is assembled in exactly one place.
///
/// A store root's key tuple and a branch placement's key tuple are the same shape under
/// the same rules, and each used to spell its own `format!("{path}.{name}")` join — one
/// in `build_one`, one in `build_branch_keys`. Those anchors are the keys of the
/// machine-written `.marrow/ids` ledger: a divergence between the two spellings does not
/// report anything, it silently re-anchors committed durable identity, and
/// `durable_identity_stability.rs` exists because that is invisible to every diagnostic
/// gate. One owner for the join is what makes the two spellings unable to diverge.
///
/// The counts are exact rather than "at most", because a reintroduced inline join would
/// leave `identity_path` behind at one site and pass a mere absence check.
#[test]
fn a_durable_key_anchor_is_joined_in_one_place() {
    let builder = production_code_of("durable.rs");
    for absent in ["KeyParam", "key_param"] {
        assert!(
            !builder.contains(absent),
            "`{absent}` names key syntax; the durable builder reads `KeyTable` rows",
        );
    }
    assert_eq!(
        builder.matches("IdentityKind::Key,").count(),
        2,
        "exactly two sites mint a key anchor: the store root's tuple and a branch's",
    );
    assert_eq!(
        builder.matches("identity_path(").count(),
        2,
        "both key-anchor sites must read the one join, and nothing else may",
    );
    let rows = production_code_of("durable/rows.rs");
    assert!(
        rows.contains("fn identity_path(") && rows.contains("fn over_wide("),
        "the key row table must own the anchor join and the width cap",
    );
}

/// Managed-index admission reads the index row table, so the durable builder names no
/// `index` syntax of its own.
///
/// Every admission rule — the per-root count cap, the projection width cap, the name
/// collision, the singleton rejection, the repeated component, the nested-member
/// component, and the identity-suffix law — used to read the parsed `IndexDecl` and
/// render each argument's path spelling at the moment it needed one. Rendering a path
/// where a rule is enforced is what makes "the same component" a per-caller answer: two
/// rules can disagree about one argument and nothing in the types objects. The table
/// renders each path once, when the row is taken, and classifies its reach there too,
/// so a rule can only ask.
///
/// The scan is the builder's own file. `rows.rs` is where the syntax is read, and the
/// live subject below is that reading — without it the absences are the absences of a
/// module that stopped building indexes.
#[test]
fn the_durable_builder_reads_index_rows_and_not_index_syntax() {
    let builder = production_code_of("durable.rs");
    for absent in [
        "IndexDecl",
        "IndexArg {",
        "field_path_spelling",
        "component.segments",
        "index.args",
    ] {
        assert!(
            !builder.contains(absent),
            "`{absent}` names index syntax; the durable builder reads `IndexTable` rows",
        );
    }
    let rows = production_code_of("durable/rows.rs");
    assert!(
        rows.contains("fn take(indexes: &'a [IndexDecl])") && rows.contains("field_path_spelling"),
        "the index row table must be the one reader of index syntax",
    );
    assert!(
        builder.contains("IndexArgReach::ThroughMember"),
        "the nested-member rule must read the row's classified reach",
    );
}

/// E6 — the durable registry's parallel steering machinery is gone, not merely
/// unused.
///
/// Each of these answered one part of a question the ledger now answers whole: was
/// this root declared, was it parked, was it refused, and has a use of it already
/// been steered. Leaving any of them reachable would let a caller reconstruct the
/// four-way answer from probes again, which is how nine refusal causes came to share
/// one steer.
#[test]
fn the_durable_steering_probes_are_deleted() {
    for deleted in [
        "admission_failed_roots",
        "admission_failed_root_named",
        "not_yet_executable_root_named",
        "admission_steered",
        "StoreBuild::IdentityIncomplete",
        "StoreBuild::Rejected",
    ] {
        let found = production_occurrences(deleted);
        assert!(
            found.is_empty(),
            "`{deleted}` is replaced by the declaration ledger and must not exist: {found:?}"
        );
    }
}

/// The plant-probe for the scan above, in both directions: it must find a needle that
/// is present in production code, and must not find one that appears only inside a
/// string literal. A scan that cannot fail is not a gate.
#[test]
fn the_deletion_scan_reads_production_code_and_only_production_code() {
    assert!(
        !production_occurrences("fn refuse_store").is_empty(),
        "the scan must see production code; if `refuse_store` was renamed, update this probe"
    );
    assert!(
        production_occurrences("{}.{}").is_empty(),
        "the scan must not read string literals: this format spelling exists only \
         inside one, and it is not a sentence a diagnostic rewording could delete"
    );
}

/// E5c — a refusal summary built without a report of its own names the pass that
/// covers it, on an exact allowlist.
///
/// `refuse_covered` is the one constructor that mints a retained cause without
/// pushing the row that reports it. Two shapes need it and no third may: a cause
/// whose owning pass runs later, and a cause an earlier occurrence of the same
/// project-wide anchor already reported. Left open, it would become the way a
/// refusal escapes being reported at all — a refused declaration with no diagnostic
/// anywhere, which is worse than the fabricated absence this lane removes.
#[test]
fn every_covered_refusal_names_its_covering_report() {
    let calls = production_occurrences("refuse_covered(");
    let sites: Vec<(String, String)> = calls
        .iter()
        .map(|(path, line)| {
            let source = fs::read_to_string(path).expect("read source file");
            let code = production_code(&source);
            (src_relative(path), covered_refusal_cause(&code, *line))
        })
        .collect();
    // The definition, the two durable classes that use it — a repeated project-wide
    // identity anchor, reported by the first store to reach it, and a durable value
    // cycle, reported by `types::reject_value_cycles` after lowering — the signature
    // whose annotation names a cause an earlier use already steered to or the shared
    // instantiation limit, and the two declaration sites of that same limit, which
    // the monomorphization owner reports once for the whole pass rather than at each
    // struct field or resource member that hit it.
    //
    // Then the three public-generation-bound declaration sites — a generic function
    // template, a generic struct template, and a generic enum template refused for
    // carrying more type parameters than `maxGenericParams` admits. Each of these is
    // the *second* arm of its refusal: the first declaration to cross the bound takes
    // the budget's one located row and reports it through `refuse_row`, so a later
    // crossing has no row of its own to push and names that first report instead.
    // This is the same one-row-per-pass discipline the instantiation limit above
    // uses, and it is why the covering report always exists.
    //
    // Then the compiler-spelling declaration site: a declared name whose fresh
    // spelling row the generation budget refuses. The budget's one located row is
    // taken by the first crossing in the pass and reported through `refuse_row`;
    // every later crossing names that report, exactly as the two arms above do.
    let allowed: Vec<(String, String)> = COVERED_REFUSAL_SITES
        .into_iter()
        .map(|(file, cause)| (file.to_string(), cause.to_string()))
        .collect();
    assert_eq!(
        sites, allowed,
        "a new `refuse_covered` call site must name the pass that reports its cause \
         and be added here deliberately"
    );
}

/// Each allowlisted site paired with the cause expression it passes.
///
/// The cause expression is what names the covering pass, so keying the allowlist on
/// it is what makes the naming checkable. Keyed on file names alone, the naming
/// lived entirely in the prose beside an assertion that could not see it, and
/// re-pointing a site at a different covering pass left that prose describing the
/// pass the site no longer names — which is exactly what happened to the two member
/// owners when they stopped hardcoding the instantiation limit.
const COVERED_REFUSAL_SITES: [(&str, &str); 11] = [
    // The constructor itself.
    ("decl.rs", "at: DeclarationSite<'_>, code: &'static str"),
    // A repeated project-wide identity anchor, reported by the first store to reach
    // it; and a durable value cycle, reported by `types::reject_value_cycles` after
    // lowering.
    ("durable.rs", "at, Code::CheckDurableIdentity.as_str()"),
    ("durable.rs", "at, Code::CheckRecursion.as_str()"),
    // A constant whose declared type crossed a bound before its shape existed: the
    // bound's one located row belongs to the pass that owns it, and the constant
    // retains that bound as its cause rather than calling the position unsupported.
    ("konst.rs", "declared, cause.code()"),
    // A signature whose annotation names a cause an earlier use already steered to,
    // or a crossed bound: the refusal channel carries the cause, so the site names
    // whichever pass owns it rather than choosing one.
    ("lower/registry.rs", "at, refused.code"),
    // The template owner's Step 0, and the two generic type-declaration owners: the
    // second and later crossings of the generation bound, whose located row the
    // first crossing in the pass already reported through `refuse_row`.
    (
        "lower/registry.rs",
        "at, Code::CheckGenerationLimit.as_str()",
    ),
    (
        "types/build.rs",
        "declared, Code::CheckGenerationLimit.as_str()",
    ),
    (
        "types/build.rs",
        "declared, Code::CheckGenerationLimit.as_str()",
    ),
    // A declared name whose fresh spelling row the generation budget refused, and
    // the spelling table's own coordinate failure, which shares the arm.
    (
        "types/build.rs",
        "declared, Code::CheckGenerationLimit.as_str()",
    ),
    // The two member owners. Since the cause-to-code owner landed, each names the
    // bound that actually refused the member rather than the instantiation limit
    // the pass used to hardcode.
    ("types/build.rs", "declared, cause.code()"),
    ("types/build.rs", "at, cause.code()"),
];

/// The cause expression the `refuse_covered` call on `line` passes, whitespace
/// collapsed. The call's arguments are read to their closing parenthesis, so a site
/// written across several lines is read whole rather than truncated at the line the
/// scan found it on.
fn covered_refusal_cause(code: &str, line: usize) -> String {
    let at = code
        .lines()
        .take(line - 1)
        .map(|text| text.len() + 1)
        .sum::<usize>();
    let call = code[at..]
        .find("refuse_covered(")
        .expect("the scan reported this line because the call is on it");
    let open = at + call + "refuse_covered".len();
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut end = open;
    for (index, byte) in bytes.iter().enumerate().skip(open) {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    end = index;
                    break;
                }
            }
            _ => {}
        }
    }
    // Whitespace collapsed and a trailing comma dropped, so a site written across
    // several lines reads identically to the same site written on one.
    code[open + 1..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(',')
        .to_string()
}

/// E6 — the module and signature namespaces' parallel probe sets are gone, not
/// merely unused.
///
/// Each answered one part of a question its ledger now answers whole: is this
/// dotted path a module of the project, did it parse, did every signature resolve,
/// and did the region behind the signature table run at all. Leaving any of them
/// reachable would let a caller reconstruct the answer from probes again, which is
/// how a module the reader can see came to be reported as one the project does not
/// contain.
#[test]
fn the_module_and_signature_probes_are_deleted() {
    for deleted in [
        "broken_modules",
        "names_broken_module",
        "module_names",
        "FunctionRegistryOutcome",
        "RegistryPhases::unavailable",
    ] {
        let found = production_occurrences(deleted);
        assert!(
            found.is_empty(),
            "`{deleted}` is replaced by the declaration ledger and must not exist: {found:?}"
        );
    }
}

/// E7 — the ledger owns no diagnostic terminal.
///
/// A refusal's row and its retained summary are one statement in the namespace's
/// own collector. A collector constructed inside `decl.rs` would be a second
/// terminal whose rows nothing seals, so a retained cause could name a report no
/// stage ever reports.
#[test]
fn the_declaration_ledger_constructs_no_diagnostic_collector() {
    let code = production_code_of("decl.rs");
    for shape in ["DiagnosticCollector::new(", ".finish()"] {
        assert!(
            !code.contains(shape),
            "`decl.rs` must not own a diagnostic terminal: `{shape}` is present",
        );
    }
}

/// E2 — a declaration builder cannot push a diagnostic and drop the key.
///
/// The shape this lane exists to kill is `diagnostics.push(row); continue;` inside
/// a block that builds a namespace: the row reports the cause once, and every later
/// lookup of the dropped name then reads as *never declared*. Refusing through
/// `refuse`/`refuse_row`/`refuse_first` makes the pushed row and the retained
/// summary one statement, so a raw push that leaves such a block without declaring
/// is the defect reappearing.
///
/// Scanned over the production projection — comments, every string spelling, and
/// `#[cfg(test)]` items blanked, offsets preserved — by brace depth rather than by
/// line, and bounded to blocks that declare, over an exact allowlist of the one
/// category that legitimately drops nothing: a report about a name an earlier
/// declaration already holds, and a `use` import, which is not a ledger namespace
/// at all. Both leave the name answerable, so neither can fabricate an absence.
#[test]
fn no_declaration_builder_pushes_a_row_and_drops_the_key() {
    // Keyed by `(file, reported code)` with an exact count, not by position: two
    // sites in one file reporting the same cause are indistinguishable in a
    // positional list, so one could be swapped for the other with the list still
    // matching, and any reordering of a file would read as a change.
    let allowed: BTreeMap<(&str, &str), usize> = BTreeMap::from([
        (("compile.rs", "Code::CheckImport"), 3),
        (("durable.rs", "Code::CheckType"), 1),
        (("konst.rs", "Code::CheckNameConflict"), 1),
        // Thirteen: seven arms that report a name an earlier *admitted* declaration
        // already holds — the alias table's three collision arms are one arm over
        // one row, so the three reports that differed only in which form they named
        // are one site rendering the form the row states — beside the six claim
        // arms, one per declare loop, that report a name an earlier *written*
        // occurrence took. The claim arms are the same category: the name stays
        // answerable through the occurrence that took it, so neither can fabricate
        // an absence, and settling a second time against one name is not a state
        // the claim can express.
        (("types/build.rs", "Code::CheckNameConflict"), 13),
        // Two: a second resource of one name, reported by the records table and by
        // the claim the first resource took.
        (("types/build.rs", "Code::CheckType"), 2),
    ]);
    let found = declaration_drop_sites();
    let mut shapes: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (file, _, code) in &found {
        *shapes.entry((file.as_str(), code.as_str())).or_default() += 1;
    }
    assert_eq!(
        shapes, allowed,
        "a declaration builder wrote a diagnostic and left its block without \
         declaring the key. Refuse through `refuse`/`refuse_row`/`refuse_first` so \
         the pushed row and the retained cause are one statement; a site that \
         genuinely drops nothing is added here deliberately: {found:?}",
    );
}

/// No non-encodable stand-in stands for a refused operation site.
///
/// While the compiler's descriptors and instruction operands carried a bare `u16` site, a
/// site the bounded plan refused had to travel through that same numeric channel, and
/// `OVER_POLICY_SITE` was the reserved number that did it. A reserved number is only ever
/// one careless comparison away from being read as a real site. The refusal is now a state
/// of the opaque site operand itself, which carries no number at all, so no such constant
/// can exist.
#[test]
fn no_reserved_number_stands_for_a_refused_site() {
    for needle in ["OVER_POLICY_SITE", "u16::MAX, |site|"] {
        let found = occurrences(needle);
        assert!(
            found.is_empty(),
            "`{needle}` reintroduces a numeric stand-in for a refused site: {found:?}",
        );
    }
}

/// NOMLEAF01: a reserved value-type row is never removed from the registry.
///
/// Pass one reserves every struct's and enum's image id before any body resolves, so
/// an earlier fill pass binds that reservation for a verdict that does not exist
/// yet. Removing a refused declaration's row leaves every such reference addressing
/// nothing, and a dangling type argument is a `GenericInvariant` — which outranks
/// diagnostics, so the cause reported at the declaration never reaches the reader.
/// A refused declaration therefore keeps its row and settles `Refused` against the
/// occurrence that took its name; only the name lookups exclude it.
#[test]
fn no_reserved_value_type_row_is_removed_from_the_registry() {
    for shape in [
        "structs.retain",
        "enums.retain",
        "structs.remove",
        "enums.remove",
        "structs.swap_remove",
        "enums.swap_remove",
    ] {
        let found = production_occurrences(shape);
        assert!(
            found.is_empty(),
            "a reserved value-type row must stay addressable so a reference minted \
             before its verdict existed cannot dangle: {shape} at {found:?}",
        );
    }
}

/// A traversal of the struct or enum table, flattened to one line: the text from
/// the table's field access through the end of the chain that reads it.
///
/// Whitespace is collapsed so a rustfmt-wrapped chain reads as one expression, which
/// is what lets the classifier below see a predicate and its scan together.
fn value_type_table_traversals(code: &str) -> Vec<String> {
    let flat = code
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" .", ".")
        .replace(". ", ".");
    let mut found = Vec::new();
    for table in [".structs", ".enums"] {
        let mut from = 0;
        while let Some(offset) = flat[from..].find(table) {
            let start = from + offset;
            found.push(flat[start..start + traversal_extent(&flat[start..])].to_string());
            from = start + table.len();
        }
    }
    found
}

/// How far a traversal beginning at `text` reaches: to the delimiter that closes the
/// construct enclosing it — the end of the chain, of the `for` body, or of the
/// function. Bounding by nesting rather than by a character budget is what keeps a
/// predicate written several lines below its scan inside the scan's own region.
fn traversal_extent(text: &str) -> usize {
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return index,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

/// Every traversal that answers a *source spelling* — the shape that must exclude a
/// refused row — paired with whether it does.
///
/// A name-keyed traversal compares a row's `name` field against a searched-for
/// value. A traversal that reaches its row by index (`[row]`, `.get(row)`) is an
/// id lookup that happens to read the row's name for display; it resolves a
/// reserved id on purpose and must not filter.
fn unfiltered_value_type_name_lookups(code: &str) -> Vec<String> {
    value_type_table_traversals(code)
        .into_iter()
        .filter(|traversal| {
            let name_keyed =
                traversal.contains("name ==") || traversal.contains("name.as_str() ==");
            let mut head = traversal.len().min(60);
            while !traversal.is_char_boundary(head) {
                head -= 1;
            }
            let head = &traversal[..head];
            let row_indexed = head.contains("[row]") || head.contains(".get(row)");
            name_keyed && !row_indexed && !traversal.contains("_is_resolvable(")
        })
        .collect()
}

/// Every lookup over the value-type tables that answers a source spelling excludes a
/// refused row, and every lookup that resolves a reserved id does not.
///
/// The candidate set is *derived*, not pinned: the tables are module-private fields
/// of the registry, so the `types` module is the only code that can traverse them, and every
/// traversal there that compares a row's name is required to test the verdict. A
/// sixth name lookup therefore cannot join the family unfiltered — it is classified
/// by its own shape, not by having been listed here.
///
/// The defect this bounds is not a missing report but a wrong resolution: a refused
/// row is retained with its image index reserved and its body never filled, so a
/// lookup that answers its name hands back a *live empty type*. Every later question
/// asked of that type — a field read, a match arm, a return check — then fabricates
/// an answer about source the compiler had already diagnosed.
#[test]
fn every_value_type_name_lookup_excludes_a_refused_row() {
    let code = production_code_of_module("types");
    assert!(
        unfiltered_value_type_name_lookups(&code).is_empty(),
        "a lookup keyed on a source spelling must answer only for an accepted \
         declaration, so a refused one reaches the ledger steer instead: {:#?}",
        unfiltered_value_type_name_lookups(&code),
    );

    // The classifier is proved live on this exact file rather than assumed: with the
    // filter removed from the source it scans, it must report the two owners it is
    // there to hold. A derivation that silently matched nothing would pass the
    // assertion above and fail here.
    let unfiltered = code
        .replace(" && self.admission.record_is_resolvable(info.type_id)", "")
        .replace(" && self.admission.enum_is_resolvable(info.enum_id)", "");
    assert_eq!(
        unfiltered_value_type_name_lookups(&unfiltered).len(),
        2,
        "the registry answers a value-type spelling once per table, and the \
         classifier sees both: {:#?}",
        unfiltered_value_type_name_lookups(&unfiltered),
    );

    // Every by-id resolver, including the two the admission directory adds: an id
    // lookup answers a reservation the compiler made, not a source spelling, so
    // filtering one on the declaration's settlement would restore the dangling
    // reference the reserved row exists to prevent.
    for lookup in [
        "fn struct_by_type",
        "fn enum_by_id",
        "fn decl_of_record",
        "fn decl_of_enum",
    ] {
        let start = code
            .find(lookup)
            .unwrap_or_else(|| panic!("{lookup} is declared in the type registry"));
        let body = &code[start..start + 200];
        assert!(
            !body.contains("verdict") && !body.contains("is_resolvable"),
            "{lookup} resolves a reserved id, including one a later pass refused; \
             filtering it would restore the dangling reference: {body}",
        );
    }
}

/// The classifier's plant probes. A derived gate that matches nothing passes for the
/// wrong reason, so each shape it must catch — and each it must leave alone — is
/// planted here rather than trusted.
#[test]
fn the_value_type_lookup_classifier_catches_a_new_unfiltered_scan() {
    let planted = "fn static_struct_by_name(&self, name: &str) -> Option<&StructInfo> {\n\
                   \x20   self.structs\n\
                   \x20       .iter()\n\
                   \x20       .find(|info| info.name == name)\n\
                   }\n";
    assert_eq!(
        unfiltered_value_type_name_lookups(planted).len(),
        1,
        "a sixth name lookup added without the verdict filter is caught by its shape",
    );

    let filtered = "fn static_struct_by_name(&self, name: &str) -> Option<&StructInfo> {\n\
                    \x20   self.structs\n\
                    \x20       .iter()\n\
                    \x20       .find(|info| info.name == name \
                    && self.admission.record_is_resolvable(info.type_id))\n\
                    }\n";
    assert!(unfiltered_value_type_name_lookups(filtered).is_empty());

    let delegating = "fn static_struct_by_name(&self, name: &str) -> Option<StructInfo> {\n\
                      \x20   self.view.registry.struct_by_name(name).cloned()\n\
                      }\n";
    assert!(
        unfiltered_value_type_name_lookups(delegating).is_empty(),
        "a reader that delegates to the filtered owner traverses no table at all",
    );

    let by_row = "fn display_name(&self, row: usize) -> &str {\n\
                  \x20   self.structs[row].name.as_str() == text.as_str()\n\
                  }\n";
    assert!(
        unfiltered_value_type_name_lookups(by_row).is_empty(),
        "a row-indexed read resolves a reserved id on purpose and must not filter",
    );
}

/// The module scan's own probe: it must aggregate the whole directory, not just
/// `mod.rs`. A regression to a single file would leave the derived gates above
/// reporting clean over a fraction of their search space, which is the failure mode
/// they exist to prevent.
#[test]
fn the_module_scan_covers_every_sibling_not_only_mod_rs() {
    let whole = production_code_of_module("types");
    let only_mod = production_code_of("types/mod.rs");
    assert!(
        whole.len() > only_mod.len(),
        "the `types` module scan returned no more than `mod.rs` alone; the sibling \
         files are not being read"
    );
    for sibling in [
        "fn build_nominals(",
        "fn place_generic_row(",
        "fn render_best_effort_display(",
    ] {
        assert!(
            whole.contains(sibling),
            "the `types` module scan is missing `{sibling}`, which lives in a sibling \
             file rather than in `mod.rs`"
        );
        assert!(
            !only_mod.contains(sibling),
            "`{sibling}` moved back into `mod.rs`; pick a probe that still proves the \
             siblings are read"
        );
    }
}

/// The tables the gate above derives over are module-private, which is what makes
/// the `types` module the whole search space. A `pub(crate)` on either field would put a
/// name lookup outside the derivation with nothing to catch it.
#[test]
fn the_value_type_tables_are_private_to_their_registry() {
    let code = production_code_of_module("types");
    for field in ["structs: Vec<StructInfo>", "enums: Vec<EnumInfo>"] {
        let start = code
            .find(field)
            .unwrap_or_else(|| panic!("{field} is declared in the type registry"));
        let line_start = code[..start].rfind('\n').map_or(0, |index| index + 1);
        assert_eq!(
            code[line_start..start].trim(),
            "",
            "`{field}` must carry no visibility, so no code outside this module can \
             scan it for a name",
        );
    }
}

/// CQGATE01: no `Expression` variant carries a block or a statement.
///
/// The statement walker binds every field of every arm, so a new block-bearing field
/// on an existing variant stops the build instead of leaving its statements never
/// lowered and never diagnosed. The expression walker covers unread fields with `..`
/// because the defect has no shape there: an expression's operands are expressions,
/// which every arm already walks. That exemption is a property of the syntax tree,
/// so it is checked rather than asserted in prose — the day an expression gains a
/// block, this fails and the expression arms must name their fields too.
#[test]
fn no_expression_variant_carries_a_block() {
    let ast = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../marrow-syntax/src/ast.rs")
            .canonicalize()
            .expect("the syntax owner's ast module"),
    )
    .expect("read ast.rs");
    assert_eq!(
        block_bearing_expression_fields(&ast),
        Vec::<&str>::new(),
        "an `Expression` variant now carries a block. The expression lowering arms \
         cover unread fields with `..`, which would leave that field's statements \
         never lowered and never diagnosed: name the fields as `lower_statement`'s \
         arms do, then narrow this gate",
    );
}

/// The block-bearing shapes named inside `pub enum Expression`, read from production
/// code so a shape spelled in a doc comment or a fixture literal is not one.
fn block_bearing_expression_fields(ast: &str) -> Vec<&'static str> {
    let code = production_code(ast);
    let start = code
        .find("pub enum Expression {")
        .expect("the expression tree is declared");
    let body = &code[start..];
    let end = body
        .find("\n}")
        .expect("the expression tree's declaration closes at column zero");
    let body = body[..end].to_string();
    ["Block", "Statement", "Stmt"]
        .into_iter()
        .filter(|shape| body.contains(shape))
        .collect()
}

/// The scan finds a planted block-bearing field and is not satisfied by the real
/// tree's absence alone — the plant probe the crate's other scanners carry, so a gate
/// that stopped looking cannot pass by looking at nothing.
#[test]
fn the_expression_block_scan_finds_a_planted_block() {
    let planted = "\
/// A doc comment naming Block, which is not a field.
pub enum Expression {
    Name { segments: Vec<Segment> },
    Probe { body: Block },
}
";
    assert_eq!(block_bearing_expression_fields(planted), vec!["Block"]);

    let clean = "\
pub enum Expression {
    Name { segments: Vec<Segment> },
}
";
    assert_eq!(
        block_bearing_expression_fields(clean),
        Vec::<&str>::new(),
        "a tree with no block-bearing field is clean",
    );
}

/// The durable store build stages eager sites **before** work that can still fail.
///
/// The lane's record previously read "every checked refusal inside `build_one` lands
/// before its eager sites are staged", and a staging test was written on that basis. It is
/// false: the first `request_eager_site` is followed by further `?`-propagating calls, so a
/// production abandonment with a nonzero staged-site count is representable. This gate
/// pins the ordering as an artifact rather than leaving the claim to prose — if the body is
/// ever reordered so that nothing fallible follows staging, this fails and the record can
/// be corrected in the other direction.
#[test]
fn fallible_work_follows_the_first_eager_site_staging_in_the_store_build() {
    let code = production_code(
        &fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/durable.rs"))
            .expect("read the durable builder"),
    );
    let body = function_bodies(&code)
        .into_iter()
        .find(|(name, _)| name == "build_one")
        .map(|(_, body)| body)
        .expect("the store build is present, so this gate has a live subject");

    let first_staging = body
        .find("request_eager_site(")
        .expect("the store build stages eager sites");
    let after = &body[first_staging..];

    // Each propagating call is named, not counted. A `?`-character floor is satisfied by
    // whichever exits happen to exist, so it cannot tell a reordering that removed one exit
    // from a body that never had it; and it reads `?` wherever the character falls rather
    // than where a call actually leaves. The subject is the exact set of calls that exit
    // with sites already staged.
    let propagating = propagating_callees(after);
    assert_eq!(
        propagating,
        vec![
            "emit_root_member_sites",
            "member_flat_at_root",
            "request_eager_site",
        ],
        "the calls that can leave the store build with eager sites already staged moved. \
         An empty set would mean nothing fallible follows staging, and the record's \
         'all failures precede staging' reading would be correct after all.",
    );
    for callee in ["emit_root_member_sites(", "member_flat_at_root("] {
        assert!(
            after.contains(callee),
            "`{callee}` runs after the first eager-site staging and can propagate an \
             invariant, so a nonzero staged-site abandonment is reachable",
        );
    }
}

/// Every `fn name` definition in `code`, paired with its brace-matched body.
fn function_bodies(code: &str) -> Vec<(String, String)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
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
        let name = rest[..name_len].to_string();
        let Some(open) = code[start..].find('{').map(|n| start + n) else {
            continue;
        };
        let mut depth = 0i32;
        let mut end = None;
        for (offset, byte) in bytes[open..].iter().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end) = end {
            out.push((name, code[open..=end].to_string()));
        }
    }
    out
}

/// Every producer a lowering call drives reports into staged owners, never into the
/// caller's.
///
/// The custody law is that a body's rows and its editor facts settle only after its batch
/// has committed or run its inverse. Handing a lowering call the caller's own collector
/// publishes its rows the moment they are pushed — while the batch is still armed — so an
/// invariant that aborts the batch afterwards leaves them behind. The capability types
/// make *settlement* unreachable without a consumed guard; this gate pins the other half,
/// that nothing is written where settlement is not needed to make it visible.
///
/// It enumerates the call sites rather than a list of enclosing function names. Naming the
/// enclosing functions is what let the generic-instance drain keep the live collector: the
/// drain lives inside `registry_phases`, which was not on the list, so the gate reported a
/// clean result over a caller it never read.
#[test]
fn every_lowering_call_hands_its_producers_staged_owners() {
    let code = production_code(
        &fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/compile.rs"))
            .expect("read the compile coordinator"),
    );

    let sites = lowering_call_sites(&code);
    // The set is asserted, not merely iterated: a gate that finds no site is a gate that
    // silently checks nothing, and a new lowering entry point must be adjudicated here
    // rather than absorbed.
    let found: Vec<&str> = sites.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        found,
        vec![
            "FnLowerer::check_template",
            "FnLowerer::lower_instance",
            "FnLowerer::lower",
            "FnLowerer::lower_test",
        ],
        "the set of lowering call sites in the compile coordinator moved; each one places \
         its producers' output in staged custody, so a new one is adjudicated here",
    );

    for (name, arguments) in &sites {
        // Whole-token: `staged_facts.sink(` ends with the same bytes as the live ledger's
        // `facts.sink(`, so a substring test would report the staged spelling as the live
        // one and refuse the very shape this gate requires.
        assert!(
            !names_the_live_ledger_sink(arguments),
            "`{name}` hands a producer the live fact ledger, so a body abandoned after \
             writing facts leaves them in the ledger a snapshot is projected from",
        );
        let staged_facts =
            arguments.contains("staged_facts.sink(") || arguments.contains("FactSink::Discarding");
        assert!(
            staged_facts,
            "`{name}` must hand its producer a staged fact owner, or `FactSink::Discarding` \
             where the facts were collected once at the template proof",
        );
        // `check_template` owns its diagnostics in a local collector that its own failure
        // drops, so it takes no collector argument at all; every other call takes one and
        // it must be the staged one.
        if *name != "FnLowerer::check_template" {
            assert!(
                arguments.contains("staged.sink()"),
                "`{name}` hands the lowerer a staged diagnostic collector",
            );
            assert!(
                !arguments.contains("\n                    diagnostics,\n"),
                "`{name}` hands the lowerer the caller's collector, so a refused body's \
                 rows are published while its batch is still armed",
            );
        }
    }
}

/// Whether `arguments` names the live fact ledger's sink as a whole token, rather than a
/// staged owner's sink whose receiver merely ends in the same bytes.
fn names_the_live_ledger_sink(arguments: &str) -> bool {
    arguments.match_indices("facts.sink(").any(|(at, _)| {
        at == 0
            || !arguments.as_bytes()[at - 1].is_ascii_alphanumeric()
                && arguments.as_bytes()[at - 1] != b'_'
    })
}

/// Every `FnLowerer::` lowering call in `code`, with the exact text of its argument list.
fn lowering_call_sites(code: &str) -> Vec<(String, String)> {
    let mut sites = Vec::new();
    for (at, _) in code.match_indices("FnLowerer::") {
        let rest = &code[at..];
        let open = match rest.find('(') {
            Some(open) => open,
            None => continue,
        };
        let name = &rest[.."FnLowerer::".len() + rest["FnLowerer::".len()..open].trim_end().len()];
        if !name.contains("lower") && !name.contains("check_template") {
            continue;
        }
        let mut depth = 0usize;
        let mut end = None;
        for (offset, byte) in rest[open..].bytes().enumerate() {
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end) = end {
            sites.push((name.to_string(), rest[open..=end].to_string()));
        }
    }
    sites
}

/// The three-part fact seam is spelled where it is load-bearing.
///
/// A body's editor facts are charged **live** against the ledger's settled totals, so a
/// body that crosses the snapshot ceiling stops rendering displays inside itself; they are
/// **retained** in a body-local owner; and the **inverse** is that owner's drop. The
/// reachable defect this closes is that `analyze` reads the fact terminal on the
/// diagnostics arm — which a precheck in *another* module makes the arm a suppressed
/// semantic invariant takes — so a body abandoned mid-project published its facts.
///
/// What makes the write-through unrepresentable is the borrow: the sink holds the ledger
/// **shared**, so a producer can charge against the settled totals and cannot retain into
/// them. That single spelling is the enforcement artifact, and it is pinned here because
/// nothing else in the tree states it.
#[test]
fn the_fact_seam_stages_its_retain_and_borrows_the_ledger_shared() {
    let analysis = production_code(
        &fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/analysis/facts.rs"))
            .expect("read the fact ledger owner"),
    );

    assert!(
        analysis.contains("ledger: &'a AnalysisFactCollector,"),
        "the fact sink borrows the ledger shared; an exclusive borrow lets a producer \
         retain into the ledger a snapshot is projected from, which is the write-through \
         this seam replaced",
    );
    assert!(
        !analysis.contains("ledger: &'a mut AnalysisFactCollector"),
        "an exclusive ledger borrow in the fact sink restores the write-through",
    );
    assert!(
        analysis.contains("fn release(self, _authority: &SettlementAuthority) -> ReleasedFacts"),
        "a staged body's facts reach the ledger only against a settlement capability, \
         which only a committed or explicitly erased guard produces",
    );

    // The released value is the sole path from a staged body into the ledger, so a second
    // construction of it would be a settlement with no capability behind it. Its
    // declaration, the destructuring binding in `absorb`, and the return type of `release`
    // are excluded by the token that precedes each, so what is counted is construction.
    let constructions = analysis
        .match_indices("ReleasedFacts {")
        .filter(|(at, _)| {
            let before = analysis[..*at].trim_end();
            !before.ends_with("struct") && !before.ends_with("let") && !before.ends_with("->")
        })
        .count();
    assert_eq!(
        constructions, 1,
        "`ReleasedFacts` is constructed exactly once — in `release`, against the \
         capability — so no path settles a body's facts without one",
    );

    // The ledger keeps no row-admission surface a producer could reach: hover and gap rows
    // exist only on the staged owner.
    assert!(
        !analysis.contains("fn admit_hover") && !analysis.contains("fn admit_gap"),
        "the ledger admits body-produced rows only through `absorb`, against a released \
         staged body",
    );
}

/// The lowering-call scanner sees a planted live-collector call — the standing rule that a
/// gate is assumed vacuous until a plant proves it is not.
///
/// The plant is the exact shape the gate exists to catch and the shape the generic-instance
/// drain actually had: a lowering call handed the caller's `diagnostics` and the live
/// `facts.sink(`. A scanner that read enclosing function names rather than argument lists
/// reported this clean.
#[test]
fn the_lowering_call_scanner_sees_a_planted_live_collector() {
    let planted = "fn registry_phases() {\n    let r = FnLowerer::lower_instance(\n        \
                   txn,\n        records,\n        diagnostics,\n        \
                   facts.sink(module.at),\n        template,\n    );\n}\n";
    let sites = lowering_call_sites(planted);
    assert_eq!(
        sites.len(),
        1,
        "the scanner finds the planted lowering call by its call site, not by the name of \
         the function that encloses it",
    );
    let (name, arguments) = &sites[0];
    assert_eq!(name, "FnLowerer::lower_instance");
    assert!(
        names_the_live_ledger_sink(arguments),
        "the scanner reads the call's own argument list, so a live fact ledger passed \
         there is visible to it",
    );
    assert!(
        !names_the_live_ledger_sink("staged_facts.sink(facts, module.at),"),
        "the staged owner's sink ends in the same bytes as the live ledger's, so the \
         scanner matches whole tokens rather than a suffix",
    );
    assert!(
        !arguments.contains("staged.sink()"),
        "the planted call stages nothing, which is what the gate refuses",
    );

    // And the real coordinator is a live subject for the same scanner.
    let code = production_code(
        &fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/compile.rs"))
            .expect("read the compile coordinator"),
    );
    assert!(
        lowering_call_sites(&code).len() >= 4,
        "the coordinator's lowering calls are found, so the gate has live subjects",
    );
}

/// The over-wide visibility enumeration, recorded rather than asserted in aggregate.
///
/// The previous sweep recorded a *claim* — that every remaining `pub(crate)` item had a live
/// cross-module caller — without the per-item list behind it, and the claim was wrong. This
/// is the list. Each entry names an item this lane widened and the tightest visibility that
/// still compiles, which the compiler itself verified: narrowing further is a build error,
/// so this table cannot drift from the truth without the crate failing to build.
///
/// `ScalingCounts` is the instructive one. It reads as module-local, but
/// `capture_scaling_counts` returns it into `analysis.rs`, so narrowing it is a private-type
/// leak. That is why the enumeration is per item and verified by compilation rather than by
/// a name scan — a scan says it is local, and it is not.
/// The visibility `item` is declared with in `code`, as the enumeration spells it.
fn declared_visibility(code: &str, item: &str) -> Option<String> {
    for line in code.lines() {
        let trimmed = line.trim_start();
        for keyword in ["struct ", "fn ", "const ", "enum ", "type "] {
            for prefix in ["pub(crate) ", "pub(super) ", "pub ", ""] {
                if trimmed.starts_with(&format!("{prefix}{keyword}{item}"))
                    && trimmed[prefix.len() + keyword.len() + item.len()..]
                        .starts_with(|c: char| !c.is_alphanumeric() && c != '_')
                {
                    return Some(match prefix {
                        "" => "private".to_string(),
                        other => other.trim_end().to_string(),
                    });
                }
            }
        }
    }
    None
}

#[test]
fn the_over_wide_visibility_enumeration_is_recorded() {
    // (item, file, visibility after the sweep)
    const ENUMERATION: &[(&str, &str, &str)] = &[
        ("MAX_ADMITTED_SOURCE_BYTES", "issuance.rs", "private"),
        ("MAX_ADMITTED_FILES", "issuance.rs", "private"),
        ("MAX_DERIVED_ROWS", "issuance.rs", "private"),
        ("RegistryInverse", "types/owner_txn.rs", "pub(super)"),
        // The three methods that carry `RegistryInverse` across the surface. Narrowing the
        // type without them is a "more private than its item" error, which is how clippy
        // found that these were over-wide too. They are private rather than `pub(super)`:
        // a private item is visible to its module's descendants, which is exactly the reach
        // `types::owner_txn` needs, while `pub(super)` from `types/mod.rs` would name the
        // crate root and be wider than the type it carries.
        ("enter_template_proof", "types/mod.rs", "private"),
        ("admit_generic_owners", "types/mod.rs", "private"),
        ("restore_generic_owners", "types/mod.rs", "private"),
        ("MetadataBuildCounter", "types/test_probes.rs", "private"),
        ("ReadyBodyMatchCounter", "types/test_probes.rs", "private"),
        ("AliasCycleCounts", "types/test_probes.rs", "pub(super)"),
        (
            "count_ready_body_match_visits",
            "types/test_probes.rs",
            "pub(super)",
        ),
        ("bump_scaling", "types/test_probes.rs", "pub(super)"),
        ("bump_alias_cycle", "types/test_probes.rs", "pub(super)"),
        (
            "capture_alias_cycle_counts",
            "types/test_probes.rs",
            "pub(super)",
        ),
        // Kept wide, with the reason: the type escapes its module through a return value.
        ("ScalingCounts", "types/test_probes.rs", "pub(crate)"),
        // Kept wide: inherent items of a type the coordinator and lowerer both hold.
        ("GenericOwnerTxn", "types/owner_txn.rs", "pub(crate)"),
    ];

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = 0usize;
    for (item, file, visibility) in ENUMERATION {
        let code = production_code(
            &fs::read_to_string(root.join(file))
                .unwrap_or_else(|_| panic!("{file} is present, so this gate has a live subject")),
        );
        // The item's OWN declaration, not a visibility keyword occurring anywhere in the
        // file: `pub(super)` appears on a dozen fields here, so a bare substring test
        // passes whatever the item itself is declared as.
        let declaration = declared_visibility(&code, item).unwrap_or_else(|| {
            panic!("`{item}` is declared in {file}, so this enumeration has a live subject")
        });
        assert_eq!(
            &declaration, visibility,
            "`{item}` in {file} is declared `{declaration}` but the enumeration records \
             `{visibility}`",
        );
        checked += 1;
    }
    assert_eq!(
        checked,
        ENUMERATION.len(),
        "every enumerated item was checked against its file",
    );
}

/// Every method of the type registry that mutates through a shared reference, with the
/// reason its receiver is `&self` rather than `&mut self`.
///
/// The registry holds four `RefCell` owners, so interior mutation is possible from any
/// shared borrow. Confining it to `&mut self` wherever a caller can supply one is what
/// keeps the remaining set small enough to reason about, and this is that remaining set —
/// stated rather than counted, because "twelve or so `&self` mutators" is not a fact anyone
/// can check against the tree.
///
/// Each entry names why the exclusive receiver is unavailable. Two families cover all of
/// them: monomorphization is re-entrant — a resolution walk holding `&TypeRegistry` is what
/// triggers the instantiation that must record into it — and the diagnostic transfer is
/// reached through `LoweringScope::registry()`, which yields a shared borrow.
///
/// The census is of the *spelling* sites, over production code only. A `#[cfg(test)]`
/// affordance is not part of the production confinement and is projected away before the
/// scan. A shared-borrow method that reaches an owner through one of these — `row_directory`
/// is reached that way by `with_metadata_session`, which is how the row directory is
/// mutated through `&self` — is a caller of a stated site, not a twelfth site: the set below
/// is every place in the registry where a shared borrow becomes a mutation.
const SHARED_RECEIVER_INTERIOR_MUTATORS: &[(&str, &str)] = &[
    (
        "adopt_generic_diagnostics",
        "the transfer is reached through a scope that yields a shared registry borrow",
    ),
    (
        "append_anchor",
        "the occurrence stream is appended by passes that hold only `&self`, for the \
         same reason the collection owner mints on first use through one",
    ),
    (
        "enter_template_proof",
        "a proof opens while the resolution that requested it holds the shared borrow",
    ),
    (
        "existing_type_instance",
        "re-entrant: the resolution walk holding the shared borrow is what looks one up",
    ),
    (
        "finish_fill_stack",
        "re-entrant: the fill it closes was entered from under the same shared borrow",
    ),
    (
        "record_active_dependency",
        "re-entrant: recorded during the walk that discovered the dependency",
    ),
    (
        "record_collection_payload_rejection",
        "re-entrant: the rejection is stated where the payload is resolved",
    ),
    (
        "record_limit",
        "re-entrant: the ceiling is reached inside a resolution, not between two",
    ),
    (
        "record_semantic_dependencies",
        "re-entrant: recorded during the walk that resolved them",
    ),
    (
        "row_directory",
        "the classification cache is consulted by projections that hold only `&self`",
    ),
    (
        "settle_fill_batch",
        "re-entrant: the batch settles inside the resolution that opened it",
    ),
    (
        "take_generic_diagnostics",
        "the transfer is reached through a scope that yields a shared registry borrow",
    ),
];

/// The type registry's interior mutation is confined to the stated set.
///
/// This is the enforcement artifact for the confinement, and it is an exact census in both
/// directions: a new `&self` mutator fails until it is stated with its reason, and one that
/// gains an exclusive receiver fails until it is removed. Counting them would not do — the
/// defect this replaces was a signature moving to `&mut self` while the family it belonged
/// to stayed shared, which no total can see.
#[test]
fn the_type_registry_confines_its_interior_mutation_to_a_stated_set() {
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("types")
            .join("mod.rs"),
    )
    .expect("read the type registry");
    let code = production_code(&source);

    let found = shared_receiver_mutators(&code);
    let stated: Vec<&str> = SHARED_RECEIVER_INTERIOR_MUTATORS
        .iter()
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        found, stated,
        "the type registry's shared-receiver interior mutators moved. A new one is a \
         widening of the confinement and must be stated with the reason an exclusive \
         receiver is unavailable; one that vanished has been confined and its entry goes.",
    );
    for (name, reason) in SHARED_RECEIVER_INTERIOR_MUTATORS {
        assert!(
            !reason.is_empty(),
            "`{name}` is stated without the reason its receiver is shared",
        );
    }

    // The scan is reading real code: the registry does hold interior-mutable owners, and a
    // projection that blanked the file would report an empty, trivially matching census.
    assert!(
        code.contains("RefCell"),
        "the registry's interior-mutable owners are still there to confine",
    );
    assert!(!found.is_empty(), "the scan found no mutator at all");
}

/// The declaration coordinate tables cannot outlive the admission that minted them.
///
/// Declaration admission is one-shot: `TypeRegistry::build` returns `Err` on a failed
/// pass and the partially built registry is dropped with everything it owns, so a
/// failed admission leaves no coordinate reachable and there is no window in which a
/// stale row could be read. That property is delivered by ownership rather than by an
/// inverse, so ownership is what this gate pins — three ways, because any one of them
/// alone could be satisfied while the property was lost:
///
/// 1. the table is a field of the registry, not an independently constructed owner;
/// 2. it is not `Clone`, so no caller can take a copy that outlives the registry;
/// 3. no production signature hands one out, by value or by reference.
///
/// If declaration admission ever becomes transactional this gate still passes and the
/// property no longer holds by ownership alone — which is why `decl_coords` carries the
/// standing note that the rows would then owe the same inverse the generic owners have.
#[test]
fn declaration_coordinates_cannot_outlive_their_admission() {
    let module = production_code_of_module("types");

    assert!(
        module.contains("coordinates: DeclarationCoordinates,"),
        "the coordinate table must be an owned field of the registry, not a free owner",
    );

    let declaration = module
        .split_once("pub(crate) struct DeclarationCoordinates {")
        .expect("the coordinate table is declared")
        .0;
    let derive = declaration
        .rsplit_once("#[derive(")
        .expect("the coordinate table carries a derive list")
        .1;
    let derive = derive.split_once(')').expect("the derive list is closed").0;
    assert!(
        !derive.contains("Clone"),
        "the coordinate table must not be `Clone`: a copy would outlive its admission, \
         which is the stale-row window one-shot ownership exists to rule out (derives: \
         `{derive}`)",
    );

    for escape in [
        "-> DeclarationCoordinates",
        "-> &DeclarationCoordinates",
        "-> Option<DeclarationCoordinates>",
    ] {
        assert!(
            !module.contains(escape),
            "no production signature may hand out the coordinate table (`{escape}`)",
        );
    }
}

/// The gate above reads code, not prose: a commented-out `Clone` or an escape spelled
/// only in a doc comment must not decide it either way.
#[test]
fn the_coordinate_ownership_gate_reads_code_and_not_prose() {
    let module = production_code_of_module("types");
    assert!(
        !module.contains("stale-row window"),
        "the projection must blank doc comments; a phrase from this module's prose survived",
    );
}

/// The declare pass decides what a name is already declared as from one table.
///
/// Six predicates asked that question — the template-name check and the template
/// member check in `register_type_templates`, the alias table's three collision
/// arms, the nominal check, and the struct and enum reservations — and each
/// answered it by scanning the project's written declaration lists again. The
/// scans were linear in the project's declarations per checked name, and they were
/// the reason the declare pass had to hold those lists borrowed for the whole pass
/// rather than only for the loop that reads them.
///
/// The census is over production code, and it is exact in the reintroduction
/// direction rather than a spot check: a slice of `(FileRef, FileIdentity, &Decl)`
/// searched for a name match is written either as `.any(|(_, _,` for a predicate
/// or as `.find(|(_, _,` for a recovery, so a seventh site written either way
/// fails here even though no existing site moved. Both needles are censused: a
/// gate that watched only the predicate shape let the cyclic-alias coordinate
/// recovery survive a whole segment's census.
#[test]
fn the_declare_pass_decides_a_declared_name_from_one_table() {
    let scans: Vec<_> = [".any(|(_, _,", ".find(|(_, _,"]
        .into_iter()
        .flat_map(production_occurrences)
        .collect();
    assert!(
        scans.is_empty(),
        "a declare-time predicate re-scans a borrowed declaration list instead of \
         reading the declared-name table: {scans:?}",
    );

    let types = production_code_of_module("types");
    assert_eq!(
        types.matches("AdmissionDirectory::take(").count(),
        1,
        "the admission directory is taken exactly once, before the first declaration \
         is admitted; a second taking point is a second answer",
    );
    for reader in [
        "admission.kind(",
        "admission.declared(",
        "admission.resource(",
        "admission.concrete(",
    ] {
        assert!(
            types.contains(reader),
            "the declare pass must read the directory it takes (`{reader}`)",
        );
    }
}

/// The legacy alias-expansion bridge is gone, with the substrate it read and the
/// expression unifier it fed.
///
/// An annotation had two answers to what it denotes while the bridge lived: the
/// arena's normalized shape, and a `TypeExpr` rebuilt with every alias name replaced
/// by its target. The second existed for one reason — a function's type parameters
/// had no interned names, so an annotation written under them could not be
/// normalized — and it ends where the signature owners begin interning those names.
/// What goes with it is not only the expansion but the second classifier built on
/// it: a unifier that walked a type expression rather than a shape, and the alias
/// record whose private field retained the expansion.
///
/// Zero occurrences rather than a census. A census says a shape is held to its known
/// callers; this says the shape is not in the tree, which is the one statement that
/// cannot be satisfied by adding a caller and updating a list.
#[test]
fn the_legacy_alias_expansion_bridge_is_gone() {
    for shape in [
        // The bridge itself.
        "function_annotation_legacy_expand",
        // The private substrate it read, its accessor, and the record holding it.
        "legacy_expansion",
        "ExpandedAlias",
        // The expression-walking unifier it fed, and the arm only that walk reached.
        "unify_type_param",
        "unify_apply_with",
    ] {
        let found = production_occurrences(shape);
        assert!(
            found.is_empty(),
            "`{shape}` is deleted with function-signature normalization; an \
             annotation has one denotation and one classifier: {found:?}",
        );
    }
    // The unifier's concrete-name resolver went with it. Its name collides with the
    // registry's live `named_type` lookup, so that ONE owner is excluded by path and
    // everything else is swept: scoping the scan to the file the deleted resolver
    // happened to live in made a resolver reintroduced in any sibling module
    // invisible, and matching the literal `fn named_type(` made one reintroduced as
    // `fn named_type<'a>(` invisible too, which is how this crate spells a generic
    // free function.
    let resolvers: Vec<(PathBuf, usize)> = production_occurrences("fn named_type")
        .into_iter()
        .filter(|(path, _)| src_relative(path) != NAMED_TYPE_OWNER)
        .collect();
    assert!(
        resolvers.is_empty(),
        "`named_type` is deleted with the expression unifier it served; the registry's \
         own lookup in `{NAMED_TYPE_OWNER}` is the one live owner of that name: {resolvers:?}",
    );
    // Exactly one declaration inside the excluded owner, not at least one. The
    // exclusion discards every `named_type` in that file, so a second free resolver
    // written beside the live associated method is discarded with it while the
    // positive half stays satisfied by the method — which is the whole of what
    // excluding a file by path costs.
    assert_eq!(
        declaration_count(&production_code_of(NAMED_TYPE_OWNER), "named_type"),
        1,
        "the excluded owner declares the live lookup exactly once; a second \
         declaration beside it is the resolver this gate deletes, hidden by the \
         exclusion that lets the sweep run tree-wide",
    );
}

/// The one file whose `named_type` is the registry's live lookup rather than the
/// deleted unifier's resolver.
const NAMED_TYPE_OWNER: &str = "types/mod.rs";

/// Whether `code` declares a function named exactly `name`, however its generic and
/// lifetime parameters are written.
///
/// Matching `fn name(` matches one spelling of a declaration and misses the two
/// this crate uses as readily — `fn name<'a>(` and `fn name<T>(` — so an absence
/// gate written that way is evaded by adding a lifetime.
fn declaration_count(code: &str, name: &str) -> usize {
    let needle = format!("fn {name}");
    code.match_indices(&needle)
        .filter(|(at, _)| {
            code.as_bytes()
                .get(at + needle.len())
                .is_none_or(|byte| !is_ident_byte(*byte))
        })
        .count()
}

/// The plant probe for the declaration matcher: every spelling of the declaration
/// is a hit, and a longer name that merely starts with it is not.
#[test]
fn the_declaration_matcher_sees_every_spelling_of_one_name() {
    for spelling in [
        "fn named_type(name: &str) {}",
        "fn named_type<'a>(name: &'a str) {}",
        "fn named_type<T>(name: T) {}",
        "fn named_type() {}",
    ] {
        assert_eq!(
            declaration_count(spelling, "named_type"),
            1,
            "`{spelling}` declares `named_type`",
        );
    }
    assert_eq!(
        declaration_count("fn named_type_of(name: &str) {}", "named_type"),
        0,
        "a longer name that starts with it is a different declaration",
    );
    assert_eq!(
        declaration_count(
            "fn named_type(a: &str) {}\nfn named_type<'a>(b: &'a str) {}\n",
            "named_type",
        ),
        2,
        "and a second declaration beside the first is counted, which is what the \
         excluded owner is held to",
    );
}

/// The compiler's crossings into the image string pool, censused per file, with the
/// raw doors closed.
///
/// Two calls turn a compiler-side spelling into an image string, `intern_string` and
/// `intern_text`, and they reach the same pool. Which sites cross is not recoverable
/// downstream: dedup returns before the pool, so a repeated crossing leaves nothing,
/// and encoding sorts the pool and rewrites every reference, so two distinct
/// crossings swapped leave the same bytes. A gate over the call sites is therefore
/// the only place the set is observable at all — which is what makes a spelling table
/// growing a second path into the image a thing that fails here rather than silently.
///
/// Both halves matter and they fail differently. The absence half says no site calls
/// the draft's interners directly, so the seam is the whole boundary rather than most
/// of it. The census half says which sites cross it, exactly and per file, so a site
/// that moves into an already-listed file is still a new site.
#[test]
fn the_image_string_pool_keeps_its_production_crossing_census() {
    let census = |needle: &str| -> BTreeMap<String, usize> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for (path, _) in production_occurrences(needle) {
            *counts.entry(src_relative(&path)).or_default() += 1;
        }
        counts
    };

    // The raw doors are reachable from one file, which is the seam that owns them.
    for door in ["intern_string(", "intern_text("] {
        assert_eq!(
            census(door),
            BTreeMap::from([("image_strings.rs".to_string(), 1)]),
            "`{door}` is the image pool's own door and may be called only by the seam",
        );
    }

    assert_eq!(
        census("image_name("),
        BTreeMap::from([
            // The seam's own declaration and its implementation.
            ("image_strings.rs".to_string(), 2),
            // The test-entry name.
            ("compile.rs".to_string(), 1),
            // Store root, index path, group, and field names.
            ("durable.rs".to_string(), 4),
            // A lowered function's own name and its source path.
            ("lower/mod.rs".to_string(), 2),
            // Struct, field, enum, variant, resource, group anchor, group, record
            // field, and durable leaf names.
            ("types/build.rs".to_string(), 9),
            // Every compiler spelling rendered into the image, for a member name and
            // for a generic instantiation's own name alike.
            ("types/resolve.rs".to_string(), 1),
        ]),
        "the compiler gained or lost a crossing into the image string pool",
    );

    assert_eq!(
        census("image_text("),
        BTreeMap::from([
            ("image_strings.rs".to_string(), 2),
            // Two durable default text constants.
            ("lower/durable.rs".to_string(), 2),
            // Text literals, the empty interpolation, and an interpolated part.
            ("lower/literals.rs".to_string(), 4),
        ]),
        "the compiler gained or lost a text-constant crossing into the image string pool",
    );
}
