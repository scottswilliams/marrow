//! The compiler spelling table's gates.
//!
//! Each one proves a property the rest of the compiler is allowed to rely on: the
//! reserved prefix's exact identity and order, that reserved content never mints a
//! row, that the dynamic offset is checked rather than assumed, that one normalized
//! byte view backs hashing, equality, and rendering alike, and that a hash collision
//! is resolved by comparing content rather than trusted.

use marrow_syntax::{Declaration, StructDecl, parse_source};

use super::*;
use crate::analysis::FileRef;
use crate::decl::DeclarationBudget;
use crate::diag::DiagnosticCollector;
use crate::types::{TemplateBody, TypeRegistry};
use marrow_image::ImageDraft;

/// A table over one synthetic module holding `source`.
fn table_over(source: &'static str) -> CompilerSpellings<'static> {
    CompilerSpellings::new(
        vec![Some((crate::test_main_file_identity(), source))],
        GenerationBudget::default(),
    )
}

/// The span of the first occurrence of `text` in `source`.
fn span_of(source: &str, text: &str) -> SourceSpan {
    let start = source
        .find(text)
        .expect("the fixture source holds the text");
    SourceSpan {
        start_byte: start,
        end_byte: start + text.len(),
        line: 1,
        column: 1,
    }
}

fn intern(
    spellings: &mut CompilerSpellings<'static>,
    source: &'static str,
    text: &str,
) -> CompilerSpellingId {
    spellings
        .intern(FileRef::admitted(0), span_of(source, text))
        .expect("the fixture stays inside the budget and the coordinate domain")
}

/// The nine reserved spellings hold ids `1..=9` in exactly the recorded order, and
/// every one renders its own text. This is the KAT: an id is stored in template rows
/// and compared against them, so a reorder silently re-labels rows, and only a pinned
/// mapping turns that into a failure.
#[test]
fn the_reserved_prefix_pins_nine_ids_in_order() {
    let expected: [(CompilerSpellingId, &str); 9] = [
        (CompilerSpellingId::OPTION, "Option"),
        (CompilerSpellingId::RESULT, "Result"),
        (CompilerSpellingId::T, "T"),
        (CompilerSpellingId::E, "E"),
        (CompilerSpellingId::NONE, "none"),
        (CompilerSpellingId::SOME, "some"),
        (CompilerSpellingId::OK, "ok"),
        (CompilerSpellingId::ERR, "err"),
        (CompilerSpellingId::VALUE, "value"),
    ];
    let spellings = table_over("");
    assert_eq!(RESERVED_SPELLINGS.len(), expected.len());
    for (position, (id, text)) in expected.iter().enumerate() {
        assert_eq!(
            RESERVED_SPELLINGS[position], *text,
            "reserved position {position} is `{text}`"
        );
        assert_eq!(
            spellings.spelling(*id).render(),
            *text,
            "id at position {position} renders `{text}`"
        );
        assert!(id.is_reserved(), "`{text}` is a reserved id");
        assert!(
            spellings.matches(*id, text),
            "`{text}` matches its own spelling"
        );
    }
}

/// The reserved prefix allocates no row and charges no minted unit, at any point in
/// any compilation. A fabricated row would give a source-less template a coordinate,
/// and a diagnostic could then name a place that does not exist.
#[test]
fn the_reserved_prefix_allocates_no_row_and_charges_nothing() {
    let generation = GenerationBudget::default();
    let spellings = CompilerSpellings::new(Vec::new(), generation.clone());
    assert_eq!(spellings.dynamic_rows(), 0);
    assert_eq!(spellings.span_rows(), 0);
    assert_eq!(generation.minted_units(), 0);
    for id in [CompilerSpellingId::OPTION, CompilerSpellingId::VALUE] {
        assert!(!spellings.spelling(id).render().is_empty());
    }
    assert_eq!(spellings.dynamic_rows(), 0);
    assert_eq!(generation.minted_units(), 0);
}

/// Source content equal to a reserved spelling answers the static id without
/// allocating a duplicate row. One vocabulary, not two: a user type named `Option`
/// and the toolchain's own carry the same spelling id.
#[test]
fn source_content_equal_to_a_reserved_spelling_reuses_the_static_id() {
    const SOURCE: &str = "Option value Widget";
    let generation = GenerationBudget::default();
    let mut spellings = CompilerSpellings::new(
        vec![Some((crate::test_main_file_identity(), SOURCE))],
        generation.clone(),
    );
    assert_eq!(
        intern(&mut spellings, SOURCE, "Option"),
        CompilerSpellingId::OPTION
    );
    assert_eq!(
        intern(&mut spellings, SOURCE, "value"),
        CompilerSpellingId::VALUE
    );
    assert_eq!(spellings.dynamic_rows(), 0);
    assert_eq!(generation.minted_units(), 0);

    let widget = intern(&mut spellings, SOURCE, "Widget");
    assert!(!widget.is_reserved());
    assert_eq!(spellings.dynamic_rows(), 1);
    assert_eq!(generation.minted_units(), 1);
}

/// Fresh content mints one row and charges exactly one minted unit; repeated content
/// mints nothing. A row is a coordinate, so its cost does not depend on how many
/// bytes the name has.
#[test]
fn a_fresh_spelling_charges_one_unit_and_a_repeat_charges_none() {
    const SOURCE: &str = "Widget Gadget Widget";
    let generation = GenerationBudget::default();
    let mut spellings = CompilerSpellings::new(
        vec![Some((crate::test_main_file_identity(), SOURCE))],
        generation.clone(),
    );
    let first = intern(&mut spellings, SOURCE, "Widget");
    assert_eq!(generation.minted_units(), 1);
    let gadget = intern(&mut spellings, SOURCE, "Gadget");
    assert_eq!(generation.minted_units(), 2);
    assert_ne!(first, gadget);

    // A name several times the byte-weighted spelling rate's unit still charges one:
    // the row is a coordinate, so a byte-weighted charge here would be counting the
    // payload the table deliberately does not hold.
    const WIDE: &str = "AnExceedinglyLongDeclaredTemplateNameIndeed";
    assert!(WIDE.len() > 16);
    let wide_generation = GenerationBudget::default();
    let mut wide = CompilerSpellings::new(
        vec![Some((crate::test_main_file_identity(), WIDE))],
        wide_generation.clone(),
    );
    let _ = intern(&mut wide, WIDE, WIDE);
    assert_eq!(wide_generation.minted_units(), 1);

    // The second occurrence of `Widget` is a different coordinate with the same
    // content, and interns to the same id without a second row.
    let second_occurrence = SourceSpan {
        start_byte: 14,
        end_byte: 20,
        line: 1,
        column: 15,
    };
    assert_eq!(&SOURCE[14..20], "Widget");
    let again = spellings
        .intern(FileRef::admitted(0), second_occurrence)
        .expect("a repeat interns");
    assert_eq!(again, first);
    assert_eq!(spellings.dynamic_rows(), 2);
    assert_eq!(generation.minted_units(), 2);
}

/// Hashing, equality, and rendering read one normalized view, so two spellings that
/// differ only in Unicode whitespace are one spelling everywhere.
#[test]
fn the_normalized_view_backs_hashing_equality_and_rendering_alike() {
    const SOURCE: &str = "nowhere :: Missing|nowhere::Missing|nowhere\u{a0}::\tMissing";
    let generation = GenerationBudget::default();
    let mut spellings = CompilerSpellings::new(
        vec![Some((crate::test_main_file_identity(), SOURCE))],
        generation.clone(),
    );
    let spaced = intern(&mut spellings, SOURCE, "nowhere :: Missing");
    let tight = intern(&mut spellings, SOURCE, "nowhere::Missing");
    let exotic = intern(&mut spellings, SOURCE, "nowhere\u{a0}::\tMissing");
    assert_eq!(spaced, tight, "spacing does not make a second spelling");
    assert_eq!(
        exotic, tight,
        "non-breaking space and tab are Unicode whitespace"
    );
    assert_eq!(spellings.dynamic_rows(), 1);
    assert_eq!(generation.minted_units(), 1);
    assert_eq!(spellings.spelling(tight).render(), "nowhere::Missing");
    assert_eq!(spellings.spelling(spaced).to_string(), "nowhere::Missing");
    assert!(spellings.matches(spaced, "nowhere  ::  Missing"));
    assert!(!spellings.matches(spaced, "nowhereMissing2"));
}

/// A rendered spelling that filtered nothing borrows its source rather than copying
/// it. Every identifier takes this path, so the ordinary case allocates nothing.
#[test]
fn rendering_borrows_when_nothing_is_filtered() {
    const SOURCE: &str = "Widget A B";
    let mut spellings = table_over(SOURCE);
    let widget = intern(&mut spellings, SOURCE, "Widget");
    assert!(matches!(
        spellings.spelling(widget).render(),
        std::borrow::Cow::Borrowed(_)
    ));
}

/// A hash collision is resolved by comparing content, never trusted. Planted here,
/// because two contents that genuinely collide under the table's hasher cannot be
/// exhibited: the property under test is that the index is a lookup accelerator and
/// the byte compare is the authority.
#[test]
fn a_forced_hash_collision_is_resolved_by_the_byte_compare() {
    const SOURCE: &str = "alpha beta";
    let mut spellings = table_over(SOURCE);
    let alpha = intern(&mut spellings, SOURCE, "alpha");
    let beta = intern(&mut spellings, SOURCE, "beta");
    assert_ne!(alpha, beta);

    // Plant `alpha`'s row at the FRONT of every bucket, so the index's first answer
    // for any content is the wrong row. Planting it behind the real row would let an
    // index that skipped the byte compare still pass by accident.
    let alpha_row = 0_u32;
    for candidates in spellings.rows.get_mut().index.values_mut() {
        candidates.retain(|row| *row != alpha_row);
        candidates.insert(0, alpha_row);
    }
    assert_eq!(
        spellings.lookup("beta"),
        Some(beta),
        "the byte compare rejects the planted candidate"
    );
    assert_eq!(spellings.lookup("gamma"), None);
    // And a third interning of `beta` still finds the existing row rather than
    // minting a duplicate behind the planted bucket.
    assert_eq!(intern(&mut spellings, SOURCE, "beta"), beta);
    assert_eq!(spellings.dynamic_rows(), 2);
}

/// The dynamic offset is checked, not assumed: the row domain ends rather than
/// wrapping, and a wrapped row could otherwise alias a reserved id and silently
/// rename a template.
#[test]
fn the_dynamic_id_offset_is_checked() {
    let first = CompilerSpellingId::at_row(0).expect("row zero is in domain");
    assert!(!first.is_reserved());
    assert_eq!(first.row(), Some(0));
    assert_eq!(CompilerSpellingId::OPTION.row(), None);

    let last = usize::try_from(u32::MAX - DYNAMIC_SPELLING_BASE).expect("fits");
    assert!(CompilerSpellingId::at_row(last).is_some());
    assert_eq!(CompilerSpellingId::at_row(last + 1), None);
    assert_eq!(CompilerSpellingId::at_row(usize::MAX), None);

    // Every row past the end refuses, and in particular none of them lands back
    // inside `1..=9`. An offset that wrapped instead of refusing would hand a source
    // row a reserved id and silently rename a toolchain template; an offset that
    // truncated a wide row would alias row zero the same way.
    for past in [
        last + 1,
        last + 2,
        usize::try_from(u32::MAX).expect("fits"),
        usize::try_from(u64::from(u32::MAX) + 1).expect("fits"),
        usize::MAX,
    ] {
        assert_eq!(
            CompilerSpellingId::at_row(past),
            None,
            "row {past} refuses rather than wrapping or truncating into the domain"
        );
    }
}

/// The layout coefficients the accounting of record prices. A wider handle or row
/// would move every figure that counts one.
#[test]
fn the_row_and_handle_layouts_are_pinned() {
    assert_eq!(size_of::<CompilerSpellingId>(), 4);
    assert_eq!(size_of::<Option<CompilerSpellingId>>(), 4);
    assert_eq!(size_of::<SpellingEntry>(), 8);
    assert_eq!(size_of::<SourceSpan>(), 24);
    // 8 bytes of row plus the 18-byte hash-index share is the 26 B/unit coefficient.
    const INDEX_SHARE_BYTES: usize = 18;
    assert_eq!(size_of::<SpellingEntry>() + INDEX_SHARE_BYTES, 26);
    assert_eq!(DYNAMIC_SPELLING_BASE, 10);
}

/// A coordinate that names no decoded module mints nothing and refuses typed. The
/// table never invents bytes for a row it cannot address.
#[test]
fn a_coordinate_outside_the_decoded_corpus_refuses() {
    let spellings = CompilerSpellings::new(vec![None], GenerationBudget::default());
    let refusal = spellings.intern(
        FileRef::admitted(0),
        SourceSpan {
            start_byte: 0,
            end_byte: 3,
            line: 1,
            column: 1,
        },
    );
    assert!(matches!(refusal, Err(SpellingRefusal::Coordinate)));
    assert_eq!(spellings.dynamic_rows(), 0);
}

/// The reserved templates the registry installs carry only reserved ids: no row, no
/// span, and no file. Their graph is exactly `Option<T> = none | some(value: T)` and
/// `Result<T, E> = ok(value: T) | err(value: E)`.
#[test]
fn the_reserved_templates_hold_only_reserved_ids() {
    let mut owner = ImageDraft::new();
    let mut draft = crate::compile::admitted(&mut owner);
    let mut diagnostics = DiagnosticCollector::new();
    let registry = TypeRegistry::build(
        &mut draft,
        Vec::new(),
        &[],
        &[],
        &[],
        &[],
        &[],
        &mut diagnostics,
        DeclarationBudget::default(),
        GenerationBudget::default(),
    )
    .expect("the reserved registry stays within the ledger budget");
    assert!(diagnostics.is_empty());
    assert_eq!(
        registry.spellings().dynamic_rows(),
        0,
        "the reserved vocabulary mints no source row"
    );
    assert_eq!(registry.spellings().span_rows(), 0);

    let templates = &registry.type_templates;
    assert_eq!(templates.len(), 2);
    let option = &templates[0];
    assert_eq!(option.name, CompilerSpellingId::OPTION);
    assert!(option.file.is_none());
    assert_eq!(option.name_span, SourceSpan::default());
    assert_eq!(
        option
            .type_params
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>(),
        vec![CompilerSpellingId::T]
    );
    let TemplateBody::Enum(Some(variants)) = &option.body else {
        panic!("Option is a filled enum template")
    };
    assert_eq!(
        variants.iter().map(|v| v.name).collect::<Vec<_>>(),
        vec![CompilerSpellingId::NONE, CompilerSpellingId::SOME]
    );
    assert!(variants[0].payload.is_empty());
    assert_eq!(variants[1].payload[0].name, CompilerSpellingId::VALUE);

    let result = &templates[1];
    assert_eq!(result.name, CompilerSpellingId::RESULT);
    assert_eq!(
        result
            .type_params
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>(),
        vec![CompilerSpellingId::T, CompilerSpellingId::E]
    );
    let TemplateBody::Enum(Some(variants)) = &result.body else {
        panic!("Result is a filled enum template")
    };
    assert_eq!(
        variants.iter().map(|v| v.name).collect::<Vec<_>>(),
        vec![CompilerSpellingId::OK, CompilerSpellingId::ERR]
    );
    for variant in variants.iter() {
        assert_eq!(variant.payload[0].name, CompilerSpellingId::VALUE);
    }
    for template in templates {
        for id in template
            .type_params
            .iter()
            .map(|(id, _)| *id)
            .chain(std::iter::once(template.name))
        {
            assert!(
                id.is_reserved(),
                "a reserved template holds only static ids"
            );
        }
    }
}

/// A user template's name slots hold real source rows whose coordinates address the
/// exact declared bytes. This is what makes the table's storage a coordinate rather
/// than a copy: resolving a row reads the module source back.
#[test]
fn a_user_template_mints_rows_addressing_its_own_source() {
    const SOURCE: &str = "struct Holder<Held> {\n    kept: Held\n}\n";
    let parsed = parse_source(SOURCE);
    assert!(!parsed.has_errors());
    let declaration: &StructDecl = parsed
        .file
        .declarations
        .iter()
        .find_map(|declaration| match declaration {
            Declaration::Struct(declaration) => Some(declaration),
            _ => None,
        })
        .expect("the generic struct parses");
    let structs = vec![(
        FileRef::admitted(0),
        crate::test_file_identity("src/main.mw"),
        declaration,
    )];
    let mut owner = ImageDraft::new();
    let mut draft = crate::compile::admitted(&mut owner);
    let mut diagnostics = DiagnosticCollector::new();
    let registry = TypeRegistry::build(
        &mut draft,
        crate::test_spelling_sources(SOURCE),
        &[],
        &[],
        &structs,
        &[],
        &[],
        &mut diagnostics,
        DeclarationBudget::default(),
        GenerationBudget::default(),
    )
    .expect("the fixture registry stays within the ledger budget");
    assert!(diagnostics.is_empty());

    let template = registry
        .type_template_by_name("Holder")
        .expect("the template registers under its source spelling");
    let info = &registry.type_templates[template];
    for (id, expected) in [(info.name, "Holder"), (info.type_params[0].0, "Held")] {
        assert!(!id.is_reserved(), "`{expected}` is a source spelling");
        assert_eq!(registry.spellings().spelling(id).render(), expected);
    }
    let TemplateBody::Struct(Some(fields)) = &info.body else {
        panic!("Holder is a filled struct template")
    };
    assert_eq!(registry.spellings().spelling(fields[0].0).render(), "kept");
    assert!(!fields[0].0.is_reserved());

    // Three fresh rows — the template name, its parameter, and its field — and three
    // span rows beside them, each addressing the declaration's own bytes.
    assert_eq!(registry.spellings().dynamic_rows(), 3);
    assert_eq!(registry.spellings().span_rows(), 3);
}
