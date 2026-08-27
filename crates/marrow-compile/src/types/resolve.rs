//! Resolving a normalized shape to a value type.
//!
//! The consumer half of the shape arena: the arena says what a written expression
//! normalizes to, and this module says what that denotation *is* — the concrete value
//! type a name binds, the instantiation an application mints, the position a type
//! parameter substitutes. It is separate from the registry's own module because the
//! two answer different questions, and because one file that answered both had
//! stopped being readable in a single pass.
//!
//! Every recursive arm is its own function. A divergent type recurses through the mint
//! owner once per level up to the mint depth bound, so the bound multiplies whatever a
//! frame on that path holds, and one dispatcher's locals are the sum of every arm's.

use super::*;
use crate::image_strings::ImageStrings;

/// What an annotation denotes at a position that admits only a scalar.
///
/// Five answers, because the positions asking this question had been collapsing five
/// different statements into "not a scalar": the scalar itself; a name the project
/// resolved and REFUSED, which owes the reader that declaration's own cause; a shape
/// that is genuinely not a scalar; a bound the charge crossed, which the pass owning
/// that bound reports once; and the normalization owner failing, which is a
/// coherence failure and never a source diagnostic.
///
/// One owner for the constant, store-key and keyed-member positions alike. Each had
/// its own two-arm reduction, and each reduction lost a different pair of the five.
pub(crate) enum ScalarClassification {
    Scalar(ScalarType),
    /// The annotation names a declaration this project refused; the reader is
    /// steered to that declaration's cause through the ledger holding it.
    RefusedDeclaration(DeclarationRefusalId),
    NotAScalar,
    /// The charge crossed this bound before the shape existed.
    Crossed(LimitCause),
    Invariant(GenericInvariant),
}

/// What a normalized member shape denotes, projected for a consumer outside this
/// owner. See [`TypeRegistry::shape_projection`].
pub(crate) enum ShapeProjection {
    Param(TypeParamIndex),
    Scalar(ScalarType),
    Nominal(NominalId),
    Struct(TypeId),
    Enum(EnumId),
    Record(TypeId),
    Optional(ShapeId),
    List(ShapeId),
    Map {
        key: ShapeId,
        value: ShapeId,
    },
    Applied {
        template: usize,
        children: Vec<ShapeId>,
    },
    /// A dedicated collection head written at an arity the alphabet does not admit.
    /// Distinct from [`Self::Unsupported`] because the head is known and the reader
    /// reports the arity it takes.
    CollectionArity(CollectionKind),
    /// Nothing a consumer of a member type can act on: a name this project never
    /// declared or refused, a bare template name, or an entry identity.
    Unsupported,
}

/// What a name a written declaration won denotes.
///
/// Six answers rather than an `Option`, because "declared and refused", "declared and
/// not a value type", and "declared as this concrete type" are different facts, and a
/// caller that conflates the first two reports a project's own refusal as a gap in the
/// language.
#[derive(Clone, Copy)]
pub(in crate::types) enum NamedShape {
    Nominal(NominalId),
    Struct(TypeId),
    Enum(EnumId),
    Record(TypeId),
    /// The declaration exists and this project refused it.
    Refused(DeclarationRefusalId),
    /// Written, and not a concrete value type: a template name spelled bare, or an
    /// alias name whose row validation evicted.
    NotAValueType,
}

impl TypeRegistry<'_> {
    /// The scalar a normalized annotation denotes, or `None` for every other shape.
    ///
    /// One optional deep is not a scalar: a caller that wanted to see through one
    /// would be asking a different question, and the two are kept apart because the
    /// member positions that ask this one refuse an optional outright.
    pub(crate) fn shape_scalar(&self, shape: ShapeId) -> Option<ScalarType> {
        match self.arena.borrow().shape(shape) {
            Some(Shape::Scalar(scalar)) => Some(scalar),
            _ => None,
        }
    }

    /// Classify an annotation at a position that admits only a scalar.
    ///
    /// The normalization and the classification happen here together because the
    /// two halves of the answer come from different places: whether the charge
    /// crossed is known only at the intern, and whether the text names a refused
    /// declaration is known only from the walk's own provenance, which survives a
    /// shape that normalized to something unsupported.
    pub(crate) fn classify_scalar(&self, ty: &TypeExpr, at: FileRef) -> ScalarClassification {
        match self.intern(ty, at, ParamEnv::default()) {
            Ok(shape) => match self.shape_scalar(shape) {
                Some(scalar) => ScalarClassification::Scalar(scalar),
                None => match self
                    .plan_refused_provenance(&self.plan_annotation(ty, ParamEnv::default()))
                    .first()
                {
                    // The first refused declaration in the walk's own order: the
                    // reader's first cause is the first name they wrote.
                    Some(id) => ScalarClassification::RefusedDeclaration(*id),
                    None => ScalarClassification::NotAScalar,
                },
            },
            Err(InternRefusal::Spelling(SpellingRefusal::Generation(crossed))) => {
                ScalarClassification::Crossed(LimitCause::Generation(crossed.kind))
            }
            Err(InternRefusal::Spelling(SpellingRefusal::Coordinate) | InternRefusal::Arena) => {
                ScalarClassification::Invariant(GenericInvariant::Normalization)
            }
        }
    }

    /// Whether a normalized annotation is an optional at its outermost position.
    pub(crate) fn shape_is_optional(&self, shape: ShapeId) -> bool {
        matches!(self.arena.borrow().shape(shape), Some(Shape::Optional(_)))
    }

    /// What a normalized name denotes.
    ///
    /// One projection of the binding column, read by every consumer of a
    /// [`Shape::Named`]. Consumers differ in which families they admit — a resource
    /// record is a value type to an annotation and is not one to a generic argument —
    /// so this answers what the name *is* and each caller decides what it may be.
    pub(in crate::types) fn named_shape(&self, decl: TypeDeclId) -> NamedShape {
        if let Some(BindingSettlement::Refused(id)) = self.admission.settlement_of(decl) {
            return NamedShape::Refused(id);
        }
        match self.admission.binding(decl) {
            Some(DeclarationBinding::Nominal(id)) => NamedShape::Nominal(id),
            Some(DeclarationBinding::Struct(ty)) => NamedShape::Struct(ty),
            Some(DeclarationBinding::Enum(id)) => NamedShape::Enum(id),
            Some(DeclarationBinding::Resource(ty)) => NamedShape::Record(ty),
            // A template name written bare, an alias name that survived to a use, or
            // a declaration whose owner never minted a row: written, and not a value
            // type at this position.
            Some(DeclarationBinding::Template(_)) | None => NamedShape::NotAValueType,
        }
    }

    /// The shape at `id`, or the coherence failure of an id this arena never minted.
    pub(in crate::types) fn shape_of(&self, id: ShapeId) -> Result<Shape, GenericInvariant> {
        self.arena
            .borrow()
            .shape(id)
            .ok_or(GenericInvariant::Normalization)
    }

    /// The shape at `id`, for a caller whose refusals and invariants share a channel.
    pub(in crate::types) fn shape_at(&self, id: ShapeId) -> Result<Shape, ResolveError> {
        Ok(self.shape_of(id)?)
    }

    /// The children of an applied shape, copied out so the arena borrow ends before
    /// the walk that resolves them mints into it.
    pub(in crate::types) fn shape_children(&self, children: ChildSpan) -> Vec<ShapeId> {
        self.arena.borrow().children(children).to_vec()
    }

    /// The children of an applied shape, for a reader that mints nothing.
    pub(in crate::types) fn shape_slice(&self, children: ChildSpan) -> Vec<ShapeId> {
        self.shape_children(children)
    }

    /// What a normalized member shape denotes, for a consumer outside this owner.
    ///
    /// A projection rather than the arena node: every question generic inference asks
    /// of a member — which value type a name denotes, which template an application
    /// applies — is already answered here, and handing out the node would make the
    /// inference walk a second classifier over shape arms. A shape inference cannot
    /// act on at all projects to one arm, so the consumer has one refusal rather than
    /// five indistinguishable ones.
    pub(crate) fn shape_projection(
        &self,
        shape: ShapeId,
    ) -> Result<ShapeProjection, GenericInvariant> {
        Ok(match self.shape_of(shape)? {
            Shape::Param(index) => ShapeProjection::Param(index),
            Shape::Scalar(scalar) => ShapeProjection::Scalar(scalar),
            Shape::Named(decl) => match self.named_shape(decl) {
                NamedShape::Nominal(id) => ShapeProjection::Nominal(id),
                NamedShape::Struct(ty) => ShapeProjection::Struct(ty),
                NamedShape::Enum(id) => ShapeProjection::Enum(id),
                NamedShape::Record(ty) => ShapeProjection::Record(ty),
                NamedShape::Refused(_) | NamedShape::NotAValueType => ShapeProjection::Unsupported,
            },
            Shape::Optional(inner) => ShapeProjection::Optional(inner),
            Shape::List(elem) => ShapeProjection::List(elem),
            Shape::Map { key, value } => ShapeProjection::Map { key, value },
            Shape::Applied { head, children } => match self.applied_template(head) {
                Ok(template) => ShapeProjection::Applied {
                    template,
                    children: self.shape_children(children),
                },
                Err(ResolveError::Invariant(invariant)) => return Err(invariant),
                Err(ResolveError::Refusal(_)) => ShapeProjection::Unsupported,
            },
            Shape::Unsupported(UnsupportedShape::ListArity) => {
                ShapeProjection::CollectionArity(CollectionKind::List)
            }
            Shape::Unsupported(UnsupportedShape::MapArity) => {
                ShapeProjection::CollectionArity(CollectionKind::Map)
            }
            Shape::UnresolvedName | Shape::UnresolvedRoot(_) => ShapeProjection::Unsupported,
        })
    }

    /// Whether the declaration `decl` won binds exactly the value type `actual`.
    ///
    /// The binding column answers directly: a declaration's row identity is the fact
    /// a resolved argument carries, so this is one comparison rather than a name
    /// rendered out of a table and compared against a stored spelling.
    pub(in crate::types) fn binding_denotes(&self, decl: TypeDeclId, actual: GArg) -> bool {
        match (self.admission.binding(decl), actual) {
            (Some(DeclarationBinding::Nominal(id)), GArg::Nominal(actual)) => id == actual,
            (Some(DeclarationBinding::Struct(ty)), GArg::Struct(actual)) => ty == actual,
            (Some(DeclarationBinding::Enum(id)), GArg::Enum(actual)) => id == actual,
            _ => false,
        }
    }

    /// Whether an applied shape's head names the template a Ready row was minted from.
    pub(in crate::types) fn head_denotes(
        &self,
        head: ShapeHead,
        template: usize,
        info: &TypeTemplate,
    ) -> bool {
        match head {
            ShapeHead::Reserved(reserved) => info.reserved == Some(reserved),
            // Compared by widening the stored row rather than narrowing the index:
            // the binding column's own packing bounds the stored value, and reading
            // it out is what keeps this comparison off the narrowing census.
            ShapeHead::Declared(decl) => matches!(
                self.admission.binding(decl),
                Some(DeclarationBinding::Template(at)) if at as usize == template
            ),
            ShapeHead::Param(_) | ShapeHead::Unresolved => false,
        }
    }

    /// Resolve a type annotation to a bare value type (a [`GArg`]), monomorphizing
    /// any `Option`/`Result`/user generic application into `draft` on first use.
    /// `None` for an optional, the resource record, or a name not yet
    /// declared as a value type.
    pub(crate) fn resolve_garg(
        &mut self,
        draft: &mut DraftTxn<'_>,
        annotation: &TypeExpr,
        file: FileRef,
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        let shape = self.intern(annotation, file, ParamEnv::default())?;
        self.resolve_garg_shape(draft, shape, &[], site)
    }

    /// Resolve an annotation a caller has already normalized.
    ///
    /// The entry for a pass that asks more than one question about one field: it
    /// interns once and asks each question of the shape, so the field's spelling
    /// content is classified once and its charge falls at one point in the order.
    pub(crate) fn resolve_shape(
        &mut self,
        draft: &mut DraftTxn<'_>,
        shape: ShapeId,
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        self.resolve_garg_shape(draft, shape, &[], site)
    }

    /// Resolve a normalized type under a substitution environment, positionally: a
    /// [`Shape::Param`] at position `i` denotes `subst[i]`.
    ///
    /// The environment is positional rather than name-keyed because the shape a
    /// template body normalized to already carries positions, and re-deriving a
    /// position from a name at every fill is the search the arena exists to delete.
    pub(in crate::types) fn resolve_garg_shape(
        &mut self,
        draft: &mut DraftTxn<'_>,
        shape: ShapeId,
        subst: &[GArg],
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        match self.shape_at(shape)? {
            Shape::Scalar(scalar) => Ok(GArg::Scalar(scalar)),
            Shape::Param(index) => subst
                .get(index.position())
                .copied()
                .ok_or(ResolveError::Refusal(ResolveRefusal::Unsupported)),
            Shape::Named(decl) => self.resolve_named_garg(decl),
            Shape::List(elem) => self.resolve_list_garg(draft, elem, subst, site),
            Shape::Map { key, value } => self.resolve_map_garg(draft, key, value, subst, site),
            Shape::Applied { head, children } => {
                self.resolve_applied_garg(draft, head, children, subst, site)
            }
            Shape::Optional(_)
            | Shape::UnresolvedName
            | Shape::UnresolvedRoot(_)
            | Shape::Unsupported(_) => Err(ResolveError::Refusal(ResolveRefusal::Unsupported)),
        }
    }

    /// The value type a normalized bare name denotes.
    pub(in crate::types) fn resolve_named_garg(
        &self,
        decl: TypeDeclId,
    ) -> Result<GArg, ResolveError> {
        match self.named_shape(decl) {
            NamedShape::Nominal(id) => Ok(GArg::Nominal(id)),
            NamedShape::Struct(ty) => Ok(GArg::Struct(ty)),
            NamedShape::Enum(id) => Ok(GArg::Enum(id)),
            // A name no value-type table answers is either genuinely undeclared or a
            // declaration this project refused; the settlement column tells them
            // apart. Answering `Unsupported` for both is what let a member position
            // describe a refused sibling as a language form the beta line does not
            // admit — the one statement the subset-gap phrase must never make.
            NamedShape::Refused(id) => Err(ResolveError::Refusal(
                ResolveRefusal::RefusedDeclaration(id),
            )),
            NamedShape::Record(_) | NamedShape::NotAValueType => {
                Err(ResolveError::Refusal(ResolveRefusal::Unsupported))
            }
        }
    }

    /// The list arm, in its own frame.
    ///
    /// A divergent type recurses through the mint owner once per level up to the mint
    /// depth bound, so every frame on that path is multiplied by the bound: the
    /// recursive arms stay separate functions rather than one dispatcher's locals
    /// summed together.
    pub(in crate::types) fn resolve_list_garg(
        &mut self,
        draft: &mut DraftTxn<'_>,
        elem: ShapeId,
        subst: &[GArg],
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        let elem = self.resolve_garg_shape(draft, elem, subst, site)?;
        Ok(GArg::Collection(self.instantiate_list(draft, elem)?))
    }

    /// The map arm, in its own frame, for the reason [`Self::resolve_list_garg`] is.
    pub(in crate::types) fn resolve_map_garg(
        &mut self,
        draft: &mut DraftTxn<'_>,
        key: ShapeId,
        value: ShapeId,
        subst: &[GArg],
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        let key = self.resolve_garg_shape(draft, key, subst, site)?;
        self.check_map_key_admissibility(key)?;
        let value = self.resolve_garg_shape(draft, value, subst, site)?;
        Ok(GArg::Collection(self.instantiate_map(draft, key, value)?))
    }

    pub(in crate::types) fn resolve_applied_garg(
        &mut self,
        draft: &mut DraftTxn<'_>,
        head: ShapeHead,
        children: ChildSpan,
        subst: &[GArg],
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        let template = self.applied_template(head)?;
        let args = self.shape_children(children);
        // The application's arguments are about to be copied into an exact-capacity
        // vector; refusing a wider application first is what keeps an argument list
        // no declaration may carry from costing its own width here.
        self.generation
            .check_generic_params(args.len(), site.into())
            .map_err(|crossed| {
                ResolveError::Refusal(ResolveRefusal::Limit(LimitCause::Generation(crossed.kind)))
            })?;
        let mut resolved = Vec::with_capacity(args.len());
        for arg in args {
            resolved.push(self.resolve_garg_shape(draft, arg, subst, site)?);
        }
        if resolved.len() != self.type_templates[template].type_params.len() {
            return Err(ResolveError::Refusal(ResolveRefusal::Unsupported));
        }
        // Concrete constraint revalidation: every resolved argument (a `Param`
        // only reaches here in the throwaway template-check draft) must support
        // its parameter's constraint.
        for ((_, constraint), arg) in self.type_templates[template]
            .type_params
            .iter()
            .zip(&resolved)
        {
            if let Some(constraint) = constraint
                && !matches!(arg, GArg::Param(_))
                && !arg.satisfies(*constraint)
            {
                // Metadata invariants dominate an ordinary constraint refusal,
                // but the successful mint path performs this same preflight and
                // must not rebuild it here.
                self.validate_type_arguments(&resolved)?;
                return Err(ResolveError::Refusal(ResolveRefusal::Unsupported));
            }
        }
        self.mint_type_instance(draft, template, &resolved, site)
            .map(|id| match id {
                TypeInstId::Record(ty) => GArg::Struct(ty),
                TypeInstId::Enum(id) => GArg::Enum(id),
            })
    }
    /// The template a normalized application head names.
    ///
    /// The reserved generics answer first and from their own binding, because the
    /// built-in owns its spelling; every other head is a written declaration, and the
    /// binding column says in one read whether that declaration is a template, some
    /// other value type, or a refusal to steer to.
    fn applied_template(&self, head: ShapeHead) -> Result<usize, ResolveError> {
        match head {
            ShapeHead::Reserved(reserved) => {
                let template = self
                    .type_templates
                    .iter()
                    .position(|template| template.reserved == Some(reserved))
                    .ok_or(ResolveError::Invariant(
                        GenericInvariant::ReservedTemplateMissing(reserved),
                    ))?;
                let actual = self.type_templates[template].body.kind();
                if actual != TypeInstKind::Enum {
                    return Err(ResolveError::Invariant(
                        GenericInvariant::TemplateKindMismatch {
                            template,
                            expected: TypeInstKind::Enum,
                            actual,
                        },
                    ));
                }
                Ok(template)
            }
            ShapeHead::Declared(decl) => {
                if let NamedShape::Refused(id) = self.named_shape(decl) {
                    return Err(ResolveError::Refusal(ResolveRefusal::RefusedDeclaration(
                        id,
                    )));
                }
                match self.admission.binding(decl) {
                    Some(DeclarationBinding::Template(at)) => Ok(at as usize),
                    _ => Err(ResolveError::Refusal(ResolveRefusal::Unsupported)),
                }
            }
            ShapeHead::Param(_) | ShapeHead::Unresolved => {
                Err(ResolveError::Refusal(ResolveRefusal::Unsupported))
            }
        }
    }

    /// Cross one compiler spelling into the image's string table.
    ///
    /// The one crossing for a member name, and it goes through the bytes: a
    /// [`CompilerSpellingId`] addresses a compiler row and an image `StrId` addresses
    /// an image row, so reinterpreting one as the other would silently rename every
    /// member of every instantiation. The draft's interner is keyed, so a name that
    /// repeats across instantiations resolves to the one image string it already
    /// minted rather than to a second copy — which is why no cache stands beside it,
    /// and why none may: a cache outside the draft would survive a rolled-back batch
    /// and hand out ids for rows that no longer exist.
    pub(in crate::types) fn image_string(
        &self,
        draft: &mut DraftTxn<'_>,
        name: CompilerSpellingId,
    ) -> Result<StrId, ResolveError> {
        Ok(draft.image_name(&self.spellings.spelling(name).render())?)
    }

    pub(in crate::types) fn fill_type_body(
        &mut self,
        draft: &mut DraftTxn<'_>,
        template: usize,
        id: TypeInstId,
        args: &[GArg],
        site: MintSite<'_>,
    ) -> Result<InstBody, ResolveError> {
        let template_info = self.template_for_args(template, args)?;
        let body_kind = template_info.body.kind();
        if id.kind() != body_kind {
            return Err(ResolveError::Invariant(
                GenericInvariant::TypeBodyKindMismatch {
                    id,
                    body: body_kind,
                },
            ));
        }
        match body_kind {
            TypeInstKind::Struct => self.fill_struct_type_body(draft, template, id, args, site),
            TypeInstKind::Enum => self.fill_enum_type_body(draft, template, id, args, site),
        }
    }

    fn fill_struct_type_body(
        &mut self,
        draft: &mut DraftTxn<'_>,
        template: usize,
        id: TypeInstId,
        args: &[GArg],
        site: MintSite<'_>,
    ) -> Result<InstBody, ResolveError> {
        let fields = {
            let template_info = self.template_for_args(template, args)?;
            let fields = template_info.body.struct_fields(template)?;
            // A handle, not a borrow: resolving a field mints through the exclusively
            // held registry, which no live read of a template may cross. Resource bound:
            // zero declaration entries per instantiation, counted where a copy would
            // happen, because an aggregate resident figure attributes no single term and
            // the divergent struct corpus stops on the 256-deep mint bound rather than
            // the 4096-wide count. `a_fill_copies_no_template_body_entries` pins it.
            let fields = Rc::clone(fields);
            #[cfg(test)]
            count_template_body_copy(&fields, <[TemplateField]>::len);
            fields
        };
        let mut resolved = Vec::with_capacity(fields.len());
        let mut defs = Vec::with_capacity(fields.len());
        for (fname, fty) in fields.iter() {
            // The substitution is the argument list itself: a member normalized to
            // `Shape::Param(i)` denotes `args[i]`, so no name is re-matched per fill.
            let arg = self.resolve_garg_shape(draft, *fty, args, site)?;
            let name = self.image_string(draft, *fname)?;
            defs.push(FieldDef {
                name,
                ty: arg.image(),
                required: true,
            });
            resolved.push((self.spellings.spelling(*fname).render().into_owned(), arg));
        }
        let TypeInstId::Record(ty) = id else {
            return Err(GenericInvariant::TypeBodyKindMismatch {
                id,
                body: TypeInstKind::Struct,
            }
            .into());
        };
        #[expect(
            clippy::expect_used,
            reason = "reserve-then-fill law: the row was reserved in this batch and fills exactly once"
        )]
        draft
            .set_record_fields(ty, defs)
            .expect("a reserved row fills once");
        Ok(InstBody::Struct(resolved))
    }

    fn fill_enum_type_body(
        &mut self,
        draft: &mut DraftTxn<'_>,
        template: usize,
        id: TypeInstId,
        args: &[GArg],
        site: MintSite<'_>,
    ) -> Result<InstBody, ResolveError> {
        let (variants, enum_name) = {
            let template_info = self.template_for_args(template, args)?;
            let variants = template_info.body.enum_variants(template)?;
            // Shared for the same reason as a struct fill, and counted the same way. The
            // copy avoided here is the larger of the two bodies: `MAX_VARIANTS` variants
            // each of `MAX_PAYLOAD_FIELDS` leaves.
            let variants = Rc::clone(variants);
            #[cfg(test)]
            count_template_body_copy(&variants, variant_entries);
            (variants, template_info.name)
        };
        // Resolved once for the whole fill: the diagnostic below and the image
        // interning read the same bytes, so a rejection cannot name the enum
        // differently from the row it rejects.
        let enum_name = self.spellings.spelling(enum_name).render().into_owned();
        let enum_name = enum_name.as_str();
        let mut reported = false;
        let mut resolved = Vec::with_capacity(variants.len());
        let mut defs = Vec::with_capacity(variants.len());
        for variant in variants.iter() {
            let mut payload = Vec::with_capacity(variant.payload.len());
            let mut leaves = Vec::with_capacity(variant.payload.len());
            for field in &variant.payload {
                let arg = self.resolve_garg_shape(draft, field.ty, args, site)?;
                // The image admits a bare scalar, record, or enum as an enum
                // payload leaf; a collection is not a payload type. Reject at the
                // mint so a checker-clean program can never emit an image the
                // verifier rejects at the Table phase.
                if let GArg::Collection(coll) = arg
                    && !reported
                {
                    let variant_name = self.spellings.spelling(variant.name).render().into_owned();
                    self.record_collection_payload_rejection(site, enum_name, &variant_name, coll);
                    reported = true;
                }
                leaves.push(arg.image());
                payload.push((
                    self.spellings.spelling(field.name).render().into_owned(),
                    arg,
                ));
            }
            let name = self.image_string(draft, variant.name)?;
            defs.push(VariantDef {
                name,
                category: false,
                payload: leaves,
            });
            resolved.push(InstVariant {
                name: self.spellings.spelling(variant.name).render().into_owned(),
                payload,
            });
        }
        let TypeInstId::Enum(enum_id) = id else {
            return Err(GenericInvariant::TypeBodyKindMismatch {
                id,
                body: TypeInstKind::Enum,
            }
            .into());
        };
        #[expect(
            clippy::expect_used,
            reason = "reserve-then-fill law: the row was reserved in this batch and fills exactly once"
        )]
        draft
            .set_enum_variants(enum_id, defs)
            .expect("a reserved row fills once");
        Ok(InstBody::Enum(resolved))
    }
}
