//! The declaration-side row tables the durable build reads instead of syntax.
//!
//! Each table is taken once, before the first store is built, from the two owners a
//! durable declaration has: the declaration the parser wrote, and the fact the type
//! registry admitted for it. The build then reaches a declaration only through a row,
//! so a consumer cannot re-derive an answer this module already decided, and the two
//! owners disagreeing about one name is unrepresentable rather than reported.

use std::collections::BTreeMap;
use std::ops::Range;

use marrow_image::bounds;
use marrow_project::FileIdentity;
use marrow_syntax::{
    IndexDecl, KeyParam, ResourceDecl, ResourceMember, SourceSpan, StoreDecl, TypeExpr,
};

use crate::analysis::FileRef;
use crate::decl::{Binding, DeclarationIndexDrift};
use crate::types::{RecordInfo, TypeRegistry};

/// A typed handle to one admitted `resource` declaration, valid only in the
/// [`ResourceDirectory`] that minted it.
///
/// A row index rather than a narrowed ordinal: it addresses this compile's
/// declaration list and never reaches the wire.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ResourceDeclId(usize);

/// One `resource` declaration as the durable builder reads it: the declaration the
/// parser wrote, and the record the type registry admitted for it.
pub(super) struct ResourceRow<'a> {
    pub(super) decl: &'a ResourceDecl,
    pub(super) record: &'a RecordInfo,
    /// The file the resource declaration — and therefore every member type
    /// annotation this row's consumers normalize — was written in. A store's own
    /// file is a different answer: a store in one file may bind a resource declared
    /// in another, and normalizing a member annotation against the store's file
    /// would address bytes the reader never wrote there.
    pub(super) at: FileRef,
}

/// Every `resource` declaration the type registry admitted, addressed by
/// [`ResourceDeclId`] and looked up by written spelling.
///
/// This is the one join between a resource's two owners — the declaration the parser
/// wrote and the record the type registry admitted — and it is performed once, before
/// any store is built. Downstream a store reaches a record only *through* a row that
/// already holds the declaration it was built from, so the two owners disagreeing
/// about one name is unrepresentable rather than reported: that is what retires the
/// invariant a second, declaration-side lookup by name used to raise.
pub(super) struct ResourceDirectory<'a> {
    rows: Vec<ResourceRow<'a>>,
    by_spelling: BTreeMap<&'a str, ResourceDeclId>,
}

impl<'a> ResourceDirectory<'a> {
    pub(super) fn take(
        resources: &[(FileRef, FileIdentity, &'a ResourceDecl)],
        records: &'a TypeRegistry,
    ) -> Self {
        let mut rows = Vec::new();
        let mut by_spelling = BTreeMap::new();
        for (at, _, decl) in resources {
            let Some(record) = records.by_name(&decl.name) else {
                continue;
            };
            let id = ResourceDeclId(rows.len());
            rows.push(ResourceRow {
                decl,
                record,
                at: *at,
            });
            // A repeated resource name is refused by the declare pass, which keeps the
            // first declaration; answering the spelling with the first row is the same
            // choice, spelled once.
            by_spelling.entry(decl.name.as_str()).or_insert(id);
        }
        Self { rows, by_spelling }
    }

    fn lookup(&self, spelling: &str) -> Option<ResourceDeclId> {
        self.by_spelling.get(spelling).copied()
    }

    /// The row `id` addresses. `id` is minted only by [`Self::take`], from a length
    /// taken immediately before the matching push, so it addresses a row of this
    /// directory by construction.
    pub(super) fn row(&self, id: ResourceDeclId) -> &ResourceRow<'a> {
        &self.rows[id.0]
    }
}

/// One `store` declaration's resource binding, resolved before any store is built.
///
/// The row carries the written spelling beside the binding because every diagnostic
/// the binding produces renders that spelling: a row that held only the resolution
/// would send its consumer back to the declaration for the half it reports.
pub(super) struct StoreRow<'a> {
    pub(super) resource: &'a str,
    pub(super) binding: StoreResourceBinding,
    /// The root's managed indexes, taken from the declaration with the binding so the
    /// build reads no `index` syntax of its own.
    pub(super) indexes: IndexTable<'a>,
    /// The root's identity key tuple, taken with the same reading.
    pub(super) keys: KeyTable<'a>,
}

/// What a `store` declaration's written resource spelling binds to.
pub(super) enum StoreResourceBinding {
    /// The spelling names a `resource` declaration the type registry admitted.
    Accepted(ResourceDeclId),
    /// The spelling names a declaration this project refused, so the name is written
    /// but binds no admitted shape.
    ///
    /// The refusal's own handle is deliberately not carried. The durable build reports
    /// the refused and the absent case with the same row at the same span, so a handle
    /// here would be a retained cause no consumer can read — and the moment a steer to
    /// that cause is wanted, it is the `named_type` lookup below that mints it, one
    /// line from where this arm is decided.
    Refused,
    /// No admitted or refused declaration answers the spelling as a resource — it
    /// names nothing, or it names a declaration of another kind.
    Absent,
}

impl<'a> StoreRow<'a> {
    pub(super) fn resolve(
        directory: &ResourceDirectory<'a>,
        records: &TypeRegistry,
        store: &'a StoreDecl,
    ) -> Result<Self, DeclarationIndexDrift> {
        let resource = store.resource.as_str();
        let binding = match directory.lookup(resource) {
            Some(id) => StoreResourceBinding::Accepted(id),
            None => match records.named_type(resource)? {
                Binding::Refused(..) => StoreResourceBinding::Refused,
                Binding::Accepted(_) | Binding::Absent => StoreResourceBinding::Absent,
            },
        };
        Ok(Self {
            resource,
            binding,
            indexes: IndexTable::take(&store.indexes),
            keys: KeyTable::take(
                KeyOwner::Store {
                    root: &store.root.root,
                    span: store.root.span,
                },
                &store.root.keys,
            ),
        })
    }

    /// The Product this store is an occurrence of, for the census.
    pub(super) fn product_key(&self) -> ProductKey<'a> {
        match self.binding {
            StoreResourceBinding::Accepted(id) => ProductKey::Bound(id),
            StoreResourceBinding::Refused | StoreResourceBinding::Absent => {
                ProductKey::Unbound(self.resource)
            }
        }
    }
}

/// The Product a store declaration counts as an occurrence of.
///
/// A bound store counts under the resolved declaration it binds; an unbound one counts
/// under its written spelling, because that is all an unbound store has. Keying the
/// bound case on the resolved declaration is what the census's own retained note asked
/// for: distinct spellings cannot name one declaration, so the partition is the
/// Product's rather than the source text's, and it stays correct if resources ever stop
/// resolving project-globally.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ProductKey<'stores> {
    Bound(ResourceDeclId),
    Unbound(&'stores str),
}

/// One `index` declaration of a store root, as the durable build reads it: the name
/// every admission diagnostic renders, the uniqueness the suffix law turns on, the
/// declaration span the count and width caps report at, and the range of argument rows
/// this index projects.
pub(super) struct IndexRow<'a> {
    pub(super) name: &'a str,
    pub(super) unique: bool,
    pub(super) span: SourceSpan,
    args: Range<usize>,
}

/// How far one projection argument reaches.
///
/// A managed index projects the root's own leaves, so the only distinction the
/// admission rules draw over an argument's path is whether it stays at the top level
/// or reaches through a member. The row states that as the closed fact it is, rather
/// than leaving a segment count for each consumer to compare against one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IndexArgReach {
    /// A single-segment path: one of the root's identity keys or top-level fields.
    TopLevel,
    /// A dotted path of more than one segment, which no index may project.
    ThroughMember,
}

/// One projection argument of a managed index: the path spelling every diagnostic
/// about it renders, its own span, and how far it reaches.
///
/// The spelling is rendered once, here, from the parsed path segments. Every consumer
/// downstream compares and reports that one rendering instead of re-rendering the
/// path, which is what makes "the same component" one answer rather than one per
/// caller.
pub(super) struct IndexArgRow {
    pub(super) spelling: String,
    pub(super) span: SourceSpan,
    pub(super) reach: IndexArgReach,
}

/// One store root's managed indexes and their projection arguments, taken once from
/// the declaration before the root is built.
///
/// The two tables are one owner because an index without its arguments admits nothing:
/// every rule reads the index row and its argument rows together, and a range into a
/// single argument vector keeps that pairing a property of the table rather than of
/// each caller's bookkeeping.
pub(super) struct IndexTable<'a> {
    indexes: Vec<IndexRow<'a>>,
    args: Vec<IndexArgRow>,
}

impl<'a> IndexTable<'a> {
    pub(super) fn take(indexes: &'a [IndexDecl]) -> Self {
        let mut rows = Vec::with_capacity(indexes.len());
        let mut args = Vec::new();
        for index in indexes {
            let start = args.len();
            for arg in &index.args {
                args.push(IndexArgRow {
                    spelling: marrow_syntax::field_path_spelling(&arg.segments),
                    span: arg.span,
                    reach: if arg.segments.len() > 1 {
                        IndexArgReach::ThroughMember
                    } else {
                        IndexArgReach::TopLevel
                    },
                });
            }
            rows.push(IndexRow {
                name: &index.name,
                unique: index.unique,
                span: index.span,
                args: start..args.len(),
            });
        }
        Self {
            indexes: rows,
            args,
        }
    }

    pub(super) fn rows(&self) -> &[IndexRow<'a>] {
        &self.indexes
    }

    /// Each index row paired with the argument rows it projects, in declaration order.
    ///
    /// The pairing is the table's, not the caller's: an index row's argument range
    /// addresses this table's argument vector and nothing else, so handing out the two
    /// together is what keeps a row from ever being read against the wrong arguments.
    pub(super) fn entries(&self) -> impl Iterator<Item = (&IndexRow<'a>, &[IndexArgRow])> {
        self.indexes
            .iter()
            .map(|row| (row, &self.args[row.args.clone()]))
    }
}

/// Which declaration a durable key tuple belongs to: the anchor its columns hang
/// under, the span its width cap reports at, and the subject that cap names.
///
/// A root's key tuple and a branch's key tuple are the same shape enforced by the
/// same rules and anchored the same way, declared in two different places. Carrying
/// the difference as a closed owner is what lets the rules and the anchor join exist
/// once: the two sites used to spell the join `format!("{path}.{name}")` twice, in
/// two functions, and a divergence between them re-anchors committed durable identity
/// with no diagnostic anywhere.
pub(super) enum KeyOwner<'a> {
    /// A `store` root's key tuple, anchored at the root placement name.
    Store { root: &'a str, span: SourceSpan },
    /// A keyed `branch` placement's key tuple, anchored at the branch's member path.
    Member { path: &'a str, span: SourceSpan },
}

impl<'a> KeyOwner<'a> {
    /// The path every column of this tuple anchors under.
    fn anchor(&self) -> &'a str {
        match self {
            Self::Store { root, .. } => root,
            Self::Member { path, .. } => path,
        }
    }

    /// What the width-cap refusal calls this tuple.
    fn subject(&self) -> &'static str {
        match self {
            Self::Store { .. } => "a store root key tuple",
            Self::Member { .. } => "a branch key tuple",
        }
    }

    fn span(&self) -> SourceSpan {
        match self {
            Self::Store { span, .. } | Self::Member { span, .. } => *span,
        }
    }
}

/// One column of a durable key tuple: the name its ledger anchor ends with, and the
/// declared type its scalar is resolved from.
///
/// The column's position in [`KeyTable::rows`] is its declaration order, which is the
/// order the identity suffix law and the image key tuple both read.
pub(super) struct KeyRow<'a> {
    pub(super) name: &'a str,
    pub(super) name_span: SourceSpan,
    pub(super) ty: &'a TypeExpr,
}

/// One declaration's durable key tuple, taken once from the declaration.
pub(super) struct KeyTable<'a> {
    owner: KeyOwner<'a>,
    rows: Vec<KeyRow<'a>>,
}

impl<'a> KeyTable<'a> {
    pub(super) fn take(owner: KeyOwner<'a>, keys: &'a [KeyParam]) -> Self {
        let rows = keys
            .iter()
            .map(|key| KeyRow {
                name: &key.name,
                name_span: key.name_span,
                ty: &key.ty,
            })
            .collect();
        Self { owner, rows }
    }

    pub(super) fn rows(&self) -> &[KeyRow<'a>] {
        &self.rows
    }

    /// The span a refusal about this tuple as a whole reports at.
    pub(super) fn span(&self) -> SourceSpan {
        self.owner.span()
    }

    /// The width-cap refusal this tuple earns, or `None` when it fits.
    ///
    /// The cap is the image's fixed key-tuple width and applies to a root and a branch
    /// alike, so it is enforced here rather than once per declaring site.
    pub(super) fn over_wide(&self) -> Option<String> {
        (self.rows.len() > bounds::MAX_KEY_COLUMNS).then(|| {
            format!(
                "{} has {} columns; the fixed limit is {}",
                self.owner.subject(),
                self.rows.len(),
                bounds::MAX_KEY_COLUMNS
            )
        })
    }

    /// The first column repeating a name an earlier column already took, and the
    /// span to report it at.
    ///
    /// Two columns of one name join to one anchor in `identity_path`, so a repeat
    /// does not address a second column: it re-anchors durable identity onto the
    /// first. The tuple is refused before any anchor is assembled from it.
    pub(super) fn repeated_column(&self) -> Option<(SourceSpan, String)> {
        self.rows.iter().enumerate().find_map(|(index, row)| {
            self.rows[..index]
                .iter()
                .any(|prior| prior.name == row.name)
                .then(|| {
                    (
                        row.name_span,
                        format!(
                            "{} repeats the key column `{}`",
                            self.owner.subject(),
                            row.name
                        ),
                    )
                })
        })
    }

    /// The ledger anchor path of one column: the owner's anchor, then the column name.
    ///
    /// This is the only place a key column's anchor is assembled. The anchors it
    /// returns are the keys of the machine-written `.marrow/ids` ledger, so a second
    /// spelling of this join would silently re-anchor durable identity — which is why
    /// the join has one owner and `durable_identity_stability.rs` freezes its output.
    pub(super) fn identity_path(&self, row: &KeyRow<'a>) -> String {
        format!("{}.{}", self.owner.anchor(), row.name)
    }

    /// This tuple's columns as rows of the member namespace they share at their
    /// layer, so the namespace reads the columns through their owner rather than
    /// through a second reading of the declaration.
    fn namespace_rows(&self) -> impl Iterator<Item = LayerMemberRow<'a>> + '_ {
        self.rows.iter().map(|row| LayerMemberRow {
            name: row.name,
            name_span: row.name_span,
            kind: LayerMemberKind::KeyColumn,
        })
    }
}

/// Which reader owns the name collisions in one layer of a resource's member
/// namespace.
///
/// A layer's fields, `group`s, `branch`es and key columns share one namespace
/// (`docs/language/resources.md`), but two readers see that layer and neither sees
/// all of it: the type layer materializes the resource's value, so it reaches every
/// member except a keyed `branch`, and the durable walk is the only reader a branch
/// reaches at all. Naming the half that is the walk's own is what keeps every
/// collision refused exactly once — a walk that refused the whole layer would report
/// every top-level field collision a second time.
#[derive(Clone, Copy)]
pub(super) enum LayerNamespace {
    /// The resource's own members, whose record slots the type layer guards. Only a
    /// pair the materialized record never holds is the walk's: one naming a branch.
    RecordSlots,
    /// A top-level unkeyed `group`'s body, whose leaf ledger the type layer guards
    /// whole, keyed and unkeyed members alike.
    GroupLeaves,
    /// A layer at or below a keyed `branch`, which the materialized record never
    /// reads. Every collision in it is the walk's.
    Branch,
    /// A `store` root's key columns against the members of the resource it binds.
    /// Those members' collisions with each other belong to the layer that declares
    /// them, so only a pair naming one key column is this table's.
    RootKeys,
}

impl LayerNamespace {
    /// The namespace of the body of one member of this layer, keyed or not.
    pub(super) fn below(self, keyed: bool) -> Self {
        match (self, keyed) {
            (Self::RecordSlots, false) => Self::GroupLeaves,
            _ => Self::Branch,
        }
    }
}

/// What one row of a layer's namespace was declared as, which is what a later
/// declaration colliding with it is told.
#[derive(Clone, Copy, PartialEq)]
enum LayerMemberKind {
    /// A field or an unkeyed `group`: a slot of the materialized record.
    Member,
    /// A keyed `branch`: a durable-graph placement the materialized record omits.
    Branch,
    /// A key column of this layer's own header, or of the root bound to it.
    KeyColumn,
}

impl LayerMemberKind {
    /// What a collision calls a declaration of this kind.
    fn subject(self) -> &'static str {
        match self {
            Self::Member | Self::Branch => "a member",
            Self::KeyColumn => "a key column",
        }
    }
}

/// One name occupying a slot of one layer's member namespace.
struct LayerMemberRow<'a> {
    name: &'a str,
    name_span: SourceSpan,
    kind: LayerMemberKind,
}

/// One layer's member namespace, taken once in declaration order.
///
/// The layer is the unit because that is what the namespace is: a member addresses
/// its siblings by simple name, so two siblings of one name have no unambiguous
/// address, while the same name at two different layers addresses two paths.
pub(super) struct LayerTable<'a> {
    owner: &'a str,
    namespace: LayerNamespace,
    rows: Vec<LayerMemberRow<'a>>,
}

impl<'a> LayerTable<'a> {
    /// A resource's own layer, or the body of one `group` or keyed `branch`: the
    /// layer's own key columns are declared in its header, ahead of the members that
    /// share their namespace.
    pub(super) fn take(
        owner: &'a str,
        namespace: LayerNamespace,
        keys: Option<&KeyTable<'a>>,
        members: &'a [ResourceMember],
    ) -> Self {
        let columns: Vec<LayerMemberRow<'a>> = keys
            .into_iter()
            .flat_map(KeyTable::namespace_rows)
            .collect();
        Self {
            owner,
            namespace,
            rows: columns.into_iter().chain(member_rows(members)).collect(),
        }
    }

    /// A `store` root's layer: the resource's members are declared first, and the
    /// root's key columns join their namespace from the `store` line.
    pub(super) fn root(
        owner: &'a str,
        members: &'a [ResourceMember],
        keys: &'a KeyTable<'a>,
    ) -> Self {
        Self {
            owner,
            namespace: LayerNamespace::RootKeys,
            rows: member_rows(members).chain(keys.namespace_rows()).collect(),
        }
    }

    /// Whether a repeat of `repeat`'s kind over a declaration of `prior`'s kind is
    /// this reader's to refuse rather than the type layer's.
    fn owns(&self, prior: LayerMemberKind, repeat: LayerMemberKind) -> bool {
        let key_column = |kind| kind == LayerMemberKind::KeyColumn;
        match self.namespace {
            LayerNamespace::RecordSlots => {
                prior == LayerMemberKind::Branch || repeat == LayerMemberKind::Branch
            }
            LayerNamespace::GroupLeaves => false,
            // A tuple naming one column twice is refused by the tuple's own owner.
            LayerNamespace::Branch => !(key_column(prior) && key_column(repeat)),
            LayerNamespace::RootKeys => key_column(prior) != key_column(repeat),
        }
    }

    /// Every declaration in this layer that repeats a name an earlier one already
    /// took and that this reader owns, each at its own name.
    pub(super) fn repeats(&self) -> impl Iterator<Item = (SourceSpan, String)> {
        self.rows.iter().enumerate().filter_map(|(index, row)| {
            let prior = self.rows[..index]
                .iter()
                .find(|prior| prior.name == row.name && self.owns(prior.kind, row.kind))?;
            Some((
                row.name_span,
                format!(
                    "`{}` already declares {} `{}`",
                    self.owner,
                    prior.kind.subject(),
                    row.name
                ),
            ))
        })
    }
}

/// One layer's declared members in source order, a keyed `group` distinguished from
/// the slots the materialized record holds.
fn member_rows(members: &[ResourceMember]) -> impl Iterator<Item = LayerMemberRow<'_>> {
    members.iter().map(|member| match member {
        ResourceMember::Field(field) => LayerMemberRow {
            name: &field.name,
            name_span: field.name_span,
            kind: LayerMemberKind::Member,
        },
        ResourceMember::Group(group) => LayerMemberRow {
            name: &group.name,
            name_span: group.name_span,
            kind: if group.keys.is_empty() {
                LayerMemberKind::Member
            } else {
                LayerMemberKind::Branch
            },
        },
    })
}
