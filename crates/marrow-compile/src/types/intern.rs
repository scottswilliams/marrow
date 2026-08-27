//! Normalizing a written type expression into the shape arena.
//!
//! This is the one place a [`TypeExpr`] becomes a [`ShapeId`]. It answers what an
//! expression denotes; it does not decide whether the compiler admits it, and it
//! emits no diagnostic. A name nothing answers interns as an unresolved shape and the
//! pass that reaches that shape reports it, at the occurrence the anchor stream
//! carries.
//!
//! # The two classifications, and why they differ
//!
//! A name in head position and the same name written bare are classified in
//! different orders, and the difference is a property of the language rather than an
//! accident:
//!
//! - **In head position** a written declaration wins over an in-scope type parameter
//!   of the same name, because no production route consults the parameter environment
//!   when resolving the head of an application.
//! - **Written bare** the type parameter wins, because every route that resolves a
//!   bare name looks the environment up first.
//!
//! Normalizing both the same way would make one of the two disagree with the resolver
//! that consumes it, so the orders are kept apart here rather than reconciled.
//!
//! # Identity does not depend on time
//!
//! A head that names a written declaration interns against the occurrence that
//! *claimed* the name, whatever that declaration later settles as. Settlement moves
//! during a build; identity may not.

use std::cell::RefMut;
use std::collections::{BTreeMap, BTreeSet};

use marrow_syntax::TypeExpr;

use super::admission::{AdmissionDirectory, BindingSettlement, TypeDeclId};
use super::shape::{AliasRow, ArenaExhausted, ShapeArena, ShapeHead, ShapeId, UnsupportedShape};
use super::spelling::{CompilerSpellingId, CompilerSpellings, SpellingRefusal};
use super::{DeclarationRefusalId, Reserved, TypeParamIndex};
use crate::analysis::FileRef;
use crate::scalar::ScalarType;

/// The dedicated collection heads. They win their position outright: a type parameter
/// spelled `List` does not turn `List<T>` into an application of that parameter.
const LIST_HEAD: &str = "List";
const MAP_HEAD: &str = "Map";

/// Why an expression could not be normalized.
///
/// Neither arm is a statement about the program. A refusal the alphabet *does* carry —
/// an unknown name, a wrong collection arity — is a shape, not an error; these two are
/// the compiler running out of room and the parser handing over a leaf that semantic
/// processing is gated against ever seeing.
#[derive(Debug)]
pub(crate) enum InternRefusal {
    /// A shape, anchor, or child slot could not be appended.
    Arena,
    /// A fresh spelling row could not be minted.
    Spelling(SpellingRefusal),
}

impl From<ArenaExhausted> for InternRefusal {
    fn from(_: ArenaExhausted) -> Self {
        Self::Arena
    }
}

impl From<SpellingRefusal> for InternRefusal {
    fn from(refusal: SpellingRefusal) -> Self {
        Self::Spelling(refusal)
    }
}

/// What the enclosing declaration's type parameters are named, by position.
///
/// Empty for an expression written outside a template, which is the ordinary case and
/// costs nothing to carry.
#[derive(Clone, Copy, Default)]
pub(crate) struct ParamEnv<'p> {
    names: &'p [CompilerSpellingId],
}

impl<'p> ParamEnv<'p> {
    pub(crate) fn of(names: &'p [CompilerSpellingId]) -> Self {
        Self { names }
    }

    /// The position `text` names, or `None`. A repeated parameter name binds the
    /// first position, exactly as every other lookup over this list does.
    fn position(self, spellings: &CompilerSpellings<'_>, text: &str) -> Option<TypeParamIndex> {
        self.names
            .iter()
            .position(|name| spellings.matches(*name, text))
            .map(TypeParamIndex::from_position)
    }
}

/// The already-interned alias targets a name may stand for.
///
/// Interning an alias-using expression substitutes the alias's own shape rather than
/// re-walking its target, which is what keeps a chain of aliases one lookup deep at
/// every use instead of one traversal per hop.
pub(crate) type AliasRows = BTreeMap<String, AliasRow>;

/// The alias population, behind one owner for its two coupled halves: the names the
/// alias declarations won, and the interned row each name resolved to at the fill
/// point.
///
/// The halves answer one question — which names this project's aliases stand for,
/// and what each stands for — and after the fill they must agree exactly: a name
/// without a row would be answered "never written" where its ledger cause is owed,
/// and a row without a name would resolve a spelling the source lost. Held as two
/// separately writable collections they can drift one write at a time; this owner
/// pairs every install with the population law and every eviction with its name, so
/// the only writes that exist keep the two halves one fact.
pub(crate) struct AliasLedger {
    /// The names the alias declarations won, present from declaration on. Between
    /// declaration and the fill point this is the only populated half.
    declared: BTreeSet<String>,
    /// The interned rows: installed whole at the fill point, evicted beside their
    /// names by validation.
    rows: AliasRows,
}

/// The two alias populations stopped agreeing. Every production write is paired, so
/// this is a compiler coherence failure, not a property of the program.
#[derive(Debug)]
pub(crate) struct AliasPopulationsDisagree;

impl AliasLedger {
    /// The ledger over the names the alias build declared, with no rows yet.
    pub(crate) fn declared(names: BTreeSet<String>) -> Self {
        Self {
            declared: names,
            rows: AliasRows::new(),
        }
    }

    /// Whether `name` is a name an alias declaration won.
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.declared.contains(name)
    }

    /// The interned rows, for the normalization walk and the target projections.
    pub(crate) fn rows(&self) -> &AliasRows {
        &self.rows
    }

    /// Install the fill point's rows, refused unless the row keys and the declared
    /// names are exactly equal — the population law, checked in both directions at
    /// the one write that could break it.
    pub(crate) fn install(&mut self, rows: AliasRows) -> Result<(), AliasPopulationsDisagree> {
        if !self.declared.iter().eq(rows.keys()) {
            return Err(AliasPopulationsDisagree);
        }
        self.rows = rows;
        Ok(())
    }

    /// Evict a refused alias from both halves, so a use of its name reaches the
    /// declaration ledger and its own cause rather than resolving the target
    /// spelling the compiler refused.
    pub(crate) fn evict(&mut self, name: &str) {
        self.declared.remove(name);
        self.rows.remove(name);
    }

    /// The population law, for the check validation runs after its evictions.
    pub(crate) fn populations_agree(&self) -> bool {
        self.declared.iter().eq(self.rows.keys())
    }

    /// A paired fixture install, for tests that stage an alias without running the
    /// alias build.
    #[cfg(test)]
    pub(crate) fn fixture_install(&mut self, name: &str, row: AliasRow) {
        self.declared.insert(name.to_string());
        self.rows.insert(name.to_string(), row);
    }

    /// Remove one row and not its name — the one-sided write production cannot
    /// express, so the population law's falsification test can observe it refuse.
    #[cfg(test)]
    pub(crate) fn desync_for_falsification(&mut self, name: &str) {
        self.rows.remove(name);
    }
}

/// Everything normalizing one expression reads and writes.
///
/// The arena is held exclusively while the spelling table is shared: an anchor
/// append and a shape append are this walk's alone, while a spelling row is minted
/// through the table's own cell so that a pass holding the registry by shared
/// reference can normalize an annotation on first use.
pub(crate) struct Interner<'a, 'src> {
    pub(crate) arena: RefMut<'a, ShapeArena>,
    pub(crate) spellings: &'a CompilerSpellings<'src>,
    pub(crate) admission: &'a AdmissionDirectory,
    pub(crate) aliases: &'a AliasRows,
}

/// What a bare name classifies as: the alias table first, then the parameter
/// environment, then a scalar spelling, then a written declaration, then nothing.
///
/// One order for the appending walk and the plan walk, so a signature owner's
/// prepared classification and every other owner's direct interning cannot
/// disagree about what a name is.
enum BareClass {
    Alias(ShapeId),
    Param(TypeParamIndex),
    Scalar(ScalarType),
    Named(TypeDeclId),
    Unresolved,
}

fn bare_class(
    spellings: &CompilerSpellings<'_>,
    admission: &AdmissionDirectory,
    aliases: &AliasRows,
    text: &str,
    env: ParamEnv<'_>,
) -> BareClass {
    if let Some(row) = aliases.get(text) {
        return BareClass::Alias(row.shape);
    }
    if let Some(index) = env.position(spellings, text) {
        return BareClass::Param(index);
    }
    if let Some(scalar) = ScalarType::from_spelling(text) {
        return BareClass::Scalar(scalar);
    }
    if let Some(winner) = admission.winner_of(text) {
        return BareClass::Named(winner);
    }
    BareClass::Unresolved
}

/// Classify a name in head position: a reserved generic, then any written
/// declaration that claimed the name, then an in-scope type parameter, then
/// nothing. The written declaration is consulted before the parameter environment
/// because no production route consults that environment for a head.
fn head_class(
    spellings: &CompilerSpellings<'_>,
    admission: &AdmissionDirectory,
    head: &str,
    env: ParamEnv<'_>,
) -> ShapeHead {
    if let Some(reserved) = reserved_head(head) {
        return ShapeHead::Reserved(reserved);
    }
    if let Some(winner) = admission.winner_of(head) {
        return ShapeHead::Declared(winner);
    }
    if let Some(index) = env.position(spellings, head) {
        return ShapeHead::Param(index);
    }
    ShapeHead::Unresolved
}

impl Interner<'_, '_> {
    /// Normalize `ty`, written in `file`, under `env`.
    ///
    /// Children are interned before their parent, so a node never addresses a shape
    /// that does not exist yet and the arena stays acyclic by construction.
    pub(crate) fn intern(
        &mut self,
        ty: &TypeExpr,
        file: FileRef,
        env: ParamEnv<'_>,
    ) -> Result<ShapeId, InternRefusal> {
        match ty {
            TypeExpr::Name { text, .. } => self.bare_name(text, env),
            TypeExpr::Optional { inner, .. } => {
                let inner = self.intern(inner, file, env)?;
                Ok(self.arena.optional(inner)?)
            }
            TypeExpr::Apply {
                head,
                head_span,
                args,
                ..
            } => self.application(head, *head_span, args, file, env),
            TypeExpr::Identity(identity) => {
                let spelling = self.spellings.intern(file, identity.root_span)?;
                Ok(self.arena.unresolved_root(spelling)?)
            }
            // A parse-recovery leaf for a missing type annotation. Resolution runs
            // only on a `!has_errors` tree, so the alphabet carries no arm for one;
            // it interns as the absent name it stands in for, and the pass that
            // reaches the shape refuses it exactly as it refuses any other.
            TypeExpr::Incomplete { .. } => Ok(self.arena.unresolved_name()?),
        }
    }

    /// Append the shape a bare name classifies as.
    fn bare_name(&mut self, text: &str, env: ParamEnv<'_>) -> Result<ShapeId, InternRefusal> {
        Ok(
            match bare_class(self.spellings, self.admission, self.aliases, text, env) {
                BareClass::Alias(shape) => shape,
                BareClass::Param(index) => self.arena.param(index)?,
                BareClass::Scalar(scalar) => self.arena.scalar(scalar)?,
                BareClass::Named(winner) => self.arena.named(winner)?,
                BareClass::Unresolved => self.arena.unresolved_name()?,
            },
        )
    }

    /// Classify and intern an application.
    ///
    /// The dedicated collection heads are answered first and at their one admitted
    /// arity each; every other arity of the same head is the alphabet's refusal shape
    /// rather than an application of a head named `List`.
    fn application(
        &mut self,
        head: &str,
        head_span: marrow_syntax::SourceSpan,
        args: &[TypeExpr],
        file: FileRef,
        env: ParamEnv<'_>,
    ) -> Result<ShapeId, InternRefusal> {
        if head == LIST_HEAD {
            let [elem] = args else {
                return Ok(self.arena.unsupported(UnsupportedShape::ListArity)?);
            };
            let elem = self.intern(elem, file, env)?;
            return Ok(self.arena.list(elem)?);
        }
        if head == MAP_HEAD {
            let [key, value] = args else {
                return Ok(self.arena.unsupported(UnsupportedShape::MapArity)?);
            };
            let key = self.intern(key, file, env)?;
            let value = self.intern(value, file, env)?;
            return Ok(self.arena.map(key, value)?);
        }
        let classified = head_class(self.spellings, self.admission, head, env);
        let mut children = Vec::with_capacity(args.len());
        for arg in args {
            children.push(self.intern(arg, file, env)?);
        }
        let shape = self.arena.applied(classified, children)?;
        // The one arm whose bytes are neither in the node nor recoverable from an
        // occurrence's own span: the anchor's span covers the whole application, so
        // the head's spelling is interned and carried beside it. Interning is
        // table-wide and lookup-first, so a head that repeats reserved or already
        // interned content charges nothing.
        if matches!(classified, ShapeHead::Unresolved) {
            self.spellings.intern(file, head_span)?;
        }
        Ok(shape)
    }

    /// Execute a plan: replay its classified operations through the arena, so
    /// nothing is reclassified between preparation and the rows it pays for.
    ///
    /// The two spelling compounds a walk can carry — an identity's root — intern
    /// here, at the append they belong to, so a plan carries no minted id and a
    /// refused charge stops the commit exactly where an appending walk would have
    /// stopped. There is deliberately no head-spelling intern: this is the
    /// signature owners' walk, whose rows carry no occurrence anchor, and the
    /// unresolved head's spelling lives where its reader — an anchor's renderer —
    /// lives.
    pub(crate) fn commit(
        &mut self,
        plan: &ShapePlan,
        file: FileRef,
    ) -> Result<ShapeId, InternRefusal> {
        let mut stack: Vec<ShapeId> = Vec::new();
        for op in &plan.ops {
            let shape = match op {
                PlanOp::Existing(shape) => *shape,
                PlanOp::Scalar(scalar) => self.arena.scalar(*scalar)?,
                PlanOp::Named(winner) => self.arena.named(*winner)?,
                PlanOp::Param(index) => self.arena.param(*index)?,
                PlanOp::UnresolvedName => self.arena.unresolved_name()?,
                PlanOp::Unsupported(reason) => self.arena.unsupported(*reason)?,
                PlanOp::Root { root_span } => {
                    let spelling = self.spellings.intern(file, *root_span)?;
                    self.arena.unresolved_root(spelling)?
                }
                PlanOp::Optional => {
                    let inner = stack.pop().ok_or(InternRefusal::Arena)?;
                    self.arena.optional(inner)?
                }
                PlanOp::List => {
                    let elem = stack.pop().ok_or(InternRefusal::Arena)?;
                    self.arena.list(elem)?
                }
                PlanOp::Map => {
                    let value = stack.pop().ok_or(InternRefusal::Arena)?;
                    let key = stack.pop().ok_or(InternRefusal::Arena)?;
                    self.arena.map(key, value)?
                }
                PlanOp::Applied { head, arity } => {
                    let arity = *arity as usize;
                    if stack.len() < arity {
                        return Err(InternRefusal::Arena);
                    }
                    let children = stack.split_off(stack.len() - arity);
                    self.arena.applied(*head, children)?
                }
            };
            stack.push(shape);
        }
        match (stack.pop(), stack.is_empty()) {
            (Some(shape), true) => Ok(shape),
            // A plan that does not reduce to exactly one shape was not produced by
            // the planner; refusing is the arena disagreeing with itself.
            _ => Err(InternRefusal::Arena),
        }
    }
}

/// One planned arena operation, in the post-order the commit replays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PlanOp {
    /// A shape that already exists — an accepted alias's target. Mints nothing.
    Existing(ShapeId),
    Scalar(ScalarType),
    Named(TypeDeclId),
    Param(TypeParamIndex),
    UnresolvedName,
    /// `Id(^root)`: the root spelling interns at commit, before its node.
    Root {
        root_span: marrow_syntax::SourceSpan,
    },
    Unsupported(UnsupportedShape),
    /// Pops one committed child.
    Optional,
    /// Pops one committed element.
    List,
    /// Pops the committed key then value.
    Map,
    /// Pops `arity` committed children, in source order.
    Applied {
        head: ShapeHead,
        arity: u32,
    },
}

/// The walk's planned operation sequence, classification already fixed: committing
/// replays the appends and reclassifies nothing, and preparing appends nothing —
/// dedup stays the arena's own at commit, so replaying a plan twice is two lookups,
/// not two nodes.
#[derive(Debug)]
pub(crate) struct ShapePlan {
    ops: Vec<PlanOp>,
    /// Every declaration the walk classified, in CLASSIFICATION order: an
    /// application's head before its arguments, and arguments in source order.
    ///
    /// Separate from `ops`, which is the POSTORDER the commit replays — an applied
    /// node cannot be appended until its children exist, so `ops` necessarily holds
    /// a head after its arguments. Provenance read off that order reported a refused
    /// child before a refused head, which is the reverse of the order the resolver
    /// refuses in and the reverse of what the reader must fix first.
    named: Vec<TypeDeclId>,
}

impl ShapePlan {
    /// Every declaration this annotation names whose winner settled refused, in
    /// the walk's own order and each once — empty exactly when the annotation
    /// names no refused declaration.
    ///
    /// Provenance is deliberately not the diagnostic join, which is lossy in both
    /// directions where provenance need not be: two distinct refused declarations
    /// meet there as the genuine gap, and a gap absorbs a refused declaration
    /// entirely, so the fold answered `Unsupported` for annotations whose names
    /// the project had resolved and refused — and the shape that answer commits
    /// reaches unification, which reports a mismatch about text the source
    /// resolved to nothing.
    ///
    /// A refused declaration therefore carries its cause and no shape whatever
    /// else the annotation names. Nothing is lost by not deferring to a gap
    /// beside it: an unresolvable name reports at the annotation on its own
    /// account, and the mismatch the committed shape used to produce named
    /// neither the gap nor the refusal.
    pub(crate) fn refused_provenance(
        &self,
        admission: &AdmissionDirectory,
    ) -> Vec<DeclarationRefusalId> {
        let mut refused: Vec<DeclarationRefusalId> = Vec::new();
        for winner in &self.named {
            if let Some(BindingSettlement::Refused(id)) = admission.settlement_of(*winner)
                && !refused.contains(&id)
            {
                refused.push(id);
            }
        }
        refused
    }
}

/// The plan half of the signature owners' walk: the same classification the
/// appending walk uses, recorded instead of appended, so a declaration refuses
/// before its rows exist and commits without a second classification.
pub(crate) struct ShapePlanner<'a, 'src> {
    pub(crate) spellings: &'a CompilerSpellings<'src>,
    pub(crate) admission: &'a AdmissionDirectory,
    pub(crate) aliases: &'a AliasRows,
}

impl ShapePlanner<'_, '_> {
    /// Plan `ty` under `env`. Total: every expression classifies, exactly as the
    /// appending walk classifies it.
    pub(crate) fn plan(&self, ty: &TypeExpr, env: ParamEnv<'_>) -> ShapePlan {
        let mut plan = ShapePlan {
            ops: Vec::new(),
            named: Vec::new(),
        };
        self.walk(ty, env, &mut plan);
        plan
    }

    fn walk(&self, ty: &TypeExpr, env: ParamEnv<'_>, plan: &mut ShapePlan) {
        match ty {
            TypeExpr::Name { text, .. } => {
                let op = match bare_class(self.spellings, self.admission, self.aliases, text, env) {
                    BareClass::Alias(shape) => PlanOp::Existing(shape),
                    BareClass::Param(index) => PlanOp::Param(index),
                    BareClass::Scalar(scalar) => PlanOp::Scalar(scalar),
                    BareClass::Named(winner) => {
                        plan.named.push(winner);
                        PlanOp::Named(winner)
                    }
                    BareClass::Unresolved => PlanOp::UnresolvedName,
                };
                plan.ops.push(op);
            }
            TypeExpr::Optional { inner, .. } => {
                self.walk(inner, env, plan);
                plan.ops.push(PlanOp::Optional);
            }
            TypeExpr::Apply { head, args, .. } => self.application(head, args, env, plan),
            TypeExpr::Identity(identity) => plan.ops.push(PlanOp::Root {
                root_span: identity.root_span,
            }),
            TypeExpr::Incomplete { .. } => plan.ops.push(PlanOp::UnresolvedName),
        }
    }

    /// The collection heads keep their arity-before-children order, and a wrong
    /// arity plans the refusal shape without visiting an argument — the appending
    /// walk's own order, recorded.
    fn application(&self, head: &str, args: &[TypeExpr], env: ParamEnv<'_>, plan: &mut ShapePlan) {
        if head == LIST_HEAD {
            let [elem] = args else {
                plan.ops
                    .push(PlanOp::Unsupported(UnsupportedShape::ListArity));
                return;
            };
            self.walk(elem, env, plan);
            plan.ops.push(PlanOp::List);
            return;
        }
        if head == MAP_HEAD {
            let [key, value] = args else {
                plan.ops
                    .push(PlanOp::Unsupported(UnsupportedShape::MapArity));
                return;
            };
            self.walk(key, env, plan);
            self.walk(value, env, plan);
            plan.ops.push(PlanOp::Map);
            return;
        }
        let classified = head_class(self.spellings, self.admission, head, env);
        // The head is recorded BEFORE its arguments, which is the order the resolver
        // refuses in — head lookup and arity before children — and therefore the
        // order a reader must fix in. The op for it still lands after them, because
        // committing an applied node pops children that must already exist.
        if let ShapeHead::Declared(winner) = classified {
            plan.named.push(winner);
        }
        for arg in args {
            self.walk(arg, env, plan);
        }
        // The arity is the argument count the source wrote; committing pops
        // exactly what the walk above pushed. Domain: the parser's own nesting
        // and length bounds keep any written list far inside `u32`.
        plan.ops.push(PlanOp::Applied {
            head: classified,
            arity: args.len() as u32,
        });
    }
}

/// Which reserved toolchain generic a head names.
///
/// The reserved names cannot be redeclared, so this answer never competes with a
/// written declaration; it is placed first because the built-in owns the spelling.
fn reserved_head(head: &str) -> Option<Reserved> {
    match head {
        "Option" => Some(Reserved::Option),
        "Result" => Some(Reserved::Result),
        _ => None,
    }
}

#[cfg(test)]
#[path = "intern_tests.rs"]
mod intern_tests;
