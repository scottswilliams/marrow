//! The function and generic-template registries resolved before body lowering.

use super::*;

use marrow_image::SettlementAuthority;

use crate::decl::{
    Binding, DeclarationBudget, DeclarationIndexDrift, DeclarationLedger, DeclarationNamespace,
    DeclarationOccurrence, DeclarationRefusalSummary, DeclarationSite, ModuleScopedName,
    refuse_covered, refuse_first, refuse_row, repeated_type_param,
};
use crate::types::{
    BodyKey, BuildError, GenerationKind, GenerationSite, GenericInvariant, InternRefusal,
    LimitCause, ParamEnv, SpellingRefusal, narrow_function_index,
};

/// Whether a signature owner ran over every declaration or stopped at its own
/// minted-units terminal.
///
/// The fact is the owner's, taken at the refusal that crossed, and it is returned
/// rather than read back from the budget because the budget's crossing record keeps
/// the FIRST crossing: a compilation that refused-and-continued past an earlier
/// crossing of another kind would answer that kind here, and the two route
/// differently — a minted-units crossing stops the compile at the owner while every
/// other limit keeps its refusal-and-continue path to the later stage that reports
/// it.
/// Returned by every owner that can meet the minted-units bound: the signature
/// owners, the durable builder, and the constant builder. The durable and constant
/// owners were the two that erased it — each turned a crossed spelling charge into
/// an ordinary refusal row and returned, and the compile walked straight into the
/// owner after them over a registry that had stopped early.
#[must_use]
pub(crate) enum OwnerOutcome {
    Complete,
    CrossedMintedUnits,
}

/// One declared function paired with where it was declared: the file identity its
/// diagnostics point into, the snapshot coordinate its editor facts are retained
/// under, and its dotted module.
pub(crate) struct DeclaredFn<'p> {
    pub(crate) file: FileIdentity,
    pub(crate) at: FileRef,
    /// This declaration's position in its module's admitted declaration list — the
    /// admission-owned half of the body key the generation budget charges once.
    pub(crate) ordinal: u32,
    pub(crate) module: String,
    pub(crate) decl: &'p FunctionDecl,
}

/// What an importable module name binds to.
///
/// The binding carries no payload: module scope resolves a name *through* the dotted
/// path, and every signature carries its own module string, so nothing is looked up
/// on the module itself. It exists to make the accepted set a typed ledger entry
/// rather than a bare name in a set, which is what lets a refused module answer with
/// its cause instead of reading as a module the project does not contain.
pub(crate) struct ModuleBinding;

/// The project's modules keyed by dotted path: importable when accepted, and refused
/// with the cause when the header disagrees with the path or the stage that produced
/// the source refused it whole. A file with no `module` header is a script — it is
/// not a module of this namespace at all, and naming it is a genuine absence.
pub(crate) type ModuleLedger = DeclarationLedger<String, ModuleBinding>;

/// One function's key in the signature namespace: its dotted module and its name.
pub(crate) type FnKey = ModuleScopedName;

/// The project's functions and the module scope a call resolves against: every
/// function signature (resolved before body lowering so a forward call resolves),
/// the module ledger, and each module's `use` bindings. A duplicate name in one
/// module is reported by its own check before this is built.
pub(crate) struct FunctionRegistry {
    sigs: DeclarationLedger<FnKey, FnSignature>,
    /// Each monomorphic function declaration in the source order body lowering
    /// walks, so a body asks about the declaration it is lowering rather than about
    /// its name. See [`SignatureWalk`].
    declarations: Vec<DeclaredSignature>,
    modules: ModuleLedger,
    /// `module -> [(final-segment binding, dotted target module)]`.
    imports: BTreeMap<String, Vec<(String, String)>>,
}

/// How the signature build resolved one monomorphic function declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignatureOutcome {
    /// Every annotation resolved; the body lowers against the signature.
    Resolved,
    /// A parameter or return type was refused and reported at this declaration.
    /// The body is refused with it: there is no parameter list to bind, and
    /// resolving the same annotation again would report the cause a second time.
    Refused,
}

/// One monomorphic function declaration as the signature build resolved it, with
/// the `Copy` site its name is written at.
#[derive(Debug, Clone, Copy)]
struct DeclaredSignature {
    at: FileRef,
    name_span: SourceSpan,
    outcome: SignatureOutcome,
}

/// A cursor over the monomorphic signature declarations, in the source order both
/// the signature build and body lowering walk them.
///
/// The refusal is keyed to the *occurrence*, never to the name. A module may
/// declare one name twice — the repeat is reported by its own duplicate check and
/// both declarations still lower a body — so a name-keyed answer serves the first
/// occurrence's outcome to every later one: it lowers a refused body, which
/// re-resolves the annotation already reported, and withholds an accepted body
/// whose image index was minted.
pub(crate) struct SignatureWalk<'a> {
    remaining: std::slice::Iter<'a, DeclaredSignature>,
}

impl SignatureWalk<'_> {
    /// How the declaration whose name is written at `at`/`name_span` resolved,
    /// consuming one entry.
    ///
    /// The site is checked, not assumed: the two walks derive their declaration
    /// sequence separately from the same parse, and a divergence is
    /// [`DeclarationIndexDrift`] rather than a refusal answered for a neighbouring
    /// declaration.
    pub(crate) fn next_at(
        &mut self,
        at: FileRef,
        name_span: SourceSpan,
    ) -> Result<SignatureOutcome, DeclarationIndexDrift> {
        let declared = self.remaining.next().ok_or(DeclarationIndexDrift)?;
        if declared.at != at || declared.name_span != name_span {
            return Err(DeclarationIndexDrift);
        }
        Ok(declared.outcome)
    }
}

pub(crate) struct TemplateProofOutcome {
    /// The proof's finished local diagnostic terminal, sealed by the local
    /// collector's one `finish` for the outer stage owner to absorb.
    pub(crate) diagnostics: BoundedDiagnostics,
    pub(crate) generic: GenericDiagnostics,
    /// The capability the proof's erased scope produced. The proof's editor facts are
    /// staged while that scope is armed and settle only against this, so a proof that
    /// left through a lowering invariant — which never reaches this value — settles none.
    pub(crate) settlement: Option<SettlementAuthority>,
}

impl FunctionRegistry {
    /// The registry of a project with no modules, functions, or imports. Each ledger
    /// carries its namespace tag and the pass's retention budget, so there is
    /// neither an untagged nor an unbudgeted empty ledger.
    ///
    /// Production builds the registry through [`Self::build`]; this exists for the
    /// lowering tests that need a scope with no function in it.
    #[cfg(test)]
    pub(crate) fn empty(budget: DeclarationBudget) -> Self {
        Self {
            sigs: DeclarationLedger::new(DeclarationNamespace::Function, budget.clone()),
            declarations: Vec::new(),
            modules: ModuleLedger::new(DeclarationNamespace::Module, budget),
            imports: BTreeMap::new(),
        }
    }

    /// Resolve every function's signature in declaration order.
    ///
    /// A signature is refused whole: one parameter or return type the compiler
    /// could not resolve refuses the declaration and takes no image index, so no
    /// signature with a short parameter list enters the table and no later
    /// declaration inherits an index that was never minted. The declaration keeps
    /// its name, so a call to it reuses that cause rather than reading as unknown.
    ///
    /// **Slot order.** `index` is an image coordinate: the i-th accepted signature
    /// must be the function the draft's i-th monomorphic slot holds. The counter
    /// below advances once per accepted occurrence, in the source order
    /// [`DeclarationLedger::accepted_occurrences`] walks, and `lower_declared_functions`
    /// visits the same declarations in the same order and refuses exactly the ones
    /// refused here — a body whose parameter or return annotation does not resolve
    /// refuses before it takes a slot. So the ledger's accepted occurrences and the
    /// image's monomorphic slots are the same sequence.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build(
        records: &mut TypeRegistry,
        draft: &mut DraftTxn<'_>,
        durable: &DurableRegistry,
        functions: &[DeclaredFn<'_>],
        modules: ModuleLedger,
        imports: BTreeMap<String, Vec<(String, String)>>,
        rows: &mut SignatureRows,
        diagnostics: &mut DiagnosticCollector,
        budget: DeclarationBudget,
    ) -> Result<(FunctionRegistry, OwnerOutcome), BuildError> {
        let mut sigs = DeclarationLedger::new(DeclarationNamespace::Function, budget);
        let mut declarations = Vec::new();
        let mut outcome = OwnerOutcome::Complete;
        // Only monomorphic functions take an image index and enter the signature
        // table; a generic function is a template with no single image entry (its
        // per-application instances are minted lazily), so it is skipped here and
        // resolved through the separate [`GenericRegistry`].
        // The slot ordinal accumulates in a carrier wider than the image's function
        // index and is narrowed exactly where a signature takes its slot, so a
        // project declaring more monomorphic functions than the image can address
        // refuses at the invariant boundary instead of wrapping onto slot zero.
        let mut index: u32 = 0;
        'declarations: for declared in functions {
            let (file, module, function) = (&declared.file, &declared.module, declared.decl);
            if !function.type_params.is_empty() {
                continue;
            }
            let at = DeclarationSite {
                name: &function.name,
                file,
                at: declared.at,
                span: function.name_span,
            };
            let mut refusal: Option<DeclarationRefusalSummary> = None;
            let mut params = Vec::with_capacity(function.params.len());
            let mut prepared = Vec::with_capacity(function.params.len());
            for param in &function.params {
                let site = MintSite {
                    file,
                    span: param.ty.span(),
                };
                // Phase A classifies the shape before the delegated live
                // resolution runs its effects, and the plan appends nothing: a
                // signature's arena and carrier rows exist only for a declaration
                // that finishes accepted.
                let plan = records.plan_annotation(&param.ty, ParamEnv::default());
                match param_type(records, draft, durable, &param.ty, TypeEnv::EMPTY, site) {
                    Ok(ty) => {
                        params.push(ty);
                        prepared.push(PreparedParam {
                            keyed: keyed_marker(param),
                            name_span: param.name_span,
                            ty_span: param.ty.span(),
                            ty: PreparedAnnotation::Lowered { plan, lowered: ty },
                        });
                    }
                    // A minted-units crossing is this owner's terminal, not an
                    // annotation refusal: the located crossing row belongs to the
                    // budget and the seam after this build reports it, so the
                    // declaration is neither refused nor declared and no later
                    // declaration resolves. The kind is read from the refusal
                    // itself because the budget's crossing record keeps the FIRST
                    // crossing: an earlier continued crossing of another kind must
                    // not mask this one into the continue channel.
                    Err(ResolveError::Refusal(ResolveRefusal::Limit(LimitCause::Generation(
                        GenerationKind::MintedUnits,
                    )))) => {
                        outcome = OwnerOutcome::CrossedMintedUnits;
                        break 'declarations;
                    }
                    Err(ResolveError::Refusal(refused)) => {
                        let refused = annotation_refusal_row(
                            records,
                            durable,
                            refused,
                            file,
                            param.ty.span(),
                            "this parameter type",
                        )?;
                        refuse_annotation(&mut refusal, diagnostics, at, refused);
                    }
                    Err(ResolveError::Invariant(invariant)) => return Err(invariant.into()),
                }
            }
            let (ret, prepared_ret) = match &function.return_type {
                None => (RetType::Unit, PreparedReturn::Unit),
                Some(annotation) => {
                    let site = MintSite {
                        file,
                        span: annotation.span(),
                    };
                    let plan = records.plan_annotation(annotation, ParamEnv::default());
                    match resolve_type(records, draft, durable, annotation, TypeEnv::EMPTY, site) {
                        // The same terminal as the parameter arm: parameters then
                        // the return is one resolution order, and the crossing
                        // stops it wherever it lands.
                        Err(ResolveError::Refusal(ResolveRefusal::Limit(
                            LimitCause::Generation(GenerationKind::MintedUnits),
                        ))) => {
                            outcome = OwnerOutcome::CrossedMintedUnits;
                            break 'declarations;
                        }
                        Err(ResolveError::Refusal(refused)) => {
                            let refused = annotation_refusal_row(
                                records,
                                durable,
                                refused,
                                file,
                                annotation.span(),
                                "this return type",
                            )?;
                            refuse_annotation(&mut refusal, diagnostics, at, refused);
                            (RetType::Unit, PreparedReturn::Unit)
                        }
                        Err(ResolveError::Invariant(invariant)) => return Err(invariant.into()),
                        Ok(ty) => (
                            RetType::Value(ty),
                            PreparedReturn::Value {
                                prepared: PreparedAnnotation::Lowered { plan, lowered: ty },
                                span: annotation.span(),
                            },
                        ),
                    }
                }
            };
            let occurrence = match refusal {
                Some(refusal) => {
                    // The refused-row sequence: the name's fresh-spelling
                    // sequence, its span row, the no-slot refused row — and none
                    // of the six emission steps.
                    match emit_refused_signature(
                        records,
                        rows,
                        declared.at,
                        module,
                        function,
                        refusal.code(),
                    ) {
                        Ok(()) => {}
                        Err(EmitStop::CrossedMintedUnits) => {
                            outcome = OwnerOutcome::CrossedMintedUnits;
                            break 'declarations;
                        }
                        Err(EmitStop::Invariant) => {
                            return Err(GenericInvariant::Normalization.into());
                        }
                    }
                    declarations.push(DeclaredSignature {
                        at: declared.at,
                        name_span: function.name_span,
                        outcome: SignatureOutcome::Refused,
                    });
                    DeclarationOccurrence::Refused(refusal)
                }
                None => {
                    let slot = narrow_function_index(u64::from(index))?;
                    // Phase B: the six-step emission, committed only for a
                    // declaration whose every annotation classified. A crossing
                    // mid-emission is the owner's terminal: rows already appended
                    // stand as append-only residue with their charges spent, and
                    // the declaration is neither declared nor consumed.
                    match emit_signature(
                        records,
                        rows,
                        declared.at,
                        module,
                        declared.ordinal,
                        function,
                        &[],
                        prepared,
                        prepared_ret,
                        OwnerSlot::Monomorphic { slot },
                    ) {
                        Ok(_row) => {}
                        Err(EmitStop::CrossedMintedUnits) => {
                            outcome = OwnerOutcome::CrossedMintedUnits;
                            break 'declarations;
                        }
                        Err(EmitStop::Invariant) => {
                            return Err(GenericInvariant::Normalization.into());
                        }
                    }
                    let signature = FnSignature {
                        module: module.clone(),
                        at: declared.at,
                        index: slot,
                        params,
                        ret,
                        public: function.public,
                        name_span: function.name_span,
                        decl_range: decl_range(function),
                    };
                    index += 1;
                    declarations.push(DeclaredSignature {
                        at: declared.at,
                        name_span: function.name_span,
                        outcome: SignatureOutcome::Resolved,
                    });
                    DeclarationOccurrence::Accepted(signature)
                }
            };
            sigs.declare(ModuleScopedName::new(module, &function.name), occurrence)?;
        }
        Ok((
            Self {
                sigs,
                declarations,
                modules,
                imports,
            },
            outcome,
        ))
    }

    /// Whether every declared signature was accepted — the completeness predicate
    /// read from the ledger rather than from a flag the build loop maintained.
    pub(crate) fn every_signature_accepted(&self) -> bool {
        self.sigs.refused().next().is_none()
    }

    /// The number of monomorphic functions, which is the number of image FUNCTIONS
    /// entries lowered before tests and generic instantiations. One per accepted
    /// occurrence, not per accepted name: a repeated function name is reported by
    /// its own duplicate check and both declarations still lower a body.
    ///
    /// The count is the counting carrier's own width, not the image's function
    /// index: it is summed with the test-body count and narrowed once, where the
    /// generic base consumes it.
    pub(crate) fn concrete_count(&self) -> usize {
        self.sigs.accepted_occurrences().count()
    }

    /// The names of every function declared in `module`, accepted or refused, so an
    /// unresolved call can offer the nearest one as a did-you-mean. Used for both an
    /// unqualified call (the caller's own module) and a qualified call (the resolved
    /// target module). A refused name is still a name the source wrote, so a
    /// near-miss on one still suggests it.
    pub(super) fn module_function_names<'s>(
        &'s self,
        module: &'s str,
    ) -> impl Iterator<Item = &'s str> {
        self.sigs
            .keys()
            .filter(move |key| key.owner() == module)
            .map(ModuleScopedName::name)
    }

    /// Resolve an unqualified call from within `module`: a function of that name in
    /// the same module, or the cause its declaration was refused for.
    pub(super) fn same_module(
        &self,
        module: &str,
        name: &str,
    ) -> Result<Binding<'_, FnSignature>, DeclarationIndexDrift> {
        self.sigs.lookup(&ModuleScopedName::new(module, name))
    }

    /// The monomorphic signature declarations, for the body-lowering walk that
    /// visits the same declarations in the same order.
    pub(crate) fn declarations(&self) -> SignatureWalk<'_> {
        SignatureWalk {
            remaining: self.declarations.iter(),
        }
    }

    /// Resolve a `::`-qualified call `prefix::item` from within `current`. A single
    /// prefix segment binds through a `use` first, then a root-level module of the
    /// same name; a multi-segment prefix names a fully-qualified module path. The
    /// target must be `pub`, except a module qualifying its own function.
    pub(super) fn resolve_qualified(
        &self,
        current: &str,
        prefix: &[NameSegment],
        item: &str,
    ) -> Result<CallResolution<'_>, DeclarationIndexDrift> {
        let module = match self.prefix_module(current, prefix)? {
            ModuleResolution::Accepted(module) => module,
            // The prefix names a module this project contains and refused. The
            // declaration reported the cause, so the call reuses it rather than
            // resolving into a scope that does not exist.
            ModuleResolution::Refused(summary) => {
                return Ok(CallResolution::ModuleRefused(summary));
            }
            ModuleResolution::Absent => return Ok(CallResolution::NotFound),
        };
        Ok(
            match self.sigs.lookup(&ModuleScopedName::new(&module, item))? {
                Binding::Accepted(sig) if sig.public || sig.module == current => {
                    CallResolution::Found(sig)
                }
                Binding::Accepted(_) => CallResolution::NotPublic,
                // A refused signature is not callable from anywhere, so visibility
                // is not the question: the declaration reported its cause and this
                // call reuses it.
                Binding::Refused(_, summary) => CallResolution::SignatureRefused(summary),
                Binding::Absent => CallResolution::NotFound,
            },
        )
    }

    /// The dotted module a `::`-qualified prefix names from within `current`, shared
    /// with generic-call resolution so both read module scope one way.
    pub(super) fn resolved_module(
        &self,
        current: &str,
        prefix: &[NameSegment],
    ) -> Result<Option<String>, DeclarationIndexDrift> {
        Ok(match self.prefix_module(current, prefix)? {
            ModuleResolution::Accepted(module) => Some(module),
            ModuleResolution::Refused(_) | ModuleResolution::Absent => None,
        })
    }

    /// What a `::`-qualified prefix names from within `current`: an importable
    /// module, a module this project contains and refused, or nothing.
    ///
    /// A failed `use` leaves no binding, so a refused dependency presents as a direct
    /// reference to its own name; a surviving binding to a since-refused target is
    /// resolved through its dotted target. One owner for both call resolution and
    /// generic-call resolution, so the two cannot disagree about module scope.
    fn prefix_module(
        &self,
        current: &str,
        prefix: &[NameSegment],
    ) -> Result<ModuleResolution<'_>, DeclarationIndexDrift> {
        let dotted = if let [single] = prefix {
            match self
                .imports
                .get(current)
                .and_then(|bindings| bindings.iter().find(|(seg, _)| seg == single.text()))
            {
                Some((_, target)) => target.clone(),
                None => single.text().to_string(),
            }
        } else {
            dotted_module_path(prefix)
        };
        Ok(match self.modules.lookup(dotted.as_str())? {
            Binding::Accepted(ModuleBinding) => ModuleResolution::Accepted(dotted),
            Binding::Refused(_, summary) => ModuleResolution::Refused(summary),
            Binding::Absent => ModuleResolution::Absent,
        })
    }
}

/// What a qualified prefix names: an importable dotted module, the cause a module of
/// this project was refused for, or nothing.
enum ModuleResolution<'a> {
    Accepted(String),
    Refused(&'a DeclarationRefusalSummary),
    Absent,
}

/// Fold one annotation refusal into the signature's retained cause.
///
/// The row is pushed where this site owns it, and the first cause is what the
/// declaration keeps, so a signature refused for several annotations steers its uses
/// to the first thing the reader has to fix.
fn refuse_annotation(
    refusal: &mut Option<DeclarationRefusalSummary>,
    diagnostics: &mut DiagnosticCollector,
    at: DeclarationSite<'_>,
    refused: AnnotationRefusal,
) {
    match refused.row {
        Some(row) => refuse_first(refusal, diagnostics, at, row),
        // The row is owed elsewhere — to the use that already steered to this cause,
        // or to the monomorphization owner that reports the shared instantiation
        // limit once. The signature is refused all the same, under the code that
        // covering report carries.
        None if refusal.is_none() => *refusal = Some(refuse_covered(at, refused.code)),
        None => {}
    }
}

/// One template's signature as phase A prepared it, before any row exists, or
/// `None` when a generation bound was crossed preparing it.
///
/// The parameter name spellings intern first — the only signature spelling
/// compounds phase A appends — because an annotation classifies against the
/// positions that list fixes: a name absent from it is a project type and a name
/// present in it is position `i`, and the classifier cannot tell them apart until
/// the list exists. Each annotation is then planned without appending, and judged:
/// an annotation whose named declarations settled refused prepares the causal
/// steer and no shape — normalizing text the owner refuses would mint rows with no
/// reader — while everything else, resolvable or not, prepares its plan.
///
/// The two refusals are not one terminal. A crossed bound's located row already
/// belongs to the budget and the compile's own terminal reports it, so it stops
/// the phase without a second report; a coordinate or arena failure is the
/// compiler disagreeing with itself. Every crossing a preparation charge can
/// produce is a minted-units crossing — the one charge beneath the spelling intern
/// is `charge_minted` — so the generation arm here is exactly the owner's
/// minted-units terminal, and the kind travels on the refusal rather than being
/// read back from the budget's first-crossing-sticky record.
struct PreparedTemplate {
    type_params: Vec<PreparedTypeParam>,
    params: Vec<PreparedParam>,
    ret: PreparedReturn,
}

/// Judge one planned annotation for the template owner: every refused declaration
/// the walk met, in the walk's order, or the plan.
fn judged(records: &TypeRegistry, plan: ShapePlan) -> PreparedAnnotation {
    let refused = records.plan_refused_provenance(&plan);
    if refused.is_empty() {
        PreparedAnnotation::Abstract { plan }
    } else {
        PreparedAnnotation::Refused { refused }
    }
}

fn prepare_template(
    records: &TypeRegistry,
    decl: &FunctionDecl,
    at: FileRef,
) -> Result<Option<PreparedTemplate>, BuildError> {
    let mut type_params = Vec::with_capacity(decl.type_params.len());
    let mut names = Vec::with_capacity(decl.type_params.len());
    for param in &decl.type_params {
        match records.intern_spelling(at, param.name_span) {
            Ok(name) => {
                names.push(name);
                type_params.push(PreparedTypeParam {
                    name,
                    constraint: param.constraint.map(TypeConstraint::from_syntax),
                    name_span: param.name_span,
                    constraint_span: param.constraint_span,
                    span: param.span,
                });
            }
            Err(InternRefusal::Spelling(SpellingRefusal::Generation(_))) => return Ok(None),
            Err(InternRefusal::Spelling(SpellingRefusal::Coordinate) | InternRefusal::Arena) => {
                return Err(BuildError::Invariant(GenericInvariant::Normalization));
            }
        }
    }
    let env = ParamEnv::of(&names);
    let params = decl
        .params
        .iter()
        .map(|param| PreparedParam {
            keyed: keyed_marker(param),
            name_span: param.name_span,
            ty_span: param.ty.span(),
            ty: judged(records, records.plan_annotation(&param.ty, env)),
        })
        .collect();
    let ret = match &decl.return_type {
        None => PreparedReturn::Unit,
        Some(annotation) => PreparedReturn::Value {
            prepared: judged(records, records.plan_annotation(annotation, env)),
            span: annotation.span(),
        },
    };
    Ok(Some(PreparedTemplate {
        type_params,
        params,
        ret,
    }))
}

/// The dotted module name a multi-segment `::` prefix spells. A module path joins on
/// `.`, unlike a name path, so this is the registry's own spelling and not the syntax
/// crate's `::` join.
fn dotted_module_path(prefix: &[NameSegment]) -> String {
    prefix
        .iter()
        .map(NameSegment::text)
        .collect::<Vec<_>>()
        .join(".")
}

/// One generic function template: the source declaration plus its type-parameter
/// names and constraints, held for lazy monomorphization. A template has no image
/// index; each concrete application is a distinct image function.
pub(crate) struct GenericTemplate<'p> {
    /// The file spelling a diagnostic reported against this template names. A
    /// diagnostic is rendered for a person and carries the identity, while every
    /// retained fact carries the compact coordinate on the signature row.
    pub(super) file: FileIdentity,
    pub(super) decl: &'p FunctionDecl,
    /// The abstract environment the proof binds, by name. The proof still walks
    /// the live declaration; call sites read the signature row instead.
    pub(super) type_params: Vec<(String, Option<TypeConstraint>)>,
    /// This template's retained signature: its coordinates, its normalized
    /// parameter and return outcomes, and the display the call-site hover renders.
    pub(super) signature: SignatureRowId,
}

/// The project's generic function templates and the module scope a generic call
/// resolves against — the same visibility rules the [`FunctionRegistry`] applies to
/// monomorphic functions, but keyed to templates rather than image indices.
pub(crate) struct GenericRegistry<'p> {
    pub(super) templates: Vec<GenericTemplate<'p>>,
    /// Every generic function declaration, accepted or refused, keyed by module and
    /// name. An accepted entry names its position in `templates`; a refused one —
    /// today, a declaration carrying more type parameters than the generation bound
    /// admits — retains its cause, so a generic call to it is steered to that cause
    /// instead of being told the function was never declared.
    declarations: DeclarationLedger<FnKey, GenericTemplateSlot>,
    /// The signature owners' shared carrier tables, in the mint order the compile
    /// ran the owners: every monomorphic declaration's rows, then every
    /// template's. Held here because the template owner is the last owner to
    /// append and the call sites that consume rows already carry this registry.
    signatures: SignatureRows,
}

/// The position in [`GenericRegistry::templates`] an accepted generic declaration
/// took. The vector stays the authority for template identity and proof order; this
/// is the ledger's binding for the same declaration.
pub(crate) struct GenericTemplateSlot(pub(super) usize);

/// A project with no generic function declared in it.
///
/// Production builds the registry through [`GenericRegistry::build`]; this exists
/// for the lowering tests that need a scope holding no template.
#[cfg(test)]
impl Default for GenericRegistry<'_> {
    fn default() -> Self {
        Self {
            templates: Vec::new(),
            declarations: DeclarationLedger::new(
                DeclarationNamespace::GenericFunction,
                DeclarationBudget::default(),
            ),
            signatures: SignatureRows::default(),
        }
    }
}

impl<'p> GenericRegistry<'p> {
    /// Collect every generic function (one carrying type parameters) as a template,
    /// paired with its source file and dotted module name.
    pub(crate) fn build(
        records: &TypeRegistry,
        functions: &[DeclaredFn<'p>],
        mut rows: SignatureRows,
        diagnostics: &mut DiagnosticCollector,
        budget: DeclarationBudget,
    ) -> Result<(Self, OwnerOutcome), BuildError> {
        // One compilation has one generation budget, and this owner reads it from
        // the registry every charge already spends against: a second budget
        // parameter would let a caller hand this loop's bound check a different
        // compilation's counters than its normalization charges.
        let generation = records.generation();
        let mut templates = Vec::new();
        let mut declarations =
            DeclarationLedger::new(DeclarationNamespace::GenericFunction, budget);
        let mut outcome = OwnerOutcome::Complete;
        for declared in functions
            .iter()
            .filter(|declared| !declared.decl.type_params.is_empty())
        {
            let decl = declared.decl;
            let at = DeclarationSite {
                name: &decl.name,
                file: &declared.file,
                at: declared.at,
                span: decl.name_span,
            };
            // The parameter list is copied into the template below; a declaration
            // wider than the bound is refused before that copy exists, and is
            // retained refused so its call sites steer rather than read as absent.
            // Both Step-0 refusals run the refused-row sequence — the name's
            // fresh-spelling compound, its span row, the no-slot refused row —
            // exactly as an M annotation refusal does; a crossing inside that
            // sequence is the owner's terminal, met before the ledger declares.
            let step_zero = match generation.check_generic_params(
                decl.type_params.len(),
                GenerationSite {
                    file: &declared.file,
                    span: decl.name_span,
                },
            ) {
                Err(crossed) => Some(match generation.take_located(crossed) {
                    Some(row) => refuse_row(diagnostics, at, row),
                    None => refuse_covered(at, Code::CheckGenerationLimit.as_str()),
                }),
                Ok(()) => repeated_type_param(&declared.file, &decl.type_params)
                    .map(|row| refuse_row(diagnostics, at, row)),
            };
            let occurrence = if let Some(refusal) = step_zero {
                match emit_refused_signature(
                    records,
                    &mut rows,
                    declared.at,
                    &declared.module,
                    decl,
                    refusal.code(),
                ) {
                    Ok(()) => {}
                    Err(EmitStop::CrossedMintedUnits) => {
                        outcome = OwnerOutcome::CrossedMintedUnits;
                        break;
                    }
                    Err(EmitStop::Invariant) => {
                        return Err(GenericInvariant::Normalization.into());
                    }
                }
                DeclarationOccurrence::Refused(refusal)
            } else {
                let Some(prepared) = prepare_template(records, decl, declared.at)? else {
                    // The located crossing row belongs to the generation budget and
                    // the seam after this build reports it. Stopping here rather
                    // than registering a template whose signature was not
                    // normalized is what keeps a consumer from reading one.
                    outcome = OwnerOutcome::CrossedMintedUnits;
                    break;
                };
                let slot = templates.len();
                let template_slot = match u32::try_from(slot) {
                    Ok(template_slot) => template_slot,
                    Err(_) => return Err(GenericInvariant::Normalization.into()),
                };
                // Phase B always emits for a template past Step 0: the template
                // is retained-accepted, and each parameter and the return carry
                // their typed outcomes — a refused annotation its payload and no
                // shape. A crossing mid-emission is the owner's terminal.
                let signature = match emit_signature(
                    records,
                    &mut rows,
                    declared.at,
                    &declared.module,
                    declared.ordinal,
                    decl,
                    &prepared.type_params,
                    prepared.params,
                    prepared.ret,
                    OwnerSlot::Template {
                        slot: template_slot,
                        display: generic_signature_display(decl),
                    },
                ) {
                    Ok(signature) => signature,
                    Err(EmitStop::CrossedMintedUnits) => {
                        outcome = OwnerOutcome::CrossedMintedUnits;
                        break;
                    }
                    Err(EmitStop::Invariant) => {
                        return Err(GenericInvariant::Normalization.into());
                    }
                };
                templates.push(GenericTemplate {
                    file: declared.file.clone(),
                    decl,
                    type_params: decl
                        .type_params
                        .iter()
                        .map(|param| {
                            (
                                param.name.clone(),
                                param.constraint.map(TypeConstraint::from_syntax),
                            )
                        })
                        .collect(),
                    signature,
                });
                DeclarationOccurrence::Accepted(GenericTemplateSlot(slot))
            };
            declarations.declare(
                ModuleScopedName::new(&declared.module, &decl.name),
                occurrence,
            )?;
        }
        Ok((
            Self {
                templates,
                declarations,
                signatures: rows,
            },
            outcome,
        ))
    }

    /// The retained refusal a generic call on `name` in `module` should be steered
    /// to, if this project declared that template and the compiler refused it.
    pub(super) fn refusal(
        &self,
        module: &str,
        name: &str,
    ) -> Result<Option<&DeclarationRefusalSummary>, DeclarationIndexDrift> {
        Ok(
            match self
                .declarations
                .lookup(&ModuleScopedName::new(module, name))?
            {
                Binding::Refused(_, summary) => Some(summary),
                Binding::Accepted(_) | Binding::Absent => None,
            },
        )
    }

    /// The templates, for the once-checked template pass and instance draining.
    pub(crate) fn templates(&self) -> &[GenericTemplate<'p>] {
        &self.templates
    }

    /// The signature owners' carrier tables.
    pub(crate) fn signatures(&self) -> &SignatureRows {
        &self.signatures
    }

    /// The retained signature row of `template`.
    pub(super) fn row_of(&self, template: &GenericTemplate<'_>) -> &SignatureRow {
        self.signatures.signature(template.signature)
    }

    /// The snapshot coordinate `template`'s editor facts are retained under.
    pub(crate) fn template_at(&self, template: &GenericTemplate<'_>) -> FileRef {
        self.row_of(template).file
    }

    /// The semantic key the generation budget charges `template`'s passes by.
    pub(crate) fn template_body_key(&self, template: &GenericTemplate<'_>) -> BodyKey {
        let row = self.row_of(template);
        BodyKey::Declaration(row.file, row.ordinal)
    }

    /// The template index of an unqualified generic call `name` from `module`, read
    /// out of the ledger that answers for every generic declaration this project
    /// wrote — so a name the compiler refused resolves to its refusal rather than to
    /// the absence a scan of the accepted templates alone would report.
    pub(super) fn same_module(
        &self,
        module: &str,
        name: &str,
    ) -> Result<Option<usize>, DeclarationIndexDrift> {
        Ok(
            match self
                .declarations
                .lookup(&ModuleScopedName::new(module, name))?
            {
                Binding::Accepted(GenericTemplateSlot(index)) => Some(*index),
                Binding::Refused(_, _) | Binding::Absent => None,
            },
        )
    }

    /// The template named `item` in `module`, with its `pub` flag, for a qualified
    /// generic call. The caller checks visibility against the calling module.
    pub(super) fn in_module(
        &self,
        module: &str,
        item: &str,
    ) -> Result<Option<(usize, bool)>, DeclarationIndexDrift> {
        Ok(self.same_module(module, item)?.map(|index| {
            let row = self.signatures.signature(self.templates[index].signature);
            (index, row.public)
        }))
    }
}

impl<'p> GenericTemplate<'p> {
    pub(crate) fn source_file(&self) -> &FileIdentity {
        &self.file
    }

    pub(crate) fn name(&self) -> &str {
        &self.decl.name
    }

    pub(crate) fn span(&self) -> SourceSpan {
        self.decl.span
    }
}

// Generic instantiation identity — for functions and value types together — is
// owned by the [`TypeRegistry`]'s single monomorphization table (see
// `reserve_fn_instance`/`next_fn_pending`), keyed by `(template, args)` and bounded
// by `MAX_INSTANTIATIONS`. The lowerer mints function instances through the shared
// `records` registry, exactly as it mints generic type instantiations.
