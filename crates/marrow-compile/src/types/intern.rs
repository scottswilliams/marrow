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

use super::Reserved;
use super::TypeParamIndex;
use super::admission::AdmissionDirectory;
use super::shape::{AliasRow, ArenaExhausted, ShapeArena, ShapeHead, ShapeId, UnsupportedShape};
use super::spelling::{CompilerSpellingId, CompilerSpellings, SpellingRefusal};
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

    /// Classify a name written bare: the parameter environment first, then a scalar
    /// spelling, then a written declaration, then nothing.
    ///
    /// An alias name is answered by the shape its target already interned to, before
    /// any of those, because an alias denotes exactly its expansion.
    fn bare_name(&mut self, text: &str, env: ParamEnv<'_>) -> Result<ShapeId, InternRefusal> {
        if let Some(row) = self.aliases.get(text) {
            return Ok(row.shape);
        }
        if let Some(index) = env.position(self.spellings, text) {
            return Ok(self.arena.param(index)?);
        }
        if let Some(scalar) = ScalarType::from_spelling(text) {
            return Ok(self.arena.scalar(scalar)?);
        }
        if let Some(winner) = self.admission.winner_of(text) {
            return Ok(self.arena.named(winner)?);
        }
        Ok(self.arena.unresolved_name()?)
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
        let classified = self.head_of(head, env);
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

    /// Classify a name in head position: a reserved generic, then any written
    /// declaration that claimed the name, then an in-scope type parameter, then
    /// nothing.
    ///
    /// The written declaration is consulted before the parameter environment because
    /// no production route consults that environment for a head.
    fn head_of(&self, head: &str, env: ParamEnv<'_>) -> ShapeHead {
        if let Some(reserved) = reserved_head(head) {
            return ShapeHead::Reserved(reserved);
        }
        if let Some(winner) = self.admission.winner_of(head) {
            return ShapeHead::Declared(winner);
        }
        if let Some(index) = env.position(self.spellings, head) {
            return ShapeHead::Param(index);
        }
        ShapeHead::Unresolved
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
