//! The shape arena: one interned identity per normalized type expression, and the
//! occurrence anchors that say where each one was written.
//!
//! A type expression carries two facts that the parsed [`TypeExpr`](marrow_syntax::TypeExpr)
//! holds as one: *what the expression denotes* and *where a reader wrote it*. Those
//! facts have different lifetimes and different consumers. The denotation is shared —
//! two declarations that write the same normalized expression denote the same thing and
//! must compare equal without walking two trees — while the occurrence is unique to
//! its declaration and is what a diagnostic points at. Holding them together is what
//! forced every consumer to clone a whole expression to ask one question about its
//! leaf.
//!
//! This module splits them:
//!
//! - A [`Shape`] is the denotation, interned. Its key is its head arm and its
//!   children's [`ShapeId`]s and nothing else — no span, no file, no spelling — so
//!   two occurrences of one normalized expression intern to one node. Shapes form a
//!   directed acyclic arena addressed by dense one-based ids.
//! - An [`Anchor`] is one occurrence: the shape it instantiates, the file it was
//!   written in, the span it covers, and — only where the shape itself cannot carry
//!   the bytes — the interned spelling of the name at its head.
//!
//! **Identity is not a verdict.** A shape says what an expression normalizes to, not
//! whether the compiler admits it. A name the project never declares interns as
//! [`Shape::UnresolvedName`] and a wrong-arity collection as [`Shape::Unsupported`];
//! both are shapes, and the refusal that reports them is still owned by the pass that
//! reaches them. Interning a defective expression is what lets that pass point at the
//! occurrence rather than re-deciding what the syntax said.
//!
//! **Shape identity is time-invariant.** [`ShapeHead::Declared`] carries the
//! occurrence that won a name, whatever that declaration went on to settle as.
//! Settlement is a fact about a declaration and changes during a build; if it
//! participated in shape identity, the same text normalized before and after
//! acceptance would intern to two different nodes.

use std::collections::HashMap;
use std::num::NonZeroU32;

use super::admission::TypeDeclId;
use super::spelling::{CompilerSpellingId, SpanRow};
use super::{Reserved, TypeParamIndex};
use crate::analysis::FileRef;
use crate::scalar::ScalarType;

/// A handle onto one interned shape.
///
/// Compiler-only by construction: it is never an image id and never converts to one.
/// One-based so an absent shape costs no extra word anywhere a shape is optional.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) struct ShapeId(NonZeroU32);

/// Four bytes here and four in an `Option` position is what the accounting of record
/// prices; a wider handle would move every row that carries one.
const _: () = assert!(size_of::<ShapeId>() == 4);
const _: () = assert!(size_of::<Option<ShapeId>>() == 4);

impl ShapeId {
    /// The id addressing dense node `at`, or `None` when the offset leaves the
    /// domain. The offset is checked rather than assumed: an unchecked add would let
    /// a wrapped node alias another shape's identity.
    fn at(at: usize) -> Option<Self> {
        let at = u32::try_from(at).ok()?;
        NonZeroU32::new(at.checked_add(1)?).map(Self)
    }

    /// The dense node this id addresses.
    fn node(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

/// A handle onto one occurrence anchor.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) struct AnchorId(NonZeroU32);

const _: () = assert!(size_of::<AnchorId>() == 4);
const _: () = assert!(size_of::<Option<AnchorId>>() == 4);

impl AnchorId {
    fn at(at: usize) -> Option<Self> {
        let at = u32::try_from(at).ok()?;
        NonZeroU32::new(at.checked_add(1)?).map(Self)
    }

    fn row(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

/// What a type application applies.
///
/// The head is an identity, never a verdict: [`Self::Declared`] names the occurrence
/// that won the head's name whatever that declaration settles as, and
/// [`Self::Unresolved`] carries no payload at all because the bytes a reader wrote
/// live on the occurrence anchor rather than in the shared denotation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ShapeHead {
    /// A written declaration won this head's name.
    Declared(TypeDeclId),
    /// A reserved toolchain generic. The built-in wins the position even where the
    /// project writes a declaration of the same name.
    Reserved(Reserved),
    /// An in-scope type parameter of the enclosing template.
    Param(TypeParamIndex),
    /// Nothing this project writes answers the head's name.
    ///
    /// Payloadless deliberately. A bare unresolvable name and an application over
    /// the same spelling render distinct bytes, and the distinction is the *shape
    /// arm* — [`Shape::UnresolvedName`] against [`Shape::Applied`] — not a payload
    /// difference. The spelling itself is on the anchor, where the occurrence that
    /// needs it can reach it.
    Unresolved,
}

/// Why a well-formed collection application is outside the admitted alphabet.
///
/// Exactly the two arities the dedicated collection heads reject. A refusal that is
/// not one of these is not a shape at all: it is a typed refusal the interning caller
/// returns, because a node for it would be a node no consumer can do anything with.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum UnsupportedShape {
    /// `List` applied to other than one argument.
    ListArity,
    /// `Map` applied to other than two arguments.
    MapArity,
}

/// The dense range of one applied shape's children in the arena's child table.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ChildSpan {
    base: u32,
    len: u32,
}

/// One interned shape node.
///
/// `Applied` is arity-agnostic: the children are a slice, so an application written
/// with the wrong number of arguments for its head is still one node with that many
/// children. Arity is a question the resolver asks of the head's declaration, and
/// answering it here would make identity depend on a lookup.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Shape {
    /// A scalar spelling.
    Scalar(ScalarType),
    /// A bare name a written declaration won.
    Named(TypeDeclId),
    /// A bare name that is an in-scope type parameter.
    Param(TypeParamIndex),
    /// `T?`.
    Optional(ShapeId),
    /// `List<T>` at its one admitted arity.
    List(ShapeId),
    /// `Map<K, V>` at its one admitted arity.
    Map { key: ShapeId, value: ShapeId },
    /// `Head<Args...>`.
    Applied {
        head: ShapeHead,
        children: ChildSpan,
    },
    /// A bare name nothing this project writes answers.
    ///
    /// Payloadless: the anchor's span *is* the name, so a consumer that needs the
    /// bytes reads retained source at that span and mints nothing.
    UnresolvedName,
    /// `Id(^root)` over a root this pass cannot yet name.
    ///
    /// The root spelling is interned rather than left on the anchor because the
    /// anchor's span covers the whole identity annotation while the fact the shape
    /// carries is the root alone.
    UnresolvedRoot(CompilerSpellingId),
    /// A well-formed collection application at an arity the alphabet does not admit.
    Unsupported(UnsupportedShape),
}

/// The node coefficient the accounting of record prices. Every arm is a tag and at
/// most two four-byte handles or one eight-byte child span, so the widest arm sets a
/// sixteen-byte stride and no arm pays for another's payload.
const _: () = assert!(size_of::<Shape>() == 16);
const _: () = assert!(size_of::<ChildSpan>() == 8);

/// One written occurrence of a shape.
///
/// Sixteen bytes, with the span held by table row rather than inline: a `SourceSpan`
/// is 24 bytes on its own, so an anchor that embedded one would be 32 and every
/// occurrence in the project would pay the difference. The span table is shared with
/// the spelling rows, which already index it the same way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Anchor {
    shape: ShapeId,
    file: FileRef,
    /// The interned head spelling, for the one shape arm whose bytes are neither in
    /// the node nor recoverable from the anchor's own span: an application over an
    /// unresolved head, whose span covers the whole application rather than the head.
    spelling: Option<CompilerSpellingId>,
    span: SpanRow,
}

/// The coefficient the accounting of record prices. The span indirection is what buys
/// it: a `SourceSpan` inline would make this 32 and double the per-occurrence charge.
const _: () = assert!(size_of::<Anchor>() == 16);

impl Anchor {
    pub(crate) fn shape(self) -> ShapeId {
        self.shape
    }

    pub(crate) fn file(self) -> FileRef {
        self.file
    }

    pub(crate) fn span_row(self) -> SpanRow {
        self.span
    }

    pub(crate) fn spelling(self) -> Option<CompilerSpellingId> {
        self.spelling
    }
}

/// The intern key: a shape's head arm and its children, and nothing else.
///
/// Spelling-free by construction. Two occurrences of one normalized expression differ
/// in file, span, and the bytes their reader typed, and none of those may reach this
/// key — if they did, an arena would hold one node per occurrence and the identity it
/// exists to provide would not exist.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum InternKey {
    Scalar(ScalarType),
    Named(TypeDeclId),
    Param(TypeParamIndex),
    Optional(ShapeId),
    List(ShapeId),
    Map(ShapeId, ShapeId),
    Applied(ShapeHead, Vec<ShapeId>),
    UnresolvedName,
    UnresolvedRoot(CompilerSpellingId),
    Unsupported(UnsupportedShape),
}

/// The key is transient by construction: it lives for one intern call plus its index
/// entry, and its owned child vector is the only allocation the arena makes per
/// distinct application.
const _: () = assert!(size_of::<InternKey>() == 32);

/// Why a shape or an anchor could not be appended.
///
/// The domains are `u32`-wide and a project that exhausts one has already crossed the
/// generation bound many times over, so this is a compiler coherence failure rather
/// than a property of the program.
#[derive(Debug)]
pub(crate) struct ArenaExhausted;

/// The compilation's interned shapes and the occurrences that reference them.
#[derive(Default)]
pub(crate) struct ShapeArena {
    nodes: Vec<Shape>,
    children: Vec<ShapeId>,
    anchors: Vec<Anchor>,
    index: HashMap<InternKey, ShapeId>,
}

impl ShapeArena {
    /// The shape at `id`, or `None` when the id is not this arena's.
    pub(crate) fn shape(&self, id: ShapeId) -> Option<Shape> {
        self.nodes.get(id.node()).copied()
    }

    /// The children of `span`, in source order.
    pub(crate) fn children(&self, span: ChildSpan) -> &[ShapeId] {
        let base = span.base as usize;
        self.children
            .get(base..base + span.len as usize)
            .unwrap_or_default()
    }

    /// The anchor at `id`, or `None` when the id is not this arena's.
    pub(crate) fn anchor(&self, id: AnchorId) -> Option<Anchor> {
        self.anchors.get(id.row()).copied()
    }

    /// Intern `shape`, returning the existing node for content already held.
    ///
    /// The child slice is written before the node so a node always addresses children
    /// that exist. A repeat interning of an applied shape does not re-append its
    /// children: the key is compared first, so the child table grows once per distinct
    /// application rather than once per occurrence.
    fn intern(&mut self, key: InternKey) -> Result<ShapeId, ArenaExhausted> {
        if let Some(existing) = self.index.get(&key) {
            return Ok(*existing);
        }
        let shape = match &key {
            InternKey::Scalar(scalar) => Shape::Scalar(*scalar),
            InternKey::Named(decl) => Shape::Named(*decl),
            InternKey::Param(index) => Shape::Param(*index),
            InternKey::Optional(inner) => Shape::Optional(*inner),
            InternKey::List(elem) => Shape::List(*elem),
            InternKey::Map(key_shape, value) => Shape::Map {
                key: *key_shape,
                value: *value,
            },
            InternKey::Applied(head, children) => {
                let base = u32::try_from(self.children.len()).map_err(|_| ArenaExhausted)?;
                let len = u32::try_from(children.len()).map_err(|_| ArenaExhausted)?;
                self.children.extend_from_slice(children);
                Shape::Applied {
                    head: *head,
                    children: ChildSpan { base, len },
                }
            }
            InternKey::UnresolvedName => Shape::UnresolvedName,
            InternKey::UnresolvedRoot(spelling) => Shape::UnresolvedRoot(*spelling),
            InternKey::Unsupported(reason) => Shape::Unsupported(*reason),
        };
        let id = ShapeId::at(self.nodes.len()).ok_or(ArenaExhausted)?;
        self.nodes.push(shape);
        self.index.insert(key, id);
        Ok(id)
    }

    pub(crate) fn scalar(&mut self, scalar: ScalarType) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::Scalar(scalar))
    }

    pub(crate) fn named(&mut self, decl: TypeDeclId) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::Named(decl))
    }

    pub(crate) fn param(&mut self, index: TypeParamIndex) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::Param(index))
    }

    pub(crate) fn optional(&mut self, inner: ShapeId) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::Optional(inner))
    }

    pub(crate) fn list(&mut self, elem: ShapeId) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::List(elem))
    }

    pub(crate) fn map(&mut self, key: ShapeId, value: ShapeId) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::Map(key, value))
    }

    pub(crate) fn applied(
        &mut self,
        head: ShapeHead,
        children: Vec<ShapeId>,
    ) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::Applied(head, children))
    }

    pub(crate) fn unresolved_name(&mut self) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::UnresolvedName)
    }

    pub(crate) fn unresolved_root(
        &mut self,
        spelling: CompilerSpellingId,
    ) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::UnresolvedRoot(spelling))
    }

    pub(crate) fn unsupported(
        &mut self,
        reason: UnsupportedShape,
    ) -> Result<ShapeId, ArenaExhausted> {
        self.intern(InternKey::Unsupported(reason))
    }

    /// Append one occurrence of `shape`.
    ///
    /// Anchors are never deduplicated: two occurrences of one shape are two distinct
    /// facts about the program, and collapsing them would lose the very thing the
    /// stream exists to carry.
    pub(crate) fn anchor_at(
        &mut self,
        shape: ShapeId,
        file: FileRef,
        span: SpanRow,
        spelling: Option<CompilerSpellingId>,
    ) -> Result<AnchorId, ArenaExhausted> {
        let id = AnchorId::at(self.anchors.len()).ok_or(ArenaExhausted)?;
        self.anchors.push(Anchor {
            shape,
            file,
            spelling,
            span,
        });
        Ok(id)
    }
}

/// What an accepted alias resolves to, and where its terminal was written.
///
/// Both halves are kept because they answer different questions: the shape says what
/// the alias denotes, and the anchor says what the reader wrote at the end of the
/// chain — which is the text a diagnostic about the target must render, and which may
/// have been written in another declaration and another file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct AliasRow {
    pub(crate) shape: ShapeId,
    pub(crate) anchor: AnchorId,
}

const _: () = assert!(size_of::<AliasRow>() == 8);

#[cfg(test)]
#[path = "shape_tests.rs"]
mod shape_tests;
