//! The public generation budget: the three source-facing bounds on how much one
//! compilation may generate, and the one owner that charges them.
//!
//! A Marrow program can name far more work than it writes. One syntactic call to a
//! generic function generates a whole monomorphic body; one declaration can generate
//! an index, a spelling, and a row family. These three bounds are the public,
//! located, source-facing statement of how much of that a compilation admits:
//!
//! - [`MAX_GENERATED_WORK`] — weighted work units: one per emitted instruction, in
//!   every pass including template proofs, plus `ceil(bytes / 4)` at every parse.
//! - [`MAX_MINTED_UNITS`] — weighted minted units: one per persistent row of any
//!   provenance, and `ceil(bytes / 16)` per freshly interned spelling.
//! - [`MAX_GENERIC_PARAMS`] — type parameters one declaration may carry.
//!
//! They are distinct from the instantiation bound beside them: that one fails a
//! *divergent* monomorphization, while these bound what a convergent program is
//! allowed to cost. They are also distinct from the compiler's internal live-byte
//! and cumulative-work authorities, whose crossings are compiler invariants — a
//! crossing here is an ordinary located refusal the source can act on.
//!
//! **Counter semantics.** A charge is checked *before* the emission or mint it pays
//! for, so a crossing leaves no partial row behind. A charge is spent: neither a
//! refusal, nor a rolled-back batch, nor an erased template proof refunds it, which
//! is why the counters live here rather than inside the image draft or the
//! generic-owner transaction — both of those restore their owners, and a budget that
//! restored with them would admit unbounded work through repeated failure. Each
//! semantic key is charged once: one [`BodyPassToken`] per body key and pass, and a
//! second token for the same pair is a compiler invariant before any work is done.
//! The first crossing owns its declaration or instantiation source span; later
//! crossings neither duplicate nor relocate it.
//!
//! **What is charged today, and what completes with C3.** Axis one — generated work
//! — is complete: every parse and every emitted instruction of every pass is charged
//! at its own seam. Axis two is levied at the mint families that exist today: the
//! function row and the two spellings it names, the type-instantiation row and its
//! spelling, and the generic function-instance reservation. Two completions belong
//! with the owners C3 introduces, and neither is a bound this module can close
//! alone:
//!
//! - The remaining declaration-time mints — resource, record, enum, group, member,
//!   store-root, and constant spellings, and the literal interner — charge nothing
//!   yet. Their charge sites attach to the same seam.
//! - A spelling is charged per intern *call*, not per unique spelling. Charging once
//!   per unique spelling needs the interner to say whether a mint is fresh before it
//!   happens, which is the flatten-at-mint spelling owner C3 installs; until then the
//!   charge over-counts a repeated spelling and never under-counts one.
//!
//! Both are recorded here rather than approximated silently, because an axis-two
//! figure derived from this module today is a floor on what a program generates, not
//! the complete count.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use marrow_codes::Code;
use marrow_project::FileIdentity;
use marrow_syntax::SourceSpan;

use crate::analysis::FileRef;
use crate::diag::SourceDiagnostic;

/// The weighted work units one compilation may generate.
pub(crate) const MAX_GENERATED_WORK: u64 = 1 << 24;

/// The weighted persistent units one compilation may mint.
pub(crate) const MAX_MINTED_UNITS: u64 = 1 << 20;

/// The type parameters one declaration may carry.
///
/// Enforced before any owner copies a parameter list, so a declaration wider than
/// this never costs a copy of its own width.
pub(crate) const MAX_GENERIC_PARAMS: usize = 64;

/// Bytes of parsed source per work unit.
const PARSE_BYTES_PER_WORK_UNIT: u64 = 4;

/// Bytes of freshly interned spelling per minted unit.
const SPELLING_BYTES_PER_MINTED_UNIT: u64 = 16;

/// Which of the three public generation bounds a crossing names.
///
/// The typed reason the `check.generation_limit` code carries: the code is stable
/// across all three, and the kind is what distinguishes them for a consumer that
/// classifies rather than reads prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GenerationKind {
    Work,
    MintedUnits,
    GenericParams,
}

impl GenerationKind {
    /// The bound this kind states.
    pub(crate) const fn bound(self) -> u64 {
        match self {
            Self::Work => MAX_GENERATED_WORK,
            Self::MintedUnits => MAX_MINTED_UNITS,
            Self::GenericParams => MAX_GENERIC_PARAMS as u64,
        }
    }

    /// What the bound counts, as the rendered diagnostic names it.
    const fn subject(self) -> &'static str {
        match self {
            Self::Work => "units of generated work",
            Self::MintedUnits => "generated units",
            Self::GenericParams => "type parameters",
        }
    }
}

/// A charge was refused because it would cross a public generation bound.
///
/// The located diagnostic is already recorded against the budget when this is
/// returned, so a caller neither builds nor relocates one: it refuses its own
/// operation and lets the phase reach its terminal.
///
/// `located` says whether THIS crossing is the one whose source location its
/// class's slot kept. Each slot keeps its class's FIRST crossing, so a later
/// crosser has no row of its own; a caller that folds a row into its own
/// declaration's refusal must ask for the row this crossing caused rather than for
/// whatever the budget happens to hold, or it publishes one declaration's located
/// row as another declaration's `AtDeclaration` cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GenerationCrossed {
    pub(crate) kind: GenerationKind,
    pub(super) located: bool,
}

/// Which bound a resolution's `Limit` refusal crossed — the refusal's own immediate
/// provenance, spanning the shared instantiation bound and the public generation
/// bounds this module owns.
///
/// Carried on the refusal rather than read back from a budget because the budget's
/// crossing record is first-crossing-sticky: a program that refused-and-continued
/// past an earlier `GenericParams` crossing would answer that kind for a later
/// `MintedUnits` crossing, and the signature owners route the two differently — a
/// `MintedUnits` crossing is their terminal while every other limit keeps its
/// refusal-and-continue bytes. Immediate provenance is what makes that routing
/// readable at the owner instead of maskable by an earlier crossing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitCause {
    /// The shared monomorphization owner's count or depth bound.
    Instantiations,
    /// A public generation bound, carrying which one.
    Generation(GenerationKind),
}

impl LimitCause {
    /// The cause's rank in the severity order the join maximizes. Terminal causes
    /// outrank continued ones — the whole compilation ending outranks one refused
    /// operation — and among terminals the owner-routed minted-units cause leads,
    /// so the signature owners' terminal can never be folded away; among the
    /// continued causes the public generation bound outranks the instantiation
    /// bound, the stricter of the two facts.
    fn severity(self) -> u8 {
        match self {
            Self::Generation(GenerationKind::MintedUnits) => 3,
            Self::Generation(GenerationKind::Work) => 2,
            Self::Generation(GenerationKind::GenericParams) => 1,
            Self::Instantiations => 0,
        }
    }

    /// The code the bound this cause names reports under.
    ///
    /// One owner for every channel that renders a refused declaration's retained
    /// cause — the annotation channel, the member channel, and the covered-refusal
    /// constructor all read this — so a steer and the budget's own located row can
    /// never name two different limits for one crossing. Each channel deciding for
    /// itself is how a signature refused across the generation bound came to cite
    /// the instantiation bound instead.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Instantiations => Code::CheckInstantiationLimit.as_str(),
            Self::Generation(_) => Code::CheckGenerationLimit.as_str(),
        }
    }

    /// Combine two limit causes for one provisional row or one annotation: the
    /// maximum of the severity order, so the fold is commutative and no
    /// dependency or discovery order can mask a terminal cause behind a continued
    /// one.
    pub(super) fn join(self, other: Self) -> Self {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }
}

/// Which lowering pass a body key is charged under.
///
/// A template body is lowered twice for two different purposes — once against
/// abstract parameters to prove the template, and once per concrete instance — so
/// the pass is part of the key rather than a second charge against one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LowerPass {
    Concrete,
    TemplateProof,
}

/// The semantic identity of one lowerable body.
///
/// Admission-owned coordinates only: a module's admitted snapshot coordinate paired
/// with the occurrence's position in that module's declaration order, or the
/// authoritative instantiation row. Never a name and never a reparsed syntax
/// address — both of those can repeat or move while the body stays the same body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum BodyKey {
    /// A declared function, test, or template body: its module coordinate and its
    /// declaration-occurrence position in that module.
    Declaration(FileRef, u32),
    /// A generic function instance: its authoritative `FnInst` row.
    Instance(u32),
}

/// Proof that one `(body key, pass)` pair has been opened exactly once.
///
/// Held for the duration of the pass over that body. It carries no capability — it
/// exists so that a rerun of a completed key is a state the type system makes
/// visible at the one place that can mint it, rather than a silent second charge
/// against the same semantic work.
#[must_use = "a body pass token records that this body key has been charged once"]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BodyPassToken {
    key: BodyKey,
    pass: LowerPass,
}

impl BodyPassToken {
    #[cfg(test)]
    pub(crate) fn key(&self) -> BodyKey {
        self.key
    }

    #[cfg(test)]
    pub(crate) fn pass(&self) -> LowerPass {
        self.pass
    }
}

/// A second token was requested for a `(body key, pass)` pair that already has one.
///
/// No rerun of a completed key exists in the compiler's drivers, so this is a
/// coherence failure of the driver that asked, reported before any of the rerun's
/// work is done and never as a source refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BodyPassReopened {
    pub(crate) key: BodyKey,
    pub(crate) pass: LowerPass,
}

impl From<BodyPassReopened> for super::GenericInvariant {
    fn from(_: BodyPassReopened) -> Self {
        Self::BodyPassReopened
    }
}

/// The lifecycle of one crossing slot's located diagnostic. The first crossing of
/// the slot's class owns its source location; taking it advances the slot to
/// `Reported`, so later crossings of that class replay without duplicating or
/// relocating it.
#[derive(Default)]
enum CrossingState {
    #[default]
    Open,
    Pending(GenerationKind, SourceDiagnostic),
    Reported(GenerationKind),
}

impl CrossingState {
    #[cfg(test)]
    fn kind(&self) -> Option<GenerationKind> {
        match self {
            Self::Open => None,
            Self::Pending(kind, _) | Self::Reported(kind) => Some(*kind),
        }
    }
}

/// Whether a crossing of `kind` stops the compilation or is refused-and-continued.
///
/// The two classes are recorded in separate slots because they answer different
/// questions and must not occupy each other's location: a `GenericParams` crossing
/// refuses one declaration and the compile goes on to its constants, proofs, and
/// bodies, while a `Work` or `MintedUnits` crossing is terminal for the whole
/// compilation. One slot for both let an earlier continued crossing swallow a
/// later terminal one's location and let the terminal predicate read a continued
/// refusal as the end of the compile.
fn terminal(kind: GenerationKind) -> bool {
    match kind {
        GenerationKind::Work | GenerationKind::MintedUnits => true,
        GenerationKind::GenericParams => false,
    }
}

#[derive(Default)]
struct Counters {
    work: Cell<u64>,
    minted: Cell<u64>,
    /// The terminal class: `Work` and `MintedUnits`.
    crossing: RefCell<CrossingState>,
    /// The continued class: `GenericParams`.
    continued: RefCell<CrossingState>,
    passes: RefCell<BTreeSet<(BodyKey, LowerPass)>>,
}

/// The one generation budget of one compilation.
///
/// A cheap shared handle, so the drive's parse charges and the registry's emission
/// and mint charges spend one set of counters. It is deliberately not a field of the
/// image draft or of the generic-owner transaction: both of those restore their
/// owners on refusal, rollback, or unwind, and a spent generation charge is never
/// refunded.
#[derive(Clone, Default)]
pub(crate) struct GenerationBudget(Rc<Counters>);

impl GenerationBudget {
    /// Charge `units` of generated work, before the emission they pay for.
    pub(crate) fn charge_work(
        &self,
        units: u64,
        site: GenerationSite<'_>,
    ) -> Result<(), GenerationCrossed> {
        let spent = self.0.work.get().saturating_add(units);
        if spent > MAX_GENERATED_WORK {
            return Err(self.record(GenerationKind::Work, site));
        }
        self.0.work.set(spent);
        Ok(())
    }

    /// Charge one parse of `bytes` source bytes at the published rate.
    pub(crate) fn charge_parse(
        &self,
        bytes: usize,
        site: GenerationSite<'_>,
    ) -> Result<(), GenerationCrossed> {
        self.charge_work(
            divide_rounding_up(bytes as u64, PARSE_BYTES_PER_WORK_UNIT),
            site,
        )
    }

    /// The minted units spent so far, for a gate that must observe what an owner
    /// charged rather than infer it.
    pub(crate) fn minted_units(&self) -> u64 {
        self.0.minted.get()
    }

    /// Debit the fixed reserved prefix's rows in one atomic charge.
    ///
    /// Siteless by construction. The prefix is the toolchain's own vocabulary and
    /// points at no source, so there is no coordinate a crossing here could name and
    /// fabricating one would let a diagnostic locate a place that does not exist. It
    /// cannot cross either: the debit is taken before any source mint and the constant
    /// fits the bound, asserted where the constant is spelled. `false` is therefore a
    /// compiler coherence failure, which is how the caller reports it.
    #[must_use]
    pub(crate) fn debit_reserved_prefix(&self, units: u64) -> bool {
        let spent = self.0.minted.get().saturating_add(units);
        if spent > MAX_MINTED_UNITS {
            return false;
        }
        self.0.minted.set(spent);
        true
    }

    /// Charge `units` of persistent minting, before the rows they pay for.
    pub(crate) fn charge_minted(
        &self,
        units: u64,
        site: GenerationSite<'_>,
    ) -> Result<(), GenerationCrossed> {
        let spent = self.0.minted.get().saturating_add(units);
        if spent > MAX_MINTED_UNITS {
            return Err(self.record(GenerationKind::MintedUnits, site));
        }
        self.0.minted.set(spent);
        Ok(())
    }

    /// Charge one freshly interned spelling of `bytes` bytes at the published rate.
    ///
    /// The byte weight is what bounds total interned spelling bytes: a program whose
    /// generated paths are long refuses at this located diagnostic rather than
    /// interning without limit under a per-row charge that cannot see width.
    pub(crate) fn charge_spelling(
        &self,
        bytes: usize,
        site: GenerationSite<'_>,
    ) -> Result<(), GenerationCrossed> {
        self.charge_minted(
            divide_rounding_up(bytes as u64, SPELLING_BYTES_PER_MINTED_UNIT),
            site,
        )
    }

    /// Refuse a declaration carrying more type parameters than the bound admits,
    /// before any owner copies its parameter list.
    pub(crate) fn check_generic_params(
        &self,
        declared: usize,
        site: GenerationSite<'_>,
    ) -> Result<(), GenerationCrossed> {
        if declared > MAX_GENERIC_PARAMS {
            return Err(self.record(GenerationKind::GenericParams, site));
        }
        Ok(())
    }

    /// Open one `(body key, pass)` pair. A second open of the same pair is refused
    /// before any of the rerun's work is charged or emitted.
    pub(crate) fn open_body_pass(
        &self,
        key: BodyKey,
        pass: LowerPass,
    ) -> Result<BodyPassToken, BodyPassReopened> {
        if !self.0.passes.borrow_mut().insert((key, pass)) {
            return Err(BodyPassReopened { key, pass });
        }
        Ok(BodyPassToken { key, pass })
    }

    /// Whether a terminal generation bound — `Work` or `MintedUnits` — has been
    /// crossed. Once true it stays true: a terminal crossing ends the compilation,
    /// and no path clears it. A continued `GenericParams` crossing deliberately
    /// does not answer here: it refused one declaration, and the constants,
    /// proofs, and bodies after it still owe their own diagnostics.
    pub(crate) fn crossed(&self) -> bool {
        !matches!(*self.0.crossing.borrow(), CrossingState::Open)
    }

    /// Which bound was crossed, if one was: the terminal slot's kind first, else
    /// the continued slot's.
    #[cfg(test)]
    pub(crate) fn crossed_kind(&self) -> Option<GenerationKind> {
        self.0
            .crossing
            .borrow()
            .kind()
            .or_else(|| self.0.continued.borrow().kind())
    }

    /// The located row THIS crossing caused, or `None` when its class's location
    /// was already owned by an earlier crossing — in which case the caller carries
    /// no row of its own and is covered by the one that stands.
    ///
    /// This is the only taker a refusal may fold from. Selecting by priority
    /// instead rested on an unenforced claim — that a folding taker always runs
    /// before another class's row can be pending — which the durable phase
    /// falsifies: `resolve_key_scalars` and the member walk collapse a spelling
    /// crossing to `None` and continue, leaving a located row pending across whole
    /// later owners. A fold that took that row stamped one declaration's location
    /// onto another declaration's refusal, which is the one thing an
    /// `AtDeclaration` steer may never do.
    pub(crate) fn take_located(&self, crossed: GenerationCrossed) -> Option<SourceDiagnostic> {
        if !crossed.located {
            return None;
        }
        Self::take_slot(self.slot_of(crossed.kind))
    }

    /// Drain one located crossing for a test that observes a crossing some owner
    /// inside the build caused, where production would report it through the seam's
    /// merge. Not a production route: a production caller either folds the row its
    /// own crossing located, or drains every pending row at a stage that publishes.
    #[cfg(test)]
    pub(crate) fn take_any_crossing(&self) -> Option<SourceDiagnostic> {
        self.take_crossing()
    }

    /// Drain one untaken located crossing, terminal slot first. For the seams that
    /// publish every pending row rather than folding one: they loop until `None`,
    /// so the order between the two slots is a rendering order, not a claim about
    /// which crossing belongs to the caller.
    fn take_crossing(&self) -> Option<SourceDiagnostic> {
        Self::take_slot(&self.0.crossing).or_else(|| Self::take_slot(&self.0.continued))
    }

    fn take_slot(slot: &RefCell<CrossingState>) -> Option<SourceDiagnostic> {
        let mut crossing = slot.borrow_mut();
        match std::mem::take(&mut *crossing) {
            CrossingState::Open => None,
            CrossingState::Pending(kind, diagnostic) => {
                *crossing = CrossingState::Reported(kind);
                Some(diagnostic)
            }
            CrossingState::Reported(kind) => {
                *crossing = CrossingState::Reported(kind);
                None
            }
        }
    }

    /// The work units spent so far.
    #[cfg(test)]
    pub(crate) fn work_spent(&self) -> u64 {
        self.0.work.get()
    }

    /// The minted units spent so far.
    #[cfg(test)]
    pub(crate) fn minted_spent(&self) -> u64 {
        self.0.minted.get()
    }

    fn record(&self, kind: GenerationKind, site: GenerationSite<'_>) -> GenerationCrossed {
        let slot = self.slot_of(kind);
        let mut crossing = slot.borrow_mut();
        let located = matches!(*crossing, CrossingState::Open);
        if located {
            *crossing = CrossingState::Pending(
                kind,
                SourceDiagnostic::at(
                    Code::CheckGenerationLimit.as_str(),
                    site.file,
                    site.span,
                    format!(
                        "compiling this program generates more than {} {}, the fixed limit",
                        kind.bound(),
                        kind.subject()
                    ),
                ),
            );
        }
        GenerationCrossed { kind, located }
    }

    /// The slot a crossing of `kind` is recorded in.
    fn slot_of(&self, kind: GenerationKind) -> &RefCell<CrossingState> {
        if terminal(kind) {
            &self.0.crossing
        } else {
            &self.0.continued
        }
    }
}

impl super::TypeRegistry<'_> {
    /// The compilation's generation budget, for the emission and mint charges every
    /// owner that reaches the registry makes.
    pub(crate) fn generation(&self) -> &GenerationBudget {
        &self.generation
    }

    /// Whether a terminal public generation bound has been crossed. Terminal for
    /// every body: a body that starts after a `Work` or `MintedUnits` crossing
    /// emits nothing and refuses. A continued `GenericParams` crossing does not
    /// fence bodies — its declaration is refused and everything else still runs.
    pub(crate) fn has_generation_limit(&self) -> bool {
        self.generation.crossed()
    }

    /// Merge the one located crossing into the stage's live collector, exactly once.
    ///
    /// The budget is one owner for the whole compilation and is never swapped out
    /// under an isolated template proof — a proof's emissions are charged and its
    /// crossing is the compilation's crossing — so the crossing is drained here, at
    /// the stage that reports, rather than travelling in the proof's transfer.
    pub(crate) fn merge_generation_crossing(&self, collector: &mut super::DiagnosticCollector) {
        while let Some(crossing) = self.generation.take_crossing() {
            collector.push(crossing);
        }
    }
}

/// Where a generation crossing is located: the declaration or instantiation the
/// charge is being made for.
#[derive(Clone, Copy)]
pub(crate) struct GenerationSite<'a> {
    pub(crate) file: &'a FileIdentity,
    pub(crate) span: SourceSpan,
}

impl<'a> From<super::MintSite<'a>> for GenerationSite<'a> {
    fn from(site: super::MintSite<'a>) -> Self {
        Self {
            file: site.file,
            span: site.span,
        }
    }
}

const fn divide_rounding_up(value: u64, divisor: u64) -> u64 {
    value.div_ceil(divisor)
}

#[cfg(test)]
mod tests {
    //! The crossing reds for the three public bounds.
    //!
    //! Each drives the same non-`cfg` charge authority production uses, at the exact
    //! N/N+1 boundary, and asserts the located span the crossing owns. There is no
    //! test-only constructor, setter, or mode: a red that could only be reached
    //! through one would be proving something the compiler cannot do.

    use super::*;

    const SPAN: SourceSpan = SourceSpan {
        start_byte: 7,
        end_byte: 11,
        line: 3,
        column: 5,
    };

    const LATER_SPAN: SourceSpan = SourceSpan {
        start_byte: 40,
        end_byte: 44,
        line: 9,
        column: 2,
    };

    fn file() -> FileIdentity {
        crate::test_file_identity("src/main.mw")
    }

    fn site(file: &FileIdentity, span: SourceSpan) -> GenerationSite<'_> {
        GenerationSite { file, span }
    }

    fn located(diagnostic: &SourceDiagnostic) -> (&'static str, SourceSpan) {
        (diagnostic.code(), diagnostic.span())
    }

    #[test]
    fn exactly_the_work_bound_is_admitted_and_one_more_unit_crosses_at_its_span() {
        let file = file();
        let budget = GenerationBudget::default();

        assert_eq!(
            budget.charge_work(MAX_GENERATED_WORK, site(&file, SPAN)),
            Ok(())
        );
        assert_eq!(budget.work_spent(), MAX_GENERATED_WORK);
        assert!(!budget.crossed(), "the exact bound is admitted");

        assert_eq!(
            budget.charge_work(1, site(&file, LATER_SPAN)),
            Err(GenerationCrossed {
                kind: GenerationKind::Work,
                located: true,
            })
        );
        assert_eq!(budget.crossed_kind(), Some(GenerationKind::Work));
        assert_eq!(
            budget.work_spent(),
            MAX_GENERATED_WORK,
            "a refused charge is not spent"
        );

        let diagnostic = budget.take_crossing().expect("the crossing is located");
        assert_eq!(located(&diagnostic), ("check.generation_limit", LATER_SPAN));
        assert!(
            budget.take_crossing().is_none(),
            "the first crossing owns the location; it is neither duplicated nor relocated"
        );
    }

    #[test]
    fn exactly_the_minted_bound_is_admitted_and_one_more_unit_crosses_at_its_span() {
        let file = file();
        let budget = GenerationBudget::default();

        assert_eq!(
            budget.charge_minted(MAX_MINTED_UNITS, site(&file, SPAN)),
            Ok(())
        );
        assert_eq!(budget.minted_spent(), MAX_MINTED_UNITS);
        assert!(!budget.crossed(), "the exact bound is admitted");

        let first = budget
            .charge_minted(1, site(&file, LATER_SPAN))
            .expect_err("one unit past the bound crosses");
        assert_eq!(
            first,
            GenerationCrossed {
                kind: GenerationKind::MintedUnits,
                located: true,
            }
        );
        assert_eq!(budget.crossed_kind(), Some(GenerationKind::MintedUnits));
        assert_eq!(budget.minted_spent(), MAX_MINTED_UNITS);

        let crossed = budget
            .charge_minted(1, site(&file, SPAN))
            .expect_err("the bound stays crossed");
        assert!(
            !crossed.located,
            "the second crossing of a class located nothing: the first owns the row"
        );
        assert!(
            budget.take_located(crossed).is_none(),
            "and a taker holding it is answered with no row rather than the first \
             crossing's, which belongs to another operation"
        );

        let diagnostic = budget.take_located(first).expect("the crossing is located");
        assert_eq!(located(&diagnostic), ("check.generation_limit", LATER_SPAN));
    }

    #[test]
    fn a_declaration_at_the_generic_parameter_bound_is_admitted_and_one_wider_crosses() {
        let file = file();
        let budget = GenerationBudget::default();

        assert_eq!(
            budget.check_generic_params(MAX_GENERIC_PARAMS, site(&file, SPAN)),
            Ok(())
        );
        assert!(!budget.crossed(), "exactly the bound is admitted");

        let first = budget
            .check_generic_params(MAX_GENERIC_PARAMS + 1, site(&file, LATER_SPAN))
            .expect_err("one parameter past the bound crosses");
        assert_eq!(
            first,
            GenerationCrossed {
                kind: GenerationKind::GenericParams,
                located: true,
            }
        );
        let diagnostic = budget.take_located(first).expect("the crossing is located");
        assert_eq!(located(&diagnostic), ("check.generation_limit", LATER_SPAN));
    }

    #[test]
    fn a_parse_charges_one_work_unit_per_four_bytes_rounding_up() {
        let file = file();
        let budget = GenerationBudget::default();

        budget
            .charge_parse(0, site(&file, SPAN))
            .expect("an empty parse charges nothing");
        assert_eq!(budget.work_spent(), 0);

        budget
            .charge_parse(1, site(&file, SPAN))
            .expect("a one-byte parse charges one unit");
        assert_eq!(budget.work_spent(), 1);

        budget
            .charge_parse(9, site(&file, SPAN))
            .expect("nine bytes charge three units");
        assert_eq!(budget.work_spent(), 4);
    }

    #[test]
    fn a_spelling_charges_one_minted_unit_per_sixteen_bytes_rounding_up() {
        let file = file();
        let budget = GenerationBudget::default();

        budget
            .charge_spelling(1, site(&file, SPAN))
            .expect("a one-byte spelling charges one unit");
        assert_eq!(budget.minted_spent(), 1);

        budget
            .charge_spelling(32, site(&file, SPAN))
            .expect("thirty-two bytes charge two units");
        assert_eq!(budget.minted_spent(), 3);
    }

    #[test]
    fn one_body_key_and_pass_opens_once_and_a_second_token_is_refused() {
        let budget = GenerationBudget::default();
        let key = BodyKey::Declaration(FileRef::admitted(2), 5);

        let token = budget
            .open_body_pass(key, LowerPass::Concrete)
            .expect("the first pass over a body opens");
        assert_eq!(token.key(), key);
        assert_eq!(token.pass(), LowerPass::Concrete);

        assert_eq!(
            budget.open_body_pass(key, LowerPass::Concrete),
            Err(BodyPassReopened {
                key,
                pass: LowerPass::Concrete
            })
        );

        let _proof = budget
            .open_body_pass(key, LowerPass::TemplateProof)
            .expect("the proof pass over the same body is a different key");
        let _instance = budget
            .open_body_pass(BodyKey::Instance(5), LowerPass::Concrete)
            .expect("an instance row is a different key from a declaration occurrence");
    }

    #[test]
    fn the_first_crossing_owns_the_location_across_kinds() {
        let file = file();
        let budget = GenerationBudget::default();

        assert!(
            budget
                .charge_work(MAX_GENERATED_WORK + 1, site(&file, SPAN))
                .is_err()
        );
        assert!(
            budget
                .charge_minted(MAX_MINTED_UNITS + 1, site(&file, LATER_SPAN))
                .is_err()
        );

        assert_eq!(budget.crossed_kind(), Some(GenerationKind::Work));
        let diagnostic = budget.take_crossing().expect("the crossing is located");
        assert_eq!(
            located(&diagnostic),
            ("check.generation_limit", SPAN),
            "the first crossing keeps its span and its kind"
        );
    }

    /// With BOTH slots holding a located row, a fold is answered from its OWN
    /// crossing's class.
    ///
    /// The taker makes two independent promises: it refuses a crossing that located
    /// nothing, and it answers from that crossing's own class slot. Only the first
    /// had a red — every integration case reaching the second is same-class, so the
    /// `located` guard returns before a slot is ever chosen, and replacing the slot
    /// selection with the priority drain left the whole tree green. This is the
    /// state the durable phase produces and the signature owners then meet: a
    /// terminal minted-units row pending from a member walk that collapsed its
    /// refusal and carried on, and a continued generic-parameters row from a later
    /// declaration's own crossing.
    #[test]
    fn a_fold_is_answered_from_its_own_class_while_both_slots_hold_a_row() {
        let file = file();
        let budget = GenerationBudget::default();

        let terminal = budget
            .charge_minted(MAX_MINTED_UNITS + 1, site(&file, SPAN))
            .expect_err("the minted bound crosses");
        let continued = budget
            .check_generic_params(MAX_GENERIC_PARAMS + 1, site(&file, LATER_SPAN))
            .expect_err("the generic-parameter bound crosses");
        assert!(
            terminal.located && continued.located,
            "each is the first crossing of its own class, so each located a row"
        );

        // The continued crossing's fold runs first, and is answered with ITS row.
        // Terminal-first priority would hand it the minted-units row here, which is
        // another operation's location published as this declaration's cause.
        let folded = budget
            .take_located(continued)
            .expect("the continued crossing located a row");
        assert_eq!(
            located(&folded),
            ("check.generation_limit", LATER_SPAN),
            "the fold is answered from the continued slot, not from whichever slot a \
             fixed priority would reach first"
        );

        // And the terminal row is still there, untaken, for the seam that publishes it.
        let drained = budget
            .take_located(terminal)
            .expect("the terminal crossing's row was not spent by the other class's fold");
        assert_eq!(located(&drained), ("check.generation_limit", SPAN));
    }

    #[test]
    fn a_later_terminal_crossing_keeps_its_own_location_past_an_earlier_continued_one() {
        let file = file();
        let budget = GenerationBudget::default();

        assert!(
            budget
                .check_generic_params(MAX_GENERIC_PARAMS + 1, site(&file, SPAN))
                .is_err()
        );
        assert!(
            !budget.crossed(),
            "a continued crossing does not end the compilation"
        );
        assert_eq!(
            budget.crossed_kind(),
            Some(GenerationKind::GenericParams),
            "the continued slot holds it, and only the continued slot"
        );

        assert!(
            budget
                .charge_minted(MAX_MINTED_UNITS + 1, site(&file, LATER_SPAN))
                .is_err()
        );
        assert!(budget.crossed(), "the terminal class is terminal");
        assert_eq!(
            budget.crossed_kind(),
            Some(GenerationKind::MintedUnits),
            "the terminal slot answers first"
        );

        // Both located rows survive, terminal first, each owned by its own class's
        // first crossing.
        let first = budget.take_crossing().expect("the terminal row is located");
        assert_eq!(located(&first), ("check.generation_limit", LATER_SPAN));
        let second = budget
            .take_crossing()
            .expect("the continued row is located");
        assert_eq!(located(&second), ("check.generation_limit", SPAN));
        assert!(budget.take_crossing().is_none());
    }

    #[test]
    fn a_shared_handle_spends_one_set_of_counters() {
        let file = file();
        let budget = GenerationBudget::default();
        let elsewhere = budget.clone();

        budget.charge_work(10, site(&file, SPAN)).expect("admitted");
        elsewhere
            .charge_work(5, site(&file, SPAN))
            .expect("admitted");

        assert_eq!(budget.work_spent(), 15);
        assert_eq!(elsewhere.work_spent(), 15);
    }
}
