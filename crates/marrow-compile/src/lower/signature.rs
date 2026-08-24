//! The signature owners' carrier rows: what a function or template declaration
//! retains once its source tree is gone.
//!
//! A declaration's signature is emitted in one physical order at the owner that
//! resolves it — type-parameter rows, parameter rows, the return, the declaration
//! metadata, the body coordinate, and the final signature row strictly last — so
//! the first budget crossing's position inside a signature is determined, and a
//! refused declaration emits its no-slot refused row and none of these. The rows
//! reference the registry's shared span table and spelling table by id rather than
//! copying spans or strings, and the typed annotation outcome is owner-split: the
//! monomorphic owner resolved a lowered type beside the normalized shape, the
//! template owner retains the shape as its abstract descriptor, and a template
//! annotation whose named declarations settled refused carries the refusal and no
//! shape — normalizing text the owner refuses would mint rows with no reader.
//!
//! One table serves both owners, in the mint order the compile runs them —
//! monomorphic declarations, then templates — so a structural reading of the id
//! sequences is a reading of the emission order itself.

use super::ltype::LTy;
use crate::analysis::FileRef;
use crate::types::{CompilerSpellingId, ResolveRefusal, ShapeId, SpanRow, TypeConstraint};

/// One declared type parameter: the phase-A spelling, its spans, and the
/// constraint discriminant. The constraint is the typed fact `supports` wrote —
/// the discriminant, not a shape — and its span row exists exactly when the
/// constraint does.
#[derive(Debug)]
pub(in crate::lower) struct TypeParamRow {
    pub(in crate::lower) name: CompilerSpellingId,
    #[expect(
        dead_code,
        reason = "consumed when the template proof moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) name_span: SpanRow,
    pub(in crate::lower) constraint: Option<TypeConstraint>,
    #[expect(
        dead_code,
        reason = "consumed when the template proof moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) constraint_span: Option<SpanRow>,
    #[expect(
        dead_code,
        reason = "consumed when the template proof moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) span: SpanRow,
}

/// A parameter annotation's typed outcome, owner-split.
#[derive(Debug)]
pub(in crate::lower) enum SignatureAnnotation {
    /// The monomorphic owner's outcome: the live resolution's lowered type beside
    /// the normalized shape.
    Lowered {
        #[expect(
            dead_code,
            reason = "consumed when call checking moves onto carrier rows at the AST drop"
        )]
        shape: ShapeId,
        #[expect(
            dead_code,
            reason = "consumed when call checking moves onto carrier rows at the AST drop"
        )]
        lowered: LTy,
        span: SpanRow,
    },
    /// The template owner's outcome: the shape is the abstract descriptor, and no
    /// lowered type persists — an abstract type is proof-only and is constructed
    /// at the proof or after substitution.
    Abstract { shape: ShapeId, span: SpanRow },
    /// A template annotation whose named declarations settled refused: the causal
    /// steer and the whole-annotation span, and no shape.
    Refused {
        cause: ResolveRefusal,
        span: SpanRow,
    },
}

impl SignatureAnnotation {
    /// The whole-annotation span row every outcome appends.
    pub(in crate::lower) fn span_row(&self) -> SpanRow {
        match self {
            Self::Lowered { span, .. }
            | Self::Abstract { span, .. }
            | Self::Refused { span, .. } => *span,
        }
    }
}

/// Whether a parameter was written with local key parameters. The marker alone is
/// retained: the signature owners never read the key list, and a body refuses a
/// keyed parameter before any key type resolves, so key-internal rows would be
/// rows with no reader.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::lower) enum KeyedMarker {
    Plain,
    Keyed,
}

/// One declared parameter: its name spelling, spans, keyed marker, and typed
/// annotation outcome.
#[derive(Debug)]
pub(in crate::lower) struct ParamRow {
    #[expect(
        dead_code,
        reason = "consumed when body parameter binding moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) name: CompilerSpellingId,
    #[expect(
        dead_code,
        reason = "consumed when body parameter binding moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) name_span: SpanRow,
    #[expect(
        dead_code,
        reason = "consumed when body parameter binding moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) keyed: KeyedMarker,
    pub(in crate::lower) ty: SignatureAnnotation,
}

/// The declared return.
#[derive(Debug)]
pub(in crate::lower) enum SignatureReturn {
    Unit,
    Value(SignatureAnnotation),
}

/// Which owner a signature row belongs to, with the owner's own slot: the
/// monomorphic image function slot, or the template slot with the precomputed
/// display the call-site hover renders. A template has no image index, and the
/// arm makes that unrepresentable rather than optional.
#[derive(Debug)]
pub(in crate::lower) enum SignatureOwner {
    Monomorphic {
        #[expect(
            dead_code,
            reason = "consumed when call lowering moves onto carrier rows at the AST drop"
        )]
        slot: u16,
    },
    Template {
        #[expect(
            dead_code,
            reason = "consumed when the instance drain moves onto carrier rows at the AST drop"
        )]
        slot: u32,
        display: String,
    },
}

/// A typed base-plus-length reference to a run of carrier rows.
#[derive(Clone, Copy, Debug)]
pub(in crate::lower) struct RowRun {
    base: u32,
    len: u32,
}

impl RowRun {
    fn range(&self) -> std::ops::Range<usize> {
        let base = self.base as usize;
        base..base + self.len as usize
    }
}

/// The final signature row, one per accepted monomorphic declaration and one per
/// retained template, appended strictly after every row it references.
#[derive(Debug)]
pub(in crate::lower) struct SignatureRow {
    #[expect(
        dead_code,
        reason = "consumed when name rendering moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) name: CompilerSpellingId,
    pub(in crate::lower) module: String,
    pub(in crate::lower) owner: SignatureOwner,
    pub(in crate::lower) public: bool,
    pub(in crate::lower) file: FileRef,
    pub(in crate::lower) ordinal: u32,
    pub(in crate::lower) name_span: SpanRow,
    #[expect(
        dead_code,
        reason = "consumed when the duplicate check and reparse move onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) header_span: SpanRow,
    pub(in crate::lower) decl_range: SpanRow,
    /// Ruling 2's second body coordinate: the declaration's own lead-token byte,
    /// narrowed at extraction, chargeless.
    #[expect(
        dead_code,
        reason = "consumed when the per-instantiation reparse lands at the AST drop"
    )]
    pub(in crate::lower) decl_start_byte: u32,
    pub(in crate::lower) ret: SignatureReturn,
    pub(in crate::lower) type_params: RowRun,
    pub(in crate::lower) params: RowRun,
}

/// A refused declaration's no-slot row: the ledger key, the site, and the cause.
/// Emitted by the refused-row sequence — usable from Step 0 and phase A — and by
/// nothing else; an accepted declaration's facts live on its signature row.
#[derive(Debug)]
pub(in crate::lower) struct RefusedSignatureRow {
    #[expect(
        dead_code,
        reason = "consumed when refused-declaration steering moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) module: String,
    #[expect(
        dead_code,
        reason = "consumed when refused-declaration steering moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) name: CompilerSpellingId,
    #[expect(
        dead_code,
        reason = "consumed when refused-declaration steering moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) at: FileRef,
    #[expect(
        dead_code,
        reason = "consumed when refused-declaration steering moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) name_span: SpanRow,
    #[expect(
        dead_code,
        reason = "consumed when refused-declaration steering moves onto carrier rows at the AST drop"
    )]
    pub(in crate::lower) cause: &'static str,
}

/// One retained signature's position in the table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::lower) struct SignatureRowId(u32);

/// The signature owners' shared tables, appended in the mint order the compile
/// runs the owners: every monomorphic declaration's rows, then every template's.
/// Append-only; the ids are dense.
#[derive(Default)]
pub(crate) struct SignatureRows {
    type_params: Vec<TypeParamRow>,
    params: Vec<ParamRow>,
    rows: Vec<SignatureRow>,
    refused: Vec<RefusedSignatureRow>,
}

impl SignatureRows {
    /// Open a run at the current end of the type-parameter table.
    pub(in crate::lower) fn type_param_run_base(&self) -> usize {
        self.type_params.len()
    }

    /// Open a run at the current end of the parameter table.
    pub(in crate::lower) fn param_run_base(&self) -> usize {
        self.params.len()
    }

    pub(in crate::lower) fn push_type_param(&mut self, row: TypeParamRow) {
        self.type_params.push(row);
    }

    pub(in crate::lower) fn push_param(&mut self, row: ParamRow) {
        self.params.push(row);
    }

    /// Close the run opened at `base`.
    ///
    /// The narrowing is checked rather than assumed: the tables are bounded far
    /// below `u32` by the declaration budgets, so an overflow is a coherence
    /// failure the caller maps at its invariant boundary.
    pub(in crate::lower) fn run_from(base: usize, len: usize) -> Option<RowRun> {
        Some(RowRun {
            base: u32::try_from(base).ok()?,
            len: u32::try_from(len).ok()?,
        })
    }

    /// Append the final signature row, strictly after its ingredient rows.
    pub(in crate::lower) fn push_signature(&mut self, row: SignatureRow) -> Option<SignatureRowId> {
        let id = u32::try_from(self.rows.len()).ok()?;
        self.rows.push(row);
        Some(SignatureRowId(id))
    }

    /// Append a refused declaration's no-slot row.
    pub(in crate::lower) fn push_refused(&mut self, row: RefusedSignatureRow) {
        self.refused.push(row);
    }

    /// The retained signature at `id`.
    pub(in crate::lower) fn signature(&self, id: SignatureRowId) -> &SignatureRow {
        &self.rows[id.0 as usize]
    }

    /// The parameter rows of `run`, in written order.
    pub(in crate::lower) fn params_of(&self, run: RowRun) -> &[ParamRow] {
        &self.params[run.range()]
    }

    /// The type-parameter rows of `run`, in written order.
    pub(in crate::lower) fn type_params_of(&self, run: RowRun) -> &[TypeParamRow] {
        &self.type_params[run.range()]
    }
}

use marrow_syntax::{FunctionDecl, ParamDecl, SourceSpan};

use super::decl_range;
use crate::types::{InternRefusal, ShapePlan, SpellingRefusal, TypeRegistry};

/// Why signature emission stopped: the owner's minted-units terminal, or a
/// coordinate/arena/domain failure that is the compiler disagreeing with itself.
///
/// Every crossing an emission charge can produce is a minted-units crossing — the
/// only charges beneath emission are fresh spelling rows — so the generation arm is
/// the terminal, and the kind is read from the refusal rather than from the
/// budget's first-crossing-sticky record.
pub(in crate::lower) enum EmitStop {
    CrossedMintedUnits,
    Invariant,
}

impl From<InternRefusal> for EmitStop {
    fn from(refusal: InternRefusal) -> Self {
        match refusal {
            InternRefusal::Spelling(SpellingRefusal::Generation(_)) => Self::CrossedMintedUnits,
            InternRefusal::Spelling(SpellingRefusal::Coordinate) | InternRefusal::Arena => {
                Self::Invariant
            }
        }
    }
}

/// The fresh-spelling sequence for the name written at `span`: charge, backing
/// span row, entry — or the existing id, charging nothing.
fn spelling_row(
    records: &TypeRegistry,
    at: FileRef,
    span: SourceSpan,
) -> Result<CompilerSpellingId, EmitStop> {
    records.intern_spelling(at, span).map_err(EmitStop::from)
}

/// One standalone span row. Uncharged this line; a refused append is the span
/// domain exhausted, which no admitted source reaches.
fn span_row(records: &TypeRegistry, span: SourceSpan) -> Result<SpanRow, EmitStop> {
    records
        .spellings()
        .push_span(span)
        .ok_or(EmitStop::Invariant)
}

/// A parameter or return annotation as phase A prepared it, before any row exists.
pub(in crate::lower) enum PreparedAnnotation {
    /// The monomorphic owner's classification: the shape plan beside the live
    /// resolution's lowered type.
    Lowered { plan: ShapePlan, lowered: LTy },
    /// The template owner's classification: the shape plan is the abstract
    /// descriptor's recipe, and nothing lowers until the proof or substitution.
    Abstract { plan: ShapePlan },
    /// A template annotation whose named declarations settled refused.
    Refused { cause: ResolveRefusal },
}

/// One prepared parameter, in written order.
pub(in crate::lower) struct PreparedParam {
    pub(in crate::lower) keyed: KeyedMarker,
    pub(in crate::lower) ty: PreparedAnnotation,
}

/// The prepared return.
pub(in crate::lower) enum PreparedReturn {
    Unit,
    Value(PreparedAnnotation),
}

/// The keyed marker a written parameter carries.
pub(in crate::lower) fn keyed_marker(param: &ParamDecl) -> KeyedMarker {
    if param.keys.is_empty() {
        KeyedMarker::Plain
    } else {
        KeyedMarker::Keyed
    }
}

/// The canonical hover display of a generic template, `fn name<T, U>(p1, p2): ret`
/// with the parameter and return types as written. Precomputed where the template
/// registers, so the call sites that render it read a row instead of a source tree.
pub(in crate::lower) fn generic_signature_display(decl: &FunctionDecl) -> String {
    let type_params = if decl.type_params.is_empty() {
        String::new()
    } else {
        let names = decl
            .type_params
            .iter()
            .map(|param| param.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        format!("<{names}>")
    };
    let params = decl
        .params
        .iter()
        .map(|param| param.ty.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    match &decl.return_type {
        None => format!("fn {}{type_params}({params})", decl.name),
        Some(ret) => format!("fn {}{type_params}({params}): {ret}", decl.name),
    }
}

/// The owner arm phase B stamps on the final row.
pub(in crate::lower) enum OwnerSlot {
    Monomorphic { slot: u16 },
    Template { slot: u32, display: String },
}

/// Commit one prepared annotation at its written span: walk-1's appends for a
/// classified outcome, then the whole-annotation span row — which a refused
/// outcome also appends, alone.
fn commit_annotation(
    records: &TypeRegistry,
    at: FileRef,
    span: SourceSpan,
    prepared: PreparedAnnotation,
) -> Result<SignatureAnnotation, EmitStop> {
    Ok(match prepared {
        PreparedAnnotation::Lowered { plan, lowered } => {
            let shape = records.commit_plan(&plan, at)?;
            SignatureAnnotation::Lowered {
                shape,
                lowered,
                span: span_row(records, span)?,
            }
        }
        PreparedAnnotation::Abstract { plan } => {
            let shape = records.commit_plan(&plan, at)?;
            SignatureAnnotation::Abstract {
                shape,
                span: span_row(records, span)?,
            }
        }
        PreparedAnnotation::Refused { cause } => SignatureAnnotation::Refused {
            cause,
            span: span_row(records, span)?,
        },
    })
}

/// Phase B for one accepted monomorphic declaration or retained template: the
/// six-step emission, in its one physical order, ending strictly on the final
/// signature row.
#[allow(clippy::too_many_arguments)]
pub(in crate::lower) fn emit_signature(
    records: &TypeRegistry,
    rows: &mut SignatureRows,
    at: FileRef,
    module: &str,
    ordinal: u32,
    decl: &FunctionDecl,
    type_param_names: &[CompilerSpellingId],
    params: Vec<PreparedParam>,
    ret: PreparedReturn,
    owner: OwnerSlot,
) -> Result<SignatureRowId, EmitStop> {
    // Step 1 — the type-parameter rows, written order: the phase-A spelling id at
    // zero charge, the name span row, the constraint discriminant as payload, the
    // constraint span row exactly when written, the whole-parameter span row, then
    // the carrier row after its ingredients.
    let tp_base = rows.type_param_run_base();
    for (name, declared) in type_param_names.iter().zip(&decl.type_params) {
        let name_span = span_row(records, declared.name_span)?;
        let constraint_span = match declared.constraint_span {
            Some(span) => Some(span_row(records, span)?),
            None => None,
        };
        let span = span_row(records, declared.span)?;
        rows.push_type_param(TypeParamRow {
            name: *name,
            name_span,
            constraint: declared.constraint.map(TypeConstraint::from_syntax),
            constraint_span,
            span,
        });
    }
    let type_params =
        SignatureRows::run_from(tp_base, type_param_names.len()).ok_or(EmitStop::Invariant)?;

    // Step 2 — the parameter rows, written order: docs cost nothing, the name's
    // fresh-spelling sequence, its span row, the keyed marker as payload, the
    // committed prepared outcome with its whole-annotation span row, then the
    // carrier row.
    let param_base = rows.param_run_base();
    let param_count = params.len();
    for (prepared, declared) in params.into_iter().zip(&decl.params) {
        let name = spelling_row(records, at, declared.name_span)?;
        let name_span = span_row(records, declared.name_span)?;
        let ty = commit_annotation(records, at, declared.ty.span(), prepared.ty)?;
        rows.push_param(ParamRow {
            name,
            name_span,
            keyed: prepared.keyed,
            ty,
        });
    }
    let params = SignatureRows::run_from(param_base, param_count).ok_or(EmitStop::Invariant)?;

    // Step 3 — the return: no rows for a unit return; a value return commits its
    // outcome at the written annotation's span.
    let ret = match (ret, &decl.return_type) {
        (PreparedReturn::Unit, _) => SignatureReturn::Unit,
        (PreparedReturn::Value(prepared), Some(annotation)) => {
            SignatureReturn::Value(commit_annotation(records, at, annotation.span(), prepared)?)
        }
        // A prepared value return exists exactly where a return annotation was
        // written; disagreement is the owner's phase A contradicting its own input.
        (PreparedReturn::Value(_), None) => return Err(EmitStop::Invariant),
    };

    // Step 4 — the declaration metadata: the function name's fresh-spelling
    // sequence sits here for accepted declarations, then its span row, the header
    // span row, and the definition range's span row.
    let name = spelling_row(records, at, decl.name_span)?;
    let name_span = span_row(records, decl.name_span)?;
    let header_span = span_row(records, decl.span)?;
    let decl_range = span_row(records, decl_range(decl))?;

    // Step 5 — the body coordinate: zero fresh units. The lead-token byte narrows
    // at extraction, where every carrier coordinate narrows.
    let decl_start_byte = u32::try_from(decl.decl_start_byte).map_err(|_| EmitStop::Invariant)?;

    // Step 6 — the final signature row, strictly last.
    let (public, owner) = match owner {
        OwnerSlot::Monomorphic { slot } => (decl.public, SignatureOwner::Monomorphic { slot }),
        OwnerSlot::Template { slot, display } => {
            (decl.public, SignatureOwner::Template { slot, display })
        }
    };
    rows.push_signature(SignatureRow {
        name,
        module: module.to_string(),
        owner,
        public,
        file: at,
        ordinal,
        name_span,
        header_span,
        decl_range,
        decl_start_byte,
        ret,
        type_params,
        params,
    })
    .ok_or(EmitStop::Invariant)
}

/// The refused-row sequence, usable from Step 0 and phase A: the function name's
/// fresh-spelling sequence, its span row, then the no-slot refused row.
pub(in crate::lower) fn emit_refused_signature(
    records: &TypeRegistry,
    rows: &mut SignatureRows,
    at: FileRef,
    module: &str,
    decl: &FunctionDecl,
    cause: &'static str,
) -> Result<(), EmitStop> {
    let name = spelling_row(records, at, decl.name_span)?;
    let name_span = span_row(records, decl.name_span)?;
    rows.push_refused(RefusedSignatureRow {
        module: module.to_string(),
        name,
        at,
        name_span,
        cause,
    });
    Ok(())
}

/// The structural row-order golden: the exact id sequences the signature owners
/// emit over a mixed monomorphic/template fixture, pinned beside the rows because
/// the ids are crate-private and the corpus can only see rendered diagnostics.
///
/// The fixture is driven through the production builders in the production order —
/// the type registry, the durable registry, the monomorphic owner, then the
/// template owner over one shared table — so the pinned dump is a reading of the
/// emission order itself: every spelling id, span row, shape id, and carrier row a
/// signature references, cross-owner, with the refused declaration holding a
/// no-slot row and none of the six steps' rows.
#[cfg(test)]
mod signature_row_order {
    use std::collections::BTreeMap;

    use marrow_syntax::{Declaration, parse_source};

    use super::super::registry::{DeclaredFn, FunctionRegistry, GenericRegistry};
    use super::*;
    use crate::analysis::FileRef;
    use crate::compile::admitted;
    use crate::decl::{DeclarationBudget, DeclarationNamespace};
    use crate::diag::DiagnosticCollector;
    use crate::lower::{ModuleLedger, SignatureOwnerOutcome};

    const SOURCE: &str = "module main\n\n\
        struct S {\n    v: int\n}\n\n\
        fn mono(a: int, b: S): S {\n    return b\n}\n\n\
        fn bad(x: Nope): int {\n    return 0\n}\n\n\
        fn tmpl<T supports equality, U>(x: T, ys: List<U>, id: Id(^r)): T {\n    return x\n}\n";

    /// Every row of every table, rendered through the typed `Debug` forms so each
    /// referenced id is pinned exactly, in append order.
    fn rendered(rows: &SignatureRows) -> String {
        let mut out = String::new();
        for (index, row) in rows.type_params.iter().enumerate() {
            out.push_str(&format!("tp[{index}] {row:?}\n"));
        }
        for (index, row) in rows.params.iter().enumerate() {
            out.push_str(&format!("param[{index}] {row:?}\n"));
        }
        for (index, row) in rows.rows.iter().enumerate() {
            out.push_str(&format!("sig[{index}] {row:?}\n"));
        }
        for (index, row) in rows.refused.iter().enumerate() {
            out.push_str(&format!("refused[{index}] {row:?}\n"));
        }
        out
    }

    #[test]
    fn the_signature_owners_emit_their_rows_in_the_gated_physical_order() {
        let identity = crate::test_main_file_identity();
        let parsed = parse_source(SOURCE);
        assert!(!parsed.has_errors(), "the fixture parses");
        let budget = DeclarationBudget::default();
        let mut draft_owner = marrow_image::ImageDraft::new();
        let mut draft = admitted(&mut draft_owner);
        let mut diagnostics = DiagnosticCollector::new();
        let structs: Vec<_> = parsed
            .file
            .declarations
            .iter()
            .filter_map(|decl| match decl {
                Declaration::Struct(decl) => Some((FileRef::admitted(0), identity.clone(), decl)),
                _ => None,
            })
            .collect();
        let mut records = crate::types::TypeRegistry::build(
            &mut draft,
            vec![Some((identity, SOURCE))],
            &[],
            &[],
            &structs,
            &[],
            &[],
            &mut diagnostics,
            budget.clone(),
            crate::types::GenerationBudget::default(),
        )
        .expect("the fixture's type registry builds");
        draft.commit();
        let durable = crate::durable::DurableRegistry::build(
            &mut draft_owner,
            &records,
            &[],
            &[],
            None,
            &mut diagnostics,
            budget.clone(),
        )
        .expect("an empty durable registry builds");
        let functions: Vec<DeclaredFn<'_>> = parsed
            .file
            .declarations
            .iter()
            .enumerate()
            .filter_map(|(ordinal, decl)| match decl {
                Declaration::Function(function) => Some(DeclaredFn {
                    file: identity.clone(),
                    at: FileRef::admitted(0),
                    ordinal: ordinal as u32,
                    module: "main".to_string(),
                    decl: function,
                }),
                _ => None,
            })
            .collect();
        assert_eq!(
            functions.len(),
            3,
            "two monomorphic declarations and one template"
        );
        let mut rows = SignatureRows::default();
        let mut draft = admitted(&mut draft_owner);
        let (_, outcome) = FunctionRegistry::build(
            &mut records,
            &mut draft,
            &durable,
            &functions,
            ModuleLedger::new(DeclarationNamespace::Module, budget.clone()),
            BTreeMap::new(),
            &mut rows,
            &mut diagnostics,
            budget.clone(),
        )
        .expect("the monomorphic owner builds");
        assert!(matches!(outcome, SignatureOwnerOutcome::Complete));
        let (generics, outcome) =
            GenericRegistry::build(&records, &functions, rows, &mut diagnostics, budget)
                .expect("the template owner builds");
        assert!(matches!(outcome, SignatureOwnerOutcome::Complete));

        assert_eq!(
            rendered(generics.signatures()),
            ROW_ORDER_ARTIFACT,
            "a signature owner's physical emission order moved",
        );
    }

    /// Captured from the tree that introduced the emission and pinned; a change to
    /// any id in any position is a change to the gated physical order or to a
    /// carrier payload, and is reviewed as one.
    const ROW_ORDER_ARTIFACT: &str = "tp[0] TypeParamRow { name: CompilerSpellingId(3), name_span: SpanRow(14), constraint: Some(Equality), constraint_span: Some(SpanRow(15)), span: SpanRow(16) }\ntp[1] TypeParamRow { name: CompilerSpellingId(14), name_span: SpanRow(17), constraint: None, constraint_span: None, span: SpanRow(18) }\nparam[0] ParamRow { name: CompilerSpellingId(10), name_span: SpanRow(1), keyed: Plain, ty: Lowered { shape: ShapeId(3), lowered: Scalar { scalar: Int, optional: false }, span: SpanRow(2) } }\nparam[1] ParamRow { name: CompilerSpellingId(11), name_span: SpanRow(4), keyed: Plain, ty: Lowered { shape: ShapeId(4), lowered: Struct { ty: TypeId(0), optional: false }, span: SpanRow(5) } }\nparam[2] ParamRow { name: CompilerSpellingId(15), name_span: SpanRow(20), keyed: Plain, ty: Abstract { shape: ShapeId(1), span: SpanRow(21) } }\nparam[3] ParamRow { name: CompilerSpellingId(16), name_span: SpanRow(23), keyed: Plain, ty: Abstract { shape: ShapeId(5), span: SpanRow(24) } }\nparam[4] ParamRow { name: CompilerSpellingId(17), name_span: SpanRow(26), keyed: Plain, ty: Abstract { shape: ShapeId(6), span: SpanRow(28) } }\nsig[0] SignatureRow { name: CompilerSpellingId(12), module: \"main\", owner: Monomorphic { slot: 0 }, public: false, file: FileRef(0), ordinal: 1, name_span: SpanRow(8), header_span: SpanRow(9), decl_range: SpanRow(10), decl_start_byte: 38, ret: Value(Lowered { shape: ShapeId(4), lowered: Struct { ty: TypeId(0), optional: false }, span: SpanRow(6) }), type_params: RowRun { base: 0, len: 0 }, params: RowRun { base: 0, len: 2 } }\nsig[1] SignatureRow { name: CompilerSpellingId(19), module: \"main\", owner: Template { slot: 0, display: \"fn tmpl<T, U>(T, List<U>, Id(^r)): T\" }, public: false, file: FileRef(0), ordinal: 3, name_span: SpanRow(31), header_span: SpanRow(32), decl_range: SpanRow(33), decl_start_byte: 120, ret: Value(Abstract { shape: ShapeId(1), span: SpanRow(29) }), type_params: RowRun { base: 0, len: 2 }, params: RowRun { base: 2, len: 3 } }\nrefused[0] RefusedSignatureRow { module: \"main\", name: CompilerSpellingId(13), at: FileRef(0), name_span: SpanRow(12), cause: \"check.unsupported\" }\n";
}
