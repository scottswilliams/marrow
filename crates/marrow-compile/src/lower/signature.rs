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
use crate::decl::DeclarationRefusalId;
use crate::types::{CompilerSpellingId, ShapeId, SpanRow, TypeConstraint};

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
    /// A template annotation whose refusal content is refused declarations alone:
    /// every one of their causes in the walk's own order, the whole-annotation
    /// span, and no shape. Keeping the whole run rather than one picked cause is
    /// what lets each refused name reach a reader, and carrying no shape is what
    /// keeps an annotation the project refused out of unification.
    Refused {
        refused: Box<[DeclarationRefusalId]>,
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
        record(EmitEvent::TypeParamRow(self.type_params.len() as u32));
        self.type_params.push(row);
    }

    pub(in crate::lower) fn push_param(&mut self, row: ParamRow) {
        record(EmitEvent::ParamRow(self.params.len() as u32));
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
        record(EmitEvent::FinalRow(id));
        self.rows.push(row);
        Some(SignatureRowId(id))
    }

    /// Append a refused declaration's no-slot row.
    pub(in crate::lower) fn push_refused(&mut self, row: RefusedSignatureRow) {
        record(EmitEvent::RefusedRow(self.refused.len() as u32));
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

/// One append the emission seam performed, in program order across both owners
/// and all four tables — the sequencing fact the tables themselves cannot carry,
/// because each table holds only its own rows in its own order.
///
/// This is the row-order golden's oracle: a purpose-built stable projection, so
/// the pin does not couple to any row struct's incidental field layout, and an
/// event stream rather than a table dump, so a cross-table reordering — a refusal
/// emitted after a later owner's signature, a span row appended out of step —
/// moves the artifact even when every table ends byte-identical.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::lower) enum EmitEvent {
    /// A name reached the spelling table through the emission seam (fresh or
    /// deduplicated; the id says which content).
    Spelling(CompilerSpellingId),
    /// A standalone span row was appended.
    Span(SpanRow),
    /// One prepared annotation was committed: its root shape, or none for a
    /// refused outcome that carries no shape.
    Committed(Option<ShapeId>),
    /// A type-parameter carrier row was appended.
    TypeParamRow(u32),
    /// A parameter carrier row was appended.
    ParamRow(u32),
    /// A no-slot refused declaration row was appended.
    RefusedRow(u32),
    /// A final signature row was appended, strictly last for its declaration.
    FinalRow(u32),
}

thread_local! {
    /// The armed trace, or `None` when nothing is observing. A disarmed window
    /// costs one thread-local read and a discriminant test per append and
    /// allocates nothing; recording itself is unconditional, so both profiles run
    /// one seam body.
    static EMITS: std::cell::RefCell<Option<Vec<EmitEvent>>> =
        const { std::cell::RefCell::new(None) };
}

fn record(event: EmitEvent) {
    EMITS.with(|events| {
        if let Some(events) = events.borrow_mut().as_mut() {
            events.push(event);
        }
    });
}

/// Run `run` with a fresh trace window and restore the prior window after,
/// returning its result paired with every emission append, in program order.
#[cfg(test)]
pub(in crate::lower) fn capture_emission<T>(run: impl FnOnce() -> T) -> (T, Vec<EmitEvent>) {
    let previous = EMITS.with(|events| events.borrow_mut().replace(Vec::new()));
    let result = run();
    let events = EMITS
        .with(|events| std::mem::replace(&mut *events.borrow_mut(), previous).unwrap_or_default());
    (result, events)
}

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
    let id = records.intern_spelling(at, span).map_err(EmitStop::from)?;
    record(EmitEvent::Spelling(id));
    Ok(id)
}

/// One standalone span row. Uncharged this line; a refused append is the span
/// domain exhausted, which no admitted source reaches.
fn span_row(records: &TypeRegistry, span: SourceSpan) -> Result<SpanRow, EmitStop> {
    let row = records
        .spellings()
        .push_span(span)
        .ok_or(EmitStop::Invariant)?;
    record(EmitEvent::Span(row));
    Ok(row)
}

/// One declared type parameter as phase A prepared it: the interned spelling, the
/// constraint discriminant — converted where the classification happened, so phase
/// B converts nothing — and the source coordinates the rows will reference.
pub(in crate::lower) struct PreparedTypeParam {
    pub(in crate::lower) name: CompilerSpellingId,
    pub(in crate::lower) constraint: Option<TypeConstraint>,
    pub(in crate::lower) name_span: SourceSpan,
    pub(in crate::lower) constraint_span: Option<SourceSpan>,
    pub(in crate::lower) span: SourceSpan,
}

/// A parameter or return annotation as phase A prepared it, before any row exists.
pub(in crate::lower) enum PreparedAnnotation {
    /// The monomorphic owner's classification: the shape plan beside the live
    /// resolution's lowered type.
    Lowered { plan: ShapePlan, lowered: LTy },
    /// The template owner's classification: the shape plan is the abstract
    /// descriptor's recipe, and nothing lowers until the proof or substitution.
    Abstract { plan: ShapePlan },
    /// A template annotation whose refusal content is refused declarations alone:
    /// their causes, in the walk's own order.
    Refused { refused: Vec<DeclarationRefusalId> },
}

/// One prepared parameter, in written order, carrying the source coordinates its
/// annotation was bound to at classification time: phase B consumes these facts
/// and re-reads no declaration node.
pub(in crate::lower) struct PreparedParam {
    pub(in crate::lower) keyed: KeyedMarker,
    pub(in crate::lower) name_span: SourceSpan,
    pub(in crate::lower) ty_span: SourceSpan,
    pub(in crate::lower) ty: PreparedAnnotation,
}

/// The prepared return, carrying the written annotation's span exactly when one
/// was written.
pub(in crate::lower) enum PreparedReturn {
    Unit,
    Value {
        prepared: PreparedAnnotation,
        span: SourceSpan,
    },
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
            record(EmitEvent::Committed(Some(shape)));
            SignatureAnnotation::Lowered {
                shape,
                lowered,
                span: span_row(records, span)?,
            }
        }
        PreparedAnnotation::Abstract { plan } => {
            let shape = records.commit_plan(&plan, at)?;
            record(EmitEvent::Committed(Some(shape)));
            SignatureAnnotation::Abstract {
                shape,
                span: span_row(records, span)?,
            }
        }
        PreparedAnnotation::Refused { refused } => {
            record(EmitEvent::Committed(None));
            SignatureAnnotation::Refused {
                refused: refused.into_boxed_slice(),
                span: span_row(records, span)?,
            }
        }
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
    type_params: &[PreparedTypeParam],
    params: Vec<PreparedParam>,
    ret: PreparedReturn,
    owner: OwnerSlot,
) -> Result<SignatureRowId, EmitStop> {
    // The replay guard, before any append: the prepared facts must agree with the
    // declaration's own cardinalities and return arm, so a phase A that prepared
    // a different declaration than the one being emitted refuses before a row
    // exists rather than emitting rows about the wrong source.
    if type_params.len() != decl.type_params.len()
        || params.len() != decl.params.len()
        || matches!(ret, PreparedReturn::Value { .. }) != decl.return_type.is_some()
    {
        return Err(EmitStop::Invariant);
    }

    // Step 1 — the type-parameter rows, written order: the phase-A spelling id at
    // zero charge, the name span row, the constraint discriminant as payload —
    // converted at classification, consumed here — the constraint span row exactly
    // when written, the whole-parameter span row, then the carrier row after its
    // ingredients.
    let tp_base = rows.type_param_run_base();
    for prepared in type_params {
        let name_span = span_row(records, prepared.name_span)?;
        let constraint_span = match prepared.constraint_span {
            Some(span) => Some(span_row(records, span)?),
            None => None,
        };
        let span = span_row(records, prepared.span)?;
        rows.push_type_param(TypeParamRow {
            name: prepared.name,
            name_span,
            constraint: prepared.constraint,
            constraint_span,
            span,
        });
    }
    let type_params =
        SignatureRows::run_from(tp_base, type_params.len()).ok_or(EmitStop::Invariant)?;

    // Step 2 — the parameter rows, written order: docs cost nothing, the name's
    // fresh-spelling sequence, its span row, the keyed marker as payload, the
    // committed prepared outcome with its whole-annotation span row, then the
    // carrier row. Every coordinate is the one phase A bound to this parameter.
    let param_base = rows.param_run_base();
    let param_count = params.len();
    for prepared in params {
        let name = spelling_row(records, at, prepared.name_span)?;
        let name_span = span_row(records, prepared.name_span)?;
        let ty = commit_annotation(records, at, prepared.ty_span, prepared.ty)?;
        rows.push_param(ParamRow {
            name,
            name_span,
            keyed: prepared.keyed,
            ty,
        });
    }
    let params = SignatureRows::run_from(param_base, param_count).ok_or(EmitStop::Invariant)?;

    // Step 3 — the return: no rows for a unit return; a value return commits its
    // outcome at the span phase A bound to it.
    let ret = match ret {
        PreparedReturn::Unit => SignatureReturn::Unit,
        PreparedReturn::Value { prepared, span } => {
            SignatureReturn::Value(commit_annotation(records, at, span, prepared)?)
        }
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

    /// The mixed fixture: an accepted monomorphic declaration, a refused one, a
    /// retained template, a template whose parameter and return name a refused
    /// declaration, and both Step-0 refusals — the over-bound parameter list built
    /// rather than written so the bound stays tested if it moves, and the repeated
    /// parameter name.
    ///
    /// `Refused` is a template annotation whose named declaration settled refused,
    /// and it has its own law: the payload and the whole-annotation span row, and
    /// no shape. Without `Wrong` in the fixture the arm was never reached, and
    /// deleting either half of what it emits left both artifacts byte-identical —
    /// an oracle blind to exactly the arm it was extended to hold.
    fn source() -> String {
        let wide_params = (0..=64)
            .map(|index| format!("T{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "module main\n\n\
             struct S {{\n    v: int\n}}\n\n\
             struct Wrong {{\n    v: Nope\n}}\n\n\
             fn mono(a: int, b: S): S {{\n    return b\n}}\n\n\
             fn bad(x: Nope): int {{\n    return 0\n}}\n\n\
             fn tmpl<T supports equality, U>(x: T, ys: List<U>, id: Id(^r)): T {{\n    return x\n}}\n\n\
             fn refl<T>(x: Wrong, y: T): Wrong {{\n    return x\n}}\n\n\
             fn wide<{wide_params}>(x: T0): int {{\n    return x\n}}\n\n\
             fn dup<Tq, Tq>(x: int): int {{\n    return x\n}}\n"
        )
    }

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
        let source = source();
        let parsed = parse_source(&source);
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
            vec![Some((identity, source.as_str()))],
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
            6,
            "two monomorphic declarations, two templates — one of them annotated \
             with a refused declaration — and two Step-0 refusals",
        );
        let mut rows = SignatureRows::default();
        let mut draft = admitted(&mut draft_owner);
        let (generics, trace) = capture_emission(|| {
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
            generics
        });

        // The program-order oracle: every append the seam performed, in program
        // order across both owners and all four tables. This is where a
        // cross-table reordering fails — the tables below could end byte-identical
        // through one.
        let trace = trace
            .iter()
            .map(|event| format!("{event:?}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            trace, EMISSION_TRACE_ARTIFACT,
            "the program-order emission trace moved",
        );

        // The payload sibling: each table's rows with every referenced id.
        assert_eq!(
            rendered(generics.signatures()),
            ROW_ORDER_ARTIFACT,
            "a carrier row's payload moved",
        );
    }

    /// Captured from the tree that introduced the trace and pinned; one event per
    /// line, program order.
    const EMISSION_TRACE_ARTIFACT: &str = "Spelling(CompilerSpellingId(10))\nSpan(SpanRow(1))\nCommitted(Some(ShapeId(3)))\nSpan(SpanRow(2))\nParamRow(0)\nSpelling(CompilerSpellingId(11))\nSpan(SpanRow(4))\nCommitted(Some(ShapeId(5)))\nSpan(SpanRow(5))\nParamRow(1)\nCommitted(Some(ShapeId(5)))\nSpan(SpanRow(6))\nSpelling(CompilerSpellingId(12))\nSpan(SpanRow(8))\nSpan(SpanRow(9))\nSpan(SpanRow(10))\nFinalRow(0)\nSpelling(CompilerSpellingId(13))\nSpan(SpanRow(12))\nRefusedRow(0)\nSpan(SpanRow(14))\nSpan(SpanRow(15))\nSpan(SpanRow(16))\nTypeParamRow(0)\nSpan(SpanRow(17))\nSpan(SpanRow(18))\nTypeParamRow(1)\nSpelling(CompilerSpellingId(15))\nSpan(SpanRow(20))\nCommitted(Some(ShapeId(1)))\nSpan(SpanRow(21))\nParamRow(2)\nSpelling(CompilerSpellingId(16))\nSpan(SpanRow(23))\nCommitted(Some(ShapeId(6)))\nSpan(SpanRow(24))\nParamRow(3)\nSpelling(CompilerSpellingId(17))\nSpan(SpanRow(26))\nCommitted(Some(ShapeId(7)))\nSpan(SpanRow(28))\nParamRow(4)\nCommitted(Some(ShapeId(1)))\nSpan(SpanRow(29))\nSpelling(CompilerSpellingId(19))\nSpan(SpanRow(31))\nSpan(SpanRow(32))\nSpan(SpanRow(33))\nFinalRow(1)\nSpan(SpanRow(34))\nSpan(SpanRow(35))\nTypeParamRow(2)\nSpelling(CompilerSpellingId(15))\nSpan(SpanRow(36))\nCommitted(None)\nSpan(SpanRow(37))\nParamRow(5)\nSpelling(CompilerSpellingId(20))\nSpan(SpanRow(39))\nCommitted(Some(ShapeId(1)))\nSpan(SpanRow(40))\nParamRow(6)\nCommitted(None)\nSpan(SpanRow(41))\nSpelling(CompilerSpellingId(21))\nSpan(SpanRow(43))\nSpan(SpanRow(44))\nSpan(SpanRow(45))\nFinalRow(2)\nSpelling(CompilerSpellingId(22))\nSpan(SpanRow(47))\nRefusedRow(1)\nSpelling(CompilerSpellingId(23))\nSpan(SpanRow(49))\nRefusedRow(2)";

    /// Captured from the tree that introduced the emission and pinned; a change to
    /// any id in any position is a change to a carrier payload, and is reviewed
    /// as one.
    const ROW_ORDER_ARTIFACT: &str = "tp[0] TypeParamRow { name: CompilerSpellingId(3), name_span: SpanRow(14), constraint: Some(Equality), constraint_span: Some(SpanRow(15)), span: SpanRow(16) }\ntp[1] TypeParamRow { name: CompilerSpellingId(14), name_span: SpanRow(17), constraint: None, constraint_span: None, span: SpanRow(18) }\ntp[2] TypeParamRow { name: CompilerSpellingId(3), name_span: SpanRow(34), constraint: None, constraint_span: None, span: SpanRow(35) }\nparam[0] ParamRow { name: CompilerSpellingId(10), name_span: SpanRow(1), keyed: Plain, ty: Lowered { shape: ShapeId(3), lowered: Scalar { scalar: Int, optional: false }, span: SpanRow(2) } }\nparam[1] ParamRow { name: CompilerSpellingId(11), name_span: SpanRow(4), keyed: Plain, ty: Lowered { shape: ShapeId(5), lowered: Struct { ty: TypeId(0), optional: false }, span: SpanRow(5) } }\nparam[2] ParamRow { name: CompilerSpellingId(15), name_span: SpanRow(20), keyed: Plain, ty: Abstract { shape: ShapeId(1), span: SpanRow(21) } }\nparam[3] ParamRow { name: CompilerSpellingId(16), name_span: SpanRow(23), keyed: Plain, ty: Abstract { shape: ShapeId(6), span: SpanRow(24) } }\nparam[4] ParamRow { name: CompilerSpellingId(17), name_span: SpanRow(26), keyed: Plain, ty: Abstract { shape: ShapeId(7), span: SpanRow(28) } }\nparam[5] ParamRow { name: CompilerSpellingId(15), name_span: SpanRow(36), keyed: Plain, ty: Refused { refused: [DeclarationRefusalId { namespace: NamedType, index: 0 }], span: SpanRow(37) } }\nparam[6] ParamRow { name: CompilerSpellingId(20), name_span: SpanRow(39), keyed: Plain, ty: Abstract { shape: ShapeId(1), span: SpanRow(40) } }\nsig[0] SignatureRow { name: CompilerSpellingId(12), module: \"main\", owner: Monomorphic { slot: 0 }, public: false, file: FileRef(0), ordinal: 2, name_span: SpanRow(8), header_span: SpanRow(9), decl_range: SpanRow(10), decl_start_byte: 68, ret: Value(Lowered { shape: ShapeId(5), lowered: Struct { ty: TypeId(0), optional: false }, span: SpanRow(6) }), type_params: RowRun { base: 0, len: 0 }, params: RowRun { base: 0, len: 2 } }\nsig[1] SignatureRow { name: CompilerSpellingId(19), module: \"main\", owner: Template { slot: 0, display: \"fn tmpl<T, U>(T, List<U>, Id(^r)): T\" }, public: false, file: FileRef(0), ordinal: 4, name_span: SpanRow(31), header_span: SpanRow(32), decl_range: SpanRow(33), decl_start_byte: 150, ret: Value(Abstract { shape: ShapeId(1), span: SpanRow(29) }), type_params: RowRun { base: 0, len: 2 }, params: RowRun { base: 2, len: 3 } }\nsig[2] SignatureRow { name: CompilerSpellingId(21), module: \"main\", owner: Template { slot: 1, display: \"fn refl<T>(Wrong, T): Wrong\" }, public: false, file: FileRef(0), ordinal: 5, name_span: SpanRow(43), header_span: SpanRow(44), decl_range: SpanRow(45), decl_start_byte: 234, ret: Value(Refused { refused: [DeclarationRefusalId { namespace: NamedType, index: 0 }], span: SpanRow(41) }), type_params: RowRun { base: 2, len: 1 }, params: RowRun { base: 5, len: 2 } }\nrefused[0] RefusedSignatureRow { module: \"main\", name: CompilerSpellingId(13), at: FileRef(0), name_span: SpanRow(12), cause: \"check.unsupported\" }\nrefused[1] RefusedSignatureRow { module: \"main\", name: CompilerSpellingId(22), at: FileRef(0), name_span: SpanRow(47), cause: \"check.generation_limit\" }\nrefused[2] RefusedSignatureRow { module: \"main\", name: CompilerSpellingId(23), at: FileRef(0), name_span: SpanRow(49), cause: \"check.name_conflict\" }\n";
}

/// The replay guard's own red: prepared facts that disagree with the declaration
/// refuse before any row exists.
#[cfg(test)]
mod replay_guard {
    use marrow_syntax::{Declaration, parse_source};

    use super::*;
    use crate::compile::admitted;
    use crate::decl::DeclarationBudget;
    use crate::diag::DiagnosticCollector;

    #[test]
    fn the_emission_refuses_prepared_facts_that_disagree_with_the_declaration() {
        let identity = crate::test_main_file_identity();
        let source = "module main\n\nfn f(a: int, b: int): int {\n    return a\n}\n\n\
                      fn t<T>(x: T): T {\n    return x\n}\n";
        let parsed = parse_source(source);
        let functions: Vec<_> = parsed
            .file
            .declarations
            .iter()
            .filter_map(|declaration| match declaration {
                Declaration::Function(decl) => Some(decl),
                _ => None,
            })
            .collect();
        let [decl, template] = functions[..] else {
            panic!("the fixture declares the monomorphic function and the template");
        };
        let mut draft_owner = marrow_image::ImageDraft::new();
        let mut draft = admitted(&mut draft_owner);
        let mut diagnostics = DiagnosticCollector::new();
        let records = crate::types::TypeRegistry::build(
            &mut draft,
            vec![Some((identity, source))],
            &[],
            &[],
            &[],
            &[],
            &[],
            &mut diagnostics,
            DeclarationBudget::default(),
            crate::types::GenerationBudget::default(),
        )
        .expect("the fixture registry builds");
        let mut rows = SignatureRows::default();

        let ((), events) = capture_emission(|| {
            // One prepared parameter against two declared: the parameter-cardinality
            // guard.
            let short = vec![PreparedParam {
                keyed: KeyedMarker::Plain,
                name_span: decl.params[0].name_span,
                ty_span: decl.params[0].ty.span(),
                ty: PreparedAnnotation::Abstract {
                    plan: records
                        .plan_annotation(&decl.params[0].ty, crate::types::ParamEnv::default()),
                },
            }];
            assert!(matches!(
                emit_signature(
                    &records,
                    &mut rows,
                    FileRef::admitted(0),
                    "main",
                    0,
                    decl,
                    &[],
                    short,
                    PreparedReturn::Value {
                        prepared: PreparedAnnotation::Abstract {
                            plan: records.plan_annotation(
                                decl.return_type.as_ref().expect("a return is written"),
                                crate::types::ParamEnv::default(),
                            ),
                        },
                        span: decl
                            .return_type
                            .as_ref()
                            .expect("a return is written")
                            .span(),
                    },
                    OwnerSlot::Monomorphic { slot: 0 },
                ),
                Err(EmitStop::Invariant)
            ));

            // A unit return against a written return annotation: the arm guard.
            let full: Vec<PreparedParam> = decl
                .params
                .iter()
                .map(|param| PreparedParam {
                    keyed: KeyedMarker::Plain,
                    name_span: param.name_span,
                    ty_span: param.ty.span(),
                    ty: PreparedAnnotation::Abstract {
                        plan: records.plan_annotation(&param.ty, crate::types::ParamEnv::default()),
                    },
                })
                .collect();
            assert!(matches!(
                emit_signature(
                    &records,
                    &mut rows,
                    FileRef::admitted(0),
                    "main",
                    0,
                    decl,
                    &[],
                    full,
                    PreparedReturn::Unit,
                    OwnerSlot::Monomorphic { slot: 0 },
                ),
                Err(EmitStop::Invariant)
            ));

            // No prepared type parameter against one declared: the type-parameter
            // guard, which the monomorphic fixture alone cannot falsify — it declares
            // none, so `0 != 0` held in every arm and deleting the disjunct changed
            // nothing. It is load-bearing: Step 1 stamps the prepared count onto the
            // final row's type-parameter run, so a replay preparing a different count
            // describes another declaration's carrier rows.
            let one: Vec<PreparedParam> = template
                .params
                .iter()
                .map(|param| PreparedParam {
                    keyed: KeyedMarker::Plain,
                    name_span: param.name_span,
                    ty_span: param.ty.span(),
                    ty: PreparedAnnotation::Abstract {
                        plan: records.plan_annotation(&param.ty, crate::types::ParamEnv::default()),
                    },
                })
                .collect();
            assert!(matches!(
                emit_signature(
                    &records,
                    &mut rows,
                    FileRef::admitted(0),
                    "main",
                    1,
                    template,
                    &[],
                    one,
                    PreparedReturn::Value {
                        prepared: PreparedAnnotation::Abstract {
                            plan: records.plan_annotation(
                                template.return_type.as_ref().expect("a return is written"),
                                crate::types::ParamEnv::default(),
                            ),
                        },
                        span: template
                            .return_type
                            .as_ref()
                            .expect("a return is written")
                            .span(),
                    },
                    OwnerSlot::Template {
                        slot: 0,
                        display: generic_signature_display(template),
                    },
                ),
                Err(EmitStop::Invariant)
            ));
        });

        // Nothing appended, anywhere: the trace observes every table the emission
        // writes — spellings, span rows, committed annotations, carrier rows,
        // refused rows, and final rows — where two table lengths observed two.
        assert_eq!(
            events.len(),
            0,
            "a guard that refuses before the first append leaves no event: {events:?}",
        );
        assert_eq!(rows.type_params.len(), 0);
        assert_eq!(rows.params.len(), 0);
        assert_eq!(rows.rows.len(), 0);
        assert_eq!(rows.refused.len(), 0);
    }
}
