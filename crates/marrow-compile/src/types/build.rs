//! Building the [`TypeRegistry`](super::TypeRegistry) from declarations: reserved
//! templates, the transparent-alias table, nominal intervals, and the
//! declare-then-fill passes for structs, enums, records, and materialized groups.

use super::*;
use crate::decl::Declared;
use crate::image_strings::ImageStrings;
use crate::types::generation::MAX_MINTED_UNITS;

/// Settle the occurrence that claimed its name with what the ledger recorded.
///
/// An occurrence that lost its name settles nothing: it holds no claim, so there is
/// no slot for it to write and no second answer for the name to carry. That is the
/// whole of the once-written rule — it is not checked here because it is not a state
/// a caller can express.
/// The ordinal the next registered template will occupy.
///
/// Read from the owner rather than counted alongside it: the reserved toolchain
/// generics occupy the first rows, and a second count of them is a second answer to
/// which row a template is.
fn template_ordinal(registry: &TypeRegistry<'_>) -> u32 {
    registry.type_templates.len() as u32
}

fn settle_claim(admission: &mut AdmissionDirectory, admitted: NameAdmission, declared: Declared) {
    if let NameAdmission::Winner(winner) = admitted {
        admission.settle(winner, declared.into());
    }
}

/// The reserved toolchain generic templates, in fixed order (`Option` then
/// `Result`), registered before any user template. They are ordinary generic enums
/// defined here rather than by user source: the `some`/`none`/`ok`/`err` payload
/// leaves reference the templates' own type parameters, so instantiation
/// monomorphizes them exactly like a user generic enum, and the lowerer recovers
/// their reserved constructor/`try`/spelling behavior from the minting template.
/// Every name slot below holds a reserved spelling id. The reserved prefix is
/// fixed at compile time, so these templates allocate no spelling row, charge no
/// minted unit, and carry no file, span, or anchor — there is no source to point
/// at, and a fabricated coordinate would let a diagnostic name a place that does
/// not exist.
pub(super) fn reserved_templates() -> Vec<TypeTemplate> {
    vec![
        TypeTemplate {
            name: CompilerSpellingId::OPTION,
            file: None,
            name_span: SourceSpan::default(),
            reserved: Some(Reserved::Option),
            type_params: vec![(CompilerSpellingId::T, None)],
            body: TemplateBody::Enum(None),
        },
        TypeTemplate {
            name: CompilerSpellingId::RESULT,
            file: None,
            name_span: SourceSpan::default(),
            reserved: Some(Reserved::Result),
            type_params: vec![(CompilerSpellingId::T, None), (CompilerSpellingId::E, None)],
            body: TemplateBody::Enum(None),
        },
    ]
}

/// The reserved prefix's fixed row count: 2 declaration rows (`Option`, `Result`),
/// 4 variant rows (`none`, `some`, `ok`, `err`), 3 payload rows (`some.value`,
/// `ok.value`, `err.value`), and the 2 global parameter shapes those payloads denote.
/// Zero edges, zero spans, zero anchors — the graph is fixed at compile time and
/// points at no source.
pub(super) const RESERVED_PREFIX_UNITS: u64 = 11;

/// The prefix fits inside the bound it is debited against, so the toolchain's own
/// vocabulary can never be the charge that crosses a program's budget.
const _: () = assert!(RESERVED_PREFIX_UNITS <= MAX_MINTED_UNITS);

/// Normalize the reserved graph's members, consuming the prepaid prefix.
///
/// The two global parameter shapes are interned directly rather than by normalizing a
/// written `T`/`E`: a reserved template has no source, and fabricating a file and span
/// so its payload could take the ordinary interning door would let a diagnostic name a
/// place that does not exist.
///
/// The rows are drawn against the atomic debit taken before any source mint, never
/// charged a second time. Both halves of that are checked here rather than assumed:
/// the graph must append exactly the prepaid count, and the budget must not have moved
/// while it did.
pub(super) fn intern_reserved_prefix(
    registry: &mut TypeRegistry<'_>,
) -> Result<(), GenericInvariant> {
    let before = registry.generation.minted_units();
    let mut rows: u64 = 0;
    let (param_t, param_e) = {
        let mut arena = registry.arena.borrow_mut();
        let param_t = arena
            .param(TypeParamIndex::from_position(0))
            .map_err(|_| GenericInvariant::Normalization)?;
        let param_e = arena
            .param(TypeParamIndex::from_position(1))
            .map_err(|_| GenericInvariant::Normalization)?;
        rows += 2;
        (param_t, param_e)
    };
    let payload = |ty: ShapeId| TemplatePayload {
        name: CompilerSpellingId::VALUE,
        ty,
    };
    let option = vec![
        TemplateVariant {
            name: CompilerSpellingId::NONE,
            payload: Vec::new(),
        },
        TemplateVariant {
            name: CompilerSpellingId::SOME,
            payload: vec![payload(param_t)],
        },
    ];
    let result = vec![
        TemplateVariant {
            name: CompilerSpellingId::OK,
            payload: vec![payload(param_t)],
        },
        TemplateVariant {
            name: CompilerSpellingId::ERR,
            payload: vec![payload(param_e)],
        },
    ];
    for variants in [&option, &result] {
        rows += 1;
        rows += variants.len() as u64;
        rows += variants
            .iter()
            .map(|variant| variant.payload.len() as u64)
            .sum::<u64>();
    }
    for (reserved, variants) in [(Reserved::Option, option), (Reserved::Result, result)] {
        // Located by its reserved tag rather than by a literal row, so the prefix's
        // fixed order is stated in one place and a reorder cannot silently give one
        // reserved generic the other's members.
        let row = registry
            .type_templates
            .iter()
            .position(|template| template.reserved == Some(reserved))
            .ok_or(GenericInvariant::ReservedTemplateMissing(reserved))?;
        registry.type_templates[row].body = TemplateBody::Enum(Some(variants.into()));
    }
    if rows != RESERVED_PREFIX_UNITS || registry.generation.minted_units() != before {
        return Err(GenericInvariant::ReservedPrefixDrift);
    }
    Ok(())
}

/// Register every generic `struct`/`enum` (one carrying type parameters) as a
/// value-type template, after the reserved toolchain generics. A template mints no
/// concrete image type; a name collision with a scalar, reserved name, alias,
/// nominal, resource, or another declared type is a `check.name_conflict`, and a
/// structurally unadmitted member (a group, key, `required` keyword, optional field,
/// or category/nested enum member) is a `check.unsupported`; a defective template is
/// dropped so no `Name<Args>` use resolves against it.
pub(super) fn register_type_templates<'a>(
    registry: &mut TypeRegistry,
    structs: &'a [(FileRef, FileIdentity, &'a StructDecl)],
    enums: &'a [(FileRef, FileIdentity, &'a EnumDecl)],
    diagnostics: &mut DiagnosticCollector,
) -> Result<Vec<PendingTemplateBody<'a>>, DeclareError> {
    let mut pending: Vec<PendingTemplateBody<'a>> = Vec::new();
    let name_taken = |registry: &TypeRegistry<'_>, name: &str| -> bool {
        ScalarType::from_spelling(name).is_some()
            || registry.aliases.contains(name)
            || registry.nominal_by_name(name).is_some()
            || registry.admission.concrete(name)
            || registry
                .type_templates
                .iter()
                .any(|template| registry.spellings().matches(template.name, name))
    };
    let struct_ids: Vec<TypeDeclId> = registry.admission.struct_ids().collect();
    let enum_ids: Vec<TypeDeclId> = registry.admission.enum_ids().collect();
    for ((at, file, decl), decl_id) in structs.iter().zip(struct_ids.iter().copied()) {
        if decl.type_params.is_empty() {
            continue;
        }
        let declared = DeclarationSite {
            name: &decl.name,
            file,
            at: *at,
            span: decl.name_span,
        };
        if is_reserved_type_name(&decl.name) {
            let refusal = refuse_row(
                diagnostics,
                declared,
                reserved_name(file, decl.name_span, &decl.name),
            );
            let admitted = registry.admission.admit(decl_id);
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            settle_claim(&mut registry.admission, admitted, recorded);
            continue;
        }
        if name_taken(registry, &decl.name) {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as a type", decl.name),
            ));
            continue;
        }
        // The predicate above cannot see a template this pass already dropped, because
        // a dropped template is never registered; the claim can, because it is written
        // when the name is taken rather than when the declaration survives.
        let winner = match registry.admission.admit(decl_id) {
            NameAdmission::Winner(winner) => winner,
            NameAdmission::Conflict => {
                diagnostics.push(SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    decl.name_span,
                    format!("`{}` is already declared as a type", decl.name),
                ));
                continue;
            }
        };
        // The parameter list is copied out of the declaration below, once into the
        // template's own owned list and once per member the template retains, so a
        // declaration wider than the bound is refused before any of those copies
        // exists. It is refused and RETAINED, so a `Name<Args>` use is steered to
        // this cause rather than told the name was never declared.
        if let Err(crossed) = registry.generation().check_generic_params(
            decl.type_params.len(),
            GenerationSite {
                file,
                span: decl.name_span,
            },
        ) {
            let refusal = match registry.generation().take_located(crossed) {
                Some(row) => refuse_row(diagnostics, declared, row),
                None => refuse_covered(declared, Code::CheckGenerationLimit.as_str()),
            };
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            registry.admission.settle(winner, recorded.into());
            continue;
        }
        if let Some(row) = repeated_type_param(file, &decl.type_params) {
            let refusal = refuse_row(diagnostics, declared, row);
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            registry.admission.settle(winner, recorded.into());
            continue;
        }
        let mut refusal = None;
        let type_params = template_type_param_names(
            registry,
            *at,
            &decl.type_params,
            diagnostics,
            declared,
            &mut refusal,
        );
        let name_id = intern_declared_name(
            registry,
            *at,
            decl.name_span,
            diagnostics,
            declared,
            &mut refusal,
        );
        let fields = template_struct_fields(
            registry,
            *at,
            file,
            decl,
            diagnostics,
            declared,
            &mut refusal,
        );
        if let Some(fields) = fields.as_ref() {
            for (_, ty) in fields {
                if let Some(row) = unknown_template_member(registry, &decl.type_params, ty, file) {
                    refuse_first(&mut refusal, diagnostics, declared, row);
                }
            }
        }
        let (fields, type_params, name_id) = match (fields, type_params, name_id, refusal) {
            (Some(fields), Some(type_params), Some(name_id), None) => {
                (fields, type_params, name_id)
            }
            // Every arm that drops the members, and every member type that names
            // nothing declared, reported through the accumulator, so a refused
            // template always carries the cause a use is steered to.
            (_, _, _, Some(refusal)) => {
                let recorded = registry
                    .named
                    .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
                registry.admission.settle(winner, recorded.into());
                continue;
            }
            _ => continue,
        };
        let recorded = registry.named.declare(
            decl.name.clone(),
            DeclarationOccurrence::Accepted(NamedTypeKind::Template),
        )?;
        registry.admission.settle(winner, recorded.into());
        registry.admission.bind(
            winner,
            DeclarationBinding::Template(template_ordinal(registry)),
        );
        pending.push(PendingTemplateBody {
            template: registry.type_templates.len(),
            at: *at,
            members: PendingMembers::Struct(fields),
        });
        registry.type_templates.push(TypeTemplate {
            name: name_id,
            file: Some(file.clone()),
            name_span: decl.name_span,
            reserved: None,
            type_params,
            body: TemplateBody::Struct(None),
        });
    }
    for ((at, file, decl), decl_id) in enums.iter().zip(enum_ids.iter().copied()) {
        if decl.type_params.is_empty() {
            continue;
        }
        let declared = DeclarationSite {
            name: &decl.name,
            file,
            at: *at,
            span: decl.name_span,
        };
        if is_reserved_type_name(&decl.name) {
            let refusal = refuse_row(
                diagnostics,
                declared,
                reserved_name(file, decl.name_span, &decl.name),
            );
            let admitted = registry.admission.admit(decl_id);
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            settle_claim(&mut registry.admission, admitted, recorded);
            continue;
        }
        if name_taken(registry, &decl.name) {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as a type", decl.name),
            ));
            continue;
        }
        // The predicate above cannot see a template this pass already dropped, because
        // a dropped template is never registered; the claim can, because it is written
        // when the name is taken rather than when the declaration survives.
        let winner = match registry.admission.admit(decl_id) {
            NameAdmission::Winner(winner) => winner,
            NameAdmission::Conflict => {
                diagnostics.push(SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    decl.name_span,
                    format!("`{}` is already declared as a type", decl.name),
                ));
                continue;
            }
        };
        // The parameter list is copied out of the declaration below, once into the
        // template's own owned list and once per member the template retains, so a
        // declaration wider than the bound is refused before any of those copies
        // exists. It is refused and RETAINED, so a `Name<Args>` use is steered to
        // this cause rather than told the name was never declared.
        if let Err(crossed) = registry.generation().check_generic_params(
            decl.type_params.len(),
            GenerationSite {
                file,
                span: decl.name_span,
            },
        ) {
            let refusal = match registry.generation().take_located(crossed) {
                Some(row) => refuse_row(diagnostics, declared, row),
                None => refuse_covered(declared, Code::CheckGenerationLimit.as_str()),
            };
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            registry.admission.settle(winner, recorded.into());
            continue;
        }
        if let Some(row) = repeated_type_param(file, &decl.type_params) {
            let refusal = refuse_row(diagnostics, declared, row);
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            registry.admission.settle(winner, recorded.into());
            continue;
        }
        let mut refusal = None;
        let type_params = template_type_param_names(
            registry,
            *at,
            &decl.type_params,
            diagnostics,
            declared,
            &mut refusal,
        );
        let name_id = intern_declared_name(
            registry,
            *at,
            decl.name_span,
            diagnostics,
            declared,
            &mut refusal,
        );
        let variants = template_enum_variants(
            registry,
            *at,
            file,
            decl,
            diagnostics,
            declared,
            &mut refusal,
        );
        if let Some(variants) = variants.as_ref() {
            for variant in variants {
                for (_, ty) in &variant.payload {
                    if let Some(row) =
                        unknown_template_member(registry, &decl.type_params, ty, file)
                    {
                        refuse_first(&mut refusal, diagnostics, declared, row);
                    }
                }
            }
        }
        let (variants, type_params, name_id) = match (variants, type_params, name_id, refusal) {
            (Some(variants), Some(type_params), Some(name_id), None) => {
                (variants, type_params, name_id)
            }
            // Every arm that drops the members, and every member type that names
            // nothing declared, reported through the accumulator, so a refused
            // template always carries the cause a use is steered to.
            (_, _, _, Some(refusal)) => {
                let recorded = registry
                    .named
                    .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
                registry.admission.settle(winner, recorded.into());
                continue;
            }
            _ => continue,
        };
        let recorded = registry.named.declare(
            decl.name.clone(),
            DeclarationOccurrence::Accepted(NamedTypeKind::Template),
        )?;
        registry.admission.settle(winner, recorded.into());
        registry.admission.bind(
            winner,
            DeclarationBinding::Template(template_ordinal(registry)),
        );
        pending.push(PendingTemplateBody {
            template: registry.type_templates.len(),
            at: *at,
            members: PendingMembers::Enum(variants),
        });
        registry.type_templates.push(TypeTemplate {
            name: name_id,
            file: Some(file.clone()),
            name_span: decl.name_span,
            reserved: None,
            type_params,
            body: TemplateBody::Enum(None),
        });
    }
    Ok(pending)
}

/// One registered template's written members, retained from registration until the
/// fill point normalizes them.
///
/// Borrowed, never copied. A template registers before any binding its members may
/// name is admitted, so its members cannot be normalized where it is registered; the
/// declaration lists outlive the build, so the annotations are read where they were
/// parsed rather than cloned into the registry and walked a second time.
pub(super) struct PendingTemplateBody<'a> {
    template: usize,
    at: FileRef,
    members: PendingMembers<'a>,
}

enum PendingMembers<'a> {
    Struct(Vec<(CompilerSpellingId, &'a TypeExpr)>),
    Enum(Vec<PendingVariant<'a>>),
}

/// One variant of a registered enum template before its payload is normalized.
pub(super) struct PendingVariant<'a> {
    name: CompilerSpellingId,
    payload: Vec<(CompilerSpellingId, &'a TypeExpr)>,
}

/// Normalize every registered template's members into the shape arena.
///
/// Runs at the fill point, after the reserved graph and the alias rows: a member may
/// name an alias, and a member's head may name any declaration the passes above
/// admitted, so this is the first line at which a template body can carry a binding
/// every consumer below reads the same way. Members are interned under the template's
/// own parameter list, so a use of a type parameter normalizes to its position and no
/// fill re-matches a name.
pub(super) fn fill_template_bodies(
    registry: &mut TypeRegistry<'_>,
    pending: &[PendingTemplateBody<'_>],
) -> Result<(), InternRefusal> {
    for body in pending {
        let params: Vec<CompilerSpellingId> = registry.type_templates[body.template]
            .type_params
            .iter()
            .map(|(name, _)| *name)
            .collect();
        let env = ParamEnv::of(&params);
        let filled = match &body.members {
            PendingMembers::Struct(fields) => {
                let mut interned = Vec::with_capacity(fields.len());
                for (name, ty) in fields {
                    interned.push((*name, registry.intern(ty, body.at, env)?));
                }
                TemplateBody::Struct(Some(interned.into()))
            }
            PendingMembers::Enum(variants) => {
                let mut interned = Vec::with_capacity(variants.len());
                for variant in variants {
                    let mut payload = Vec::with_capacity(variant.payload.len());
                    for (name, ty) in &variant.payload {
                        payload.push(TemplatePayload {
                            name: *name,
                            ty: registry.intern(ty, body.at, env)?,
                        });
                    }
                    interned.push(TemplateVariant {
                        name: variant.name,
                        payload,
                    });
                }
                TemplateBody::Enum(Some(interned.into()))
            }
        };
        registry.type_templates[body.template].body = filled;
    }
    Ok(())
}

/// The row refusing a generic template's member type that names nothing this
/// project declares, or `None` when the spelling is resolvable.
///
/// A template's member types are resolved per instantiation, so without this check
/// a template whose member names an undeclared type is registered whole and its
/// defect is first reported at a *construction* site — blaming the construction for
/// a declaration's error, and never reporting the declaration at all. The
/// declaration set is read raw because templates register before the concrete types
/// reserve, which is also what lets one template name another declared later.
fn unknown_template_member(
    registry: &TypeRegistry,
    params: &[marrow_syntax::TypeParamDecl],
    ty: &TypeExpr,
    file: &FileIdentity,
) -> Option<SourceDiagnostic> {
    let declares = |name: &str| {
        params.iter().any(|param| param.name == name)
            || ScalarType::from_spelling(name).is_some()
            || registry.aliases.contains(name)
            || registry.nominal_by_name(name).is_some()
            || registry.admission.declared(name)
            || registry
                .type_templates
                .iter()
                .any(|template| registry.spellings().matches(template.name, name))
            || matches!(name, "List" | "Map")
    };
    match ty {
        TypeExpr::Name { text, span, .. } => (!declares(text)).then(|| {
            SourceDiagnostic::at(
                Code::CheckType.as_str(),
                file,
                *span,
                format!("`{text}` does not name a known type"),
            )
        }),
        TypeExpr::Optional { inner, .. } => unknown_template_member(registry, params, inner, file),
        TypeExpr::Apply {
            head,
            head_span,
            args,
            ..
        } => {
            if !declares(head) {
                return Some(SourceDiagnostic::at(
                    Code::CheckType.as_str(),
                    file,
                    *head_span,
                    format!("`{head}` does not name a known type"),
                ));
            }
            args.iter()
                .find_map(|arg| unknown_template_member(registry, params, arg, file))
        }
        // An entry identity names a store root, resolved by the durable owner, and a
        // parse-recovery leaf never reaches a `!has_errors` tree.
        TypeExpr::Identity(_) | TypeExpr::Incomplete { .. } => None,
    }
}

/// Intern one declared name, refusing the declaration whole when no fresh spelling
/// row can be minted.
///
/// A refusal here is a budget crossing, not a property of the name: the declaration
/// is refused and RETAINED, so a use is steered to the crossing rather than told the
/// name was never written.
fn intern_declared_name(
    registry: &mut TypeRegistry<'_>,
    at: FileRef,
    span: SourceSpan,
    diagnostics: &mut DiagnosticCollector,
    declared: DeclarationSite<'_>,
    refusal: &mut Option<DeclarationRefusalSummary>,
) -> Option<CompilerSpellingId> {
    let crossed = match registry.intern_name(at, span) {
        Ok(id) => return Some(id),
        Err(refused) => refused,
    };
    // The row THIS crossing located, if it located one. A later crossing of the
    // same class located nothing — the first owns its class's location — and a
    // taker that answered with whatever the slot held would stamp one
    // declaration's location onto this declaration's refusal.
    let row = match crossed {
        SpellingRefusal::Generation(crossed) => registry.generation().take_located(crossed),
        SpellingRefusal::Coordinate => None,
    };
    match row {
        Some(row) => refuse_first(refusal, diagnostics, declared, row),
        None => {
            if refusal.is_none() {
                *refusal = Some(refuse_covered(
                    declared,
                    Code::CheckGenerationLimit.as_str(),
                ));
            }
        }
    }
    None
}

/// The interned type-parameter names and constraints of a generic template, or
/// `None` when a name could not be interned.
fn template_type_param_names(
    registry: &mut TypeRegistry<'_>,
    at: FileRef,
    params: &[marrow_syntax::TypeParamDecl],
    diagnostics: &mut DiagnosticCollector,
    declared: DeclarationSite<'_>,
    refusal: &mut Option<DeclarationRefusalSummary>,
) -> Option<Vec<(CompilerSpellingId, Option<TypeConstraint>)>> {
    let mut interned = Vec::with_capacity(params.len());
    for param in params {
        let name = intern_declared_name(
            registry,
            at,
            param.name_span,
            diagnostics,
            declared,
            refusal,
        )?;
        interned.push((name, param.constraint.map(TypeConstraint::from_syntax)));
    }
    Some(interned)
}

/// The named field-type expressions of a generic struct template, or `None` if any
/// member is not the bare `name: Type` form (matching the concrete-struct rule; the
/// field types themselves are resolved per instantiation).
fn template_struct_fields<'a>(
    registry: &mut TypeRegistry<'_>,
    at: FileRef,
    file: &FileIdentity,
    decl: &'a StructDecl,
    diagnostics: &mut DiagnosticCollector,
    declared: DeclarationSite<'_>,
    refusal: &mut Option<DeclarationRefusalSummary>,
) -> Option<Vec<(CompilerSpellingId, &'a TypeExpr)>> {
    let mut fields = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut ok = true;
    for member in &decl.members {
        let ResourceMember::Field(field) = member else {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                unsupported(file, member.span(), "a struct group"),
            );
            ok = false;
            continue;
        };
        if !field.keys.is_empty() {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                unsupported(file, field.span, "a keyed struct field"),
            );
            ok = false;
            continue;
        }
        if field.required {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                unsupported(
                    file,
                    field.span,
                    "the `required` keyword on a struct field (struct fields are always required)",
                ),
            );
            ok = false;
            continue;
        }
        if matches!(field.ty, TypeExpr::Optional { .. }) {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                unsupported(file, field.ty.span(), "an optional struct field type"),
            );
            ok = false;
            continue;
        }
        if seen.contains(&field.name) {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    field.name_span,
                    format!("struct field `{}` is already declared", field.name),
                ),
            );
            ok = false;
            continue;
        }
        seen.push(field.name.clone());
        let Some(name) = intern_declared_name(
            registry,
            at,
            field.name_span,
            diagnostics,
            declared,
            refusal,
        ) else {
            ok = false;
            continue;
        };
        fields.push((name, &field.ty));
    }
    ok.then_some(fields)
}

/// The variants (name plus named payload leaves) of a generic enum template, or
/// `None` if any member is a `category` or a nested member (a generic enum is flat;
/// its payload field types are resolved per instantiation).
fn template_enum_variants<'a>(
    registry: &mut TypeRegistry<'_>,
    at: FileRef,
    file: &FileIdentity,
    decl: &'a EnumDecl,
    diagnostics: &mut DiagnosticCollector,
    declared: DeclarationSite<'_>,
    refusal: &mut Option<DeclarationRefusalSummary>,
) -> Option<Vec<PendingVariant<'a>>> {
    let mut variants = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut ok = true;
    for member in &decl.members {
        if member.category || !member.members.is_empty() {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                unsupported(
                    file,
                    member.span,
                    "a category or nested member on a generic enum",
                ),
            );
            ok = false;
            continue;
        }
        if seen.contains(&member.name) {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    member.name_span,
                    format!("enum member `{}` is already declared", member.name),
                ),
            );
            ok = false;
            continue;
        }
        seen.push(member.name.clone());
        let mut seen_payload: Vec<String> = Vec::new();
        let mut payload = Vec::new();
        for field in &member.payload {
            if seen_payload.contains(&field.name) {
                refuse_first(
                    refusal,
                    diagnostics,
                    declared,
                    SourceDiagnostic::at(
                        Code::CheckNameConflict.as_str(),
                        file,
                        field.name_span,
                        format!("enum payload field `{}` is already declared", field.name),
                    ),
                );
                ok = false;
                continue;
            }
            seen_payload.push(field.name.clone());
            let Some(name) = intern_declared_name(
                registry,
                at,
                field.name_span,
                diagnostics,
                declared,
                refusal,
            ) else {
                ok = false;
                continue;
            };
            payload.push((name, &field.ty));
        }
        let Some(name) = intern_declared_name(
            registry,
            at,
            member.name_span,
            diagnostics,
            declared,
            refusal,
        ) else {
            ok = false;
            continue;
        };
        variants.push(PendingVariant { name, payload });
    }
    ok.then_some(variants)
}

/// One alias declaration admitted into the raw table: its target and the site the
/// alias was written at.
///
/// The site rides on the row because the cycle report below must point at the
/// declaration that entered the table. Recovering it afterwards by searching the
/// declaration list for a name match answers with the *first* homonym rather than
/// with this row, and it can only be written at all while the pass still borrows
/// the declaration list for its whole length.
pub(super) struct RawAlias<'a> {
    declared: DeclarationSite<'a>,
    ty: TypeExpr,
    /// The claim this occurrence took on its name. It rides on the row because the
    /// cycle refusal below settles from the partitioned table, after the loop that
    /// claimed has ended.
    winner: WinnerId,
}

/// Where the terminal of an alias expansion was written: the file and the span of
/// the occurrence the chain actually bottoms out at.
///
/// Raw and uninterned, deliberately. A spelling row charges a minted unit against
/// the generation budget, and which declaration crosses that budget decides which
/// diagnostic a program near it reports — so interning during alias expansion would
/// move bytes under generation pressure without changing a single line of the
/// program. The coordinate is interned, or merely read, only when a consumer needs
/// the bytes.
///
/// This is a coordinate, never a spelling: the same terminal reached through two
/// different chains is the same bytes but is not the same fact about either chain.
#[derive(Clone, Copy, Debug)]
pub(super) struct TerminalCoordinate {
    pub(super) at: FileRef,
    pub(super) span: SourceSpan,
}

/// The coefficient the accounting of record prices, as a per-alias delta on the
/// existing table. `SourceSpan` is two `usize`s and two `u32`s at 8-byte alignment,
/// so adding a `FileRef` rounds the pair to 32 rather than packing to 28.
const _: () = assert!(size_of::<TerminalCoordinate>() == 32);

/// What a member-position resolution failure reports.
///
/// Two arms rather than an `Option`, because the absence of a row is not the
/// absence of a cause: a member refused across a bound owes its declaration that
/// bound's code, and the pass that publishes the located row publishes exactly one.
pub(crate) enum MemberRefusal {
    /// The member's own report, at the member's own span.
    Row(SourceDiagnostic),
    /// The member is refused for a bound whose one located row a covering pass
    /// publishes; the declaration retains that bound as its cause.
    Covered(LimitCause),
}

/// Partition the alias declarations into the declared-name set and the acyclic
/// targets, each still exactly as written. A duplicate alias name, or a name
/// already written as a resource, struct, or enum, is a `check.name_conflict`
/// naming the form it is first written as; an alias on a cyclic chain is a
/// `check.recursion` and enters neither half.
///
/// What a target denotes is decided once, later: `intern_alias_rows` walks this
/// partition in dependency order at the fill point and interns each target into
/// the row a chained alias then resolves through in one lookup.
pub(super) fn build_alias_table<'a>(
    named: &mut DeclarationLedger<String, NamedTypeKind>,
    aliases: &'a [(FileRef, FileIdentity, &'a AliasDecl)],
    admission: &mut AdmissionDirectory,
    diagnostics: &mut DiagnosticCollector,
) -> Result<(BTreeSet<String>, AcyclicAliases<'a>), DeclareError> {
    let alias_ids: Vec<TypeDeclId> = admission.alias_ids().collect();
    let mut raw: BTreeMap<String, RawAlias<'a>> = BTreeMap::new();
    for ((at, file, decl), decl_id) in aliases.iter().zip(alias_ids.iter().copied()) {
        let declared = DeclarationSite {
            name: &decl.name,
            file,
            at: *at,
            span: decl.name_span,
        };
        // A parse error blocks compilation before this runs, so a missing target
        // only means the declaration itself was reported; skip it quietly.
        let Some(ty) = &decl.ty else { continue };
        if is_reserved_type_name(&decl.name) {
            let refusal = refuse_row(
                diagnostics,
                declared,
                reserved_name(file, decl.name_span, &decl.name),
            );
            let admitted = admission.admit(decl_id);
            let recorded =
                named.declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            settle_claim(admission, admitted, recorded);
            continue;
        }
        if raw.contains_key(&decl.name) {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("an alias named `{}` is already declared", decl.name),
            ));
            continue;
        }
        // A name written in more than one form collides with the first of them the
        // row reports, which is what keeps a resource-and-struct name reported as
        // the resource it is first written as.
        if let Some(kind) = admission.kind(&decl.name) {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as {}", decl.name, kind.subject()),
            ));
            continue;
        }
        let winner = match admission.admit(decl_id) {
            NameAdmission::Winner(winner) => winner,
            NameAdmission::Conflict => {
                diagnostics.push(SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    decl.name_span,
                    format!("an alias named `{}` is already declared", decl.name),
                ));
                continue;
            }
        };
        raw.insert(
            decl.name.clone(),
            RawAlias {
                declared,
                ty: ty.clone(),
                winner,
            },
        );
    }

    // Split the table by cycle membership in its existing sorted key order, which
    // is the order the cyclic members are reported in. Partitioning the rows out
    // is what lets each one be reported from the row that entered the table: the
    // row carries its own declaration site, so the report needs no lookup back
    // into the declaration list and no assertion that such a lookup would hit.
    let (cyclic_membership, dependency_order) = alias_cycle_membership(&raw);
    let names: Vec<String> = raw.keys().cloned().collect();
    let mut acyclic: BTreeMap<String, RawAlias<'a>> = BTreeMap::new();
    let mut cyclic: Vec<(String, RawAlias<'a>)> = Vec::new();
    for ((name, row), is_cyclic) in raw.into_iter().zip(cyclic_membership.iter().copied()) {
        if is_cyclic {
            cyclic.push((name, row));
        } else {
            acyclic.insert(name, row);
        }
    }
    let order: Vec<String> = dependency_order
        .into_iter()
        .filter(|node| !cyclic_membership[*node])
        .filter_map(|node| names.get(node).cloned())
        .collect();
    #[cfg(test)]
    bump_alias_cycle(|counts| counts.cyclic_aliases += cyclic.len());
    for (name, row) in cyclic {
        let refusal = refuse(
            diagnostics,
            row.declared,
            Code::CheckRecursion.as_str(),
            format!("alias `{name}` is part of a cyclic alias chain"),
        );
        let recorded = named.declare(name, DeclarationOccurrence::Refused(refusal))?;
        admission.settle(row.winner, recorded.into());
    }

    // The survivors are acyclic. What each target denotes is the alias row the fill
    // point interns; this is the name set alone, and it is what tells a name this
    // project declared and could not resolve from a name it never wrote at all —
    // `validate_alias_targets` evicts from both, so the two stay one population.
    let declared: BTreeSet<String> = acyclic.keys().cloned().collect();
    Ok((
        declared,
        AcyclicAliases {
            rows: acyclic,
            order,
        },
    ))
}

/// The acyclic alias partition, retained from intake to validation.
///
/// The rows are what the fill point interns and what validation reports from: a row
/// carries the site its declaration was written at, and recovering that afterwards by
/// searching the declaration list answers with the first homonym rather than with this
/// row. `order` is dependency-first over `rows`, taken from the cycle partition's own
/// finishing order so the graph is walked once for both questions.
pub(super) struct AcyclicAliases<'a> {
    pub(super) rows: BTreeMap<String, RawAlias<'a>>,
    order: Vec<String>,
}

/// Intern every acyclic alias target into the arena, and install the rows.
///
/// The partition is walked in dependency order, so a target naming another alias
/// finds that alias's row already interned and resolves to it in one lookup. A chain
/// of any length therefore costs one traversal in total rather than one traversal per
/// member of it, which is the whole reason the expanded copy is no longer built.
pub(super) fn intern_alias_rows(
    registry: &mut TypeRegistry<'_>,
    acyclic: &AcyclicAliases<'_>,
) -> Result<(), InternRefusal> {
    let mut rows = AliasRows::new();
    for name in &acyclic.order {
        let Some(raw) = acyclic.rows.get(name) else {
            continue;
        };
        let here = raw.declared.at;
        let shape = registry.intern_target(&raw.ty, here, &rows)?;
        let terminal = terminal_of(&acyclic.rows, &raw.ty, here);
        let anchor = registry.append_anchor(shape, terminal)?;
        rows.insert(name.clone(), AliasRow { shape, anchor });
    }
    // Every row's anchor addresses that row's own shape and carries no head
    // spelling — an alias terminal is a name or an application written whole, never
    // an occurrence whose head bytes live apart from its span. Validation reads
    // both halves, so the fill is checked total here rather than at the first alias
    // that turns out to have neither.
    for row in rows.values() {
        let held = registry
            .arena
            .borrow()
            .anchor(row.anchor)
            .ok_or(InternRefusal::Arena)?;
        if held.shape() != row.shape || held.spelling().is_some() {
            return Err(InternRefusal::Arena);
        }
    }
    // The install is where the population law holds or nothing does: the row keys
    // and the declared names must be exactly equal, in both directions.
    registry
        .aliases
        .install(rows)
        .map_err(|_| InternRefusal::Arena)?;
    Ok(())
}

/// Where an alias chain bottoms out: the file and span of the occurrence the last hop
/// actually wrote.
///
/// The traversal twin of [`expand_in`], answering only the coordinate half. `here` is
/// the file the expression being walked was written in; it is not derivable from the
/// expression, and the walk crosses files because the `Name` arm descends into a
/// target written wherever the alias it names was declared.
fn terminal_of(
    table: &BTreeMap<String, RawAlias<'_>>,
    ty: &TypeExpr,
    here: FileRef,
) -> TerminalCoordinate {
    match ty {
        TypeExpr::Name { text, span, .. } => match table.get(text) {
            Some(row) => terminal_of(table, &row.ty, row.declared.at),
            None => TerminalCoordinate {
                at: here,
                span: *span,
            },
        },
        // The peel at `validate_alias_targets` reads the *inner* of an optional
        // target, so the terminal must be the inner's for the two to agree.
        TypeExpr::Optional { inner, .. } => terminal_of(table, inner, here),
        // An applied form is its own terminal: it is never a name a chain bottoms out
        // at, and its arguments are alternatives rather than a continuation.
        TypeExpr::Apply { span, .. } => TerminalCoordinate {
            at: here,
            span: *span,
        },
        TypeExpr::Identity(_) | TypeExpr::Incomplete { .. } => TerminalCoordinate {
            at: here,
            span: ty.span(),
        },
    }
}

/// Classify cyclic aliases with two iterative graph passes. Node indices follow
/// the alias table's sorted key order; graph order never owns diagnostics.
fn alias_cycle_membership(table: &BTreeMap<String, RawAlias<'_>>) -> (Vec<bool>, Vec<usize>) {
    let node_count = table.len();
    let node_by_name: BTreeMap<&str, usize> = table
        .keys()
        .enumerate()
        .map(|(node, name)| (name.as_str(), node))
        .collect();
    let mut adjacency = vec![Vec::new(); node_count];
    let mut reverse = vec![Vec::new(); node_count];
    let mut self_edges = vec![false; node_count];

    for (source, row) in table.values().enumerate() {
        referenced_names(&row.ty, &mut |name| {
            let Some(&destination) = node_by_name.get(name) else {
                return;
            };
            adjacency[source].push(destination);
            reverse[destination].push(source);
            self_edges[source] |= source == destination;
            #[cfg(test)]
            bump_alias_cycle(|counts| counts.resolved_edges += 1);
        });
    }

    let finishing_order = alias_graph_finishing_order(&adjacency);
    // Postorder over the reference graph is dependency-first: a row is emitted after
    // every row it names. The fill point interns in this order, which is what lets a
    // hop resolve to a row that already exists instead of demanding one mid-walk.
    let dependency_order = finishing_order.clone();
    let mut assigned = vec![false; node_count];
    let mut cyclic = vec![false; node_count];
    let mut stack = Vec::new();
    let mut component = Vec::new();

    for root in finishing_order.into_iter().rev() {
        if assigned[root] {
            continue;
        }
        assigned[root] = true;
        stack.push(root);
        #[cfg(test)]
        bump_alias_cycle(|counts| counts.node_entries += 1);

        while let Some(node) = stack.pop() {
            component.push(node);
            for &next in &reverse[node] {
                #[cfg(test)]
                bump_alias_cycle(|counts| counts.edge_inspections += 1);
                if !assigned[next] {
                    assigned[next] = true;
                    stack.push(next);
                    #[cfg(test)]
                    bump_alias_cycle(|counts| counts.node_entries += 1);
                }
            }
        }

        let component_is_cyclic = component.len() > 1 || self_edges[component[0]];
        if component_is_cyclic {
            for node in component.drain(..) {
                cyclic[node] = true;
            }
        } else {
            component.clear();
        }
    }

    (cyclic, dependency_order)
}

/// Iterative depth-first postorder for the first Kosaraju pass.
fn alias_graph_finishing_order(adjacency: &[Vec<usize>]) -> Vec<usize> {
    let mut entered = vec![false; adjacency.len()];
    let mut order = Vec::with_capacity(adjacency.len());
    let mut stack: Vec<(usize, usize)> = Vec::new();

    for root in 0..adjacency.len() {
        if entered[root] {
            continue;
        }
        entered[root] = true;
        stack.push((root, 0));
        #[cfg(test)]
        bump_alias_cycle(|counts| counts.node_entries += 1);

        while let Some((node, next_edge)) = stack.last_mut() {
            let Some(&next) = adjacency[*node].get(*next_edge) else {
                order.push(*node);
                stack.pop();
                continue;
            };
            *next_edge += 1;
            #[cfg(test)]
            bump_alias_cycle(|counts| counts.edge_inspections += 1);
            if !entered[next] {
                entered[next] = true;
                stack.push((next, 0));
                #[cfg(test)]
                bump_alias_cycle(|counts| counts.node_entries += 1);
            }
        }
    }

    order
}

/// Visit every type name a target mentions. `referenced_names` and `expand_in`
/// walk the same structure; keeping the traversal here keeps them aligned.
fn referenced_names<'t>(ty: &'t TypeExpr, visit: &mut impl FnMut(&'t str)) {
    #[cfg(test)]
    bump_alias_cycle(|counts| counts.target_visits += 1);
    match ty {
        TypeExpr::Name { text, .. } => visit(text),
        TypeExpr::Optional { inner, .. } => referenced_names(inner, visit),
        TypeExpr::Apply { args, .. } => {
            for arg in args {
                referenced_names(arg, visit);
            }
        }
        TypeExpr::Identity(_) | TypeExpr::Incomplete { .. } => {}
    }
}

/// Expand a target over an acyclic raw table: every name that is an alias is replaced
/// by its own already-expanded target, structurally.
///
/// One consumer: the nominal base-type classifier, which runs before the fill point
/// and so reads the raw partition's own expansion rather than the arena — where the
/// expansion *bottoms out* is answered by [`terminal_of`], whose coordinate the fill
/// point puts on the alias row's anchor.
fn expand_in(table: &BTreeMap<String, RawAlias<'_>>, ty: &TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Name { text, .. } => match table.get(text) {
            Some(row) => expand_in(table, &row.ty),
            None => ty.clone(),
        },
        TypeExpr::Optional { inner, span } => TypeExpr::Optional {
            inner: Box::new(expand_in(table, inner)),
            span: *span,
        },
        TypeExpr::Apply {
            head,
            head_span,
            args,
            span,
        } => TypeExpr::Apply {
            head: head.clone(),
            head_span: *head_span,
            args: args.iter().map(|arg| expand_in(table, arg)).collect(),
            span: *span,
        },
        TypeExpr::Identity(_) | TypeExpr::Incomplete { .. } => ty.clone(),
    }
}

/// Every alias must denote a known type, used or not: its expansion is a scalar,
/// the record type, or one optional over either. An unknown name is a
/// `check.type` at the alias; a well-formed but unadmitted shape is a
/// `check.unsupported`.
pub(super) fn validate_alias_targets(
    registry: &mut TypeRegistry,
    aliases: &[(FileRef, FileIdentity, &AliasDecl)],
    diagnostics: &mut DiagnosticCollector,
) -> Result<(), BuildError> {
    let alias_ids: Vec<TypeDeclId> = registry.admission.alias_ids().collect();
    let mut refused: Vec<String> = Vec::new();
    for ((at, file, decl), decl_id) in aliases.iter().zip(alias_ids.iter().copied()) {
        let Some(row) = registry.aliases.rows().get(&decl.name).copied() else {
            continue; // duplicate or cyclic: already reported
        };
        let declared = DeclarationSite {
            name: &decl.name,
            file,
            at: *at,
            span: decl.span,
        };
        // One optional deep is an admitted target; the shape beneath it is what must
        // name a value type. Peeling here rather than in the classifier keeps the
        // no-nested-optional rule in the one place that owns it.
        let head = match registry.shape_of(row.shape)? {
            Shape::Optional(inner) => inner,
            _ => row.shape,
        };
        let refusal = match registry.shape_of(head)? {
            Shape::Scalar(_) => None,
            Shape::Named(target) => match registry.named_shape(target) {
                NamedShape::Nominal(_)
                | NamedShape::Struct(_)
                | NamedShape::Enum(_)
                | NamedShape::Record(_) => None,
                // The declaration exists and this project refused it: steer the alias
                // to that cause, because telling the reader the name is unknown when
                // it is declared two lines above is the fabricated absence the
                // declaration ledger exists to kill.
                NamedShape::Refused(id) => Some(refuse_row(
                    diagnostics,
                    declared,
                    declaration_refused(file, decl.span, registry.named.refusal(id)?),
                )),
                // A bare template name, or an alias name validation already evicted:
                // written, and not a type an alias can denote.
                NamedShape::NotAValueType => Some(alias_target_absent(
                    registry,
                    diagnostics,
                    declared,
                    decl,
                    row,
                )?),
            },
            Shape::UnresolvedName => Some(alias_target_absent(
                registry,
                diagnostics,
                declared,
                decl,
                row,
            )?),
            Shape::Param(_)
            | Shape::Optional(_)
            | Shape::List(_)
            | Shape::Map { .. }
            | Shape::Applied { .. }
            | Shape::UnresolvedRoot(_)
            | Shape::Unsupported(_) => Some(refuse_row(
                diagnostics,
                declared,
                unsupported(
                    file,
                    decl.span,
                    &format!("the target type of alias `{}`", decl.name),
                ),
            )),
        };
        let occurrence = match refusal {
            Some(refusal) => {
                refused.push(decl.name.clone());
                DeclarationOccurrence::Refused(refusal)
            }
            None => DeclarationOccurrence::Accepted(NamedTypeKind::Alias),
        };
        // Both occurrences of a duplicated alias name reach here — each looks up the
        // shared winner's expansion — and each reports its own row, but only the one
        // that took the name settles it.
        let admitted = registry.admission.admit(decl_id);
        let recorded = registry.named.declare(decl.name.clone(), occurrence)?;
        settle_claim(&mut registry.admission, admitted, recorded);
    }
    // A refused alias's provisional row is evicted, so a use of its name stops
    // resolving to the target that could not be resolved and reaches the ledger
    // instead. Without this the use would resolve the unknown *target* spelling and
    // be told that name is missing, blaming a name the source never wrote. An
    // accepted alias keeps the row the fill point appended: there is no second
    // append, copy, or charge at acceptance.
    for name in refused {
        registry.aliases.evict(&name);
    }
    // The population law again, after the last write validation makes: eviction is
    // paired inside the owner, so a disagreement here is the owner itself broken.
    if !registry.aliases.populations_agree() {
        return Err(BuildError::Invariant(GenericInvariant::Normalization));
    }
    Ok(())
}

/// Refuse an alias whose target names nothing this project declares.
///
/// The target text is rendered from the coordinate the terminal was *written* at,
/// reached through the row's own occurrence anchor — so the coordinate the diagnostic
/// reports and the coordinate the arena holds for that occurrence cannot differ, and
/// neither is the parser-normalized copy that would be a second answer to what a name
/// looks like. Reading it costs nothing: the view borrows retained source and mints
/// no row.
fn alias_target_absent(
    registry: &TypeRegistry<'_>,
    diagnostics: &mut DiagnosticCollector,
    declared: DeclarationSite<'_>,
    decl: &AliasDecl,
    row: AliasRow,
) -> Result<DeclarationRefusalSummary, BuildError> {
    let terminal = registry
        .anchor_coordinate(row.anchor)
        .map_err(|_| BuildError::Invariant(GenericInvariant::Normalization))?;
    Ok(refuse(
        diagnostics,
        declared,
        Code::CheckType.as_str(),
        format!(
            "alias `{}` does not name a known type: `{}`",
            decl.name,
            registry.spellings.written(terminal.at, terminal.span)
        ),
    ))
}

/// Resolve the nominal type declarations against the aliases already installed
/// in `registry`. A name collision with an alias, resource, or earlier nominal
/// is a `check.name_conflict`; a base that does not expand to `int` is a
/// `check.unsupported`; a non-literal, stepped, or empty interval is a
/// `check.type`; the capability list must draw from the closed set without
/// repeats. A declaration with a defect is dropped whole rather than admitted
/// half-checked.
pub(super) fn build_nominals(
    registry: &mut TypeRegistry,
    acyclic: &AcyclicAliases<'_>,
    nominals: &[(FileRef, FileIdentity, &NominalDecl)],
    diagnostics: &mut DiagnosticCollector,
) -> Result<Vec<NominalInfo>, DeclareError> {
    let nominal_ids: Vec<TypeDeclId> = registry.admission.nominal_ids().collect();
    let mut built: Vec<NominalInfo> = Vec::new();
    for ((at, file, decl), decl_id) in nominals.iter().zip(nominal_ids.iter().copied()) {
        let declared = DeclarationSite {
            name: &decl.name,
            file,
            at: *at,
            span: decl.name_span,
        };
        // A parse error blocks compilation before this runs; a missing piece
        // only means the declaration itself was reported, so skip it quietly.
        let (Some(base), Some(interval)) = (&decl.base, &decl.interval) else {
            continue;
        };
        if is_reserved_type_name(&decl.name) {
            let refusal = refuse_row(
                diagnostics,
                declared,
                reserved_name(file, decl.name_span, &decl.name),
            );
            let admitted = registry.admission.admit(decl_id);
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            settle_claim(&mut registry.admission, admitted, recorded);
            continue;
        }
        // Scalar spellings are keywords the parser already rejects as names;
        // owning them here keeps the conflict predicate self-contained. A nominal
        // this pass already refused holds its name too, so the repeat conflicts
        // whichever of the two the compiler could admit.
        if ScalarType::from_spelling(&decl.name).is_some()
            || registry.aliases.contains(&decl.name)
            || registry.admission.declared(&decl.name)
            || registry.named.declared(&decl.name)
        {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as a type", decl.name),
            ));
            continue;
        }
        let winner = match registry.admission.admit(decl_id) {
            NameAdmission::Winner(winner) => winner,
            NameAdmission::Conflict => {
                diagnostics.push(SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    decl.name_span,
                    format!("`{}` is already declared as a type", decl.name),
                ));
                continue;
            }
        };
        // The one consumer that runs before the fill point, so it reads the raw
        // partition's own expansion rather than the arena: no shape exists yet for
        // an annotation written here, and minting one early would put a nominal
        // base ahead of the alias rows in the charge order.
        let base_expansion = expand_in(&acyclic.rows, base);
        let refused = match scalar_of(&base_expansion) {
            Some(ScalarType::Int) => None,
            Some(other) => Some(refuse_row(
                diagnostics,
                declared,
                unsupported(
                    file,
                    base.span(),
                    &format!("a nominal type over `{}`", other.spelling()),
                ),
            )),
            None => Some(refuse_row(
                diagnostics,
                declared,
                unsupported(file, base.span(), "this nominal base type"),
            )),
        };
        if let Some(refusal) = refused {
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            registry.admission.settle(winner, recorded.into());
            continue;
        }
        let interval = match nominal_interval(file, interval) {
            Ok(bounds) => Ok(bounds),
            Err(row) => Err(refuse_row(diagnostics, declared, *row)),
        };
        let (lo, hi) = match interval {
            Ok(bounds) => bounds,
            Err(refusal) => {
                let recorded = registry
                    .named
                    .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
                registry.admission.settle(winner, recorded.into());
                continue;
            }
        };
        let supports = match support_set(file, decl) {
            Ok(supports) => supports,
            Err(row) => {
                let refusal = refuse_row(diagnostics, declared, *row);
                let recorded = registry
                    .named
                    .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
                registry.admission.settle(winner, recorded.into());
                continue;
            }
        };
        let recorded = registry.named.declare(
            decl.name.clone(),
            DeclarationOccurrence::Accepted(NamedTypeKind::Nominal),
        )?;
        registry.admission.settle(winner, recorded.into());
        registry.admission.bind(
            winner,
            DeclarationBinding::Nominal(NominalId(built.len() as u32)),
        );
        built.push(NominalInfo {
            name: decl.name.clone(),
            lo,
            hi,
            supports,
        });
    }
    Ok(built)
}

/// Evaluate a nominal `in` range to its inclusive `[lo, hi]` bounds. The range
/// follows the language's range operators — `lo..hi` excludes the end, `lo..=hi`
/// includes it — with int-literal bounds (a leading `-` allowed), no step, and
/// at least one admitted value.
/// The interval's inclusive bounds, or the row that refuses it. The row is
/// returned rather than pushed so the caller can retain it as the declaration's
/// cause in the same statement that reports it.
fn nominal_interval(
    file: &FileIdentity,
    interval: &Expression,
) -> Result<(i64, i64), Box<SourceDiagnostic>> {
    let error = |span, message: &str| {
        Err(Box::new(SourceDiagnostic::at(
            Code::CheckType.as_str(),
            file,
            span,
            message.to_string(),
        )))
    };
    let Some(range) = range_expr(interval) else {
        return error(
            interval.span(),
            "a nominal interval is a range of int literals, such as `0..150`",
        );
    };
    if range.step.is_some() {
        return error(range.span, "a nominal interval takes no step");
    }
    let (Some(start), Some(end)) = (range.start, range.end) else {
        return error(range.span, "a nominal interval needs both bounds");
    };
    let (Some(lo), Some(end_value)) = (literal_int(start), literal_int(end)) else {
        return error(range.span, "a nominal interval's bounds are int literals");
    };
    // Normalize the end-exclusive spelling to the inclusive upper bound. A
    // literal never spells `i64::MIN`, so the exclusive form always has a
    // representable predecessor; the checked form keeps that self-evident.
    let hi = if range.inclusive_end {
        Some(end_value)
    } else {
        end_value.checked_sub(1)
    };
    match hi {
        Some(hi) if lo <= hi => Ok((lo, hi)),
        _ => error(range.span, "this interval admits no values"),
    }
}

/// The value of an int literal, or a negated int literal, or `None`.
fn literal_int(expr: &Expression) -> Option<i64> {
    match expr {
        Expression::Literal {
            kind: LiteralKind::Integer,
            text,
            ..
        } => crate::lower::parse_int(text),
        Expression::Unary {
            op: UnaryOp::Neg,
            operand,
            ..
        } => match &**operand {
            Expression::Literal {
                kind: LiteralKind::Integer,
                text,
                ..
            } => crate::lower::parse_int(text).and_then(i64::checked_neg),
            _ => None,
        },
        _ => None,
    }
}

/// Resolve a declaration's `supports` spellings against the closed capability
/// set, rejecting an unknown or repeated capability.
fn support_set(
    file: &FileIdentity,
    decl: &NominalDecl,
) -> Result<SupportSet, Box<SourceDiagnostic>> {
    let mut supports = SupportSet::default();
    for spelling in &decl.supports {
        let flag = match spelling.name.as_str() {
            "add" => &mut supports.add,
            "subtract" => &mut supports.subtract,
            "step" => &mut supports.step,
            "scale" => &mut supports.scale,
            other => {
                return Err(Box::new(SourceDiagnostic::at(
                    Code::CheckType.as_str(),
                    file,
                    spelling.span,
                    format!(
                        "unknown capability `{other}`; the capabilities are add, subtract, step, scale"
                    ),
                )));
            }
        };
        if *flag {
            return Err(Box::new(SourceDiagnostic::at(
                Code::CheckType.as_str(),
                file,
                spelling.span,
                format!("capability `{}` is repeated", spelling.name),
            )));
        }
        *flag = true;
    }
    Ok(supports)
}

/// One struct reserved in pass one: the file it was declared in, its declaration,
/// and the image record index it will fill in pass two.
pub(super) struct ReservedStruct<'a> {
    pub(super) file: FileIdentity,
    pub(super) at: FileRef,
    pub(super) decl: &'a StructDecl,
    pub(super) type_id: TypeId,
    /// The claim pass one took on this name, carried so pass two settles against the
    /// occurrence that took it rather than re-deciding which one that was.
    pub(super) winner: WinnerId,
}

/// Pass one for the dense struct types: reserve each admitted struct's image
/// [`RecordTypeDef`] index (empty for now) and register its name, so pass two may
/// resolve a field that names any other struct or enum. A name collision with a
/// scalar, alias, nominal, resource, or earlier struct is a `check.name_conflict`;
/// a colliding or reserved-name struct is dropped and never reserved.
pub(super) fn declare_structs<'a>(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    structs: &'a [(TypeDeclId, FileRef, FileIdentity, &StructDecl)],
    diagnostics: &mut DiagnosticCollector,
) -> Result<Vec<ReservedStruct<'a>>, DeclareError> {
    let mut reserved: Vec<ReservedStruct<'a>> = Vec::new();
    for (decl_id, at, file, decl) in structs {
        let declared = DeclarationSite {
            name: &decl.name,
            file,
            at: *at,
            span: decl.name_span,
        };
        if is_reserved_type_name(&decl.name) {
            let refusal = refuse_row(
                diagnostics,
                declared,
                reserved_name(file, decl.name_span, &decl.name),
            );
            let admitted = registry.admission.admit(*decl_id);
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            settle_claim(&mut registry.admission, admitted, recorded);
            continue;
        }
        if ScalarType::from_spelling(&decl.name).is_some()
            || registry.aliases.contains(&decl.name)
            || registry.nominal_by_name(&decl.name).is_some()
            || registry.admission.resource(&decl.name)
            || registry.struct_by_name(&decl.name).is_some()
        {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as a type", decl.name),
            ));
            continue;
        }
        let winner = match registry.admission.admit(*decl_id) {
            NameAdmission::Winner(winner) => winner,
            NameAdmission::Conflict => {
                diagnostics.push(SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    decl.name_span,
                    format!("`{}` is already declared as a type", decl.name),
                ));
                continue;
            }
        };
        let name_id = draft.image_name(&decl.name)?;
        let type_id = draft.reserve_record_type(name_id)?;
        registry.admission.reserve_record(*decl_id, type_id);
        registry
            .admission
            .bind(winner, DeclarationBinding::Struct(type_id));
        registry
            .coordinates
            .declare(type_id, *at, file, decl.name_span);
        registry.structs.push(StructInfo {
            type_id,
            name: decl.name.clone(),
            fields: Vec::new(),
        });
        reserved.push(ReservedStruct {
            file: file.clone(),
            at: *at,
            decl,
            type_id,
            winner,
        });
    }
    Ok(reserved)
}

/// Pass two for the dense struct types: resolve each reserved struct's fields
/// against the full registry and fill both the registry info and the image record.
/// A struct field is the bare `name: Type` form over any value type — a scalar,
/// nominal, another struct, or a closed enum (`Option`/`Result`/a user `enum`);
/// a group, keyed field, the `required` keyword, an optional type, or an unknown
/// type is `check.unsupported`. A declaration with a member defect is refused whole
/// (its reserved image record stays empty and its name leaves the accepted set) so
/// a later construction or match cannot resolve against a broken struct. Its
/// reserved row stays in place carrying [`DeclarationVerdict::Refused`], so a
/// reference an earlier fill pass minted against the reservation addresses a
/// refused declaration rather than dangling.
pub(super) fn fill_structs(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    reserved: &[ReservedStruct<'_>],
    diagnostics: &mut DiagnosticCollector,
) -> Result<(), BuildError> {
    for item in reserved {
        let declared = DeclarationSite {
            name: &item.decl.name,
            file: &item.file,
            at: item.at,
            span: item.decl.name_span,
        };
        let occurrence = struct_fields(draft, registry, declared, item.decl, diagnostics)?
            .map_accepted(|(fields, field_defs)| {
                #[expect(
                    clippy::expect_used,
                    reason = "reserve-then-fill law: the row was reserved in this batch and fills exactly once"
                )]
                draft.set_record_fields(item.type_id, field_defs)
                    .expect("a reserved row fills once");
                if let Some(info) = registry
                    .structs
                    .iter_mut()
                    .find(|info| info.type_id == item.type_id)
                {
                    info.fields = fields;
                }
                NamedTypeKind::Struct
            });
        let recorded = registry.named.declare(item.decl.name.clone(), occurrence)?;
        registry.admission.settle(item.winner, recorded.into());
    }
    Ok(())
}

/// Resolve a struct's members to its required value fields and their image
/// definitions, or `None` if any member is not the bare `name: Type` form over a
/// value type.
type ResolvedStructFields = (Vec<FieldInfo>, Vec<FieldDef>);

fn struct_fields(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    declared: DeclarationSite<'_>,
    decl: &StructDecl,
    diagnostics: &mut DiagnosticCollector,
) -> Result<DeclarationOccurrence<ResolvedStructFields>, GenericInvariant> {
    let file = declared.file;
    let mut fields = Vec::new();
    let mut field_defs = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut refusal = None;
    let mut limited: Option<LimitCause> = None;
    for member in &decl.members {
        let ResourceMember::Field(field) = member else {
            refuse_first(
                &mut refusal,
                diagnostics,
                declared,
                unsupported(file, member.span(), "a struct group"),
            );
            continue;
        };
        if !field.keys.is_empty() {
            refuse_first(
                &mut refusal,
                diagnostics,
                declared,
                unsupported(file, field.span, "a keyed struct field"),
            );
            continue;
        }
        if field.required {
            refuse_first(
                &mut refusal,
                diagnostics,
                declared,
                unsupported(
                    file,
                    field.span,
                    "the `required` keyword on a struct field (struct fields are always required)",
                ),
            );
            continue;
        }
        // Normalized once for the whole field. The optional refusal and the
        // resolution below both read this one shape, so the field's spelling
        // content is classified once and charged once rather than at each question.
        let field_shape = match registry.intern(&field.ty, declared.at, ParamEnv::default()) {
            Ok(shape) => shape,
            // A crossing here is a public generation bound, whose one located row
            // the covering pass publishes; the kind travels so the declaration's
            // retained cause names the bound that actually refused it.
            Err(InternRefusal::Spelling(SpellingRefusal::Generation(crossed))) => {
                limited = hold(limited, LimitCause::Generation(crossed.kind));
                continue;
            }
            Err(InternRefusal::Spelling(SpellingRefusal::Coordinate) | InternRefusal::Arena) => {
                return Err(GenericInvariant::Normalization);
            }
        };
        if registry.shape_is_optional(field_shape) {
            refuse_first(
                &mut refusal,
                diagnostics,
                declared,
                unsupported(file, field.ty.span(), "an optional struct field type"),
            );
            continue;
        }
        if seen.contains(&field.name) {
            refuse_first(
                &mut refusal,
                diagnostics,
                declared,
                SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    field.name_span,
                    format!("struct field `{}` is already declared", field.name),
                ),
            );
            continue;
        }
        seen.push(field.name.clone());
        let field_ty = match registry.resolve_shape(
            draft,
            field_shape,
            MintSite {
                file,
                span: field.ty.span(),
            },
        ) {
            Ok(ty) => ty,
            Err(ResolveError::Refusal(refused)) => {
                match registry.member_refusal_row(
                    refused,
                    file,
                    field.ty.span(),
                    "this struct field type",
                )? {
                    MemberRefusal::Row(row) => {
                        refuse_first(&mut refusal, diagnostics, declared, row);
                    }
                    MemberRefusal::Covered(cause) => limited = hold(limited, cause),
                }
                continue;
            }
            Err(ResolveError::Invariant(invariant)) => return Err(invariant),
        };
        let field_name_id = draft.image_name(&field.name)?;
        field_defs.push(FieldDef {
            name: field_name_id,
            ty: field_ty.image(),
            required: true,
        });
        fields.push(FieldInfo {
            name: field.name.clone(),
            ty: field_ty,
            required: true,
        });
    }
    Ok(match (refusal, limited) {
        (Some(refusal), _) => DeclarationOccurrence::Refused(refusal),
        // The crossed bound reports once, at the pass that owns it; this
        // declaration is refused for that cause and cites that cause's own code.
        (None, Some(cause)) => {
            DeclarationOccurrence::Refused(refuse_covered(declared, cause.code()))
        }
        (None, None) => DeclarationOccurrence::Accepted((fields, field_defs)),
    })
}

/// Keep the more severe of a declaration's crossed bounds, so which limit it cites
/// does not depend on which member the walk reached first.
fn hold(held: Option<LimitCause>, next: LimitCause) -> Option<LimitCause> {
    Some(held.map_or(next, |held| held.join(next)))
}

/// One enum reserved in pass one: the file it was declared in, its declaration,
/// and the image ENUMS index it will fill in pass two.
pub(super) struct ReservedEnum<'a> {
    pub(super) file: FileIdentity,
    pub(super) at: FileRef,
    pub(super) decl: &'a EnumDecl,
    pub(super) enum_id: EnumId,
    /// The claim pass one took on this name, for the reason given at
    /// [`ReservedStruct::winner`].
    pub(super) winner: WinnerId,
}

/// Pass one for the closed flat enum types: reserve each admitted enum's image
/// [`EnumTypeDef`] index (empty for now) and register its name. A name collision
/// with a scalar, alias, nominal, resource, struct, or earlier enum is a
/// `check.name_conflict`; a colliding or reserved-name enum is dropped and never
/// reserved. Reserving user enums before pass two resolves any field types keeps
/// their image indices ahead of the `Option`/`Result` instantiations minted lazily
/// during field resolution.
pub(super) fn declare_enums<'a>(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    enums: &'a [(TypeDeclId, FileRef, FileIdentity, &EnumDecl)],
    diagnostics: &mut DiagnosticCollector,
) -> Result<Vec<ReservedEnum<'a>>, DeclareError> {
    let mut reserved: Vec<ReservedEnum<'a>> = Vec::new();
    for (decl_id, at, file, decl) in enums {
        let declared = DeclarationSite {
            name: &decl.name,
            file,
            at: *at,
            span: decl.name_span,
        };
        if is_reserved_type_name(&decl.name) {
            let refusal = refuse_row(
                diagnostics,
                declared,
                reserved_name(file, decl.name_span, &decl.name),
            );
            let admitted = registry.admission.admit(*decl_id);
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            settle_claim(&mut registry.admission, admitted, recorded);
            continue;
        }
        if ScalarType::from_spelling(&decl.name).is_some()
            || registry.aliases.contains(&decl.name)
            || registry.nominal_by_name(&decl.name).is_some()
            || registry.struct_by_name(&decl.name).is_some()
            || registry.admission.resource(&decl.name)
            || registry.enum_by_name(&decl.name).is_some()
        {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as a type", decl.name),
            ));
            continue;
        }
        // The predicate above reads the reserved rows, which an enum refused for
        // declaring more members than the image admits never reaches; the claim is
        // written before that refusal, so the repeat is reported against it.
        let winner = match registry.admission.admit(*decl_id) {
            NameAdmission::Winner(winner) => winner,
            NameAdmission::Conflict => {
                diagnostics.push(SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    decl.name_span,
                    format!("`{}` is already declared as a type", decl.name),
                ));
                continue;
            }
        };
        if decl.members.len() > marrow_image::bounds::MAX_VARIANTS {
            let refusal = refuse(
                diagnostics,
                declared,
                Code::CheckResourceLimit.as_str(),
                format!(
                    "an enum declares {} members; the fixed limit is {}",
                    decl.members.len(),
                    marrow_image::bounds::MAX_VARIANTS
                ),
            );
            let recorded = registry
                .named
                .declare(decl.name.clone(), DeclarationOccurrence::Refused(refusal))?;
            registry.admission.settle(winner, recorded.into());
            continue;
        }
        let name_id = draft.image_name(&decl.name)?;
        let enum_id = draft.reserve_enum_type(name_id)?;
        registry.admission.reserve_enum(*decl_id, enum_id);
        registry
            .admission
            .bind(winner, DeclarationBinding::Enum(enum_id));
        registry.enums.push(EnumInfo {
            enum_id,
            name: decl.name.clone(),
            variants: Vec::new(),
        });
        reserved.push(ReservedEnum {
            file: file.clone(),
            at: *at,
            decl,
            enum_id,
            winner,
        });
    }
    Ok(reserved)
}

/// Pass two for the closed flat enum types: resolve each reserved enum's variants
/// and fill both the registry info and the image ENUMS entry. Hierarchy is
/// deferred: a `category` member or a member with nested members is
/// `check.unsupported`. A member's payload is the dense `name: Type` form over bare
/// scalars; an optional or non-scalar payload type is `check.unsupported`. A
/// declaration with a defect is refused whole (its reserved image entry stays empty
/// and its name leaves the accepted set) so a later match cannot resolve against a
/// broken enum. Its reserved row stays in place carrying
/// [`DeclarationVerdict::Refused`], for the reason given at [`fill_structs`].
pub(super) fn fill_enums(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    reserved: &[ReservedEnum<'_>],
    diagnostics: &mut DiagnosticCollector,
) -> Result<(), BuildError> {
    for item in reserved {
        let declared = DeclarationSite {
            name: &item.decl.name,
            file: &item.file,
            at: item.at,
            span: item.decl.name_span,
        };
        let occurrence = enum_variants(draft, registry, declared, item.decl, diagnostics)?
            .map_accepted(|(variants, variant_defs)| {
                #[expect(
                    clippy::expect_used,
                    reason = "reserve-then-fill law: the row was reserved in this batch and fills exactly once"
                )]
                draft.set_enum_variants(item.enum_id, variant_defs)
                    .expect("a reserved row fills once");
                if let Some(info) = registry
                    .enums
                    .iter_mut()
                    .find(|info| info.enum_id == item.enum_id)
                {
                    info.variants = variants;
                }
                NamedTypeKind::Enum
            });
        let recorded = registry.named.declare(item.decl.name.clone(), occurrence)?;
        registry.admission.settle(item.winner, recorded.into());
    }
    Ok(())
}

/// One enum's selectable variants and the image definitions that carry them.
type EnumVariants = (Vec<VariantInfo>, Vec<VariantDef>);

/// One enum member's payload fields, as info and as the scalars the image holds.
type EnumPayload = (Vec<EnumPayloadInfo>, Vec<ScalarType>);

/// Resolve an enum's members to its selectable variants and their image
/// definitions, or `None` if any member is unsupported. On the flat line every
/// member is a leaf: a `category` member or one with nested members is deferred.
fn enum_variants(
    draft: &mut DraftTxn<'_>,
    registry: &TypeRegistry,
    declared: DeclarationSite<'_>,
    decl: &EnumDecl,
    diagnostics: &mut DiagnosticCollector,
) -> Result<DeclarationOccurrence<EnumVariants>, BuildError> {
    let file = declared.file;
    let mut variants = Vec::new();
    let mut variant_defs = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut refusal = None;
    for member in &decl.members {
        if member.category {
            refuse_first(
                &mut refusal,
                diagnostics,
                declared,
                unsupported(
                    file,
                    member.span,
                    "a `category` enum member (hierarchical enums are deferred)",
                ),
            );
            continue;
        }
        if !member.members.is_empty() {
            refuse_first(
                &mut refusal,
                diagnostics,
                declared,
                unsupported(
                    file,
                    member.span,
                    "a nested enum member (hierarchical enums are deferred)",
                ),
            );
            continue;
        }
        if seen.contains(&member.name) {
            refuse_first(
                &mut refusal,
                diagnostics,
                declared,
                SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    member.name_span,
                    format!("enum member `{}` is already declared", member.name),
                ),
            );
            continue;
        }
        seen.push(member.name.clone());
        let Some((payload, payload_scalars)) =
            enum_payload(registry, declared, member, diagnostics, &mut refusal)?
        else {
            continue;
        };
        let name_id = draft.image_name(&member.name)?;
        variant_defs.push(VariantDef {
            name: name_id,
            category: false,
            payload: payload_scalars
                .iter()
                .map(|scalar| ImageType::scalar(scalar.image()))
                .collect(),
        });
        variants.push(VariantInfo {
            name: member.name.clone(),
            payload,
        });
    }
    Ok(match refusal {
        Some(refusal) => DeclarationOccurrence::Refused(refusal),
        None => DeclarationOccurrence::Accepted((variants, variant_defs)),
    })
}

/// Resolve one member's payload fields to their scalars and info, or `None` when
/// a field is not the bare `name: scalar` form. A defect refuses the whole
/// declaration, so it is recorded in the enum's shared refusal rather than
/// returned separately.
fn enum_payload(
    registry: &TypeRegistry,
    declared: DeclarationSite<'_>,
    member: &EnumMember,
    diagnostics: &mut DiagnosticCollector,
    refusal: &mut Option<DeclarationRefusalSummary>,
) -> Result<Option<EnumPayload>, BuildError> {
    let file = declared.file;
    if member.payload.len() > marrow_image::bounds::MAX_PAYLOAD_FIELDS {
        refuse_first(
            refusal,
            diagnostics,
            declared,
            SourceDiagnostic::at(
                Code::CheckResourceLimit.as_str(),
                file,
                member.span,
                format!(
                    "an enum member carries {} payload fields; the fixed limit is {}",
                    member.payload.len(),
                    marrow_image::bounds::MAX_PAYLOAD_FIELDS
                ),
            ),
        );
        return Ok(None);
    }
    let mut payload = Vec::new();
    let mut scalars = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut ok = true;
    for field in &member.payload {
        // One normalization answers both questions this loop asks of a payload
        // field: whether it is optional, and which scalar it denotes.
        let field_shape = match registry.intern(&field.ty, declared.at, ParamEnv::default()) {
            Ok(shape) => shape,
            Err(InternRefusal::Spelling(SpellingRefusal::Generation(_))) => {
                return Ok(None);
            }
            Err(InternRefusal::Spelling(SpellingRefusal::Coordinate) | InternRefusal::Arena) => {
                return Err(BuildError::Invariant(GenericInvariant::Normalization));
            }
        };
        if registry.shape_is_optional(field_shape) {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                unsupported(file, field.ty.span(), "an optional enum payload field type"),
            );
            ok = false;
            continue;
        }
        if seen.contains(&field.name) {
            refuse_first(
                refusal,
                diagnostics,
                declared,
                SourceDiagnostic::at(
                    Code::CheckNameConflict.as_str(),
                    file,
                    field.name_span,
                    format!("enum payload field `{}` is already declared", field.name),
                ),
            );
            ok = false;
            continue;
        }
        seen.push(field.name.clone());
        let Some(scalar) = registry.shape_scalar(field_shape) else {
            // A payload naming a declaration this project refused is steered to
            // that cause; only a genuinely unknown or unadmitted spelling is
            // described as an unsupported payload type.
            let row =
                registry.unresolved_member_row(&field.ty, file, "this enum payload field type")?;
            refuse_first(refusal, diagnostics, declared, row);
            ok = false;
            continue;
        };
        payload.push(EnumPayloadInfo {
            name: field.name.clone(),
            scalar,
        });
        scalars.push(scalar);
    }
    Ok(ok.then_some((payload, scalars)))
}

/// Pass one for the admitted record types: reserve each resource's image
/// [`RecordTypeDef`] index (empty for now, ahead of the structs) and register its
/// name, returning the surviving resource declarations for pass two in the same
/// order as [`TypeRegistry::records`]. A reserved resource name, or a name a prior
/// resource already declared, drops that resource with a precise diagnostic; the
/// first declaration of a name stands. The durable graph still admits one store
/// this line, so a second resource is a value record type, never a second root.
pub(super) fn declare_records<'a>(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    resources: &'a [(FileRef, FileIdentity, &ResourceDecl)],
    diagnostics: &mut DiagnosticCollector,
) -> Result<Vec<(FileRef, FileIdentity, &'a ResourceDecl)>, DeclareError> {
    let resource_ids: Vec<TypeDeclId> = registry.admission.resource_ids().collect();
    let mut survivors = Vec::new();
    for ((at, file, resource), decl_id) in resources.iter().zip(resource_ids.iter().copied()) {
        let declared = DeclarationSite {
            name: &resource.name,
            file,
            at: *at,
            span: resource.name_span,
        };
        if is_reserved_type_name(&resource.name) {
            let refusal = refuse_row(
                diagnostics,
                declared,
                reserved_name(file, resource.name_span, &resource.name),
            );
            let admitted = registry.admission.admit(decl_id);
            let recorded = registry.named.declare(
                resource.name.clone(),
                DeclarationOccurrence::Refused(refusal),
            )?;
            settle_claim(&mut registry.admission, admitted, recorded);
            continue;
        }
        // Two resources of the same name have no unambiguous record identity, so a
        // repeat is a precise typed rejection and the first declaration stands.
        if registry
            .records
            .iter()
            .any(|info| info.name == resource.name)
        {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckType.as_str(),
                file,
                resource.name_span,
                format!("`{}` is already declared as a resource", resource.name),
            ));
            continue;
        }
        let winner = match registry.admission.admit(decl_id) {
            NameAdmission::Winner(winner) => winner,
            NameAdmission::Conflict => {
                diagnostics.push(SourceDiagnostic::at(
                    Code::CheckType.as_str(),
                    file,
                    resource.name_span,
                    format!("`{}` is already declared as a resource", resource.name),
                ));
                continue;
            }
        };
        let name_id = draft.image_name(&resource.name)?;
        let type_id = draft.reserve_record_type(name_id)?;
        registry.admission.reserve_record(decl_id, type_id);
        registry
            .admission
            .bind(winner, DeclarationBinding::Resource(type_id));
        registry
            .coordinates
            .declare(type_id, *at, file, resource.name_span);
        registry.records.push(RecordInfo {
            type_id,
            name: resource.name.clone(),
            fields: Vec::new(),
            groups: Vec::new(),
        });
        let recorded = registry.named.declare(
            resource.name.clone(),
            DeclarationOccurrence::Accepted(NamedTypeKind::Resource),
        )?;
        registry.admission.settle(winner, recorded.into());
        survivors.push((*at, file.clone(), *resource));
    }
    Ok(survivors)
}

/// Pass two for the record types: fill each reserved record from its surviving
/// declaration, in the reserved order.
pub(super) fn fill_records(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    record_decls: &[(FileRef, FileIdentity, &ResourceDecl)],
    diagnostics: &mut DiagnosticCollector,
) -> Result<(), BuildError> {
    // The survivors are in the same order as the reserved records, so record `index`
    // is the one this declaration reserved.
    for (index, (at, file, resource)) in record_decls.iter().enumerate() {
        let declared = DeclarationSite {
            name: &resource.name,
            file,
            at: *at,
            span: resource.name_span,
        };
        fill_record(draft, registry, index, declared, resource, diagnostics)?;
    }
    Ok(())
}

/// Fill one reserved record (`registry.records[index]`) from its resource
/// declaration: declare each member into the registry's member ledger and fill both
/// the registry info and the image record from what the ledger accepted. A resource
/// field is a scalar, nominal scalar, dense struct, or closed enum value
/// (`Option`/`Result`/a user `enum`). A collection, keyed field, or unknown spelling
/// is not admitted; an unkeyed group is materialized separately below.
///
/// A refused member is `check.unsupported` at its own span and only that member
/// leaves the accepted set — the record keeps its other members. The refusal stays
/// in the ledger, so a later use of that member is steered to the cause rather than
/// told the record has no such field.
fn fill_record(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    index: usize,
    declared: DeclarationSite<'_>,
    resource: &ResourceDecl,
    diagnostics: &mut DiagnosticCollector,
) -> Result<(), BuildError> {
    let file = declared.file;
    let type_id = registry.records[index].type_id;
    let mut groups = Vec::new();
    let mut group_slot_defs = Vec::new();
    // An unkeyed group contributes one trailing slot to the same record the fields
    // fill, but it is not a member-ledger entry: the ledger's accepted set is read
    // back as the record's leading field slots, and admitting a group there would
    // move it out of the trailing group block the verifier ties to a `Group` member.
    // So the group half of the slot namespace is carried here and consulted from
    // both arms, keeping one namespace across both member kinds.
    let mut group_slots: Vec<&str> = Vec::new();
    for member in &resource.members {
        match member {
            ResourceMember::Field(field) => {
                let at = DeclarationSite {
                    name: &field.name,
                    file,
                    at: declared.at,
                    span: field.span,
                };
                let occurrence = if group_slots.contains(&field.name.as_str())
                    || registry
                        .members
                        .declared(&MemberKey::field(&resource.name, &field.name))
                {
                    // Two members of one name have no unambiguous slot in the
                    // record; the first declaration stands and the repeat is a
                    // precise rejection rather than a silently dropped member.
                    DeclarationOccurrence::Refused(refuse_row(
                        diagnostics,
                        at,
                        member_conflict(file, field.span, &resource.name, &field.name),
                    ))
                } else if field.keys.is_empty() {
                    resource_member(draft, registry, at, field, "this field type", diagnostics)?
                } else {
                    // A keyed scalar leaf (`tags(pos: int): string`) is a keyed
                    // positional layer, not yet part of the beta durable graph. It is
                    // refused so the shape is a precise rejection, not a silent drop.
                    DeclarationOccurrence::Refused(refuse_row(
                        diagnostics,
                        at,
                        unsupported(file, field.span, "a keyed field"),
                    ))
                };
                registry
                    .members
                    .declare(MemberKey::field(&resource.name, &field.name), occurrence)?;
            }
            ResourceMember::Group(group) if group.keys.is_empty() => {
                if group_slots.contains(&group.name.as_str())
                    || registry
                        .members
                        .declared(&MemberKey::field(&resource.name, &group.name))
                {
                    refuse_row(
                        diagnostics,
                        DeclarationSite {
                            name: &group.name,
                            file,
                            at: declared.at,
                            span: group.name_span,
                        },
                        member_conflict(file, group.name_span, &resource.name, &group.name),
                    );
                    continue;
                }
                group_slots.push(&group.name);
                // An unkeyed `group` is a nested sub-record value: its scalar/enum
                // leaves become a group record type, and the containing value gains one
                // required slot holding that record. Its durable identity is owned
                // separately by `durable.rs`; this is the materialized-value side only.
                let (leaf_fields, leaf_defs) = build_group_leaves(
                    draft,
                    registry,
                    &resource.name,
                    group,
                    declared,
                    diagnostics,
                )?;
                let anchor = format!("{}.{}", resource.name, group.name);
                let group_name_id = draft.image_name(&anchor)?;
                let group_type_id = draft.add_record_type(RecordTypeDef {
                    name: group_name_id,
                    fields: leaf_defs,
                })?;
                group_slot_defs.push(FieldDef {
                    name: draft.image_name(&group.name)?,
                    ty: ImageType::Record {
                        idx: group_type_id,
                        optional: false,
                    },
                    required: true,
                });
                groups.push(GroupInfo {
                    name: group.name.clone(),
                    type_id: group_type_id,
                    fields: leaf_fields,
                });
            }
            ResourceMember::Group(_) => {
                // A keyed `branch` (a `group` with key parameters) is a durable-graph
                // member, resolved by `durable.rs`; it is an addressed collection, not
                // part of the materialized value.
            }
        }
    }
    // The ledger is the authority for which members survived and in what order, so
    // the record's fields and the image slots are read out of it rather than
    // accumulated beside it.
    let fields = registry.accepted_members(&resource.name);
    let mut field_defs: Vec<FieldDef> = fields
        .iter()
        .map(|field| {
            Ok(FieldDef {
                name: draft.image_name(&field.name)?,
                ty: field.ty.image(),
                required: field.required,
            })
        })
        .collect::<Result<_, BuildError>>()?;
    // The record is group-inclusive: its top-level field slots followed by one
    // group-record slot per unkeyed group, in declaration order. The verifier ties the
    // field slots to the durable member tree's fields and each trailing group slot to a
    // `Group` member, so this one record type serves both the durable graph and the
    // storeless value model.
    field_defs.extend(group_slot_defs);
    #[expect(
        clippy::expect_used,
        reason = "reserve-then-fill law: the row was reserved in this batch and fills exactly once"
    )]
    draft
        .set_record_fields(type_id, field_defs)
        .expect("a reserved row fills once");
    let info = &mut registry.records[index];
    info.fields = fields;
    info.groups = groups;
    Ok(())
}

/// The row rejecting a second member of one name in `owner`, which has no
/// unambiguous slot in the record the owner materializes.
fn member_conflict(
    file: &FileIdentity,
    span: SourceSpan,
    owner: &str,
    member: &str,
) -> SourceDiagnostic {
    SourceDiagnostic::at(
        Code::CheckNameConflict.as_str(),
        file,
        span,
        format!("`{owner}` already declares a member `{member}`"),
    )
}

/// Resolve one resource member's declared type to the value it binds, or to the
/// refusal the member ledger retains.
///
/// A resource member is a value drawn from the closed acyclic durable value set: a
/// scalar, a nominal scalar, a dense struct, or a closed enum (`Option`/`Result`/a
/// user `enum`). A collection is not a durable member value; an abstract parameter
/// never reaches a concrete record.
fn resource_member(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    at: DeclarationSite<'_>,
    field: &FieldDecl,
    subject: &str,
    diagnostics: &mut DiagnosticCollector,
) -> Result<DeclarationOccurrence<FieldInfo>, GenericInvariant> {
    let file = at.file;
    Ok(
        match registry.resolve_garg(
            draft,
            &field.ty,
            at.at,
            MintSite {
                file,
                span: field.ty.span(),
            },
        ) {
            Ok(ty @ (GArg::Scalar(_) | GArg::Nominal(_) | GArg::Struct(_) | GArg::Enum(_))) => {
                DeclarationOccurrence::Accepted(FieldInfo {
                    name: field.name.clone(),
                    ty,
                    required: field.required,
                })
            }
            // A member type that resolves but is outside the durable value set is a
            // genuine subset gap; one that names a refused declaration is steered to
            // that declaration's own cause.
            Ok(_) => DeclarationOccurrence::Refused(refuse_row(
                diagnostics,
                at,
                unsupported(file, field.ty.span(), subject),
            )),
            Err(ResolveError::Refusal(refused)) => {
                match registry.member_refusal_row(refused, file, field.ty.span(), subject)? {
                    MemberRefusal::Row(row) => {
                        DeclarationOccurrence::Refused(refuse_row(diagnostics, at, row))
                    }
                    // The crossed bound reports once, at the pass that owns it; this
                    // member is refused for that cause and cites that cause's code.
                    MemberRefusal::Covered(cause) => {
                        DeclarationOccurrence::Refused(refuse_covered(at, cause.code()))
                    }
                }
            }
            Err(ResolveError::Invariant(invariant)) => return Err(invariant),
        },
    )
}

/// The direct scalar/enum leaves of an unkeyed group, in declaration order,
/// returning both the registry field infos and the image field defs. A keyed leaf,
/// a nested group or keyed branch inside the group, or a non-value leaf type is a
/// precise `check.unsupported` that refuses only that leaf. Nested groups and
/// group-scoped branches are deferred; refusing them keeps them from silently
/// dropping, and keeps the leaf name answerable at its uses.
fn build_group_leaves(
    draft: &mut DraftTxn<'_>,
    registry: &mut TypeRegistry,
    record: &str,
    group: &GroupDecl,
    declared: DeclarationSite<'_>,
    diagnostics: &mut DiagnosticCollector,
) -> Result<(Vec<FieldInfo>, Vec<FieldDef>), BuildError> {
    let file = declared.file;
    let anchor = format!("{record}.{}", group.name);
    for member in &group.members {
        let field = match member {
            ResourceMember::Field(field) => field,
            ResourceMember::Group(inner) => {
                let at = DeclarationSite {
                    name: &inner.name,
                    file,
                    at: declared.at,
                    span: inner.span,
                };
                let key = MemberKey::leaf(record, &group.name, &inner.name);
                // A member occupies its name whether or not it was accepted, so a
                // repeat here is a name conflict exactly as it is at a leaf below.
                // The nested group is refused either way; the repeat is the thing
                // the reader has to fix first.
                let row = if registry.members.declared(&key) {
                    member_conflict(file, inner.span, &anchor, &inner.name)
                } else {
                    let what = if inner.keys.is_empty() {
                        "a nested group"
                    } else {
                        "a keyed branch inside a group"
                    };
                    unsupported(file, inner.span, what)
                };
                let refusal = refuse_row(diagnostics, at, row);
                registry
                    .members
                    .declare(key, DeclarationOccurrence::Refused(refusal))?;
                continue;
            }
        };
        let at = DeclarationSite {
            name: &field.name,
            file,
            at: declared.at,
            span: field.span,
        };
        let occurrence =
            if registry
                .members
                .declared(&MemberKey::leaf(record, &group.name, &field.name))
            {
                DeclarationOccurrence::Refused(refuse_row(
                    diagnostics,
                    at,
                    member_conflict(file, field.span, &anchor, &field.name),
                ))
            } else if field.keys.is_empty() {
                resource_member(
                    draft,
                    registry,
                    at,
                    field,
                    "this group field type",
                    diagnostics,
                )?
            } else {
                DeclarationOccurrence::Refused(refuse_row(
                    diagnostics,
                    at,
                    unsupported(file, field.span, "a keyed field"),
                ))
            };
        registry.members.declare(
            MemberKey::leaf(record, &group.name, &field.name),
            occurrence,
        )?;
    }
    let fields = registry.accepted_members(&anchor);
    let field_defs = fields
        .iter()
        .map(|leaf| {
            Ok(FieldDef {
                name: draft.image_name(&leaf.name)?,
                ty: leaf.ty.image(),
                required: leaf.required,
            })
        })
        .collect::<Result<_, BuildError>>()?;
    Ok((fields, field_defs))
}
