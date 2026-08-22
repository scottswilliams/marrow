//! The hand-built registry fixtures the instantiation-state families share.
//!
//! A fixture builds a template the way a declaration does — member types as written
//! expressions — and the registry builder normalizes them into its own arena at the
//! point the fill point would. A fixture that pre-interned its members, or that
//! admitted no declaration for the names its members apply, would be proving
//! something about the fixture rather than about the compiler.

use super::super::spelling::fixture;
use super::super::*;

use marrow_image::ImageDraft;

use crate::compile::admitted;

/// A fresh armed transaction over its own leaked owner, for fixtures that never
/// touch the owner again.
pub(super) fn fresh_draft() -> DraftTxn<'static> {
    let owner: &'static mut ImageDraft = Box::leak(Box::new(ImageDraft::new()));
    admitted(owner)
}

/// The wide collection id at `index`, spelled compactly for the corpus.
pub(super) fn coll(index: u16) -> CollTypeId {
    CollTypeId::from_index(index)
}

pub(super) fn name(text: &str) -> TypeExpr {
    TypeExpr::Name {
        text: text.to_string(),
        segment_spans: Vec::new(),
        span: SourceSpan::default(),
    }
}

pub(super) fn apply(head: &str, args: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Apply {
        head: head.to_string(),
        head_span: SourceSpan::default(),
        args,
        span: SourceSpan::default(),
    }
}

/// A hand-built template, written the way a declaration writes one: member types as
/// source expressions, normalized into the fixture registry's own arena when the
/// registry is built. A fixture that pre-interned its members would be interning
/// against a different table from the one the registry reads.
pub(super) struct FixtureTemplate {
    name: &'static str,
    pub(super) type_params: Vec<(CompilerSpellingId, Option<TypeConstraint>)>,
    members: FixtureMembers,
}

pub(super) enum FixtureMembers {
    Struct(Vec<(String, TypeExpr)>),
    Enum(Vec<(String, TypeExpr)>),
}

pub(super) fn template(name: &'static str, fields: Vec<(&str, TypeExpr)>) -> FixtureTemplate {
    FixtureTemplate {
        name,
        type_params: vec![(CompilerSpellingId::T, None)],
        members: FixtureMembers::Struct(
            fields
                .into_iter()
                .map(|(field, ty)| (field.to_string(), ty))
                .collect(),
        ),
    }
}

pub(super) fn enum_template(name: &'static str, payload: TypeExpr) -> FixtureTemplate {
    FixtureTemplate {
        name,
        type_params: vec![(CompilerSpellingId::T, None)],
        members: FixtureMembers::Enum(vec![("item".to_string(), payload)]),
    }
}

/// Merge a finished generic transfer into a fresh collector and read the
/// complete ordered rows, panicking on a limited terminal (these fixtures
/// stay far below the ceilings).
pub(super) fn ordered(outcome: GenericDiagnostics) -> Vec<SourceDiagnostic> {
    let mut collector = DiagnosticCollector::new();
    outcome.merge_into(&mut collector);
    collector.finish().expect_complete()
}

pub(super) fn registry(templates: Vec<FixtureTemplate>) -> TypeRegistry<'static> {
    seeded_registry(Vec::new(), templates)
}

/// A registry holding the reserved prefix — normalized exactly as a compiled
/// project's is — and then `templates`.
pub(super) fn reserved_registry(templates: Vec<FixtureTemplate>) -> TypeRegistry<'static> {
    seeded_registry(reserved_templates(), templates)
}

pub(super) fn seeded_registry(
    seed: Vec<TypeTemplate>,
    templates: Vec<FixtureTemplate>,
) -> TypeRegistry<'static> {
    let names: Vec<&str> = templates.iter().map(|t| t.name).collect();
    let mut registry = empty_registry(AdmissionDirectory::fixture_templates(seed.len(), &names));
    let reserved = !seed.is_empty();
    registry.type_templates = seed;
    if reserved {
        intern_reserved_prefix(&mut registry).expect("the reserved prefix interns");
    }
    intern_fixture_templates(&mut registry, templates);
    registry
}

/// Normalize each fixture template's members into the registry's arena and install
/// the templates, exactly as the fill point does for a compiled project.
pub(super) fn intern_fixture_templates(
    registry: &mut TypeRegistry<'static>,
    templates: Vec<FixtureTemplate>,
) {
    let file = FileRef::at(0).expect("the fixture file coordinate is inside the domain");
    for fixture_template in templates {
        let params: Vec<CompilerSpellingId> = fixture_template
            .type_params
            .iter()
            .map(|(name, _)| *name)
            .collect();
        let env = ParamEnv::of(&params);
        let body = match &fixture_template.members {
            FixtureMembers::Struct(fields) => TemplateBody::Struct(Some(
                fields
                    .iter()
                    .map(|(field, ty)| {
                        (
                            fixture::spelling_id(field),
                            registry
                                .intern(ty, file, env)
                                .expect("a fixture member normalizes"),
                        )
                    })
                    .collect(),
            )),
            FixtureMembers::Enum(payload) => TemplateBody::Enum(Some(
                vec![TemplateVariant {
                    name: CompilerSpellingId::VALUE,
                    payload: payload
                        .iter()
                        .map(|(field, ty)| TemplatePayload {
                            name: fixture::spelling_id(field),
                            ty: registry
                                .intern(ty, file, env)
                                .expect("a fixture member normalizes"),
                        })
                        .collect(),
                }]
                .into(),
            )),
        };
        registry.type_templates.push(TypeTemplate {
            name: fixture::spelling_id(fixture_template.name),
            file: Some(crate::test_file_identity("src/main.mw")),
            name_span: SourceSpan::default(),
            reserved: None,
            type_params: fixture_template.type_params,
            body,
        });
    }
}

pub(super) fn empty_registry(admission: AdmissionDirectory) -> TypeRegistry<'static> {
    TypeRegistry {
        admission,
        spellings: fixture::table(),
        named: DeclarationLedger::new(
            DeclarationNamespace::NamedType,
            DeclarationBudget::default(),
        ),
        members: DeclarationLedger::new(
            DeclarationNamespace::ResourceMember,
            DeclarationBudget::default(),
        ),
        aliases: BTreeSet::new(),
        alias_rows: AliasRows::new(),
        arena: RefCell::default(),
        nominals: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        records: Vec::new(),
        type_templates: Vec::new(),
        generics: RefCell::default(),
        collections: RefCell::default(),
        collection_index: RefCell::default(),
        row_directory: RefCell::default(),
        coordinates: DeclarationCoordinates::default(),
        generation: crate::types::GenerationBudget::default(),
    }
}

/// Normalize a fixture annotation under a one-parameter environment, as the fill
/// point normalizes a template member: the parameter's position is what the resolver
/// then substitutes against.
pub(super) fn param_shape(
    registry: &TypeRegistry<'static>,
    param: &str,
    annotation: &TypeExpr,
) -> ShapeId {
    let params = [fixture::spelling_id(param)];
    registry
        .intern(
            annotation,
            FileRef::at(0).expect("the fixture file coordinate is inside the domain"),
            ParamEnv::of(&params),
        )
        .expect("a fixture annotation normalizes")
}

pub(super) fn site(line: u32) -> MintSite<'static> {
    MintSite {
        file: crate::test_main_file_identity(),
        span: SourceSpan {
            line,
            column: 9,
            ..SourceSpan::default()
        },
    }
}
