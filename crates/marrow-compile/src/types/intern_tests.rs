//! Cross-owner gates over the classifier: the facts a byte artifact cannot carry
//! because the two states it separates render identically.

use marrow_image::ImageDraft;
use marrow_syntax::{Declaration, StructDecl, parse_source};

use super::super::*;
use crate::decl::DeclarationBudget;

/// Build a registry over one module's declarations, through the production pass, and
/// hand back the registry with the source retained.
fn built(source: &'static str) -> TypeRegistry<'static> {
    built_with(source, GenerationBudget::default(), true)
}

fn built_with(
    source: &'static str,
    generation: GenerationBudget,
    clean: bool,
) -> TypeRegistry<'static> {
    let parsed = Box::leak(Box::new(parse_source(source)));
    assert!(!parsed.has_errors(), "the fixture module parses");
    let aliases: Vec<(FileRef, FileIdentity, &marrow_syntax::AliasDecl)> = parsed
        .file
        .declarations
        .iter()
        .filter_map(|declaration| match declaration {
            Declaration::Alias(declaration) => Some((
                FileRef::admitted(0),
                crate::test_file_identity("src/main.mw"),
                declaration,
            )),
            _ => None,
        })
        .collect();
    let structs: Vec<(FileRef, FileIdentity, &StructDecl)> = parsed
        .file
        .declarations
        .iter()
        .filter_map(|declaration| match declaration {
            Declaration::Struct(declaration) => Some((
                FileRef::admitted(0),
                crate::test_file_identity("src/main.mw"),
                declaration,
            )),
            _ => None,
        })
        .collect();
    let owner: &'static mut ImageDraft = Box::leak(Box::new(ImageDraft::new()));
    let draft: &'static mut DraftTxn<'static> =
        Box::leak(Box::new(crate::compile::admitted(owner)));
    let mut diagnostics = DiagnosticCollector::new();
    let registry = TypeRegistry::build(
        draft,
        crate::test_spelling_sources(source),
        &aliases,
        &[],
        &structs,
        &[],
        &[],
        &mut diagnostics,
        DeclarationBudget::default(),
        generation,
    )
    .expect("the fixture registry stays within the ledger budget");
    assert!(
        !clean || diagnostics.is_empty(),
        "the fixture module checks clean: {:?}",
        diagnostics.finish().expect_complete(),
    );
    registry
}

/// The claim: shape identity does not depend on time. A template member normalized at
/// the fill point — where the declaration it names is still `Pending` — and the same
/// text normalized after that declaration is `Accepted` intern to one node.
///
/// Nothing made of bytes can see this. Both normalizations render the same spelling at
/// different spans, and every diagnostic either could reach is identical; only the
/// interned identity separates a time-invariant classifier from one that would give
/// the same written type two denotations in one compilation.
#[test]
fn a_member_interns_identically_before_and_after_its_target_is_accepted() {
    const SOURCE: &str =
        "struct Thing {\n    n: int\n}\n\nstruct Box<T> {\n    held: Thing\n    slot: T\n}\n";
    let registry = built(SOURCE);

    let template = registry
        .type_template_by_name("Box")
        .expect("the generic struct registers as a template");
    let TemplateBody::Struct(Some(fields)) = &registry.type_templates[template].body else {
        panic!("the template's members are filled at the fill point")
    };
    let at_fill_point = fields[0].1;

    // The target's settlement moved between the two normalizations: the declare pass
    // reserved its row before the fill point and the fill pass accepted it after, so
    // this is the crossing the pin is about rather than two reads of one state.
    let thing = registry
        .admission
        .winner_of("Thing")
        .expect("the concrete struct claimed its name");
    assert_eq!(
        registry.admission.settlement_of(thing),
        Some(BindingSettlement::Accepted),
        "the target is accepted by the time the second normalization runs",
    );

    let after_acceptance = registry
        .intern(
            &TypeExpr::Name {
                text: "Thing".to_string(),
                segment_spans: Vec::new(),
                span: SourceSpan {
                    start_byte: 44,
                    end_byte: 49,
                    line: 6,
                    column: 11,
                },
            },
            FileRef::admitted(0),
            ParamEnv::default(),
        )
        .expect("a declared name normalizes");
    assert_eq!(
        at_fill_point, after_acceptance,
        "one written type normalized to two nodes across its target's settlement",
    );
    assert!(matches!(
        registry.shape_of(after_acceptance),
        Ok(Shape::Named(bound)) if bound == thing
    ));
}

/// The claim: the reserved graph appends exactly the rows its one atomic debit paid
/// for, and appends them without charging the budget again.
///
/// The debit is taken before the first source mint, so a second charge here would not
/// only double-count: it would move which declaration in a program near the bound is
/// the one refused.
#[test]
fn the_reserved_prefix_is_prepaid_and_charges_nothing_more() {
    let registry = built("struct Thing {\n    n: int\n}\n");
    assert_eq!(
        registry.generation.minted_units(),
        RESERVED_PREFIX_UNITS + 1,
        "the reserved prefix's debit plus the one declaration this module writes",
    );

    // The two global parameter shapes the reserved payloads denote, interned once each
    // and shared: `Option`'s `T`, `Result`'s `T`, and `Result`'s `E` are three payload
    // rows over two nodes.
    let payloads: Vec<ShapeId> = registry
        .type_templates
        .iter()
        .filter(|template| template.reserved.is_some())
        .filter_map(|template| match &template.body {
            TemplateBody::Enum(Some(variants)) => Some(variants),
            _ => None,
        })
        .flat_map(|variants| variants.iter())
        .flat_map(|variant| variant.payload.iter())
        .map(|payload| payload.ty)
        .collect();
    assert_eq!(
        payloads.len(),
        3,
        "the reserved graph has three payload rows"
    );
    let distinct: std::collections::BTreeSet<ShapeId> = payloads.iter().copied().collect();
    assert_eq!(
        distinct.len(),
        2,
        "the reserved payloads denote two parameter positions, not three nodes",
    );
    for shape in distinct {
        assert!(matches!(registry.shape_of(shape), Ok(Shape::Param(_))));
    }
}

/// The claim: a minted-unit crossing at the fill point terminates the phase, and it
/// terminates it *before* any consumer of the incomplete arena runs.
///
/// The two halves are one fact. A crossing that merely refused the row it was charged
/// for would leave the fills, the validation pass, and every settlement reader looking
/// at an arena whose alias rows stop half-way — and each of them would then report a
/// second, fabricated cause for the one budget crossing the program actually has.
/// The located row belongs to the budget; the phase returns and lets the compile's own
/// terminal report it.
#[test]
fn a_fill_point_minted_crossing_terminates_before_any_consumer_of_the_arena() {
    // A target whose head names nothing: an unresolved application head is the one
    // arm whose bytes are neither in the node nor recoverable from the occurrence's
    // own span, so the fill point interns it and charges for it.
    const SOURCE: &str = "alias Wide = Nope<int>\n\nstruct Holder {\n    kept: Wide\n}\n";
    let file = crate::test_file_identity("src/main.mw");
    let span = SourceSpan {
        start_byte: 0,
        end_byte: 0,
        line: 1,
        column: 1,
    };

    // What this module costs when nothing refuses it, measured rather than assumed:
    // the pre-spend below leaves it exactly one unit short, so the charge that crosses
    // is the last one the module makes and the assertions say where that is.
    let probe = GenerationBudget::default();
    built_with(SOURCE, probe.clone(), false);
    let total = probe.minted_spent();
    assert!(
        total > RESERVED_PREFIX_UNITS,
        "the fixture must mint past its prepaid prefix or it proves nothing: {total}",
    );

    let generation = GenerationBudget::default();
    generation
        .charge_minted(
            crate::types::generation::MAX_MINTED_UNITS - total + 1,
            GenerationSite { file: &file, span },
        )
        .expect("the pre-spend is inside the bound");

    let registry = built_with(SOURCE, generation.clone(), false);

    assert!(
        registry.has_generation_limit(),
        "the fill point's charge refusal is the compilation's crossing",
    );
    // Nothing downstream ran: no member was filled, no alias was validated, and the
    // alias's own declaration never settled.
    assert!(
        registry.structs.iter().all(|info| info.fields.is_empty()),
        "a fill ran on an arena the fill point did not finish",
    );
    let alias = registry
        .admission
        .winner_of("Wide")
        .expect("the alias claimed its name");
    assert_eq!(
        registry.admission.settlement_of(alias),
        Some(BindingSettlement::Pending),
        "a settlement was written for the operation the crossing refused",
    );
    let crossing = generation
        .take_any_crossing()
        .expect("the located crossing row belongs to the budget");
    assert_eq!(
        crossing.code(),
        marrow_codes::Code::CheckGenerationLimit.as_str()
    );
}

/// The alias population law holds at install, refuses one-sided divergence, and is
/// falsifiable: a row removed without its name is the write production cannot make,
/// and the law observes it.
#[test]
fn the_alias_population_law_refuses_a_one_sided_write() {
    let registry = built("alias Amount = int\n\nstruct S {\n    value: Amount\n}\n");
    assert!(
        registry.aliases.populations_agree(),
        "the production build installs and evicts in pairs"
    );
    assert!(registry.aliases.contains("Amount"));

    let mut ledger = {
        let mut declared = std::collections::BTreeSet::new();
        declared.insert("Amount".to_string());
        AliasLedger::declared(declared)
    };
    let row = *registry
        .aliases
        .rows()
        .get("Amount")
        .expect("the accepted alias holds its row");

    // Install refuses in both directions: a declared name without a row, and a row
    // without a declared name.
    assert!(ledger.install(AliasRows::new()).is_err());
    let mut extra = AliasRows::new();
    extra.insert("Amount".to_string(), row);
    extra.insert("Ghost".to_string(), row);
    assert!(ledger.install(extra).is_err());
    let mut exact = AliasRows::new();
    exact.insert("Amount".to_string(), row);
    ledger.install(exact).expect("exactly-equal keys install");
    assert!(ledger.populations_agree());

    // The one-sided write, planted through the falsification hook: the law flips.
    ledger.desync_for_falsification("Amount");
    assert!(
        !ledger.populations_agree(),
        "a row removed without its name must be observable"
    );

    // The paired eviction keeps the law.
    ledger.evict("Amount");
    assert!(ledger.populations_agree());
}

/// Refused provenance is collected in CLASSIFICATION order, head before arguments,
/// each declaration once.
///
/// The carrier vector itself is asserted, not a rendering of it: the diagnostic
/// channel cannot distinguish these orders, because a steer is once-per-key and the
/// steer helper reads only the last row — so a reordered or duplicated vector shows
/// the same diagnostics. `Wrong<A, B, A>` names four positions over three refused
/// declarations, which pins the order and the deduplication together.
#[test]
fn refused_provenance_reports_the_head_before_its_arguments_and_each_once() {
    let registry = built_with(
        "module main\n\n         struct Wrong<T> {\n    value: Nope\n}\n\n         struct A {\n    value: Nope\n}\n\n         struct B {\n    value: Nope\n}\n",
        GenerationBudget::default(),
        false,
    );
    let source = "module main\n\nstruct Probe {\n    value: Wrong<A, B, A>\n}\n";
    let parsed = parse_source(source);
    let annotation = parsed
        .file
        .declarations
        .iter()
        .find_map(|declaration| match declaration {
            Declaration::Struct(decl) => decl.members.first().and_then(|member| match member {
                marrow_syntax::ResourceMember::Field(field) => Some(&field.ty),
                marrow_syntax::ResourceMember::Group(_) => None,
            }),
            _ => None,
        })
        .expect("the probe declares one annotated field");

    let plan = registry.plan_annotation(annotation, ParamEnv::default());
    let refused = registry.plan_refused_provenance(&plan);
    let named: Vec<&str> = refused
        .iter()
        .map(|id| {
            registry
                .refusal(*id)
                .expect("the refusal ledger stays coherent")
                .name()
        })
        .collect();
    assert_eq!(
        named,
        vec!["Wrong", "A", "B"],
        "the head is the reader's first cause, the arguments follow in source order, \
         and the repeated argument is not repeated in the run",
    );
}
