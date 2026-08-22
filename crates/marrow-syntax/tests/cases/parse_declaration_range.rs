//! The byte-range declaration entry point: one declaration reparsed out of the
//! source it was already parsed from, in that source's own coordinates.
//!
//! The contract this suite pins has two halves. The **differential** half says a
//! reparse is indistinguishable from the whole-file parse it reproduces: over every
//! documented source block and every tracked fixture, each function and test
//! declaration reparsed from its own header-through-body range compares equal to the
//! declaration the whole-file parse built — and structural equality over these nodes
//! compares every span they carry, so a coordinate that drifted by one byte or one
//! line fails here rather than surfacing later as a diagnostic pointing at the wrong
//! text. The **refusal** half says a coordinate that does not address exactly one
//! function or test declaration is refused as a coordinate, never reported as a
//! defect in the program.
//!
//! Diagnostics are the third axis and are not separable from the first two: a
//! malformed declaration reparses to the same error nodes and the same located rows
//! the whole-file parse produced, because parsing stays total either way.

use crate::common;
use crate::common::CompletePayload;
use marrow_syntax::{
    BodyDeclaration, Declaration, DeclarationRange, DeclarationRangeRefusal, FunctionDecl,
    ParsedDeclaration, SourceSpan, TestDecl, parse_declaration_at, parse_source,
};

/// The body coordinate of a declaration: the header-through-body span joined from its
/// header line and its body's end, plus the lead byte that tells it from a neighbour
/// sharing that line.
fn coordinate(header: SourceSpan, body: SourceSpan, lead_byte: usize) -> DeclarationRange {
    DeclarationRange {
        span: SourceSpan {
            start_byte: header.start_byte,
            end_byte: body.end_byte,
            line: header.line,
            column: header.column,
        },
        lead_byte,
    }
}

/// Every function and test declaration of `source`, paired with its coordinate, as the
/// whole-file parse built them.
fn whole_file_declarations(source: &str) -> Vec<(DeclarationRange, BodyDeclaration)> {
    parse_source(source)
        .file
        .declarations
        .iter()
        .filter_map(|declaration| match declaration {
            Declaration::Function(function) => Some((
                coordinate(function.span, function.body.span, function.decl_start_byte),
                BodyDeclaration::Function(function.clone()),
            )),
            Declaration::Test(test) => Some((
                coordinate(test.span, test.body.span, test.decl_start_byte),
                BodyDeclaration::Test(test.clone()),
            )),
            _ => None,
        })
        .collect()
}

/// The same declaration with its doc lines dropped.
///
/// A declaration's own span opens at its header, so `///` lines above it are outside
/// every range this entry point is given and a reparse cannot see them. They are
/// syntax-only — the formatter reads them and no semantic owner does — so the
/// differential holds them aside rather than widening the coordinate to carry text no
/// consumer of the reparse reads.
fn without_docs(declaration: &BodyDeclaration) -> BodyDeclaration {
    match declaration {
        BodyDeclaration::Function(function) => BodyDeclaration::Function(FunctionDecl {
            docs: Vec::new(),
            ..function.clone()
        }),
        BodyDeclaration::Test(test) => BodyDeclaration::Test(TestDecl {
            docs: Vec::new(),
            ..test.clone()
        }),
    }
}

/// A hand-built coordinate on line one, for the cases that deliberately hand the
/// entry point something no parse produced.
fn at_line_one(start_byte: usize, end_byte: usize, lead_byte: usize) -> DeclarationRange {
    DeclarationRange {
        span: SourceSpan {
            start_byte,
            end_byte,
            line: 1,
            column: 1,
        },
        lead_byte,
    }
}

fn reparse(source: &str, at: DeclarationRange) -> ParsedDeclaration {
    parse_declaration_at(source, at).expect("a declaration's own range addresses it")
}

/// The same, over a fixture this suite asserts is well-formed. A fixture that
/// silently stopped parsing would still produce declarations — parsing is total —
/// and would quietly stop testing what its case is named for.
fn clean_declarations(source: &str) -> Vec<(DeclarationRange, BodyDeclaration)> {
    let parsed = parse_source(source);
    assert!(
        parsed.diagnostics.complete().is_empty(),
        "this case's fixture must parse cleanly, got {:#?}",
        parsed.diagnostics,
    );
    whole_file_declarations(source)
}

/// The differential, over the documented corpus and the tracked fixtures: every
/// declaration reparsed from its own range is the declaration the whole-file parse
/// built, span for span, and reports nothing.
#[test]
fn a_reparsed_declaration_equals_the_one_the_whole_file_parse_built() {
    let mut sources: Vec<(String, String)> = common::documented_source_blocks()
        .into_iter()
        .map(|block| (format!("{}#{}", block.path, block.index), block.source))
        .collect();
    sources.extend(common::tracked_mw_fixtures());

    let mut compared = 0usize;
    for (name, source) in &sources {
        if parse_source(source).has_errors() {
            continue;
        }
        for (at, expected) in whole_file_declarations(source) {
            let reparsed = reparse(source, at);
            assert!(
                reparsed.diagnostics.complete().is_empty(),
                "{name}: reparsing a clean declaration reported {:#?}",
                reparsed.diagnostics
            );
            assert_eq!(
                reparsed.declaration,
                without_docs(&expected),
                "{name}: the declaration at {at:?} reparsed to a different tree",
            );
            compared += 1;
        }
    }
    assert!(
        compared >= 50,
        "the differential needs a corpus to be evidence; it compared {compared} declarations",
    );
}

/// The coordinates are the file's, not the range's. A declaration late in a file
/// reparses with the line numbers and byte offsets the whole file gives it — the
/// property that fails first if the range were lexed as a source of its own.
#[test]
fn a_reparsed_declaration_carries_the_files_own_coordinates() {
    let source = "\
module a::b

const limit: int = 3

fn late(value: int): int {
    value + limit
}
";
    let [(at, expected)] = clean_declarations(source).try_into().ok().unwrap();
    assert_eq!(at.span.line, 5, "the fixture's declaration is on line five");
    assert!(
        at.span.start_byte > 0,
        "the fixture's declaration is not first",
    );

    let BodyDeclaration::Function(function) = reparse(source, at).declaration else {
        panic!("the range addresses a function");
    };
    let BodyDeclaration::Function(whole) = expected else {
        panic!("the whole-file parse built a function");
    };
    assert_eq!(function.name_span, whole.name_span);
    assert_eq!(function.span.line, 5);
    assert_eq!(function.body.span.line, 5);
    assert_eq!(
        &source[function.name_span.start_byte..function.name_span.end_byte],
        "late",
        "the reparsed name span addresses the name in the whole source",
    );
}

/// A malformed declaration reparses to the same error nodes and the same located
/// rows the whole-file parse produced. The entry point refuses coordinates, not
/// programs.
#[test]
fn a_malformed_declaration_reparses_to_its_whole_file_diagnostics() {
    let source = "\
fn first() {
}

fn broken(value: ): int {
    value
}
";
    let whole = parse_source(source);
    let whole_rows: Vec<_> = whole
        .diagnostics
        .complete()
        .iter()
        .map(|row| (row.reason.clone(), row.span, row.message.clone()))
        .collect();
    assert!(!whole_rows.is_empty(), "the fixture is malformed");

    let (at, _) = whole_file_declarations(source)
        .into_iter()
        .find(|(at, _)| source[at.span.start_byte..].starts_with("fn broken"))
        .expect("the malformed declaration is still structured");
    let reparsed = reparse(source, at);
    let reparsed_rows: Vec<_> = reparsed
        .diagnostics
        .complete()
        .iter()
        .map(|row| (row.reason.clone(), row.span, row.message.clone()))
        .collect();

    assert!(reparsed.has_errors());
    assert_eq!(
        reparsed_rows, whole_rows,
        "the reparse reported different rows than the whole-file parse",
    );
}

/// A range that does not address this source is refused as a range.
#[test]
fn a_range_outside_the_source_is_refused() {
    let source = "fn f() {\n}\n";
    let past_end = at_line_one(0, source.len() + 1, 0);
    let backwards = at_line_one(5, 0, 5);
    let lead_outside = at_line_one(0, source.len(), source.len());
    assert_eq!(
        parse_declaration_at(source, past_end).err(),
        Some(DeclarationRangeRefusal::Range)
    );
    assert_eq!(
        parse_declaration_at(source, backwards).err(),
        Some(DeclarationRangeRefusal::Range)
    );
    assert_eq!(
        parse_declaration_at(source, lead_outside).err(),
        Some(DeclarationRangeRefusal::Range),
        "a lead byte at or past the span's end is outside it",
    );

    // A range that splits a character is a range failure, not a lexer one: slicing
    // it would panic, so it is refused before anything reads the bytes.
    let multibyte = "fn f() {\n    let s = \"é\"\n}\n";
    let quote = multibyte.find('é').expect("the fixture holds one");
    let split = at_line_one(0, quote + 1, 0);
    assert_eq!(
        parse_declaration_at(multibyte, split).err(),
        Some(DeclarationRangeRefusal::Range)
    );
}

/// A range that does not begin a physical line is refused at its origin. Every
/// declaration's own span does begin one, so this is a stale or invented coordinate.
#[test]
fn a_range_that_does_not_begin_a_line_is_refused() {
    let source = "fn f() {\n}\n";
    let mid_line = DeclarationRange {
        span: SourceSpan {
            start_byte: 3,
            end_byte: source.len(),
            line: 1,
            column: 4,
        },
        lead_byte: 3,
    };
    assert_eq!(
        parse_declaration_at(source, mid_line).err(),
        Some(DeclarationRangeRefusal::Origin)
    );

    let zero_line = DeclarationRange {
        span: SourceSpan {
            start_byte: 0,
            end_byte: source.len(),
            line: 0,
            column: 1,
        },
        lead_byte: 0,
    };
    assert_eq!(
        parse_declaration_at(source, zero_line).err(),
        Some(DeclarationRangeRefusal::Origin)
    );

    // A lead byte inside the span that no token opens at is the same failure: the
    // coordinate names a declaration this source does not have there.
    let between_tokens = at_line_one(0, source.len(), 2);
    assert_eq!(
        parse_declaration_at(source, between_tokens).err(),
        Some(DeclarationRangeRefusal::Origin),
        "no token of the fixture header opens at byte two",
    );
}

/// A range that covers no declaration, more than one, or a declaration of another
/// kind is refused for its shape.
#[test]
fn a_range_that_is_not_one_function_or_test_is_refused() {
    let source = "\
const limit: int = 3

fn a() {
}

fn b() {
}
";
    // An empty span cannot contain a lead token at all, so it fails as a range
    // before anything asks what shape its text has.
    let empty = at_line_one(0, 0, 0);
    assert_eq!(
        parse_declaration_at(source, empty).err(),
        Some(DeclarationRangeRefusal::Range),
        "an empty span holds no lead byte",
    );

    let a = source.find("fn a").expect("the fixture holds one");
    let both = DeclarationRange {
        span: SourceSpan {
            start_byte: a,
            end_byte: source.len(),
            line: 3,
            column: 1,
        },
        lead_byte: a,
    };
    assert_eq!(
        parse_declaration_at(source, both).err(),
        Some(DeclarationRangeRefusal::Shape),
        "a range over two declarations addresses neither",
    );

    let konst = at_line_one(0, source.find('\n').expect("the fixture is multi-line"), 0);
    assert_eq!(
        parse_declaration_at(source, konst).err(),
        Some(DeclarationRangeRefusal::Shape),
        "a constant is not one of the two forms that carry a body",
    );
}

/// Two declarations sharing one physical line each reparse to themselves.
///
/// Their spans are equal — a header span opens at column 1 of its line — so the span
/// alone is not a declaration identity. The lead byte is, and it is what selects
/// where parsing begins inside the region the span bounds.
#[test]
fn declarations_sharing_a_line_each_reparse_to_themselves() {
    let source = "fn a() { } fn b() { }\n";
    let ranges = clean_declarations(source);
    assert_eq!(ranges.len(), 2, "the fixture declares two functions");
    let [(first, first_decl), (second, second_decl)] = ranges.try_into().ok().unwrap();
    assert_eq!(
        first.span.start_byte, second.span.start_byte,
        "both declarations open at the same line",
    );
    assert_ne!(
        first.lead_byte, second.lead_byte,
        "the lead byte is what tells them apart",
    );

    for (at, expected) in [(first, first_decl), (second, second_decl)] {
        let reparsed = reparse(source, at);
        assert!(reparsed.diagnostics.complete().is_empty());
        assert_eq!(reparsed.declaration, without_docs(&expected));
    }
}

/// The same, over a `pub fn` written with irregular spacing: the lead token is `pub`,
/// not `fn`, so a `fn`-anchored origin would reparse a public function as private and
/// place every span in its header eight bytes early. Full AST, span, and diagnostic
/// equality against the whole-file parse.
#[test]
fn a_shared_line_public_declaration_reparses_with_its_visibility() {
    let source = "fn  a( ) { }   pub  fn  b( ) : int { 1 }\n";
    let ranges = clean_declarations(source);
    assert_eq!(ranges.len(), 2, "the fixture declares two functions");
    let [(_, _), (at, expected)] = ranges.try_into().ok().unwrap();

    let BodyDeclaration::Function(whole) = &expected else {
        panic!("the coordinate addresses a function");
    };
    assert!(whole.public, "the fixture's second declaration is public");
    assert_eq!(
        &source[at.lead_byte..at.lead_byte + 3],
        "pub",
        "the lead token is the visibility keyword, not `fn`",
    );

    let reparsed = reparse(source, at);
    assert!(
        reparsed.diagnostics.complete().is_empty(),
        "reparsing a clean declaration reported {:#?}",
        reparsed.diagnostics,
    );
    assert_eq!(reparsed.declaration, without_docs(&expected));

    // Anchoring at `fn` instead would drop the visibility. Pinned as the falsification
    // the lead-token contract exists for.
    let at_fn = DeclarationRange {
        lead_byte: source[at.lead_byte..]
            .find("fn")
            .map(|offset| at.lead_byte + offset)
            .expect("the header writes `fn`"),
        ..at
    };
    let BodyDeclaration::Function(anchored_at_fn) = reparse(source, at_fn).declaration else {
        panic!("the coordinate addresses a function");
    };
    assert!(
        !anchored_at_fn.public,
        "anchoring at `fn` is what would lose the `pub`",
    );
}

/// A test declaration reparses through the same door as a function.
#[test]
fn a_test_declaration_reparses_through_the_same_entry_point() {
    let source = "\
fn helper(): int {
    1
}

test \"the helper answers\" {
    assert helper() == 1
}
";
    let (at, expected) = clean_declarations(source)
        .into_iter()
        .find(|(_, declaration)| matches!(declaration, BodyDeclaration::Test(_)))
        .expect("the fixture declares a test");
    let reparsed = reparse(source, at);
    assert!(reparsed.diagnostics.complete().is_empty());
    assert_eq!(reparsed.declaration, without_docs(&expected));
}

/// The range covers the declaration and not the lines above it, and it covers every
/// part of the header the documented corpus does not happen to write. A keyed
/// parameter is structured by the parser and refused by the checker, so no corpus
/// source carries one; doc lines sit above a declaration's own span, so no range can
/// carry them.
#[test]
fn the_range_covers_the_declaration_and_not_the_lines_above_it() {
    let source = "\
/// The running total.
/// Two lines of it.
fn total(scores[player: string]: int): int {
    return 0
}
";
    let [(at, expected)] = clean_declarations(source).try_into().ok().unwrap();
    let BodyDeclaration::Function(whole) = &expected else {
        panic!("the range addresses a function");
    };
    assert_eq!(whole.docs.len(), 2, "the fixture writes two doc lines");
    assert_eq!(
        whole.params.first().map(|param| param.keys.len()),
        Some(1),
        "the fixture writes one keyed parameter",
    );
    assert!(
        at.span.start_byte > 0,
        "the declaration's own span opens below its doc lines",
    );

    let reparsed = reparse(source, at);
    assert!(reparsed.diagnostics.complete().is_empty());
    assert_eq!(reparsed.declaration, without_docs(&expected));
}

/// The line seed is live: reparsing a declaration under a line number one greater
/// than its own moves every line the reparse reports by exactly one, and moves no
/// byte offset. This is the falsification for the coordinate-carrying half of the
/// entry point — an implementation that lexed the range as its own source would
/// report line one here and would not move at all.
#[test]
fn the_line_seed_is_what_places_a_reparsed_declaration() {
    let source = "\
module a::b

fn late(): int {
    1
}
";
    let [(at, _)] = clean_declarations(source).try_into().ok().unwrap();
    let BodyDeclaration::Function(placed) = reparse(source, at).declaration else {
        panic!("the range addresses a function");
    };

    let shifted_at = DeclarationRange {
        span: SourceSpan {
            line: at.span.line + 1,
            ..at.span
        },
        ..at
    };
    let BodyDeclaration::Function(shifted) = reparse(source, shifted_at).declaration else {
        panic!("the range addresses a function");
    };

    assert_eq!(shifted.name_span.line, placed.name_span.line + 1);
    assert_eq!(shifted.body.span.line, placed.body.span.line + 1);
    assert_eq!(shifted.name_span.start_byte, placed.name_span.start_byte);
    assert_eq!(shifted.name_span.column, placed.name_span.column);
    assert_ne!(
        placed.name_span.line, 1,
        "the fixture's declaration is not on line one, so a range-local lexer would differ",
    );
}
