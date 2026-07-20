//! The project named-type registry: transparent aliases and the record type.
//!
//! This is the single owner of what a source type name denotes. A transparent
//! `alias Name = Type` denotes exactly its expansion — it mints no identity and
//! no constructor — so every annotation classification calls [`TypeRegistry::expand`]
//! before reading the spelling. A nominal `type Name: int in lo..hi` mints a
//! distinct type: the registry owns its identity — name, inclusive interval, and
//! `supports` capability set — while the image records only its base scalar, so
//! the interval is carried by the guard instructions the compiler emits, not by
//! an image type table. Two product kinds lower into image [`RecordTypeDef`]s,
//! the single canonical product-leaf order owner: the optional `resource` (a record
//! with required and sparse scalar, nominal, dense-struct, or closed-enum fields plus
//! materialized unkeyed groups) and any number of dense `struct` value types (every
//! field required, non-durable, constructible and read by value). Keyed resource
//! children belong to the durable graph rather than this record. Value types are built
//! declare-then-fill so a field may name any other value type regardless of order; the
//! sole nesting restriction is acyclicity.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};

use marrow_codes::Code;
use marrow_image::{
    CollectionTypeDef, EnumId, EnumTypeDef, FieldDef, ImageDraft, ImageType, RecordTypeDef, Scalar,
    TypeId, VariantDef,
};
use marrow_syntax::{
    AliasDecl, EnumDecl, EnumMember, Expression, GroupDecl, LiteralKind, NominalDecl, ResourceDecl,
    ResourceMember, SourceSpan, StructDecl, TypeExpr, UnaryOp, range_expr,
};

use crate::diag::SourceDiagnostic;
use crate::scalar::ScalarType;

/// The identity of a nominal type in [`TypeRegistry`] order, carried by the
/// lowered type so classification never re-reads the source spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NominalId(pub(crate) u16);

/// A concrete bare (non-optional) value type used as a `Option`/`Result` type
/// argument. Monomorphization keys an instantiation on the exact argument types,
/// so `Option[int]` and `Option[string]` are distinct instantiations, and
/// `Option[Option[int]]` nests through the [`GArg::Enum`] case. A resource record
/// is not a value type, so it is not a representable argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GArg {
    Scalar(ScalarType),
    Nominal(NominalId),
    Struct(TypeId),
    /// An unkeyed `group` namespace materialized as a nested sub-record value by its
    /// image record-type index. A group is a value unit — read, assigned, and copied
    /// whole — whose leaves carry their own required/sparse flags; unlike a
    /// [`Struct`](GArg::Struct) it is not a user-nameable value type and it admits
    /// sparse leaves. It shares the image [`RecordTypeDef`] representation, so it
    /// erases to [`ImageType::Record`] like a struct.
    Group(TypeId),
    Enum(EnumId),
    /// A finite collection value (`List<T>` / `Map<K, V>`) by its image COLLTYPES
    /// index. The element/key/value source types live in the registry's collection
    /// table (`CollSpec`), so a nested collection or a nominal element keeps its
    /// source identity even though the image erases a nominal element to `int`.
    Collection(u16),
    /// An abstract generic type parameter by its declaration index, present only
    /// during the once-checked template pass of a generic function. A monomorphized
    /// instantiation carries no `Param`: every parameter is substituted by its
    /// concrete argument first. `image()` returns a sentinel that only ever reaches
    /// the throwaway draft the template pass discards.
    Param(u16),
}

impl GArg {
    /// The image type this argument monomorphizes to as an enum payload leaf or a
    /// record field. A nominal erases to its base `int` (its interval is carried by
    /// guards, not the image), matching how a nominal is recorded everywhere else.
    pub(crate) fn image(self) -> ImageType {
        match self {
            GArg::Scalar(scalar) => ImageType::scalar(scalar.image()),
            GArg::Nominal(_) => ImageType::scalar(Scalar::Int),
            GArg::Struct(ty) | GArg::Group(ty) => ImageType::Record {
                idx: ty.index(),
                optional: false,
            },
            GArg::Enum(id) => ImageType::Enum {
                idx: id.index(),
                optional: false,
            },
            GArg::Collection(idx) => ImageType::Collection {
                idx,
                optional: false,
            },
            // A `Param` only exists inside the discarded template-check draft; the
            // sentinel keeps that throwaway image well-formed and is never encoded
            // or run. A real image carries the substituted concrete type instead.
            GArg::Param(_) => ImageType::scalar(Scalar::Int),
        }
    }

    /// Whether this argument is admitted as a `Map` key type: any scalar key type
    /// (`int`/`bool`/`string`/`bytes`/`date`/`instant`/`duration`) or a nominal int
    /// (which erases to `int`). Structs, enums, and collections are rejected as keys,
    /// mirroring the closed durable-key scalar family. Every current scalar is
    /// key-eligible, so this covers the whole `ScalarType` set.
    pub(crate) fn is_key_type(self) -> bool {
        match self {
            GArg::Scalar(_) | GArg::Nominal(_) => true,
            GArg::Struct(_)
            | GArg::Group(_)
            | GArg::Enum(_)
            | GArg::Collection(_)
            | GArg::Param(_) => false,
        }
    }

    /// Whether a concrete argument supports the given generic constraint, checked
    /// at every application of a constrained generic. The equality domain is every
    /// type the `==`/`!=` operator admits (scalar, nominal, enum); the order domain
    /// is every type the `<`/`>` operators admit (`int`/`text`/`bytes`/`date`/
    /// `instant`/`duration` and nominal int). A struct or collection supports
    /// neither; `bool` and an enum support equality but not order. `Param` never
    /// reaches a concrete revalidation.
    pub(crate) fn satisfies(self, constraint: TypeConstraint) -> bool {
        match constraint {
            TypeConstraint::Equality => {
                matches!(self, GArg::Scalar(_) | GArg::Nominal(_) | GArg::Enum(_))
            }
            TypeConstraint::Order => matches!(
                self,
                GArg::Scalar(
                    ScalarType::Int
                        | ScalarType::Text
                        | ScalarType::Bytes
                        | ScalarType::Date
                        | ScalarType::Instant
                        | ScalarType::Duration
                ) | GArg::Nominal(_)
            ),
        }
    }
}

/// The closed generic type-parameter constraint set, mirroring
/// [`marrow_syntax::TypeConstraint`] as a checker-owned fact. `Order` also licenses
/// equality (every orderable type compares for equality), so an order-constrained
/// parameter admits `==` as well as `<`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypeConstraint {
    Equality,
    Order,
}

impl TypeConstraint {
    pub(crate) fn from_syntax(constraint: marrow_syntax::TypeConstraint) -> Self {
        match constraint {
            marrow_syntax::TypeConstraint::Equality => TypeConstraint::Equality,
            marrow_syntax::TypeConstraint::Order => TypeConstraint::Order,
        }
    }

    /// Whether this constraint licenses `==`/`!=` over the parameter.
    pub(crate) fn admits_equality(self) -> bool {
        matches!(self, TypeConstraint::Equality | TypeConstraint::Order)
    }

    /// Whether this constraint licenses `<`/`<=`/`>`/`>=` over the parameter.
    pub(crate) fn admits_order(self) -> bool {
        matches!(self, TypeConstraint::Order)
    }

    pub(crate) fn spelling(self) -> &'static str {
        match self {
            TypeConstraint::Equality => "equality",
            TypeConstraint::Order => "order",
        }
    }
}

/// One concrete collection instantiation, keyed by the *source* element/key/value
/// types so `List[Age]` and `List[int]` stay distinct even though both erase to the
/// same image. The registry's collection table indexes these in the same order the
/// image COLLTYPES table records them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollSpec {
    List { elem: GArg },
    Map { key: GArg, value: GArg },
}

impl CollSpec {
    fn kind(self) -> CollectionKind {
        match self {
            Self::List { .. } => CollectionKind::List,
            Self::Map { .. } => CollectionKind::Map,
        }
    }

    fn definition(self) -> CollectionTypeDef {
        match self {
            Self::List { elem } => CollectionTypeDef::List { elem: elem.image() },
            Self::Map { key, value } => CollectionTypeDef::Map {
                key: key.image(),
                value: value.image(),
            },
        }
    }
}

/// The `none`/`some` and `ok`/`err` variant indices, fixed for every `Option` and
/// `Result` instantiation so construction, `match`, and `try` agree on the tag.
/// They follow from the declaration order of the reserved templates' variants.
pub(crate) const OPTION_NONE: u16 = 0;
pub(crate) const OPTION_SOME: u16 = 1;
pub(crate) const RESULT_OK: u16 = 0;
pub(crate) const RESULT_ERR: u16 = 1;

/// The maximum number of distinct generic instantiations (functions and value
/// types together) one program may mint. A well-typed program with an acyclic call
/// and containment graph produces a finite set; this bound (campaign law 9) fails a
/// divergent monomorphization — a generic that recurses into itself over an
/// ever-growing type — with a typed `check.instantiation_limit` before the
/// worklist allocates unboundedly, rather than looping.
pub(crate) const MAX_INSTANTIATIONS: usize = 4096;

/// The maximum nesting depth of generic type instantiation minting. A member of a
/// minted type may itself mint a type, recursing natively; this bound (at the
/// parser's type-nesting limit, so any finite source-shaped nesting fits) stops a
/// divergent chain — a generic type whose field grows the argument at every level —
/// before it can exhaust the native stack, reporting `check.instantiation_limit`.
pub(crate) const MINT_DEPTH_LIMIT: usize = 256;

/// Why resolution of a generic value type could not produce a usable type.
/// `Limit` is diagnosed once by the shared monomorphization owner; `Unsupported`
/// is contextualized by each declaration or lowering consumer at its current site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolveRefusal {
    Limit,
    Unsupported,
}

impl ResolveRefusal {
    /// Combine refusals for one provisional row. A terminal shared limit dominates
    /// a contextual unsupported use regardless of discovery or edge order.
    fn join(self, other: Self) -> Self {
        if matches!(self, Self::Limit) || matches!(other, Self::Limit) {
            Self::Limit
        } else {
            Self::Unsupported
        }
    }
}

/// A generic-resolution failure is either a source-semantic refusal or a compiler
/// coherence failure. Only the refusal arm may enter a rejected cache row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolveError {
    Refusal(ResolveRefusal),
    Invariant(GenericInvariant),
}

impl From<ResolveRefusal> for ResolveError {
    fn from(refusal: ResolveRefusal) -> Self {
        Self::Refusal(refusal)
    }
}

impl From<GenericInvariant> for ResolveError {
    fn from(invariant: GenericInvariant) -> Self {
        Self::Invariant(invariant)
    }
}

/// Whether a generic value-type template or instantiated body is product- or
/// sum-shaped. This remains compiler-private bookkeeping, not a source type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypeInstKind {
    Struct,
    Enum,
}

/// Which compiler-owned collection family participates in a cache/draft mismatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollectionKind {
    List,
    Map,
}

/// Why a proof-clone boundary could not produce an isolated coherent owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProofCloneError {
    UnstableFillState,
    LimitOwnerNotOpen,
}

/// A closed classification of malformed generic-cache bookkeeping. These cases are
/// compiler coherence failures and cannot be contextualized as source Unsupported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GenericCacheInvariant {
    ActiveBatchMissing,
    ActiveBatchRange,
    ActiveRowCardinality,
    ActiveRowKeyMismatch,
    ActiveFillStackNotEmpty,
    FailureIndexOutOfRange,
    DependentIndexOutOfRange,
    StableRowInActiveBatch,
    IncompleteRowWithoutRefusal,
    FillingReuseOutsideBatch,
    SettledRowMissing,
    SettledRowStillFilling,
    FillStackMismatch,
}

/// Detailed compiler-private causes that cross the build boundary only through the
/// redacted public `CompileInvariant` wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GenericInvariant {
    ProofClone(ProofCloneError),
    CacheState(GenericCacheInvariant),
    ReservedTemplateMissing(Reserved),
    TemplateKindMismatch {
        template: usize,
        expected: TypeInstKind,
        actual: TypeInstKind,
    },
    TypeBodyKindMismatch {
        id: TypeInstId,
        body: TypeInstKind,
    },
    ReadyBodyMissing(TypeInstId),
    ReadyEnumVariantMissing {
        id: EnumId,
        template: usize,
        variant: usize,
    },
    CollectionIndexMismatch {
        kind: CollectionKind,
        cache_index: usize,
        draft_index: usize,
    },
}

/// A row position already proven to be relative to the active fill batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FillOffset(usize);

/// One monotone refusal update waiting to traverse reverse dependency edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingRefusal {
    offset: FillOffset,
    refusal: ResolveRefusal,
}

/// Whether `name` is a reserved generic type name the user cannot redeclare. The
/// toolchain owns `Option`/`Result` (as generic enums) and `List`/`Map` (as
/// compiler collections).
pub(crate) fn is_reserved_type_name(name: &str) -> bool {
    matches!(name, "Option" | "Result" | "List" | "Map")
}

/// Which reserved toolchain generic a template is. `Option` and `Result` are
/// ordinary generic enums the toolchain registers through the same instantiation
/// machinery user generic enums use; only their names and constructor spellings
/// (`none`/`some`/`ok`/`err`, prefix `try`) are reserved, so the lowerer recovers
/// them from the minting template rather than a bespoke instantiation table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reserved {
    Option,
    Result,
}

/// One payload leaf of a generic enum template variant: its field name and the
/// type expression it carries (over the template's type parameters).
#[derive(Clone)]
struct TemplatePayload {
    name: String,
    ty: TypeExpr,
}

/// One variant of a generic enum template: its name and named payload fields.
#[derive(Clone)]
struct TemplateVariant {
    name: String,
    payload: Vec<TemplatePayload>,
}

type TemplateVariantPayload = (usize, Vec<(String, TypeExpr)>);
pub(crate) type ResolvedEnumVariants = Vec<(String, Vec<GArg>)>;

/// The member shape of a generic type template: a `struct`'s named fields or an
/// `enum`'s variants, each carried as a type expression over the template's type
/// parameters and substituted at instantiation.
#[derive(Clone)]
enum TemplateBody {
    Struct(Vec<(String, TypeExpr)>),
    Enum(Vec<TemplateVariant>),
}

impl TemplateBody {
    fn kind(&self) -> TypeInstKind {
        match self {
            Self::Struct(_) => TypeInstKind::Struct,
            Self::Enum(_) => TypeInstKind::Enum,
        }
    }
}

/// One generic value-type template: a `struct Name[T, ...]` or `enum Name[T, ...]`
/// (or a reserved toolchain generic), held for lazy monomorphization. A template
/// mints no image index of its own; each distinct `Name<Args>` application mints one
/// through the shared instantiation owner.
#[derive(Clone)]
struct TypeTemplate {
    name: String,
    file: String,
    name_span: SourceSpan,
    reserved: Option<Reserved>,
    type_params: Vec<(String, Option<TypeConstraint>)>,
    body: TemplateBody,
}

impl TypeTemplate {
    fn is_enum(&self) -> bool {
        matches!(self.body, TemplateBody::Enum(_))
    }
}

/// The resolved member shape of one minted type instantiation, read by the lowerer
/// for construction, `match`, field access, and cycle checking without re-resolving
/// the template.
#[derive(Clone)]
pub(crate) enum InstBody {
    Struct(Vec<(String, GArg)>),
    Enum(Vec<InstVariant>),
}

impl InstBody {
    fn kind(&self) -> TypeInstKind {
        match self {
            Self::Struct(_) => TypeInstKind::Struct,
            Self::Enum(_) => TypeInstKind::Enum,
        }
    }
}

/// One resolved variant of a minted enum instantiation: its name and the concrete
/// value types its payload fields carry, in declaration order.
#[derive(Clone)]
pub(crate) struct InstVariant {
    pub(crate) name: String,
    pub(crate) payload: Vec<(String, GArg)>,
}

/// The image index a minted type instantiation occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypeInstId {
    Record(TypeId),
    Enum(EnumId),
}

impl TypeInstId {
    fn kind(self) -> TypeInstKind {
        match self {
            Self::Record(_) => TypeInstKind::Struct,
            Self::Enum(_) => TypeInstKind::Enum,
        }
    }
}

/// A sortable active-batch key for a generic type row. Image IDs are insertion
/// ordered within their own record/enum tables; the variant keeps those domains
/// disjoint without searching the stable cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TypeInstKey {
    Record(u16),
    Enum(u16),
}

impl From<TypeInstId> for TypeInstKey {
    fn from(id: TypeInstId) -> Self {
        match id {
            TypeInstId::Record(ty) => Self::Record(ty.index()),
            TypeInstId::Enum(id) => Self::Enum(id.index()),
        }
    }
}

/// One minted generic type instantiation: which template and concrete arguments
/// produced it, the image index it occupies, and its resolved member shape.
#[derive(Clone)]
struct TypeInst {
    template: usize,
    args: Vec<GArg>,
    id: TypeInstId,
    state: TypeInstState,
    /// Provisional rows that semantically refer to this row during the active fill
    /// batch. Empty for every settled row.
    dependents: Vec<usize>,
}

/// A reserved type row is visible to recursive filling before its body is
/// committed, but semantic consumers can observe only `Ready` rows.
#[derive(Clone)]
enum TypeInstState {
    Filling { staged: Option<InstBody> },
    Ready(InstBody),
    Rejected(ResolveRefusal),
}

/// One minted generic function instantiation awaiting body lowering: its function
/// template index (into the lowerer's generic registry), concrete arguments, and
/// the reserved image function index.
#[derive(Clone)]
struct FnInst {
    template: usize,
    args: Vec<GArg>,
    func: u16,
}

/// The source location a type instantiation is minted from, threaded through
/// [`TypeRegistry::mint_type_instance`] so a mint-time rejection — a collection as
/// an enum payload leaf — points at the construction or annotation site rather than
/// the reserved `Option`/`Result` template, which carries no user span. `file` is
/// empty only for a synthetic mint with no source anchor.
#[derive(Clone, Copy)]
pub(crate) struct MintSite<'a> {
    pub(crate) file: &'a str,
    pub(crate) span: SourceSpan,
}

/// The lifecycle of the one terminal instantiation-limit diagnostic. The first
/// refusal owns its source location; taking it advances the owner to `Reported`, so
/// cached `Rejected(Limit)` rows replay without duplicating or relocating it.
#[derive(Default)]
enum LimitState {
    #[default]
    Open,
    Pending(SourceDiagnostic),
    Reported,
}

/// One owner-ordered transfer from an isolated generic proof pass: the optional
/// terminal limit first, followed by payload diagnostics gathered before it.
#[must_use = "generic diagnostics must be adopted or reported as one ordered outcome"]
pub(crate) struct GenericDiagnostics {
    limit: Option<SourceDiagnostic>,
    payloads: Vec<SourceDiagnostic>,
}

impl GenericDiagnostics {
    /// Consume this transfer in its canonical owner order.
    pub(crate) fn into_ordered(self) -> Vec<SourceDiagnostic> {
        let mut diagnostics =
            Vec::with_capacity(self.payloads.len() + usize::from(self.limit.is_some()));
        if let Some(limit) = self.limit {
            diagnostics.push(limit);
        }
        diagnostics.extend(self.payloads);
        diagnostics
    }
}

/// The single owner of generic instantiation identity across functions and value
/// types. Interior-mutable so a shared `&TypeRegistry` mints instances during field
/// resolution and body lowering. Type instantiations mint their image record/enum
/// eagerly (declare-then-fill, so a self-referential instantiation terminates and
/// the containment-cycle check rejects it); function instantiations reserve an image
/// index and enqueue their body for the driver to drain in mint order. The explicit
/// [`TypeRegistry::clone_for_generic_check`] boundary is the only supported way to
/// copy stable owner state into an isolated proof pass.
#[derive(Default)]
struct Monomorph {
    type_insts: Vec<TypeInst>,
    fn_base: u16,
    fn_insts: Vec<FnInst>,
    fn_queue: VecDeque<FnInst>,
    /// The first row appended by the active outermost synchronous fill. Settlement
    /// touches only this contiguous suffix, never the stable prefix.
    fill_batch_start: Option<usize>,
    /// Direct image-id lookup for rows in that active suffix. Cleared atomically at
    /// settlement, so semantic dependency discovery never scans the stable cache.
    fill_rows: BTreeMap<TypeInstKey, usize>,
    /// The active synchronous fill stack. Its length is the native recursion depth
    /// bounded by [`MINT_DEPTH_LIMIT`].
    fill_stack: Vec<usize>,
    fill_failures: Vec<(usize, ResolveRefusal)>,
    /// One owner for the shared type/function instantiation limit, kept separate
    /// from ordered collection-payload diagnostics.
    limit: LimitState,
    collection_payloads: Vec<SourceDiagnostic>,
}

/// The closed capability set a nominal declaration's `supports` list unlocks.
/// Each flag independently admits operators over the nominal (see the lowerer's
/// operator mapping); construction and `.checked` need no capability.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SupportSet {
    pub(crate) add: bool,
    pub(crate) subtract: bool,
    pub(crate) step: bool,
    pub(crate) scale: bool,
}

/// One nominal type: a distinct int-based type whose every value lies in the
/// inclusive interval `[lo, hi]`.
#[derive(Clone)]
pub(crate) struct NominalInfo {
    pub(crate) name: String,
    pub(crate) lo: i64,
    pub(crate) hi: i64,
    pub(crate) supports: SupportSet,
}

/// One resolved record field, in declaration order. A resource field is a scalar,
/// nominal scalar, dense struct, or closed enum (`Option`/`Result`/a user `enum`);
/// a struct field may additionally use a collection. Nesting is admitted behind the
/// value-graph acyclicity proof.
#[derive(Clone)]
pub(crate) struct FieldInfo {
    pub(crate) name: String,
    pub(crate) ty: GArg,
    pub(crate) required: bool,
}

/// One unkeyed `group` namespace of the resource, materialized as a nested
/// sub-record value. `type_id` is the group's image [`RecordTypeDef`] (a value
/// record, not a durable root); `fields` are the group's direct scalar/enum leaves
/// in declaration order, each carrying its own required/sparse flag. A group value
/// occupies one required slot in the containing record's materialized value.
#[derive(Clone)]
pub(crate) struct GroupInfo {
    pub(crate) name: String,
    pub(crate) type_id: TypeId,
    pub(crate) fields: Vec<FieldInfo>,
}

impl GroupInfo {
    pub(crate) fn field(&self, name: &str) -> Option<(u16, &FieldInfo)> {
        field_index(&self.fields, name)
    }
}

/// The project's single record type. `type_id` is the group-inclusive materialized
/// record: its top-level scalar/enum field slots followed by one slot per unkeyed group
/// (a nested group sub-record). The verifier ties the field slots to the durable member
/// tree's fields and each trailing group slot to a `Group` member, so one record type
/// serves both the durable graph and the storeless value model.
#[derive(Clone)]
pub(crate) struct RecordInfo {
    pub(crate) type_id: TypeId,
    pub(crate) name: String,
    pub(crate) fields: Vec<FieldInfo>,
    pub(crate) groups: Vec<GroupInfo>,
}

impl RecordInfo {
    pub(crate) fn field(&self, name: &str) -> Option<(u16, &FieldInfo)> {
        field_index(&self.fields, name)
    }

    /// The materialized-record slot of the unkeyed group named `name`, if any. Group
    /// slots follow the top-level fields in `type_id`, so the slot index is the field
    /// count plus the group's declaration ordinal.
    pub(crate) fn group(&self, name: &str) -> Option<(u16, &GroupInfo)> {
        self.groups
            .iter()
            .enumerate()
            .find(|(_, group)| group.name == name)
            .map(|(ordinal, group)| ((self.fields.len() + ordinal) as u16, group))
    }
}

/// One dense product type: a `struct` whose every field is present inline. It
/// shares the image [`RecordTypeDef`] representation with the resource record —
/// the single canonical product-leaf order owner — but is a distinct value type:
/// non-durable, constructed and read by value, every field required. A struct is
/// admitted as a parameter and a return type (carried as an `ImageType::Record`).
#[derive(Clone)]
pub(crate) struct StructInfo {
    pub(crate) type_id: TypeId,
    pub(crate) name: String,
    pub(crate) fields: Vec<FieldInfo>,
}

impl StructInfo {
    pub(crate) fn field(&self, name: &str) -> Option<(u16, &FieldInfo)> {
        field_index(&self.fields, name)
    }
}

/// One enum-variant payload leaf: a named scalar carried by that variant, in
/// declaration order. The name is used for named construction; the image records
/// only the scalar.
#[derive(Clone)]
pub(crate) struct EnumPayloadInfo {
    pub(crate) name: String,
    pub(crate) scalar: ScalarType,
}

/// One selectable enum variant: its member name and dense scalar payload.
#[derive(Clone)]
pub(crate) struct VariantInfo {
    pub(crate) name: String,
    pub(crate) payload: Vec<EnumPayloadInfo>,
}

/// One closed flat enum value type. It lowers to an image [`EnumTypeDef`]; its
/// distinct nominal identity lives here. Hierarchical categories are deferred, so
/// every variant is a selectable leaf.
#[derive(Clone)]
pub(crate) struct EnumInfo {
    pub(crate) enum_id: EnumId,
    pub(crate) name: String,
    pub(crate) variants: Vec<VariantInfo>,
}

impl EnumInfo {
    /// The index and info of the variant named `name` in declaration order.
    pub(crate) fn variant(&self, name: &str) -> Option<(u16, &VariantInfo)> {
        self.variants
            .iter()
            .enumerate()
            .find(|(_, variant)| variant.name == name)
            .map(|(index, variant)| (index as u16, variant))
    }
}

/// The index and info of the field named `name` in declaration order, shared by
/// the resource record and the dense struct so field lookup has one owner.
fn field_index<'f>(fields: &'f [FieldInfo], name: &str) -> Option<(u16, &'f FieldInfo)> {
    fields
        .iter()
        .enumerate()
        .find(|(_, field)| field.name == name)
        .map(|(index, field)| (index as u16, field))
}

/// The project named-type registry: the transparent aliases, the nominal int
/// types, the dense struct value types, and the durable-capable record types.
#[derive(Default)]
pub(crate) struct TypeRegistry {
    /// `alias name -> alias-free expanded target`. Cyclic aliases are reported
    /// at build and never enter this map.
    aliases: BTreeMap<String, TypeExpr>,
    nominals: Vec<NominalInfo>,
    structs: Vec<StructInfo>,
    enums: Vec<EnumInfo>,
    /// The project's `resource` record types, in source order. Each is a value
    /// record type; at most one backs a durable store this line. Names are unique
    /// (a duplicate is rejected at declare), so a name selects at most one.
    records: Vec<RecordInfo>,
    /// The generic value-type templates: the reserved toolchain generics
    /// (`Option`/`Result`) followed by the user `struct`/`enum` templates. Fixed
    /// after `build`; instantiations reference a template by index.
    type_templates: Vec<TypeTemplate>,
    generics: RefCell<Monomorph>,
    /// The concrete collection instantiations minted so far, in image COLLTYPES
    /// order. Interior-mutable so a shared `&TypeRegistry` can mint one on first use
    /// of a concrete `List`/`Map`, deduping by source element/key/value types.
    collections: RefCell<Vec<CollSpec>>,
    /// A coherence failure found while the declare/fill build still owned this
    /// registry mutably. The public build driver checks it before any consumer runs.
    build_invariant: Option<GenericInvariant>,
}

impl TypeRegistry {
    /// Validate the three representations that make one instantiated body usable:
    /// the template declaration, the reserved image-ID domain, and the resolved
    /// body shape. The image ID is checked against the body first because that is
    /// the direct safety boundary every semantic reader relies on.
    fn validate_inst_body(
        &self,
        template: usize,
        id: TypeInstId,
        body: &InstBody,
    ) -> Result<(), GenericInvariant> {
        let body_kind = body.kind();
        if id.kind() != body_kind {
            return Err(GenericInvariant::TypeBodyKindMismatch {
                id,
                body: body_kind,
            });
        }
        let template_kind = self.type_templates[template].body.kind();
        if template_kind != id.kind() {
            return Err(GenericInvariant::TemplateKindMismatch {
                template,
                expected: template_kind,
                actual: id.kind(),
            });
        }
        Ok(())
    }

    /// Return a semantic body only after the central template/ID/body law holds.
    /// Filling and Rejected rows deliberately remain unavailable; their immutable
    /// template/argument metadata is reserved for display spelling only.
    fn ready_inst_body<'a>(
        &self,
        inst: &'a TypeInst,
    ) -> Result<Option<&'a InstBody>, GenericInvariant> {
        let TypeInstState::Ready(body) = &inst.state else {
            return Ok(None);
        };
        self.validate_inst_body(inst.template, inst.id, body)?;
        Ok(Some(body))
    }

    /// The image enum index of the reserved `Option[inner]`, minting it on first use.
    pub(crate) fn instantiate_reserved_option(
        &self,
        draft: &mut ImageDraft,
        inner: GArg,
        site: MintSite<'_>,
    ) -> Result<EnumId, ResolveError> {
        let template = self.application_template("Option")?;
        match self.mint_type_instance(draft, template, &[inner], site) {
            Ok(TypeInstId::Enum(id)) => Ok(id),
            Ok(TypeInstId::Record(_)) => Err(ResolveError::Invariant(
                GenericInvariant::TemplateKindMismatch {
                    template,
                    expected: TypeInstKind::Enum,
                    actual: TypeInstKind::Struct,
                },
            )),
            Err(error) => Err(error),
        }
    }

    /// Select the compiler-owned template for one generic application. Reserved
    /// applications resolve by their reserved identity, never by a same-spelled
    /// user row, and both reserved templates are required to remain enums.
    pub(crate) fn application_template(&self, head: &str) -> Result<usize, ResolveError> {
        let reserved = match head {
            "Option" => Some(Reserved::Option),
            "Result" => Some(Reserved::Result),
            _ => None,
        };
        let template = if let Some(reserved) = reserved {
            self.type_templates
                .iter()
                .position(|template| template.reserved == Some(reserved))
                .ok_or(ResolveError::Invariant(
                    GenericInvariant::ReservedTemplateMissing(reserved),
                ))?
        } else {
            self.type_template_by_name(head)
                .ok_or(ResolveError::Refusal(ResolveRefusal::Unsupported))?
        };
        if reserved.is_some() {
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
        }
        Ok(template)
    }

    /// The template index of a reserved toolchain generic.
    #[cfg(test)]
    fn reserved_template(&self, reserved: Reserved) -> usize {
        match reserved {
            Reserved::Option => 0,
            Reserved::Result => 1,
        }
    }

    /// The template index of a generic value type named `head` (a reserved
    /// `Option`/`Result` or a user `struct`/`enum` template), if one exists.
    pub(crate) fn type_template_by_name(&self, head: &str) -> Option<usize> {
        self.type_templates
            .iter()
            .position(|template| template.name == head)
    }

    /// Whether a generic type template's head names an enum (versus a struct).
    pub(crate) fn template_is_enum(&self, template: usize) -> bool {
        self.type_templates[template].is_enum()
    }

    /// The declared type-parameter names and constraints of a generic type template.
    pub(crate) fn template_type_params(
        &self,
        template: usize,
    ) -> &[(String, Option<TypeConstraint>)] {
        &self.type_templates[template].type_params
    }

    /// The source name of a generic type template.
    pub(crate) fn template_name(&self, template: usize) -> &str {
        &self.type_templates[template].name
    }

    /// The declared field names and type expressions (over the template's type
    /// parameters) of a generic struct template, for construction inference. `None`
    /// if the template is an enum.
    pub(crate) fn template_struct_fields(
        &self,
        template: usize,
    ) -> Result<Vec<(String, TypeExpr)>, GenericInvariant> {
        match &self.type_templates[template].body {
            TemplateBody::Struct(fields) => Ok(fields.clone()),
            TemplateBody::Enum(_) => Err(GenericInvariant::TemplateKindMismatch {
                template,
                expected: TypeInstKind::Struct,
                actual: TypeInstKind::Enum,
            }),
        }
    }

    /// The declared payload field names and type expressions of one variant of a
    /// generic enum template, for construction inference. The returned ordinal binds
    /// the later Ready-body lookup to the exact template member selected here.
    /// `None` means an enum template has no such variant; a struct template is an
    /// exact kind invariant rather than an absent enum member.
    pub(crate) fn template_variant_payload(
        &self,
        template: usize,
        variant: &str,
    ) -> Result<Option<TemplateVariantPayload>, GenericInvariant> {
        match &self.type_templates[template].body {
            TemplateBody::Enum(variants) => Ok(variants
                .iter()
                .enumerate()
                .find(|(_, candidate)| candidate.name == variant)
                .map(|(index, candidate)| {
                    (
                        index,
                        candidate
                            .payload
                            .iter()
                            .map(|field| (field.name.clone(), field.ty.clone()))
                            .collect(),
                    )
                })),
            TemplateBody::Struct(_) => Err(GenericInvariant::TemplateKindMismatch {
                template,
                expected: TypeInstKind::Enum,
                actual: TypeInstKind::Struct,
            }),
        }
    }

    /// Resolve a type annotation to a bare value type (a [`GArg`]), monomorphizing
    /// any `Option`/`Result`/user generic application into `draft` on first use.
    /// `None` for an optional, the resource record, or a name not yet
    /// declared as a value type.
    pub(crate) fn resolve_garg(
        &self,
        draft: &mut ImageDraft,
        annotation: &TypeExpr,
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        self.resolve_garg_expanded(draft, &self.expand(annotation), &[], site)
    }

    /// Resolve a type expression under a substitution environment (`param name ->
    /// concrete argument`), used when a generic template body is monomorphized. The
    /// expression is already alias-expanded.
    fn resolve_garg_env(
        &self,
        draft: &mut ImageDraft,
        ty: &TypeExpr,
        subst: &[(String, GArg)],
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        self.resolve_garg_expanded(draft, &self.expand(ty), subst, site)
    }

    fn resolve_garg_expanded(
        &self,
        draft: &mut ImageDraft,
        ty: &TypeExpr,
        subst: &[(String, GArg)],
        site: MintSite<'_>,
    ) -> Result<GArg, ResolveError> {
        match ty {
            TypeExpr::Name { text, .. } => {
                if let Some((_, arg)) = subst.iter().find(|(name, _)| name == text) {
                    Ok(*arg)
                } else if let Some(scalar) = ScalarType::from_spelling(text) {
                    Ok(GArg::Scalar(scalar))
                } else if let Some((id, _)) = self.nominal_by_name(text) {
                    Ok(GArg::Nominal(id))
                } else if let Some(info) = self.struct_by_name(text) {
                    Ok(GArg::Struct(info.type_id))
                } else {
                    self.enum_by_name(text)
                        .map(|info| GArg::Enum(info.enum_id))
                        .ok_or(ResolveError::Refusal(ResolveRefusal::Unsupported))
                }
            }
            TypeExpr::Apply { head, args, .. } => match head.as_str() {
                "List" => {
                    let [elem] = args.as_slice() else {
                        return Err(ResolveError::Refusal(ResolveRefusal::Unsupported));
                    };
                    let elem =
                        self.resolve_garg_expanded(draft, &self.expand(elem), subst, site)?;
                    Ok(GArg::Collection(self.instantiate_list(draft, elem)?))
                }
                "Map" => {
                    let [key, value] = args.as_slice() else {
                        return Err(ResolveError::Refusal(ResolveRefusal::Unsupported));
                    };
                    let key = self.resolve_garg_expanded(draft, &self.expand(key), subst, site)?;
                    // A map key is drawn from the durable-key scalar family; a struct,
                    // enum, collection, or decimal key is not admitted.
                    if !key.is_key_type() {
                        return Err(ResolveError::Refusal(ResolveRefusal::Unsupported));
                    }
                    let value =
                        self.resolve_garg_expanded(draft, &self.expand(value), subst, site)?;
                    Ok(GArg::Collection(self.instantiate_map(draft, key, value)?))
                }
                _ => {
                    let template = self.application_template(head)?;
                    let mut resolved = Vec::with_capacity(args.len());
                    for arg in args {
                        resolved.push(self.resolve_garg_expanded(
                            draft,
                            &self.expand(arg),
                            subst,
                            site,
                        )?);
                    }
                    if resolved.len() != self.type_templates[template].type_params.len() {
                        return Err(ResolveError::Refusal(ResolveRefusal::Unsupported));
                    }
                    // Concrete constraint revalidation: every resolved argument (a
                    // `Param` only reaches here in the throwaway template-check draft)
                    // must support its parameter's constraint.
                    for ((_, constraint), arg) in self.type_templates[template]
                        .type_params
                        .iter()
                        .zip(&resolved)
                    {
                        if let Some(constraint) = constraint
                            && !matches!(arg, GArg::Param(_))
                            && !arg.satisfies(*constraint)
                        {
                            return Err(ResolveError::Refusal(ResolveRefusal::Unsupported));
                        }
                    }
                    self.mint_type_instance(draft, template, &resolved, site)
                        .map(|id| match id {
                            TypeInstId::Record(ty) => GArg::Struct(ty),
                            TypeInstId::Enum(id) => GArg::Enum(id),
                        })
                }
            },
            _ => Err(ResolveError::Refusal(ResolveRefusal::Unsupported)),
        }
    }

    /// Mint (or reuse) the instantiation of a generic type template at concrete
    /// arguments, returning its image index. Declare-then-fill reserves the record or
    /// enum and a provisional cache row before resolving members, so recursive lookup
    /// can reuse its identity without exposing a semantic body. The outermost fill
    /// settles every provisional row to `Ready` or `Rejected` through the recorded
    /// dependency graph; the containment-cycle check then rejects a real value cycle.
    /// A shared bound or depth refusal returns `Err(Limit)` and records the one owned
    /// `check.instantiation_limit` diagnostic.
    pub(crate) fn mint_type_instance(
        &self,
        draft: &mut ImageDraft,
        template: usize,
        args: &[GArg],
        site: MintSite<'_>,
    ) -> Result<TypeInstId, ResolveError> {
        let existing = self
            .generics
            .borrow()
            .type_insts
            .iter()
            .position(|inst| inst.template == template && inst.args == args);
        if let Some(index) = existing {
            let mut generics = self.generics.borrow_mut();
            let id = generics.type_insts[index].id;
            match &generics.type_insts[index].state {
                TypeInstState::Ready(_) => {
                    self.ready_inst_body(&generics.type_insts[index])?;
                    return Ok(id);
                }
                TypeInstState::Rejected(refusal) => {
                    return Err(ResolveError::Refusal(*refusal));
                }
                TypeInstState::Filling { .. } => {}
            }
            let Some(start) = generics.fill_batch_start else {
                return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                    GenericCacheInvariant::FillingReuseOutsideBatch,
                )));
            };
            let Some(&dependent) = generics.fill_stack.last() else {
                return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                    GenericCacheInvariant::FillingReuseOutsideBatch,
                )));
            };
            let valid = index >= start
                && index < generics.type_insts.len()
                && dependent >= start
                && dependent < generics.type_insts.len()
                && generics.fill_rows.get(&TypeInstKey::from(id)) == Some(&index)
                && matches!(
                    generics.type_insts[dependent].state,
                    TypeInstState::Filling { .. }
                )
                && generics
                    .fill_rows
                    .get(&TypeInstKey::from(generics.type_insts[dependent].id))
                    == Some(&dependent);
            if !valid {
                return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                    GenericCacheInvariant::FillingReuseOutsideBatch,
                )));
            }
            if dependent != index {
                generics.type_insts[index].dependents.push(dependent);
            }
            return Ok(id);
        }
        {
            let generics = self.generics.borrow();
            let over_count =
                generics.type_insts.len() + generics.fn_insts.len() >= MAX_INSTANTIATIONS;
            let over_depth = generics.fill_stack.len() >= MINT_DEPTH_LIMIT;
            if over_count || over_depth {
                drop(generics);
                let fallback = &self.type_templates[template];
                let site = if site.file.is_empty() {
                    MintSite {
                        file: &fallback.file,
                        span: fallback.name_span,
                    }
                } else {
                    site
                };
                self.record_limit(
                    site,
                    "a generic type likely nests inside itself over an ever-growing type",
                );
                return Err(ResolveError::Refusal(ResolveRefusal::Limit));
            }
        }
        // Reserve the image index and a provisional cache row before filling, so a
        // member that names this same instantiation finds its identity and the fill
        // terminates without making an unfinished body semantically readable.
        let name_id = draft.intern_string(&self.type_templates[template].name);
        let id = if self.type_templates[template].is_enum() {
            let enum_id = draft.add_enum_type(EnumTypeDef {
                name: name_id,
                variants: Vec::new(),
            });
            TypeInstId::Enum(enum_id)
        } else {
            let type_id = draft.add_record_type(RecordTypeDef {
                name: name_id,
                fields: Vec::new(),
            });
            TypeInstId::Record(type_id)
        };
        let inst_index = {
            let mut generics = self.generics.borrow_mut();
            let index = generics.type_insts.len();
            if generics.fill_stack.is_empty() && generics.fill_batch_start.is_none() {
                generics.fill_batch_start = Some(index);
            }
            generics.type_insts.push(TypeInst {
                template,
                args: args.to_vec(),
                id,
                state: TypeInstState::Filling { staged: None },
                dependents: Vec::new(),
            });
            generics.fill_rows.insert(id.into(), index);
            index
        };
        self.record_active_dependency(inst_index);
        self.record_semantic_dependencies(inst_index, args.iter().copied());
        // Fill the reserved members. A member may recursively mint further
        // instantiations; the fill-stack length bounds that native recursion so a
        // divergent chain (an ever-growing argument) trips the limit before it can
        // overflow the stack, while any finite nesting (source nesting is itself
        // depth-bounded) completes.
        {
            let mut generics = self.generics.borrow_mut();
            generics.fill_stack.push(inst_index);
        }
        let filled = self.fill_type_body(draft, template, id, args, site);
        let outermost = self.finish_fill_stack(inst_index)?;
        let immediate_refusal = match filled {
            Ok(body) => {
                self.record_inst_body_dependencies(inst_index, &body);
                self.generics.borrow_mut().type_insts[inst_index].state =
                    TypeInstState::Filling { staged: Some(body) };
                None
            }
            Err(ResolveError::Refusal(refusal)) => {
                self.generics
                    .borrow_mut()
                    .fill_failures
                    .push((inst_index, refusal));
                Some(refusal)
            }
            Err(ResolveError::Invariant(invariant)) => {
                return Err(ResolveError::Invariant(invariant));
            }
        };
        if outermost {
            self.settle_fill_batch()?;
            return self.settled_type_result(inst_index, id);
        }
        match immediate_refusal {
            Some(refusal) => Err(ResolveError::Refusal(refusal)),
            None => Ok(id),
        }
    }

    /// Close one native fill frame. A mismatch is observed without consuming the
    /// actual top frame so the first cache invariant preserves all hostile state.
    fn finish_fill_stack(&self, inst_index: usize) -> Result<bool, ResolveError> {
        let mut generics = self.generics.borrow_mut();
        if generics.fill_stack.last() != Some(&inst_index) {
            return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::FillStackMismatch,
            )));
        }
        generics.fill_stack.pop();
        Ok(generics.fill_stack.is_empty())
    }

    /// Resolve a reserved type instantiation's members under its argument
    /// substitution, writing the image record/enum fields and returning the resolved
    /// body. A member refusal returns its typed `Unsupported` or `Limit` variant for
    /// outermost dependency settlement.
    fn fill_type_body(
        &self,
        draft: &mut ImageDraft,
        template: usize,
        id: TypeInstId,
        args: &[GArg],
        site: MintSite<'_>,
    ) -> Result<InstBody, ResolveError> {
        let body_kind = self.type_templates[template].body.kind();
        if id.kind() != body_kind {
            return Err(ResolveError::Invariant(
                GenericInvariant::TypeBodyKindMismatch {
                    id,
                    body: body_kind,
                },
            ));
        }
        let subst: Vec<(String, GArg)> = self.type_templates[template]
            .type_params
            .iter()
            .map(|(name, _)| name.clone())
            .zip(args.iter().copied())
            .collect();
        let body = self.type_templates[template].body.clone();
        Ok(match body {
            TemplateBody::Struct(fields) => {
                let mut resolved = Vec::with_capacity(fields.len());
                let mut defs = Vec::with_capacity(fields.len());
                for (fname, fty) in &fields {
                    let arg = self.resolve_garg_env(draft, fty, &subst, site)?;
                    defs.push(FieldDef {
                        name: draft.intern_string(fname),
                        ty: arg.image(),
                        required: true,
                    });
                    resolved.push((fname.clone(), arg));
                }
                let TypeInstId::Record(ty) = id else {
                    return Err(ResolveError::Invariant(
                        GenericInvariant::TypeBodyKindMismatch {
                            id,
                            body: TypeInstKind::Struct,
                        },
                    ));
                };
                draft.set_record_fields(ty, defs);
                InstBody::Struct(resolved)
            }
            TemplateBody::Enum(variants) => {
                let enum_name = &self.type_templates[template].name;
                let mut reported = false;
                let mut resolved = Vec::with_capacity(variants.len());
                let mut defs = Vec::with_capacity(variants.len());
                for variant in &variants {
                    let mut payload = Vec::with_capacity(variant.payload.len());
                    let mut leaves = Vec::with_capacity(variant.payload.len());
                    for field in &variant.payload {
                        let arg = self.resolve_garg_env(draft, &field.ty, &subst, site)?;
                        // The image admits a bare scalar, record, or enum as an enum
                        // payload leaf; a collection is not a payload type. Reject at the
                        // mint so a checker-clean program can never emit an image the
                        // verifier rejects at the Table phase.
                        if let GArg::Collection(coll) = arg
                            && !reported
                        {
                            self.record_collection_payload_rejection(
                                site,
                                enum_name,
                                &variant.name,
                                coll,
                            );
                            reported = true;
                        }
                        leaves.push(arg.image());
                        payload.push((field.name.clone(), arg));
                    }
                    defs.push(VariantDef {
                        name: draft.intern_string(&variant.name),
                        category: false,
                        payload: leaves,
                    });
                    resolved.push(InstVariant {
                        name: variant.name.clone(),
                        payload,
                    });
                }
                let TypeInstId::Enum(enum_id) = id else {
                    return Err(ResolveError::Invariant(
                        GenericInvariant::TypeBodyKindMismatch {
                            id,
                            body: TypeInstKind::Enum,
                        },
                    ));
                };
                draft.set_enum_variants(enum_id, defs);
                InstBody::Enum(resolved)
            }
        })
    }

    fn record_active_dependency(&self, dependency: usize) {
        let mut generics = self.generics.borrow_mut();
        let Some(&dependent) = generics.fill_stack.last() else {
            return;
        };
        let dependency_is_provisional = generics
            .type_insts
            .get(dependency)
            .is_some_and(|inst| matches!(inst.state, TypeInstState::Filling { .. }));
        if dependent == dependency || !dependency_is_provisional {
            return;
        }
        if let Some(inst) = generics.type_insts.get_mut(dependency) {
            inst.dependents.push(dependent);
        }
    }

    fn record_semantic_dependencies(&self, dependent: usize, args: impl IntoIterator<Item = GArg>) {
        let mut pending: Vec<GArg> = args.into_iter().collect();
        let mut dependency_ids = Vec::new();
        while let Some(arg) = pending.pop() {
            match arg {
                GArg::Struct(ty) => dependency_ids.push(TypeInstId::Record(ty)),
                GArg::Enum(id) => dependency_ids.push(TypeInstId::Enum(id)),
                GArg::Collection(index) => match self.collection_spec(index) {
                    CollSpec::List { elem } => pending.push(elem),
                    CollSpec::Map { key, value } => {
                        pending.push(key);
                        pending.push(value);
                    }
                },
                GArg::Scalar(_) | GArg::Nominal(_) | GArg::Group(_) | GArg::Param(_) => {}
            }
        }
        let mut generics = self.generics.borrow_mut();
        for dependency_id in dependency_ids {
            let Some(&dependency) = generics.fill_rows.get(&dependency_id.into()) else {
                continue;
            };
            let dependency_is_provisional = generics
                .type_insts
                .get(dependency)
                .is_some_and(|inst| matches!(inst.state, TypeInstState::Filling { .. }));
            if dependent != dependency && dependency_is_provisional {
                generics.type_insts[dependency].dependents.push(dependent);
            }
        }
    }

    fn record_inst_body_dependencies(&self, dependent: usize, body: &InstBody) {
        let args: Vec<GArg> = match body {
            InstBody::Struct(fields) => fields.iter().map(|(_, arg)| *arg).collect(),
            InstBody::Enum(variants) => variants
                .iter()
                .flat_map(|variant| variant.payload.iter().map(|(_, arg)| *arg))
                .collect(),
        };
        self.record_semantic_dependencies(dependent, args);
    }

    fn strengthen_refusal(
        refusals: &mut [Option<ResolveRefusal>],
        offset: FillOffset,
        incoming: ResolveRefusal,
    ) -> Option<ResolveRefusal> {
        let slot = &mut refusals[offset.0];
        let joined = slot.map_or(incoming, |current| current.join(incoming));
        if *slot == Some(joined) {
            None
        } else {
            *slot = Some(joined);
            Some(joined)
        }
    }

    /// Publish one prevalidated staged body. The helper remains typed even though
    /// settlement validates the complete plan first, so a hostile internal caller
    /// cannot silently leave a row provisional or publish an incoherent body.
    fn commit_ready_state(&self, inst: &mut TypeInst) -> Result<(), ResolveError> {
        let TypeInstState::Filling { staged } = &inst.state else {
            return Err(GenericInvariant::CacheState(
                GenericCacheInvariant::StableRowInActiveBatch,
            )
            .into());
        };
        let Some(body) = staged.as_ref() else {
            return Err(GenericInvariant::CacheState(
                GenericCacheInvariant::IncompleteRowWithoutRefusal,
            )
            .into());
        };
        self.validate_inst_body(inst.template, inst.id, body)?;

        let body = match &mut inst.state {
            TypeInstState::Filling { staged } => staged.take().ok_or({
                ResolveError::Invariant(GenericInvariant::CacheState(
                    GenericCacheInvariant::IncompleteRowWithoutRefusal,
                ))
            })?,
            TypeInstState::Ready(_) | TypeInstState::Rejected(_) => {
                return Err(GenericInvariant::CacheState(
                    GenericCacheInvariant::StableRowInActiveBatch,
                )
                .into());
            }
        };
        inst.state = TypeInstState::Ready(body);
        Ok(())
    }

    fn settle_fill_batch(&self) -> Result<(), ResolveError> {
        let mut generics = self.generics.borrow_mut();
        let Some(start) = generics.fill_batch_start else {
            return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::ActiveBatchMissing,
            )));
        };
        let end = generics.type_insts.len();
        let Some(active_len) = end.checked_sub(start) else {
            return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::ActiveBatchRange,
            )));
        };
        if !generics.fill_stack.is_empty() {
            return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::ActiveFillStackNotEmpty,
            )));
        }
        if generics.fill_rows.len() != active_len {
            return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::ActiveRowCardinality,
            )));
        }
        if !generics.fill_rows.iter().all(|(key, index)| {
            (*index >= start)
                && (*index < end)
                && generics
                    .type_insts
                    .get(*index)
                    .is_some_and(|inst| TypeInstKey::from(inst.id) == *key)
        }) {
            return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::ActiveRowKeyMismatch,
            )));
        }
        if generics
            .fill_failures
            .iter()
            .any(|(index, _)| *index < start || *index >= end)
        {
            return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::FailureIndexOutOfRange,
            )));
        }

        let mut refusals = vec![None; active_len];
        let mut pending = VecDeque::new();
        for &(index, refusal) in &generics.fill_failures {
            let offset = FillOffset(index - start);
            if let Some(refusal) = Self::strengthen_refusal(&mut refusals, offset, refusal) {
                pending.push_back(PendingRefusal { offset, refusal });
            }
        }
        for (offset, inst) in generics.type_insts[start..].iter().enumerate() {
            let TypeInstState::Filling { staged } = &inst.state else {
                return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                    GenericCacheInvariant::StableRowInActiveBatch,
                )));
            };
            if inst
                .dependents
                .iter()
                .any(|dependent| *dependent < start || *dependent >= end)
            {
                return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                    GenericCacheInvariant::DependentIndexOutOfRange,
                )));
            }
            if staged.is_none() && refusals[offset].is_none() {
                return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                    GenericCacheInvariant::IncompleteRowWithoutRefusal,
                )));
            }
        }

        while let Some(work) = pending.pop_front() {
            // An earlier weaker update may still be queued after this row has joined
            // a stronger refusal. Only the current lattice value traverses edges.
            if refusals[work.offset.0] != Some(work.refusal) {
                continue;
            }
            for &dependent in &generics.type_insts[start + work.offset.0].dependents {
                let offset = FillOffset(dependent - start);
                if let Some(refusal) = Self::strengthen_refusal(&mut refusals, offset, work.refusal)
                {
                    pending.push_back(PendingRefusal { offset, refusal });
                }
            }
        }

        // Validate the complete commit plan before moving any body.
        for (offset, inst) in generics.type_insts[start..].iter().enumerate() {
            let TypeInstState::Filling { staged } = &inst.state else {
                return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                    GenericCacheInvariant::StableRowInActiveBatch,
                )));
            };
            if refusals[offset].is_none() {
                let Some(body) = staged.as_ref() else {
                    return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                        GenericCacheInvariant::IncompleteRowWithoutRefusal,
                    )));
                };
                self.validate_inst_body(inst.template, inst.id, body)?;
            }
        }

        // Every coherence check and refusal propagation above is read-only with
        // respect to the owner. Move state only after the whole batch is validated.
        for (inst, refusal) in generics.type_insts[start..].iter_mut().zip(refusals) {
            if let Some(refusal) = refusal {
                inst.state = TypeInstState::Rejected(refusal);
            } else {
                self.commit_ready_state(inst)?;
            }
        }
        generics.fill_batch_start = None;
        generics.fill_rows.clear();
        generics.fill_failures = Vec::new();
        for inst in &mut generics.type_insts[start..] {
            inst.dependents = Vec::new();
        }
        Ok(())
    }

    fn settled_type_result(
        &self,
        index: usize,
        id: TypeInstId,
    ) -> Result<TypeInstId, ResolveError> {
        let generics = self.generics.borrow();
        let Some(inst) = generics.type_insts.get(index) else {
            return Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::SettledRowMissing,
            )));
        };
        match &inst.state {
            TypeInstState::Ready(_) => {
                self.ready_inst_body(inst)?;
                Ok(id)
            }
            TypeInstState::Rejected(refusal) => Err(ResolveError::Refusal(*refusal)),
            TypeInstState::Filling { .. } => Err(ResolveError::Invariant(
                GenericInvariant::CacheState(GenericCacheInvariant::SettledRowStillFilling),
            )),
        }
    }

    fn record_limit(&self, site: MintSite<'_>, subject: &str) {
        let mut generics = self.generics.borrow_mut();
        if matches!(generics.limit, LimitState::Open) {
            generics.limit = LimitState::Pending(SourceDiagnostic::at(
                Code::CheckInstantiationLimit.as_str(),
                site.file,
                site.span,
                format!(
                    "monomorphizing this program requires more than {MAX_INSTANTIATIONS} generic \
                     instantiations; {subject}"
                ),
            ));
        }
    }

    /// Record the mint-time rejection of a collection payload leaf at the construction
    /// or annotation site. The instantiation still fills its body so the shared
    /// instance cache stays consistent; the non-empty pending queue makes the driver
    /// reject before the image is encoded, so the collection leaf never reaches the
    /// verifier.
    fn record_collection_payload_rejection(
        &self,
        site: MintSite<'_>,
        enum_name: &str,
        variant_name: &str,
        coll: u16,
    ) {
        let kind = match self.collection_spec(coll) {
            CollSpec::List { .. } => "List",
            CollSpec::Map { .. } => "Map",
        };
        self.generics
            .borrow_mut()
            .collection_payloads
            .push(SourceDiagnostic::at(
                Code::CheckUnsupported.as_str(),
                site.file,
                site.span,
                format!(
                    "the `{variant_name}` payload of `{enum_name}` is a `{kind}` value. An enum \
                 member payload is a bare scalar, a struct, or another enum; a collection is not a \
                 payload type. Declare a struct that holds the collection and use that struct as \
                 the payload."
                ),
            ));
    }

    /// The template index and concrete arguments a minted type instantiation came
    /// from, if `id` names one. Used by generic-function inference to unify a
    /// parameter type `Pair<T, U>` against an argument's instantiation.
    pub(crate) fn instantiation_of(
        &self,
        id: TypeInstId,
    ) -> Result<Option<(usize, Vec<GArg>)>, GenericInvariant> {
        let generics = self.generics.borrow();
        let Some(inst) = generics.type_insts.iter().find(|inst| inst.id == id) else {
            return Ok(None);
        };
        if self.ready_inst_body(inst)?.is_none() {
            return Ok(None);
        }
        Ok(Some((inst.template, inst.args.clone())))
    }

    /// The resolved member shape of a minted type instantiation, if `id` names one.
    pub(crate) fn type_inst_body(
        &self,
        id: TypeInstId,
    ) -> Result<Option<InstBody>, GenericInvariant> {
        let generics = self.generics.borrow();
        let Some(inst) = generics.type_insts.iter().find(|inst| inst.id == id) else {
            return Ok(None);
        };
        Ok(self.ready_inst_body(inst)?.cloned())
    }

    /// The `Option<T>` argument an enum instantiation carries, if it is the reserved
    /// `Option` template's.
    pub(crate) fn as_option(&self, id: EnumId) -> Result<Option<GArg>, GenericInvariant> {
        let generics = self.generics.borrow();
        let Some(inst) = generics
            .type_insts
            .iter()
            .find(|inst| inst.id == TypeInstId::Enum(id))
        else {
            return Ok(None);
        };
        if self.ready_inst_body(inst)?.is_none() {
            return Ok(None);
        }
        Ok(
            (self.type_templates[inst.template].reserved == Some(Reserved::Option))
                .then(|| inst.args[0]),
        )
    }

    /// The `Result<T, E>` arguments an enum instantiation carries, if it is the
    /// reserved `Result` template's.
    pub(crate) fn as_result(&self, id: EnumId) -> Result<Option<(GArg, GArg)>, GenericInvariant> {
        let generics = self.generics.borrow();
        let Some(inst) = generics
            .type_insts
            .iter()
            .find(|inst| inst.id == TypeInstId::Enum(id))
        else {
            return Ok(None);
        };
        if self.ready_inst_body(inst)?.is_none() {
            return Ok(None);
        }
        Ok(
            (self.type_templates[inst.template].reserved == Some(Reserved::Result))
                .then(|| (inst.args[0], inst.args[1])),
        )
    }

    /// The variants (name plus resolved payload types) of an enum value, whether a
    /// concrete user `enum` or a generic enum instantiation, for `match` lowering.
    pub(crate) fn enum_variants(
        &self,
        id: EnumId,
    ) -> Result<Option<ResolvedEnumVariants>, GenericInvariant> {
        if let Some(info) = self.enum_by_id(id) {
            return Ok(Some(
                info.variants
                    .iter()
                    .map(|variant| {
                        (
                            variant.name.clone(),
                            variant
                                .payload
                                .iter()
                                .map(|field| GArg::Scalar(field.scalar))
                                .collect(),
                        )
                    })
                    .collect(),
            ));
        }
        let generics = self.generics.borrow();
        let Some(inst) = generics
            .type_insts
            .iter()
            .find(|inst| inst.id == TypeInstId::Enum(id))
        else {
            return Ok(None);
        };
        let Some(body) = self.ready_inst_body(inst)? else {
            return Ok(None);
        };
        match body {
            InstBody::Enum(variants) => Ok(Some(
                variants
                    .iter()
                    .map(|variant| {
                        (
                            variant.name.clone(),
                            variant.payload.iter().map(|(_, arg)| *arg).collect(),
                        )
                    })
                    .collect(),
            )),
            InstBody::Struct(_) => Err(GenericInvariant::TypeBodyKindMismatch {
                id: TypeInstId::Enum(id),
                body: TypeInstKind::Struct,
            }),
        }
    }

    /// The durable-ledger anchor spelling of an enum value: a concrete user `enum`
    /// by its declared name, and a generic enum instantiation (`Option`, `Result`, a
    /// user generic) by its space-free `Name[arg,...]` spelling. Space-free so the
    /// result is a valid `marrow.ids` anchor path (printable ASCII, no spaces). The
    /// spelling is stable across appending an enum member, so an append preserves the
    /// sum anchor while minting only the new member.
    ///
    /// The bracket, space-free-comma recursion below is deliberately independent of
    /// the angle-form display owner ([`inst_spelling`](Self::inst_spelling) and its
    /// family): the two never call each other, so changing a user-facing diagnostic
    /// delimiter can never move an opaque durable identity byte. The near-duplication
    /// is the isolation boundary, not accidental repetition.
    pub(crate) fn enum_anchor_spelling(
        &self,
        id: EnumId,
    ) -> Result<Option<String>, GenericInvariant> {
        if let Some(info) = self.enum_by_id(id) {
            return Ok(Some(info.name.clone()));
        }
        let generics = self.generics.borrow();
        let Some(inst) = generics
            .type_insts
            .iter()
            .find(|inst| inst.id == TypeInstId::Enum(id))
        else {
            return Ok(None);
        };
        if self.ready_inst_body(inst)?.is_none() {
            return Ok(None);
        }
        let name = self.type_templates[inst.template].name.clone();
        let args = inst
            .args
            .iter()
            .map(|arg| garg_anchor_spelling(self, *arg))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(format!("{name}[{}]", args.join(","))))
    }

    /// Validate compiler-owned enum readiness throughout one durable value before
    /// the durable layer resolves any ledger identity. Ordinary unavailable shapes
    /// remain contextual durable refusals; a Ready enum carrying a non-enum body is
    /// a compiler invariant.
    pub(crate) fn validate_durable_enum_shapes(&self, arg: GArg) -> Result<(), GenericInvariant> {
        self.validate_durable_enum_shapes_at(arg, 0)
    }

    fn validate_durable_enum_shapes_at(
        &self,
        arg: GArg,
        depth: usize,
    ) -> Result<(), GenericInvariant> {
        if depth > marrow_image::bounds::MAX_DURABLE_VALUE_DEPTH {
            return Ok(());
        }
        match arg {
            GArg::Struct(ty) => {
                if let Some((_, args)) = self.instantiation_of(TypeInstId::Record(ty))? {
                    for arg in args {
                        self.validate_durable_enum_shapes_at(arg, depth + 1)?;
                    }
                }
                if let Some(info) = self.struct_by_type(ty) {
                    for field in &info.fields {
                        self.validate_durable_enum_shapes_at(field.ty, depth + 1)?;
                    }
                } else if let Some(InstBody::Struct(fields)) =
                    self.type_inst_body(TypeInstId::Record(ty))?
                {
                    for (_, field) in fields {
                        self.validate_durable_enum_shapes_at(field, depth + 1)?;
                    }
                }
            }
            GArg::Enum(id) => {
                if let Some((_, args)) = self.instantiation_of(TypeInstId::Enum(id))? {
                    for arg in args {
                        self.validate_durable_enum_shapes_at(arg, depth + 1)?;
                    }
                }
                if let Some(variants) = self.enum_variants(id)? {
                    for (_, payload) in variants {
                        for field in payload {
                            self.validate_durable_enum_shapes_at(field, depth + 1)?;
                        }
                    }
                }
            }
            GArg::Collection(index) => match self.collection_spec(index) {
                CollSpec::List { elem } => {
                    self.validate_durable_enum_shapes_at(elem, depth + 1)?;
                }
                CollSpec::Map { key, value } => {
                    self.validate_durable_enum_shapes_at(key, depth + 1)?;
                    self.validate_durable_enum_shapes_at(value, depth + 1)?;
                }
            },
            GArg::Scalar(_) | GArg::Nominal(_) | GArg::Group(_) | GArg::Param(_) => {}
        }
        Ok(())
    }

    /// The durable-anchor spelling of a generic instantiation, `Name[arg,arg]` with a
    /// space-free comma, or `None` if `id` names no instantiation. The opaque-ledger
    /// twin of [`inst_spelling`](Self::inst_spelling); it never calls the display
    /// family.
    fn inst_anchor_spelling(&self, id: TypeInstId) -> Result<Option<String>, GenericInvariant> {
        let generics = self.generics.borrow();
        let Some(inst) = generics.type_insts.iter().find(|inst| inst.id == id) else {
            return Ok(None);
        };
        if self.ready_inst_body(inst)?.is_none() {
            return Ok(None);
        }
        let name = self.type_templates[inst.template].name.clone();
        let args = inst
            .args
            .iter()
            .map(|arg| garg_anchor_spelling(self, *arg))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(format!("{name}[{}]", args.join(","))))
    }

    /// The durable-anchor spelling of a collection instantiation, `List[..]` /
    /// `Map[..,..]` with a space-free comma. The opaque-ledger twin of
    /// [`collection_spelling`](Self::collection_spelling).
    fn collection_anchor_spelling(&self, idx: u16) -> Result<String, GenericInvariant> {
        match self.collection_spec(idx) {
            CollSpec::List { elem } => Ok(format!("List[{}]", garg_anchor_spelling(self, elem)?)),
            CollSpec::Map { key, value } => Ok(format!(
                "Map[{},{}]",
                garg_anchor_spelling(self, key)?,
                garg_anchor_spelling(self, value)?
            )),
        }
    }

    /// The source spelling of a generic type instantiation, `Name<arg, ...>`, if
    /// `id` names one. The canonical angle-form display owner for diagnostics and
    /// cycle labels; durable identity uses [`enum_anchor_spelling`](Self::enum_anchor_spelling).
    pub(crate) fn inst_spelling(&self, id: TypeInstId) -> Option<String> {
        let generics = self.generics.borrow();
        let inst = generics
            .type_insts
            .iter()
            .find(|inst| inst.id == id && !matches!(inst.state, TypeInstState::Filling { .. }))?;
        let name = self.type_templates[inst.template].name.clone();
        let args: Vec<String> = inst
            .args
            .iter()
            .map(|arg| garg_spelling(self, *arg))
            .collect();
        Some(format!("{name}<{}>", args.join(", ")))
    }

    /// Set the base image function index for generic function instantiations, once
    /// every monomorphic function and test has consumed its index.
    pub(crate) fn set_fn_base(&self, base: u16) {
        self.generics.borrow_mut().fn_base = base;
    }

    /// Reserve the image function index for `(fn template, args)`, minting and
    /// enqueuing a fresh instance on first request and reusing it thereafter. A shared
    /// bound refusal records the first coherent mint site and returns `Err(Limit)`.
    pub(crate) fn reserve_fn_instance(
        &self,
        template: usize,
        args: Vec<GArg>,
        site: MintSite<'_>,
    ) -> Result<u16, ResolveRefusal> {
        let mut generics = self.generics.borrow_mut();
        if let Some(inst) = generics
            .fn_insts
            .iter()
            .find(|inst| inst.template == template && inst.args == args)
        {
            return Ok(inst.func);
        }
        if generics.type_insts.len() + generics.fn_insts.len() >= MAX_INSTANTIATIONS {
            drop(generics);
            self.record_limit(
                site,
                "a generic function likely recurses over an ever-growing type",
            );
            return Err(ResolveRefusal::Limit);
        }
        let func = generics.fn_base + generics.fn_insts.len() as u16;
        let inst = FnInst {
            template,
            args,
            func,
        };
        generics.fn_insts.push(inst.clone());
        generics.fn_queue.push_back(inst);
        Ok(func)
    }

    /// The next generic function instance awaiting body lowering: its template index,
    /// concrete arguments, and reserved image function index.
    pub(crate) fn next_fn_pending(&self) -> Option<(usize, Vec<GArg>, u16)> {
        self.generics
            .borrow_mut()
            .fn_queue
            .pop_front()
            .map(|inst| (inst.template, inst.args, inst.func))
    }

    /// Drain the one owner-ordered generic outcome. Taking a pending limit advances
    /// its owner to `Reported`, so cached `Rejected(Limit)` rows replay silently.
    pub(crate) fn take_generic_diagnostics(&self) -> GenericDiagnostics {
        let mut generics = self.generics.borrow_mut();
        let limit = match std::mem::replace(&mut generics.limit, LimitState::Reported) {
            LimitState::Open => {
                generics.limit = LimitState::Open;
                None
            }
            LimitState::Pending(diagnostic) => Some(diagnostic),
            LimitState::Reported => None,
        };
        GenericDiagnostics {
            limit,
            payloads: std::mem::take(&mut generics.collection_payloads),
        }
    }

    pub(crate) fn has_instantiation_limit(&self) -> bool {
        !matches!(self.generics.borrow().limit, LimitState::Open)
    }

    pub(crate) fn adopt_generic_diagnostics(&self, outcome: GenericDiagnostics) {
        let GenericDiagnostics {
            limit,
            mut payloads,
        } = outcome;
        let mut generics = self.generics.borrow_mut();
        if matches!(generics.limit, LimitState::Open)
            && let Some(diagnostic) = limit
        {
            generics.limit = LimitState::Pending(diagnostic);
        }
        generics.collection_payloads.append(&mut payloads);
    }

    /// The image COLLTYPES index of `List[elem]`, minting it into `draft` on first
    /// use and reusing it thereafter. Dedup is by the *source* element type, so
    /// `List[Age]` and `List[int]` stay distinct rows even though both erase to
    /// `List[int]` in the image.
    pub(crate) fn instantiate_list(
        &self,
        draft: &mut ImageDraft,
        elem: GArg,
    ) -> Result<u16, ResolveError> {
        self.instantiate_collection(draft, CollSpec::List { elem })
    }

    /// The image COLLTYPES index of `Map[key, value]`, minting it on first use and
    /// reusing it thereafter, deduped by source key/value types.
    pub(crate) fn instantiate_map(
        &self,
        draft: &mut ImageDraft,
        key: GArg,
        value: GArg,
    ) -> Result<u16, ResolveError> {
        self.instantiate_collection(draft, CollSpec::Map { key, value })
    }

    fn instantiate_collection(
        &self,
        draft: &mut ImageDraft,
        spec: CollSpec,
    ) -> Result<u16, ResolveError> {
        let kind = spec.kind();
        let collections = self.collections.borrow();
        let cache_index = collections.len();
        let draft_index = draft.collection_type_count();
        if cache_index != draft_index {
            return Err(ResolveError::Invariant(
                GenericInvariant::CollectionIndexMismatch {
                    kind,
                    cache_index,
                    draft_index,
                },
            ));
        }
        if let Some(index) = collections.iter().position(|candidate| *candidate == spec) {
            return Ok(index as u16);
        }
        drop(collections);

        let id = draft.add_collection_type(spec.definition());
        debug_assert_eq!(id.index() as usize, cache_index);
        let mut collections = self.collections.borrow_mut();
        debug_assert_eq!(collections.len(), cache_index);
        collections.push(spec);
        Ok(id.index())
    }

    /// The source element/key/value spec of a minted collection instantiation.
    pub(crate) fn collection_spec(&self, idx: u16) -> CollSpec {
        self.collections.borrow()[idx as usize]
    }

    /// The source spelling of a collection instantiation (`List<T>` / `Map<K, V>`),
    /// used in diagnostics and cycle labels. The canonical angle-form display owner.
    pub(crate) fn collection_spelling(&self, idx: u16) -> String {
        match self.collection_spec(idx) {
            CollSpec::List { elem } => format!("List<{}>", garg_spelling(self, elem)),
            CollSpec::Map { key, value } => format!(
                "Map<{}, {}>",
                garg_spelling(self, key),
                garg_spelling(self, value)
            ),
        }
    }

    pub(crate) fn by_name(&self, name: &str) -> Option<&RecordInfo> {
        self.records.iter().find(|info| info.name == name)
    }

    pub(crate) fn struct_by_name(&self, name: &str) -> Option<&StructInfo> {
        self.structs.iter().find(|info| info.name == name)
    }

    pub(crate) fn struct_by_type(&self, ty: TypeId) -> Option<&StructInfo> {
        self.structs.iter().find(|info| info.type_id == ty)
    }

    pub(crate) fn enum_by_name(&self, name: &str) -> Option<&EnumInfo> {
        self.enums.iter().find(|info| info.name == name)
    }

    pub(crate) fn enum_by_id(&self, id: EnumId) -> Option<&EnumInfo> {
        self.enums.iter().find(|info| info.enum_id == id)
    }

    pub(crate) fn nominal_by_name(&self, name: &str) -> Option<(NominalId, &NominalInfo)> {
        self.nominals
            .iter()
            .position(|info| info.name == name)
            .map(|index| (NominalId(index as u16), &self.nominals[index]))
    }

    pub(crate) fn nominal(&self, id: NominalId) -> &NominalInfo {
        &self.nominals[id.0 as usize]
    }

    pub(crate) fn by_name_for_type(&self, ty: TypeId) -> Option<&RecordInfo> {
        self.records.iter().find(|info| info.type_id == ty)
    }

    /// The unkeyed group whose materialized-value record type is `ty`, if any. Field
    /// resolution of a group sub-record value (`entry.group.field`) resolves its
    /// leaves through this owner. Group record types are distinct across resources,
    /// so at most one record owns a group of a given type.
    pub(crate) fn group_by_type(&self, ty: TypeId) -> Option<&GroupInfo> {
        self.records
            .iter()
            .flat_map(|record| record.groups.iter())
            .find(|group| group.type_id == ty)
    }

    /// The alias-free form of a type annotation: every name that is an alias is
    /// replaced by its expanded target, structurally, so classification reads
    /// only scalar spellings and declared type names. Diagnostics stay on the
    /// caller's annotation span — expansion carries the alias target's spans,
    /// which point at another declaration.
    pub(crate) fn expand(&self, ty: &TypeExpr) -> TypeExpr {
        match ty {
            TypeExpr::Name { text, .. } => match self.aliases.get(text) {
                Some(target) => target.clone(),
                None => ty.clone(),
            },
            TypeExpr::Optional { inner, span } => TypeExpr::Optional {
                inner: Box::new(self.expand(inner)),
                span: *span,
            },
            TypeExpr::Apply { head, args, span } => TypeExpr::Apply {
                head: head.clone(),
                args: args.iter().map(|arg| self.expand(arg)).collect(),
                span: *span,
            },
            TypeExpr::Identity(_) => ty.clone(),
        }
    }

    /// Build the registry: the alias table (duplicates, resource-name collisions,
    /// and cycles rejected; targets pre-expanded to alias-free form and validated
    /// against the known types), then the value types in two passes.
    ///
    /// Value types (the resource records, the dense structs, and the closed
    /// enums) are built declare-then-fill: pass one reserves every type's image
    /// index with empty members and decides name conflicts, so pass two can resolve
    /// each field or payload against the full set of declared types regardless of
    /// declaration order — a struct field may name a later struct or enum, two
    /// structs may reference each other, and a resource field may name a user enum.
    /// The only nesting restriction is acyclicity: a value type may not contain
    /// itself directly or transitively, reported at check time (and independently
    /// re-rejected by the verifier). The resource records reserve their image
    /// indices before the structs, so a project's durable root and sites keep the
    /// same record index whether or not dense structs are also declared.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build(
        draft: &mut ImageDraft,
        aliases: &[(String, &AliasDecl)],
        nominals: &[(String, &NominalDecl)],
        structs: &[(String, &StructDecl)],
        enums: &[(String, &EnumDecl)],
        resources: &[(String, &ResourceDecl)],
        diagnostics: &mut Vec<SourceDiagnostic>,
    ) -> Self {
        let mut registry = Self {
            aliases: build_alias_table(aliases, resources, structs, enums, diagnostics),
            nominals: Vec::new(),
            structs: Vec::new(),
            enums: Vec::new(),
            records: Vec::new(),
            type_templates: reserved_templates(),
            generics: RefCell::default(),
            collections: RefCell::default(),
            build_invariant: None,
        };
        registry.nominals =
            build_nominals(&registry, nominals, resources, structs, enums, diagnostics);

        // A generic `struct`/`enum` (one carrying type parameters) is a template
        // monomorphized on use, not a concrete image type; the concrete declarations
        // are declared-then-filled below, the templates registered aside.
        let concrete_structs: Vec<(String, &StructDecl)> = structs
            .iter()
            .filter(|(_, decl)| decl.type_params.is_empty())
            .map(|(file, decl)| (file.clone(), *decl))
            .collect();
        let concrete_enums: Vec<(String, &EnumDecl)> = enums
            .iter()
            .filter(|(_, decl)| decl.type_params.is_empty())
            .map(|(file, decl)| (file.clone(), *decl))
            .collect();
        register_type_templates(&mut registry, structs, enums, resources, diagnostics);

        // Pass one: reserve every value type's image index with empty members and
        // decide name conflicts. The records reserve first (image indices `0..n`),
        // so a project's durable root and sites keep the same record index whether
        // or not dense structs are also declared.
        let record_decls = declare_records(draft, &mut registry, resources, diagnostics);
        let struct_decls = declare_structs(
            draft,
            &mut registry,
            &concrete_structs,
            resources,
            diagnostics,
        );
        let enum_decls = declare_enums(
            draft,
            &mut registry,
            &concrete_enums,
            resources,
            diagnostics,
        );

        // Pass two: resolve and fill each definition's members against the full
        // registry, monomorphizing any generic field type on first use.
        let result = fill_records(draft, &mut registry, &record_decls, diagnostics)
            .and_then(|()| fill_structs(draft, &mut registry, &struct_decls, diagnostics));
        match result {
            Ok(()) => {
                fill_enums(draft, &mut registry, &enum_decls, diagnostics);
                validate_alias_targets(&registry, aliases, diagnostics);
            }
            Err(invariant) => registry.build_invariant = Some(invariant),
        }
        registry
    }

    pub(crate) fn build_invariant(&self) -> Option<GenericInvariant> {
        self.build_invariant
    }

    /// A stable semantic copy of this registry, including the collection and
    /// built-in-generic instantiation tables. The once-checked template pass of a generic function
    /// runs against this clone paired with a clone of the in-progress
    /// [`ImageDraft`], so it sees every already-minted collection/enum at the same
    /// index the real image records. Stable type rows and function reservations are
    /// copied without reindexing, so the shared bound has the same headroom; any new
    /// type instantiation over abstract parameters lands only in the discarded clone.
    /// The clone starts a fresh diagnostic/fill owner, and the pass discards its
    /// emitted code, so nothing crosses back except the consumed diagnostic outcome.
    pub(crate) fn clone_for_generic_check(&self) -> Result<Self, GenericInvariant> {
        let generics = self
            .generics
            .try_borrow()
            .map_err(|_| GenericInvariant::ProofClone(ProofCloneError::UnstableFillState))?;
        let collections = self
            .collections
            .try_borrow()
            .map_err(|_| GenericInvariant::ProofClone(ProofCloneError::UnstableFillState))?;
        let has_unstable_row = generics.type_insts.iter().any(|inst| {
            matches!(inst.state, TypeInstState::Filling { .. }) || !inst.dependents.is_empty()
        });
        if generics.fill_batch_start.is_some()
            || !generics.fill_rows.is_empty()
            || !generics.fill_stack.is_empty()
            || !generics.fill_failures.is_empty()
            || has_unstable_row
            || self.build_invariant.is_some()
        {
            return Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState,
            ));
        }
        if !matches!(generics.limit, LimitState::Open) {
            return Err(GenericInvariant::ProofClone(
                ProofCloneError::LimitOwnerNotOpen,
            ));
        }
        for inst in &generics.type_insts {
            self.ready_inst_body(inst)?;
        }
        let clone = Self {
            aliases: self.aliases.clone(),
            nominals: self.nominals.clone(),
            structs: self.structs.clone(),
            enums: self.enums.clone(),
            records: self.records.clone(),
            type_templates: self.type_templates.clone(),
            generics: RefCell::new(Monomorph {
                type_insts: generics.type_insts.clone(),
                fn_base: generics.fn_base,
                fn_insts: generics.fn_insts.clone(),
                fn_queue: generics.fn_queue.clone(),
                fill_batch_start: None,
                fill_rows: BTreeMap::new(),
                fill_stack: Vec::new(),
                fill_failures: Vec::new(),
                limit: LimitState::Open,
                collection_payloads: Vec::new(),
            }),
            collections: RefCell::new(collections.clone()),
            build_invariant: None,
        };
        Ok(clone)
    }
}

/// The reserved toolchain generic templates, in fixed order (`Option` then
/// `Result`), registered before any user template. They are ordinary generic enums
/// defined here rather than by user source: the `some`/`none`/`ok`/`err` payload
/// leaves reference the templates' own type parameters, so instantiation
/// monomorphizes them exactly like a user generic enum, and the lowerer recovers
/// their reserved constructor/`try`/spelling behavior from the minting template.
fn reserved_templates() -> Vec<TypeTemplate> {
    let param = |name: &str| TypeExpr::Name {
        text: name.to_string(),
        span: SourceSpan::default(),
    };
    let payload = |ty: TypeExpr| TemplatePayload {
        name: "value".to_string(),
        ty,
    };
    vec![
        TypeTemplate {
            name: "Option".to_string(),
            file: String::new(),
            name_span: SourceSpan::default(),
            reserved: Some(Reserved::Option),
            type_params: vec![("T".to_string(), None)],
            body: TemplateBody::Enum(vec![
                TemplateVariant {
                    name: "none".to_string(),
                    payload: Vec::new(),
                },
                TemplateVariant {
                    name: "some".to_string(),
                    payload: vec![payload(param("T"))],
                },
            ]),
        },
        TypeTemplate {
            name: "Result".to_string(),
            file: String::new(),
            name_span: SourceSpan::default(),
            reserved: Some(Reserved::Result),
            type_params: vec![("T".to_string(), None), ("E".to_string(), None)],
            body: TemplateBody::Enum(vec![
                TemplateVariant {
                    name: "ok".to_string(),
                    payload: vec![payload(param("T"))],
                },
                TemplateVariant {
                    name: "err".to_string(),
                    payload: vec![payload(param("E"))],
                },
            ]),
        },
    ]
}

/// Register every generic `struct`/`enum` (one carrying type parameters) as a
/// value-type template, after the reserved toolchain generics. A template mints no
/// concrete image type; a name collision with a scalar, reserved name, alias,
/// nominal, resource, or another declared type is a `check.name_conflict`, and a
/// structurally unadmitted member (a group, key, `required` keyword, optional field,
/// or category/nested enum member) is a `check.unsupported`; a defective template is
/// dropped so no `Name<Args>` use resolves against it.
fn register_type_templates(
    registry: &mut TypeRegistry,
    structs: &[(String, &StructDecl)],
    enums: &[(String, &EnumDecl)],
    resources: &[(String, &ResourceDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) {
    let type_param_names =
        |params: &[marrow_syntax::TypeParamDecl]| -> Vec<(String, Option<TypeConstraint>)> {
            params
                .iter()
                .map(|param| {
                    (
                        param.name.clone(),
                        param.constraint.map(TypeConstraint::from_syntax),
                    )
                })
                .collect()
        };
    let name_taken = |registry: &TypeRegistry, name: &str| -> bool {
        ScalarType::from_spelling(name).is_some()
            || registry.aliases.contains_key(name)
            || registry.nominal_by_name(name).is_some()
            || resources.iter().any(|(_, r)| r.name == name)
            || structs
                .iter()
                .filter(|(_, d)| d.type_params.is_empty())
                .any(|(_, d)| d.name == name)
            || enums
                .iter()
                .filter(|(_, d)| d.type_params.is_empty())
                .any(|(_, d)| d.name == name)
            || registry
                .type_templates
                .iter()
                .any(|template| template.name == name)
    };
    for (file, decl) in structs {
        if decl.type_params.is_empty() {
            continue;
        }
        if is_reserved_type_name(&decl.name) {
            diagnostics.push(reserved_name(file, decl.name_span, &decl.name));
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
        let Some(fields) = template_struct_fields(file, decl, diagnostics) else {
            continue;
        };
        registry.type_templates.push(TypeTemplate {
            name: decl.name.clone(),
            file: file.clone(),
            name_span: decl.name_span,
            reserved: None,
            type_params: type_param_names(&decl.type_params),
            body: TemplateBody::Struct(fields),
        });
    }
    for (file, decl) in enums {
        if decl.type_params.is_empty() {
            continue;
        }
        if is_reserved_type_name(&decl.name) {
            diagnostics.push(reserved_name(file, decl.name_span, &decl.name));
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
        let Some(variants) = template_enum_variants(file, decl, diagnostics) else {
            continue;
        };
        registry.type_templates.push(TypeTemplate {
            name: decl.name.clone(),
            file: file.clone(),
            name_span: decl.name_span,
            reserved: None,
            type_params: type_param_names(&decl.type_params),
            body: TemplateBody::Enum(variants),
        });
    }
}

/// The named field-type expressions of a generic struct template, or `None` if any
/// member is not the bare `name: Type` form (matching the concrete-struct rule; the
/// field types themselves are resolved per instantiation).
fn template_struct_fields(
    file: &str,
    decl: &StructDecl,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Option<Vec<(String, TypeExpr)>> {
    let mut fields = Vec::new();
    let mut ok = true;
    for member in &decl.members {
        let ResourceMember::Field(field) = member else {
            diagnostics.push(unsupported(file, member.span(), "a struct group"));
            ok = false;
            continue;
        };
        if !field.keys.is_empty() {
            diagnostics.push(unsupported(file, field.span, "a keyed struct field"));
            ok = false;
            continue;
        }
        if field.required {
            diagnostics.push(unsupported(
                file,
                field.span,
                "the `required` keyword on a struct field (struct fields are always required)",
            ));
            ok = false;
            continue;
        }
        if matches!(field.ty, TypeExpr::Optional { .. }) {
            diagnostics.push(unsupported(
                file,
                field.ty.span(),
                "an optional struct field type",
            ));
            ok = false;
            continue;
        }
        fields.push((field.name.clone(), field.ty.clone()));
    }
    ok.then_some(fields)
}

/// The variants (name plus named payload leaves) of a generic enum template, or
/// `None` if any member is a `category` or a nested member (a generic enum is flat;
/// its payload field types are resolved per instantiation).
fn template_enum_variants(
    file: &str,
    decl: &EnumDecl,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Option<Vec<TemplateVariant>> {
    let mut variants = Vec::new();
    let mut ok = true;
    for member in &decl.members {
        if member.category || !member.members.is_empty() {
            diagnostics.push(unsupported(
                file,
                member.span,
                "a category or nested member on a generic enum",
            ));
            ok = false;
            continue;
        }
        variants.push(TemplateVariant {
            name: member.name.clone(),
            payload: member
                .payload
                .iter()
                .map(|field| TemplatePayload {
                    name: field.name.clone(),
                    ty: field.ty.clone(),
                })
                .collect(),
        });
    }
    ok.then_some(variants)
}

/// Resolve the alias declarations to an alias-free name → target map. A
/// duplicate alias name or a collision with a resource name is a
/// `check.name_conflict`; an alias on a cyclic chain is a `check.recursion`
/// and does not enter the map.
fn build_alias_table(
    aliases: &[(String, &AliasDecl)],
    resources: &[(String, &ResourceDecl)],
    structs: &[(String, &StructDecl)],
    enums: &[(String, &EnumDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> BTreeMap<String, TypeExpr> {
    let mut raw: BTreeMap<String, TypeExpr> = BTreeMap::new();
    for (file, decl) in aliases {
        // A parse error blocks compilation before this runs, so a missing target
        // only means the declaration itself was reported; skip it quietly.
        let Some(ty) = &decl.ty else { continue };
        if is_reserved_type_name(&decl.name) {
            diagnostics.push(reserved_name(file, decl.name_span, &decl.name));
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
        if resources
            .iter()
            .any(|(_, resource)| resource.name == decl.name)
        {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as a resource", decl.name),
            ));
            continue;
        }
        if structs.iter().any(|(_, item)| item.name == decl.name) {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as a struct", decl.name),
            ));
            continue;
        }
        if enums.iter().any(|(_, item)| item.name == decl.name) {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as an enum", decl.name),
            ));
            continue;
        }
        raw.insert(decl.name.clone(), ty.clone());
    }

    // Reject every alias that can reach itself through the names its target
    // mentions. Reported per alias on the cycle, at its declaration.
    let cyclic: Vec<String> = raw
        .keys()
        .filter(|name| reaches_itself(name, &raw))
        .cloned()
        .collect();
    for name in &cyclic {
        let (file, decl) = aliases
            .iter()
            .find(|(_, decl)| &decl.name == name)
            .expect("cyclic alias came from the declaration list");
        diagnostics.push(SourceDiagnostic::at(
            Code::CheckRecursion.as_str(),
            file,
            decl.name_span,
            format!("alias `{name}` is part of a cyclic alias chain"),
        ));
        raw.remove(name);
    }

    // The survivors are acyclic; expand each target to alias-free form.
    let expanded: BTreeMap<String, TypeExpr> = raw
        .keys()
        .map(|name| (name.clone(), expand_in(&raw, &raw[name])))
        .collect();
    expanded
}

/// Whether alias `start` can reach itself by following alias-name references.
fn reaches_itself(start: &str, table: &BTreeMap<String, TypeExpr>) -> bool {
    let mut stack: Vec<&str> = Vec::new();
    referenced_names(&table[start], &mut |name| {
        if table.contains_key(name) {
            stack.push(name);
        }
    });
    let mut visited: Vec<&str> = Vec::new();
    while let Some(node) = stack.pop() {
        if node == start {
            return true;
        }
        if visited.contains(&node) {
            continue;
        }
        visited.push(node);
        if let Some(target) = table.get(node) {
            referenced_names(target, &mut |name| {
                if table.contains_key(name) {
                    stack.push(name);
                }
            });
        }
    }
    false
}

/// Visit every type name a target mentions. `referenced_names` and `expand_in`
/// walk the same structure; keeping the traversal here keeps them aligned.
fn referenced_names<'t>(ty: &'t TypeExpr, visit: &mut impl FnMut(&'t str)) {
    match ty {
        TypeExpr::Name { text, .. } => visit(text),
        TypeExpr::Optional { inner, .. } => referenced_names(inner, visit),
        TypeExpr::Apply { args, .. } => {
            for arg in args {
                referenced_names(arg, visit);
            }
        }
        TypeExpr::Identity(_) => {}
    }
}

/// Expand a target over an acyclic raw table (build-time twin of
/// [`TypeRegistry::expand`], which reads the finished alias-free map).
fn expand_in(table: &BTreeMap<String, TypeExpr>, ty: &TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Name { text, .. } => match table.get(text) {
            Some(target) => expand_in(table, target),
            None => ty.clone(),
        },
        TypeExpr::Optional { inner, span } => TypeExpr::Optional {
            inner: Box::new(expand_in(table, inner)),
            span: *span,
        },
        TypeExpr::Apply { head, args, span } => TypeExpr::Apply {
            head: head.clone(),
            args: args.iter().map(|arg| expand_in(table, arg)).collect(),
            span: *span,
        },
        TypeExpr::Identity(_) => ty.clone(),
    }
}

/// Every alias must denote a known type, used or not: its expansion is a scalar,
/// the record type, or one optional over either. An unknown name is a
/// `check.type` at the alias; a well-formed but unadmitted shape is a
/// `check.unsupported`.
fn validate_alias_targets(
    registry: &TypeRegistry,
    aliases: &[(String, &AliasDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) {
    for (file, decl) in aliases {
        let Some(expanded) = registry.aliases.get(&decl.name) else {
            continue; // duplicate or cyclic: already reported
        };
        let head = match expanded {
            TypeExpr::Optional { inner, .. } => inner.as_ref(),
            other => other,
        };
        match head {
            TypeExpr::Name { text, .. } => {
                if ScalarType::from_spelling(text).is_none()
                    && registry.by_name(text).is_none()
                    && registry.nominal_by_name(text).is_none()
                    && registry.struct_by_name(text).is_none()
                    && registry.enum_by_name(text).is_none()
                {
                    diagnostics.push(SourceDiagnostic::at(
                        Code::CheckType.as_str(),
                        file,
                        decl.span,
                        format!("alias `{}` does not name a known type: `{text}`", decl.name),
                    ));
                }
            }
            _ => diagnostics.push(unsupported(
                file,
                decl.span,
                &format!("the target type of alias `{}`", decl.name),
            )),
        }
    }
}

/// Resolve the nominal type declarations against the aliases already installed
/// in `registry`. A name collision with an alias, resource, or earlier nominal
/// is a `check.name_conflict`; a base that does not expand to `int` is a
/// `check.unsupported`; a non-literal, stepped, or empty interval is a
/// `check.type`; the capability list must draw from the closed set without
/// repeats. A declaration with a defect is dropped whole rather than admitted
/// half-checked.
#[allow(clippy::too_many_arguments)]
fn build_nominals(
    registry: &TypeRegistry,
    nominals: &[(String, &NominalDecl)],
    resources: &[(String, &ResourceDecl)],
    structs: &[(String, &StructDecl)],
    enums: &[(String, &EnumDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Vec<NominalInfo> {
    let mut built: Vec<NominalInfo> = Vec::new();
    for (file, decl) in nominals {
        // A parse error blocks compilation before this runs; a missing piece
        // only means the declaration itself was reported, so skip it quietly.
        let (Some(base), Some(interval)) = (&decl.base, &decl.interval) else {
            continue;
        };
        if is_reserved_type_name(&decl.name) {
            diagnostics.push(reserved_name(file, decl.name_span, &decl.name));
            continue;
        }
        // Scalar spellings are keywords the parser already rejects as names;
        // owning them here keeps the conflict predicate self-contained.
        if ScalarType::from_spelling(&decl.name).is_some()
            || registry.aliases.contains_key(&decl.name)
            || resources
                .iter()
                .any(|(_, resource)| resource.name == decl.name)
            || structs.iter().any(|(_, item)| item.name == decl.name)
            || enums.iter().any(|(_, item)| item.name == decl.name)
            || built.iter().any(|info| info.name == decl.name)
        {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                decl.name_span,
                format!("`{}` is already declared as a type", decl.name),
            ));
            continue;
        }
        match scalar_of(&registry.expand(base)) {
            Some(ScalarType::Int) => {}
            Some(other) => {
                diagnostics.push(unsupported(
                    file,
                    base.span(),
                    &format!("a nominal type over `{}`", other.spelling()),
                ));
                continue;
            }
            None => {
                diagnostics.push(unsupported(file, base.span(), "this nominal base type"));
                continue;
            }
        }
        let Some((lo, hi)) = nominal_interval(file, interval, diagnostics) else {
            continue;
        };
        let Some(supports) = support_set(file, decl, diagnostics) else {
            continue;
        };
        built.push(NominalInfo {
            name: decl.name.clone(),
            lo,
            hi,
            supports,
        });
    }
    built
}

/// Evaluate a nominal `in` range to its inclusive `[lo, hi]` bounds. The range
/// follows the language's range operators — `lo..hi` excludes the end, `lo..=hi`
/// includes it — with int-literal bounds (a leading `-` allowed), no step, and
/// at least one admitted value.
fn nominal_interval(
    file: &str,
    interval: &Expression,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Option<(i64, i64)> {
    let error = |diagnostics: &mut Vec<SourceDiagnostic>, span, message: &str| {
        diagnostics.push(SourceDiagnostic::at(
            Code::CheckType.as_str(),
            file,
            span,
            message.to_string(),
        ));
        None
    };
    let Some(range) = range_expr(interval) else {
        return error(
            diagnostics,
            interval.span(),
            "a nominal interval is a range of int literals, such as `0..150`",
        );
    };
    if range.step.is_some() {
        return error(diagnostics, range.span, "a nominal interval takes no step");
    }
    let (Some(start), Some(end)) = (range.start, range.end) else {
        return error(
            diagnostics,
            range.span,
            "a nominal interval needs both bounds",
        );
    };
    let (Some(lo), Some(end_value)) = (literal_int(start), literal_int(end)) else {
        return error(
            diagnostics,
            range.span,
            "a nominal interval's bounds are int literals",
        );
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
        Some(hi) if lo <= hi => Some((lo, hi)),
        _ => error(diagnostics, range.span, "this interval admits no values"),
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
    file: &str,
    decl: &NominalDecl,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Option<SupportSet> {
    let mut supports = SupportSet::default();
    for spelling in &decl.supports {
        let flag = match spelling.name.as_str() {
            "add" => &mut supports.add,
            "subtract" => &mut supports.subtract,
            "step" => &mut supports.step,
            "scale" => &mut supports.scale,
            other => {
                diagnostics.push(SourceDiagnostic::at(
                    Code::CheckType.as_str(),
                    file,
                    spelling.span,
                    format!(
                        "unknown capability `{other}`; the capabilities are add, subtract, step, scale"
                    ),
                ));
                return None;
            }
        };
        if *flag {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckType.as_str(),
                file,
                spelling.span,
                format!("capability `{}` is repeated", spelling.name),
            ));
            return None;
        }
        *flag = true;
    }
    Some(supports)
}

/// One struct reserved in pass one: the file it was declared in, its declaration,
/// and the image record index it will fill in pass two.
struct ReservedStruct<'a> {
    file: String,
    decl: &'a StructDecl,
    type_id: TypeId,
}

/// Pass one for the dense struct types: reserve each admitted struct's image
/// [`RecordTypeDef`] index (empty for now) and register its name, so pass two may
/// resolve a field that names any other struct or enum. A name collision with a
/// scalar, alias, nominal, resource, or earlier struct is a `check.name_conflict`;
/// a colliding or reserved-name struct is dropped and never reserved.
fn declare_structs<'a>(
    draft: &mut ImageDraft,
    registry: &mut TypeRegistry,
    structs: &'a [(String, &StructDecl)],
    resources: &[(String, &ResourceDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Vec<ReservedStruct<'a>> {
    let mut reserved: Vec<ReservedStruct<'a>> = Vec::new();
    for (file, decl) in structs {
        if is_reserved_type_name(&decl.name) {
            diagnostics.push(reserved_name(file, decl.name_span, &decl.name));
            continue;
        }
        if ScalarType::from_spelling(&decl.name).is_some()
            || registry.aliases.contains_key(&decl.name)
            || registry.nominal_by_name(&decl.name).is_some()
            || resources
                .iter()
                .any(|(_, resource)| resource.name == decl.name)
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
        let name_id = draft.intern_string(&decl.name);
        let type_id = draft.add_record_type(RecordTypeDef {
            name: name_id,
            fields: Vec::new(),
        });
        registry.structs.push(StructInfo {
            type_id,
            name: decl.name.clone(),
            fields: Vec::new(),
        });
        reserved.push(ReservedStruct {
            file: file.clone(),
            decl,
            type_id,
        });
    }
    reserved
}

/// Pass two for the dense struct types: resolve each reserved struct's fields
/// against the full registry and fill both the registry info and the image record.
/// A struct field is the bare `name: Type` form over any value type — a scalar,
/// nominal, another struct, or a closed enum (`Option`/`Result`/a user `enum`);
/// a group, keyed field, the `required` keyword, an optional type, or an unknown
/// type is `check.unsupported`. A declaration with a member defect is dropped
/// whole (its reserved image record stays empty and its name leaves the registry)
/// so a later construction or match cannot resolve against a broken struct.
fn fill_structs(
    draft: &mut ImageDraft,
    registry: &mut TypeRegistry,
    reserved: &[ReservedStruct<'_>],
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Result<(), GenericInvariant> {
    let mut dropped: Vec<TypeId> = Vec::new();
    for item in reserved {
        match struct_fields(draft, registry, &item.file, item.decl, diagnostics)? {
            Some((fields, field_defs)) => {
                draft.set_record_fields(item.type_id, field_defs);
                if let Some(info) = registry
                    .structs
                    .iter_mut()
                    .find(|info| info.type_id == item.type_id)
                {
                    info.fields = fields;
                }
            }
            None => dropped.push(item.type_id),
        }
    }
    registry
        .structs
        .retain(|info| !dropped.contains(&info.type_id));
    Ok(())
}

/// Resolve a struct's members to its required value fields and their image
/// definitions, or `None` if any member is not the bare `name: Type` form over a
/// value type.
type ResolvedStructFields = (Vec<FieldInfo>, Vec<FieldDef>);

fn struct_fields(
    draft: &mut ImageDraft,
    registry: &TypeRegistry,
    file: &str,
    decl: &StructDecl,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Result<Option<ResolvedStructFields>, GenericInvariant> {
    let mut fields = Vec::new();
    let mut field_defs = Vec::new();
    let mut ok = true;
    for member in &decl.members {
        let ResourceMember::Field(field) = member else {
            diagnostics.push(unsupported(file, member.span(), "a struct group"));
            ok = false;
            continue;
        };
        if !field.keys.is_empty() {
            diagnostics.push(unsupported(file, field.span, "a keyed struct field"));
            ok = false;
            continue;
        }
        if field.required {
            diagnostics.push(unsupported(
                file,
                field.span,
                "the `required` keyword on a struct field (struct fields are always required)",
            ));
            ok = false;
            continue;
        }
        if matches!(registry.expand(&field.ty), TypeExpr::Optional { .. }) {
            diagnostics.push(unsupported(
                file,
                field.ty.span(),
                "an optional struct field type",
            ));
            ok = false;
            continue;
        }
        let field_ty = match registry.resolve_garg(
            draft,
            &field.ty,
            MintSite {
                file,
                span: field.ty.span(),
            },
        ) {
            Ok(ty) => ty,
            Err(ResolveError::Refusal(ResolveRefusal::Unsupported)) => {
                diagnostics.push(unsupported(file, field.ty.span(), "this struct field type"));
                ok = false;
                continue;
            }
            Err(ResolveError::Refusal(ResolveRefusal::Limit)) => {
                ok = false;
                continue;
            }
            Err(ResolveError::Invariant(invariant)) => return Err(invariant),
        };
        let field_name_id = draft.intern_string(&field.name);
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
    Ok(ok.then_some((fields, field_defs)))
}

/// One enum reserved in pass one: the file it was declared in, its declaration,
/// and the image ENUMS index it will fill in pass two.
struct ReservedEnum<'a> {
    file: String,
    decl: &'a EnumDecl,
    enum_id: EnumId,
}

/// Pass one for the closed flat enum types: reserve each admitted enum's image
/// [`EnumTypeDef`] index (empty for now) and register its name. A name collision
/// with a scalar, alias, nominal, resource, struct, or earlier enum is a
/// `check.name_conflict`; a colliding or reserved-name enum is dropped and never
/// reserved. Reserving user enums before pass two resolves any field types keeps
/// their image indices ahead of the `Option`/`Result` instantiations minted lazily
/// during field resolution.
fn declare_enums<'a>(
    draft: &mut ImageDraft,
    registry: &mut TypeRegistry,
    enums: &'a [(String, &EnumDecl)],
    resources: &[(String, &ResourceDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Vec<ReservedEnum<'a>> {
    let mut reserved: Vec<ReservedEnum<'a>> = Vec::new();
    for (file, decl) in enums {
        if is_reserved_type_name(&decl.name) {
            diagnostics.push(reserved_name(file, decl.name_span, &decl.name));
            continue;
        }
        if ScalarType::from_spelling(&decl.name).is_some()
            || registry.aliases.contains_key(&decl.name)
            || registry.nominal_by_name(&decl.name).is_some()
            || registry.struct_by_name(&decl.name).is_some()
            || resources
                .iter()
                .any(|(_, resource)| resource.name == decl.name)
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
        let name_id = draft.intern_string(&decl.name);
        let enum_id = draft.add_enum_type(EnumTypeDef {
            name: name_id,
            variants: Vec::new(),
        });
        registry.enums.push(EnumInfo {
            enum_id,
            name: decl.name.clone(),
            variants: Vec::new(),
        });
        reserved.push(ReservedEnum {
            file: file.clone(),
            decl,
            enum_id,
        });
    }
    reserved
}

/// Pass two for the closed flat enum types: resolve each reserved enum's variants
/// and fill both the registry info and the image ENUMS entry. Hierarchy is
/// deferred: a `category` member or a member with nested members is
/// `check.unsupported`. A member's payload is the dense `name: Type` form over bare
/// scalars; an optional or non-scalar payload type is `check.unsupported`. A
/// declaration with a defect is dropped whole (its reserved image entry stays empty
/// and its name leaves the registry) so a later match cannot resolve against a
/// broken enum.
fn fill_enums(
    draft: &mut ImageDraft,
    registry: &mut TypeRegistry,
    reserved: &[ReservedEnum<'_>],
    diagnostics: &mut Vec<SourceDiagnostic>,
) {
    let mut dropped: Vec<EnumId> = Vec::new();
    for item in reserved {
        match enum_variants(draft, registry, &item.file, item.decl, diagnostics) {
            Some((variants, variant_defs)) => {
                draft.set_enum_variants(item.enum_id, variant_defs);
                if let Some(info) = registry
                    .enums
                    .iter_mut()
                    .find(|info| info.enum_id == item.enum_id)
                {
                    info.variants = variants;
                }
            }
            None => dropped.push(item.enum_id),
        }
    }
    registry
        .enums
        .retain(|info| !dropped.contains(&info.enum_id));
}

/// Resolve an enum's members to its selectable variants and their image
/// definitions, or `None` if any member is unsupported. On the flat line every
/// member is a leaf: a `category` member or one with nested members is deferred.
fn enum_variants(
    draft: &mut ImageDraft,
    registry: &TypeRegistry,
    file: &str,
    decl: &EnumDecl,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Option<(Vec<VariantInfo>, Vec<VariantDef>)> {
    let mut variants = Vec::new();
    let mut variant_defs = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut ok = true;
    for member in &decl.members {
        if member.category {
            diagnostics.push(unsupported(
                file,
                member.span,
                "a `category` enum member (hierarchical enums are deferred)",
            ));
            ok = false;
            continue;
        }
        if !member.members.is_empty() {
            diagnostics.push(unsupported(
                file,
                member.span,
                "a nested enum member (hierarchical enums are deferred)",
            ));
            ok = false;
            continue;
        }
        if seen.contains(&member.name) {
            diagnostics.push(SourceDiagnostic::at(
                Code::CheckNameConflict.as_str(),
                file,
                member.name_span,
                format!("enum member `{}` is already declared", member.name),
            ));
            ok = false;
            continue;
        }
        seen.push(member.name.clone());
        let Some((payload, payload_scalars)) = enum_payload(registry, file, member, diagnostics)
        else {
            ok = false;
            continue;
        };
        let name_id = draft.intern_string(&member.name);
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
    ok.then_some((variants, variant_defs))
}

/// Resolve one member's payload fields to their scalars and info, or `None` when
/// a field is not the bare `name: scalar` form.
fn enum_payload(
    registry: &TypeRegistry,
    file: &str,
    member: &EnumMember,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Option<(Vec<EnumPayloadInfo>, Vec<ScalarType>)> {
    let mut payload = Vec::new();
    let mut scalars = Vec::new();
    let mut ok = true;
    for field in &member.payload {
        if matches!(registry.expand(&field.ty), TypeExpr::Optional { .. }) {
            diagnostics.push(unsupported(
                file,
                field.ty.span(),
                "an optional enum payload field type",
            ));
            ok = false;
            continue;
        }
        let Some(scalar) = scalar_of(&registry.expand(&field.ty)) else {
            diagnostics.push(unsupported(
                file,
                field.ty.span(),
                "this enum payload field type",
            ));
            ok = false;
            continue;
        };
        payload.push(EnumPayloadInfo {
            name: field.name.clone(),
            scalar,
        });
        scalars.push(scalar);
    }
    ok.then_some((payload, scalars))
}

/// Pass one for the admitted record types: reserve each resource's image
/// [`RecordTypeDef`] index (empty for now, ahead of the structs) and register its
/// name, returning the surviving resource declarations for pass two in the same
/// order as [`TypeRegistry::records`]. A reserved resource name, or a name a prior
/// resource already declared, drops that resource with a precise diagnostic; the
/// first declaration of a name stands. The durable graph still admits one store
/// this line, so a second resource is a value record type, never a second root.
fn declare_records<'a>(
    draft: &mut ImageDraft,
    registry: &mut TypeRegistry,
    resources: &'a [(String, &ResourceDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Vec<(String, &'a ResourceDecl)> {
    let mut survivors = Vec::new();
    for (file, resource) in resources {
        if is_reserved_type_name(&resource.name) {
            diagnostics.push(reserved_name(file, resource.name_span, &resource.name));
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
        let name_id = draft.intern_string(&resource.name);
        let type_id = draft.add_record_type(RecordTypeDef {
            name: name_id,
            fields: Vec::new(),
        });
        registry.records.push(RecordInfo {
            type_id,
            name: resource.name.clone(),
            fields: Vec::new(),
            groups: Vec::new(),
        });
        survivors.push((file.clone(), *resource));
    }
    survivors
}

/// Pass two for the record types: fill each reserved record from its surviving
/// declaration, in the reserved order.
fn fill_records(
    draft: &mut ImageDraft,
    registry: &mut TypeRegistry,
    record_decls: &[(String, &ResourceDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Result<(), GenericInvariant> {
    // The survivors are in the same order as the reserved records, so record `index`
    // is the one this declaration reserved.
    for (index, (file, resource)) in record_decls.iter().enumerate() {
        fill_record(draft, registry, index, file, resource, diagnostics)?;
    }
    Ok(())
}

/// Fill one reserved record (`registry.records[index]`) from its resource
/// declaration: resolve each field against the full registry and fill both the
/// registry info and the image record. A resource field is a scalar, nominal scalar,
/// dense struct, or closed enum value (`Option`/`Result`/a user `enum`). A collection,
/// keyed field, or unknown spelling is not admitted; an unkeyed group is materialized
/// separately below. A bad member is `check.unsupported` and only that member is
/// skipped (the record keeps its other fields).
fn fill_record(
    draft: &mut ImageDraft,
    registry: &mut TypeRegistry,
    index: usize,
    file: &str,
    resource: &ResourceDecl,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Result<(), GenericInvariant> {
    let type_id = registry.records[index].type_id;
    let mut fields = Vec::new();
    let mut field_defs = Vec::new();
    let mut groups = Vec::new();
    let mut group_slot_defs = Vec::new();
    for member in &resource.members {
        match member {
            ResourceMember::Field(field) => {
                if !field.keys.is_empty() {
                    // A keyed scalar leaf (`tags(pos: int): string`) is a keyed
                    // positional layer, not yet part of the beta durable graph. It is
                    // reported so the shape is a precise rejection, not a silent drop.
                    diagnostics.push(unsupported(file, field.span, "a keyed field"));
                    continue;
                }
                // A resource field is a value drawn from the closed acyclic durable
                // value set: a scalar, a nominal scalar, a dense struct, or a closed
                // enum (`Option`/`Result`/a user `enum`). A collection is not a durable
                // field value; an abstract parameter never reaches a concrete record.
                let field_ty = match registry.resolve_garg(
                    draft,
                    &field.ty,
                    MintSite {
                        file,
                        span: field.ty.span(),
                    },
                ) {
                    Ok(
                        ty @ (GArg::Scalar(_) | GArg::Nominal(_) | GArg::Struct(_) | GArg::Enum(_)),
                    ) => ty,
                    Ok(_) | Err(ResolveError::Refusal(ResolveRefusal::Unsupported)) => {
                        diagnostics.push(unsupported(file, field.ty.span(), "this field type"));
                        continue;
                    }
                    Err(ResolveError::Refusal(ResolveRefusal::Limit)) => continue,
                    Err(ResolveError::Invariant(invariant)) => return Err(invariant),
                };
                let field_name_id = draft.intern_string(&field.name);
                field_defs.push(FieldDef {
                    name: field_name_id,
                    ty: field_ty.image(),
                    required: field.required,
                });
                fields.push(FieldInfo {
                    name: field.name.clone(),
                    ty: field_ty,
                    required: field.required,
                });
            }
            ResourceMember::Group(group) if group.keys.is_empty() => {
                // An unkeyed `group` is a nested sub-record value: its scalar/enum
                // leaves become a group record type, and the containing value gains one
                // required slot holding that record. Its durable identity is owned
                // separately by `durable.rs`; this is the materialized-value side only.
                let (leaf_fields, leaf_defs) =
                    build_group_leaves(draft, registry, group, file, diagnostics)?;
                let anchor = format!("{}.{}", resource.name, group.name);
                let group_name_id = draft.intern_string(&anchor);
                let group_type_id = draft.add_record_type(RecordTypeDef {
                    name: group_name_id,
                    fields: leaf_defs,
                });
                group_slot_defs.push(FieldDef {
                    name: draft.intern_string(&group.name),
                    ty: ImageType::Record {
                        idx: group_type_id.index(),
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
    // The record is group-inclusive: its top-level field slots followed by one
    // group-record slot per unkeyed group, in declaration order. The verifier ties the
    // field slots to the durable member tree's fields and each trailing group slot to a
    // `Group` member, so this one record type serves both the durable graph and the
    // storeless value model.
    field_defs.extend(group_slot_defs);
    draft.set_record_fields(type_id, field_defs);
    let info = &mut registry.records[index];
    info.fields = fields;
    info.groups = groups;
    Ok(())
}

/// The direct scalar/enum leaves of an unkeyed group, in declaration order,
/// returning both the registry field infos and the image field defs. A keyed leaf,
/// a nested group or keyed branch inside the group, or a non-value leaf type is a
/// precise `check.unsupported` that skips only that leaf. Nested groups and
/// group-scoped branches are deferred; reporting keeps them from silently dropping.
fn build_group_leaves(
    draft: &mut ImageDraft,
    registry: &TypeRegistry,
    group: &GroupDecl,
    file: &str,
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Result<(Vec<FieldInfo>, Vec<FieldDef>), GenericInvariant> {
    let mut fields = Vec::new();
    let mut field_defs = Vec::new();
    for member in &group.members {
        let field = match member {
            ResourceMember::Field(field) => field,
            ResourceMember::Group(inner) => {
                let what = if inner.keys.is_empty() {
                    "a nested group"
                } else {
                    "a keyed branch inside a group"
                };
                diagnostics.push(unsupported(file, inner.span, what));
                continue;
            }
        };
        if !field.keys.is_empty() {
            diagnostics.push(unsupported(file, field.span, "a keyed field"));
            continue;
        }
        let field_ty = match registry.resolve_garg(
            draft,
            &field.ty,
            MintSite {
                file,
                span: field.ty.span(),
            },
        ) {
            Ok(ty @ (GArg::Scalar(_) | GArg::Nominal(_) | GArg::Struct(_) | GArg::Enum(_))) => ty,
            Ok(_) | Err(ResolveError::Refusal(ResolveRefusal::Unsupported)) => {
                diagnostics.push(unsupported(file, field.ty.span(), "this group field type"));
                continue;
            }
            Err(ResolveError::Refusal(ResolveRefusal::Limit)) => continue,
            Err(ResolveError::Invariant(invariant)) => return Err(invariant),
        };
        let field_name_id = draft.intern_string(&field.name);
        field_defs.push(FieldDef {
            name: field_name_id,
            ty: field_ty.image(),
            required: field.required,
        });
        fields.push(FieldInfo {
            name: field.name.clone(),
            ty: field_ty,
            required: field.required,
        });
    }
    Ok((fields, field_defs))
}

/// Reject a cycle in the value-containment graph at check time: a struct, record,
/// or enum that (directly or transitively) contains itself would be an infinite
/// value. Edges run from a product's fields and an enum's payload leaves to the
/// value types they name, including through the built-in `Option`/`Result`
/// instantiations minted during field resolution. Every struct or record on a cycle
/// is reported at its declaration with the cycle path; the verifier independently
/// re-rejects any cycle that still reaches it, so this is a source-facing check, not
/// the trust boundary.
pub(crate) fn reject_value_cycles(
    registry: &TypeRegistry,
    structs: &[(String, &StructDecl)],
    resources: &[(String, &ResourceDecl)],
    diagnostics: &mut Vec<SourceDiagnostic>,
) -> Result<(), GenericInvariant> {
    let graph = ValueGraph::build(registry)?;
    for info in &registry.structs {
        if let Some(path) = graph.cycle_through(ValueNode::Record(info.type_id)) {
            let (file, span) = structs
                .iter()
                .find(|(_, decl)| decl.name == info.name)
                .map(|(file, decl)| (file.clone(), decl.name_span))
                .expect("a reserved struct has a surviving declaration");
            diagnostics.push(value_cycle_diagnostic(&file, span, &info.name, &path));
        }
    }
    for record in &registry.records {
        if let Some(path) = graph.cycle_through(ValueNode::Record(record.type_id)) {
            let (file, span) = resources
                .iter()
                .find(|(_, decl)| decl.name == record.name)
                .map(|(file, decl)| (file.clone(), decl.name_span))
                .expect("a reserved record has a surviving declaration");
            diagnostics.push(value_cycle_diagnostic(&file, span, &record.name, &path));
        }
    }
    // A monomorphized generic type on a cycle (`Tree[int]` containing `Tree[int]`)
    // is an ordinary record/enum cycle per instantiation; report each once at its
    // template's declaration.
    let mut reported: Vec<usize> = Vec::new();
    for inst in &registry.generics.borrow().type_insts {
        if registry.ready_inst_body(inst)?.is_none() {
            continue;
        }
        let node = match inst.id {
            TypeInstId::Record(ty) => ValueNode::Record(ty),
            TypeInstId::Enum(id) => ValueNode::Enum(id),
        };
        if reported.contains(&inst.template) {
            continue;
        }
        if let Some(path) = graph.cycle_through(node) {
            reported.push(inst.template);
            let template = &registry.type_templates[inst.template];
            diagnostics.push(value_cycle_diagnostic(
                &template.file,
                template.name_span,
                &template.name,
                &path,
            ));
        }
    }
    Ok(())
}

fn value_cycle_diagnostic(
    file: &str,
    span: SourceSpan,
    name: &str,
    path: &[String],
) -> SourceDiagnostic {
    SourceDiagnostic::at(
        Code::CheckRecursion.as_str(),
        file,
        span,
        format!(
            "value type `{name}` contains itself through the cycle {}",
            path.join(" -> ")
        ),
    )
}

/// A node in the value-containment graph: a record type (the resource record or a
/// struct — both are image records) or an enum type (a user enum or a built-in
/// `Option`/`Result` instantiation).
#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueNode {
    Record(TypeId),
    Enum(EnumId),
}

/// The value-containment graph over the project's records and enums, used to prove
/// acyclicity at check time.
struct ValueGraph {
    nodes: Vec<ValueNode>,
    labels: Vec<String>,
    edges: Vec<Vec<usize>>,
}

impl ValueGraph {
    fn build(registry: &TypeRegistry) -> Result<Self, GenericInvariant> {
        let mut nodes: Vec<ValueNode> = Vec::new();
        let mut labels: Vec<String> = Vec::new();
        let mut targets: Vec<Vec<GArg>> = Vec::new();
        let mut push = |node: ValueNode, label: String, outgoing: Vec<GArg>| {
            nodes.push(node);
            labels.push(label);
            targets.push(outgoing);
        };
        for record in &registry.records {
            push(
                ValueNode::Record(record.type_id),
                record.name.clone(),
                record.fields.iter().map(|field| field.ty).collect(),
            );
        }
        for info in &registry.structs {
            push(
                ValueNode::Record(info.type_id),
                info.name.clone(),
                info.fields.iter().map(|field| field.ty).collect(),
            );
        }
        for info in &registry.enums {
            push(ValueNode::Enum(info.enum_id), info.name.clone(), Vec::new());
        }
        for inst in &registry.generics.borrow().type_insts {
            let Some(body) = registry.ready_inst_body(inst)? else {
                continue;
            };
            let node = match inst.id {
                TypeInstId::Record(ty) => ValueNode::Record(ty),
                TypeInstId::Enum(id) => ValueNode::Enum(id),
            };
            let label = registry
                .inst_spelling(inst.id)
                .unwrap_or_else(|| "instantiation".to_string());
            let outgoing = match body {
                InstBody::Struct(fields) => fields.iter().map(|(_, arg)| *arg).collect(),
                InstBody::Enum(variants) => variants
                    .iter()
                    .flat_map(|variant| variant.payload.iter().map(|(_, arg)| *arg))
                    .collect(),
            };
            push(node, label, outgoing);
        }

        // Image IDs are dense within their record and enum domains. Parallel dense
        // maps keep edge construction O(V + E) without adding a second semantic
        // classifier or a whole-cache lookup index.
        let record_len = nodes
            .iter()
            .filter_map(|node| match node {
                ValueNode::Record(id) => Some(id.index() as usize + 1),
                ValueNode::Enum(_) => None,
            })
            .max()
            .unwrap_or(0);
        let enum_len = nodes
            .iter()
            .filter_map(|node| match node {
                ValueNode::Enum(id) => Some(id.index() as usize + 1),
                ValueNode::Record(_) => None,
            })
            .max()
            .unwrap_or(0);
        let mut record_index = vec![None; record_len];
        let mut enum_index = vec![None; enum_len];
        for (index, node) in nodes.iter().copied().enumerate() {
            match node {
                ValueNode::Record(id) => record_index[id.index() as usize] = Some(index),
                ValueNode::Enum(id) => enum_index[id.index() as usize] = Some(index),
            }
        }
        let index_of = |target: ValueNode| match target {
            ValueNode::Record(id) => record_index.get(id.index() as usize).copied().flatten(),
            ValueNode::Enum(id) => enum_index.get(id.index() as usize).copied().flatten(),
        };
        let arg_target = |arg: GArg| match arg {
            GArg::Struct(ty) | GArg::Group(ty) => Some(ValueNode::Record(ty)),
            GArg::Enum(id) => Some(ValueNode::Enum(id)),
            // A collection is a finite value (an empty list/map terminates), so a
            // field reached only through one is not an infinite value: it adds no
            // containment edge, and `struct Node { kids: List[Node] }` is admitted.
            // A `Param` never enters the real registry's value graph (the cycle
            // check runs only on concrete named types).
            GArg::Scalar(_) | GArg::Nominal(_) | GArg::Collection(_) | GArg::Param(_) => None,
        };
        let mut edges: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (from, outgoing) in targets.iter().enumerate() {
            for &arg in outgoing {
                if let Some(target) = arg_target(arg)
                    && let Some(to) = index_of(target)
                {
                    edges[from].push(to);
                }
            }
        }
        Ok(ValueGraph {
            nodes,
            labels,
            edges,
        })
    }

    /// The label path of a cycle that passes through `node`, or `None` if `node` is
    /// not on any cycle. The path starts and ends at `node`'s label.
    fn cycle_through(&self, node: ValueNode) -> Option<Vec<String>> {
        let start = self.nodes.iter().position(|n| *n == node)?;
        let mut trail: Vec<usize> = Vec::new();
        let mut visited = vec![false; self.nodes.len()];
        if self.reaches(start, start, &mut visited, &mut trail) {
            let mut path: Vec<String> = trail.iter().map(|i| self.labels[*i].clone()).collect();
            path.push(self.labels[start].clone());
            return Some(path);
        }
        None
    }

    /// Whether `current` can reach `target` following one or more edges, recording
    /// the traversal in `trail`. A DFS bounded by `visited`; the graph is finite.
    fn reaches(
        &self,
        current: usize,
        target: usize,
        visited: &mut [bool],
        trail: &mut Vec<usize>,
    ) -> bool {
        trail.push(current);
        for &next in &self.edges[current] {
            if next == target {
                return true;
            }
            if !visited[next] {
                visited[next] = true;
                if self.reaches(next, target, visited, trail) {
                    return true;
                }
            }
        }
        trail.pop();
        false
    }
}

/// The canonical angle-form display spelling of a bare value-type argument,
/// recursing through nested generic instantiations. Shared by cycle labels and
/// diagnostics. The durable-anchor twin is [`garg_anchor_spelling`].
pub(crate) fn garg_spelling(registry: &TypeRegistry, arg: GArg) -> String {
    match arg {
        GArg::Scalar(scalar) => scalar.spelling().to_string(),
        GArg::Nominal(id) => registry.nominal(id).name.clone(),
        GArg::Struct(ty) => registry
            .inst_spelling(TypeInstId::Record(ty))
            .or_else(|| registry.struct_by_type(ty).map(|info| info.name.clone()))
            .or_else(|| {
                registry
                    .by_name_for_type(ty)
                    .map(|record| record.name.clone())
            })
            .unwrap_or_else(|| "struct".to_string()),
        GArg::Group(ty) => registry
            .group_by_type(ty)
            .map(|group| group.name.clone())
            .unwrap_or_else(|| "group".to_string()),
        GArg::Enum(id) => registry
            .inst_spelling(TypeInstId::Enum(id))
            .or_else(|| registry.enum_by_id(id).map(|info| info.name.clone()))
            .unwrap_or_else(|| "enum".to_string()),
        GArg::Collection(idx) => registry.collection_spelling(idx),
        // A `Param` never enters the real registry's cycle labels; it only exists
        // in the discarded template-check draft.
        GArg::Param(index) => format!("<type parameter {index}>"),
    }
}

/// The durable-anchor spelling of a bare value-type argument: the space-free,
/// bracket-form opaque-ledger twin of [`garg_spelling`], recursing through nested
/// generic instantiations. It never calls the angle-form display owner, so the
/// ledger bytes stay byte-stable and independent of diagnostic spelling. The
/// deliberate near-duplication is the isolation boundary the durable identity relies
/// on; do not merge the two behind a shared delimiter policy.
fn garg_anchor_spelling(registry: &TypeRegistry, arg: GArg) -> Result<String, GenericInvariant> {
    Ok(match arg {
        GArg::Scalar(scalar) => scalar.spelling().to_string(),
        GArg::Nominal(id) => registry.nominal(id).name.clone(),
        GArg::Struct(ty) => registry
            .inst_anchor_spelling(TypeInstId::Record(ty))?
            .or_else(|| registry.struct_by_type(ty).map(|info| info.name.clone()))
            .or_else(|| {
                registry
                    .by_name_for_type(ty)
                    .map(|record| record.name.clone())
            })
            .unwrap_or_else(|| "struct".to_string()),
        GArg::Group(ty) => registry
            .group_by_type(ty)
            .map(|group| group.name.clone())
            .unwrap_or_else(|| "group".to_string()),
        GArg::Enum(id) => registry
            .inst_anchor_spelling(TypeInstId::Enum(id))?
            .or_else(|| registry.enum_by_id(id).map(|info| info.name.clone()))
            .unwrap_or_else(|| "enum".to_string()),
        GArg::Collection(idx) => registry.collection_anchor_spelling(idx)?,
        // A `Param` never reaches a durable anchor: the real registry is fully
        // monomorphized before an enum's identity is resolved. The space-free token
        // preserves the no-spaces ledger-path invariant for the impossible case.
        GArg::Param(index) => format!("<typeparameter{index}>"),
    })
}

fn scalar_of(ty: &TypeExpr) -> Option<ScalarType> {
    match ty {
        TypeExpr::Name { text, .. } => ScalarType::from_spelling(text),
        _ => None,
    }
}

/// The diagnostic for a declaration that reuses a built-in generic type name.
fn reserved_name(file: &str, span: SourceSpan, name: &str) -> SourceDiagnostic {
    SourceDiagnostic::at(
        Code::CheckNameConflict.as_str(),
        file,
        span,
        format!("`{name}` is a built-in generic type and cannot be redeclared"),
    )
}

fn unsupported(file: &str, span: SourceSpan, subject: &str) -> SourceDiagnostic {
    SourceDiagnostic::at(
        Code::CheckUnsupported.as_str(),
        file,
        span,
        format!("{subject} is not yet supported on the beta line"),
    )
}

#[cfg(test)]
mod instantiation_state_tests {
    use super::*;
    use marrow_syntax::{Declaration, parse_source};

    fn name(text: &str) -> TypeExpr {
        TypeExpr::Name {
            text: text.to_string(),
            span: SourceSpan::default(),
        }
    }

    fn apply(head: &str, args: Vec<TypeExpr>) -> TypeExpr {
        TypeExpr::Apply {
            head: head.to_string(),
            args,
            span: SourceSpan::default(),
        }
    }

    fn template(name: &str, fields: Vec<(&str, TypeExpr)>) -> TypeTemplate {
        TypeTemplate {
            name: name.to_string(),
            file: "src/main.mw".to_string(),
            name_span: SourceSpan::default(),
            reserved: None,
            type_params: vec![("T".to_string(), None)],
            body: TemplateBody::Struct(
                fields
                    .into_iter()
                    .map(|(field, ty)| (field.to_string(), ty))
                    .collect(),
            ),
        }
    }

    fn enum_template(name: &str, payload: TypeExpr) -> TypeTemplate {
        TypeTemplate {
            name: name.to_string(),
            file: "src/main.mw".to_string(),
            name_span: SourceSpan::default(),
            reserved: None,
            type_params: vec![("T".to_string(), None)],
            body: TemplateBody::Enum(vec![TemplateVariant {
                name: "value".to_string(),
                payload: vec![TemplatePayload {
                    name: "item".to_string(),
                    ty: payload,
                }],
            }]),
        }
    }

    fn registry(templates: Vec<TypeTemplate>) -> TypeRegistry {
        TypeRegistry {
            aliases: BTreeMap::new(),
            nominals: Vec::new(),
            structs: Vec::new(),
            enums: Vec::new(),
            records: Vec::new(),
            type_templates: templates,
            generics: RefCell::default(),
            collections: RefCell::default(),
            build_invariant: None,
        }
    }

    fn site(line: u32) -> MintSite<'static> {
        MintSite {
            file: "src/main.mw",
            span: SourceSpan {
                line,
                column: 9,
                ..SourceSpan::default()
            },
        }
    }

    fn row<'a>(registry: &'a TypeRegistry, name: &str) -> std::cell::Ref<'a, TypeInst> {
        std::cell::Ref::map(registry.generics.borrow(), |generics| {
            generics
                .type_insts
                .iter()
                .find(|inst| registry.type_templates[inst.template].name == name)
                .expect("named row exists")
        })
    }

    #[derive(Debug, PartialEq, Eq)]
    enum StableLimit {
        Open,
        Pending(SourceDiagnostic),
        Reported,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum StableRowState {
        Filling,
        Staged,
        Ready,
        RejectedLimit,
        RejectedUnsupported,
    }

    #[derive(Debug, PartialEq, Eq)]
    struct StableRow {
        template: usize,
        args: Vec<GArg>,
        id: TypeInstId,
        state: StableRowState,
        body: Option<StableBody>,
        dependents: Vec<usize>,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum StableBody {
        Struct(Vec<(String, GArg)>),
        Enum(Vec<(String, Vec<(String, GArg)>)>),
    }

    fn stable_body(body: &InstBody) -> StableBody {
        match body {
            InstBody::Struct(fields) => StableBody::Struct(fields.clone()),
            InstBody::Enum(variants) => StableBody::Enum(
                variants
                    .iter()
                    .map(|variant| (variant.name.clone(), variant.payload.clone()))
                    .collect(),
            ),
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct StableSnapshot {
        rows: Vec<StableRow>,
        collections: Vec<CollSpec>,
        fn_base: u16,
        functions: Vec<(usize, Vec<GArg>, u16)>,
        queue: Vec<(usize, Vec<GArg>, u16)>,
        fill_batch_start: Option<usize>,
        fill_rows: Vec<(TypeInstKey, usize)>,
        fill_stack: Vec<usize>,
        fill_failures: Vec<(usize, ResolveRefusal)>,
        limit: StableLimit,
        payloads: Vec<SourceDiagnostic>,
        build_invariant: Option<GenericInvariant>,
    }

    fn stable_snapshot(registry: &TypeRegistry) -> StableSnapshot {
        let generics = registry.generics.borrow();
        let rows = generics
            .type_insts
            .iter()
            .map(|inst| {
                let (state, body) = match &inst.state {
                    TypeInstState::Filling { staged: None } => (StableRowState::Filling, None),
                    TypeInstState::Filling { staged: Some(body) } => {
                        (StableRowState::Staged, Some(stable_body(body)))
                    }
                    TypeInstState::Ready(body) => (StableRowState::Ready, Some(stable_body(body))),
                    TypeInstState::Rejected(ResolveRefusal::Limit) => {
                        (StableRowState::RejectedLimit, None)
                    }
                    TypeInstState::Rejected(ResolveRefusal::Unsupported) => {
                        (StableRowState::RejectedUnsupported, None)
                    }
                };
                StableRow {
                    template: inst.template,
                    args: inst.args.clone(),
                    id: inst.id,
                    state,
                    body,
                    dependents: inst.dependents.clone(),
                }
            })
            .collect();
        let functions = generics
            .fn_insts
            .iter()
            .map(|inst| (inst.template, inst.args.clone(), inst.func))
            .collect();
        let queue = generics
            .fn_queue
            .iter()
            .map(|inst| (inst.template, inst.args.clone(), inst.func))
            .collect();
        let limit = match &generics.limit {
            LimitState::Open => StableLimit::Open,
            LimitState::Pending(diagnostic) => StableLimit::Pending(diagnostic.clone()),
            LimitState::Reported => StableLimit::Reported,
        };
        StableSnapshot {
            rows,
            collections: registry.collections.borrow().clone(),
            fn_base: generics.fn_base,
            functions,
            queue,
            fill_batch_start: generics.fill_batch_start,
            fill_rows: generics
                .fill_rows
                .iter()
                .map(|(key, index)| (*key, *index))
                .collect(),
            fill_stack: generics.fill_stack.clone(),
            fill_failures: generics.fill_failures.clone(),
            limit,
            payloads: generics.collection_payloads.clone(),
            build_invariant: registry.build_invariant,
        }
    }

    fn active_registry() -> TypeRegistry {
        let registry = registry(vec![template("Active", vec![("value", name("T"))])]);
        let mut draft = ImageDraft::new();
        registry
            .mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(1))
            .expect("seed row mints ready");
        let mut generics = registry.generics.borrow_mut();
        let prior = std::mem::replace(
            &mut generics.type_insts[0].state,
            TypeInstState::Rejected(ResolveRefusal::Unsupported),
        );
        let TypeInstState::Ready(body) = prior else {
            panic!("seed row is Ready")
        };
        generics.type_insts[0].state = TypeInstState::Filling { staged: Some(body) };
        generics.fill_batch_start = Some(0);
        let id = generics.type_insts[0].id;
        generics.fill_rows.insert(id.into(), 0);
        drop(generics);
        registry
    }

    fn cache_invariant_name(cause: GenericCacheInvariant) -> &'static str {
        match cause {
            GenericCacheInvariant::ActiveBatchMissing => "active batch missing",
            GenericCacheInvariant::ActiveBatchRange => "active batch range",
            GenericCacheInvariant::ActiveRowCardinality => "active row cardinality",
            GenericCacheInvariant::ActiveRowKeyMismatch => "active row key mismatch",
            GenericCacheInvariant::ActiveFillStackNotEmpty => "active fill stack not empty",
            GenericCacheInvariant::FailureIndexOutOfRange => "failure index out of range",
            GenericCacheInvariant::DependentIndexOutOfRange => "dependent index out of range",
            GenericCacheInvariant::StableRowInActiveBatch => "stable row in active batch",
            GenericCacheInvariant::IncompleteRowWithoutRefusal => "incomplete row without refusal",
            GenericCacheInvariant::FillingReuseOutsideBatch => "Filling reuse outside batch",
            GenericCacheInvariant::SettledRowMissing => "settled row missing",
            GenericCacheInvariant::SettledRowStillFilling => "settled row still Filling",
            GenericCacheInvariant::FillStackMismatch => "fill stack mismatch",
        }
    }

    #[test]
    fn settlement_precommit_faults_are_exact_and_read_only() {
        #[derive(Clone, Copy)]
        enum Fault {
            MissingBatch,
            BatchRange,
            NonemptyStack,
            RowCardinality,
            RowKey,
            FailureRange,
            StableRow,
            DependentRange,
            IncompleteRow,
        }

        let cases = [
            (
                Fault::MissingBatch,
                GenericCacheInvariant::ActiveBatchMissing,
            ),
            (Fault::BatchRange, GenericCacheInvariant::ActiveBatchRange),
            (
                Fault::NonemptyStack,
                GenericCacheInvariant::ActiveFillStackNotEmpty,
            ),
            (
                Fault::RowCardinality,
                GenericCacheInvariant::ActiveRowCardinality,
            ),
            (Fault::RowKey, GenericCacheInvariant::ActiveRowKeyMismatch),
            (
                Fault::FailureRange,
                GenericCacheInvariant::FailureIndexOutOfRange,
            ),
            (
                Fault::StableRow,
                GenericCacheInvariant::StableRowInActiveBatch,
            ),
            (
                Fault::DependentRange,
                GenericCacheInvariant::DependentIndexOutOfRange,
            ),
            (
                Fault::IncompleteRow,
                GenericCacheInvariant::IncompleteRowWithoutRefusal,
            ),
        ];

        for (fault, expected) in cases {
            let registry = active_registry();
            {
                let mut generics = registry.generics.borrow_mut();
                match fault {
                    Fault::MissingBatch => generics.fill_batch_start = None,
                    Fault::BatchRange => generics.fill_batch_start = Some(2),
                    Fault::NonemptyStack => generics.fill_stack.push(0),
                    Fault::RowCardinality => generics.fill_rows.clear(),
                    Fault::RowKey => {
                        let key = TypeInstKey::from(generics.type_insts[0].id);
                        generics.fill_rows.insert(key, 1);
                    }
                    Fault::FailureRange => generics
                        .fill_failures
                        .push((1, ResolveRefusal::Unsupported)),
                    Fault::StableRow => {
                        let prior = std::mem::replace(
                            &mut generics.type_insts[0].state,
                            TypeInstState::Rejected(ResolveRefusal::Unsupported),
                        );
                        let TypeInstState::Filling { staged: Some(body) } = prior else {
                            panic!("active row has a staged body")
                        };
                        generics.type_insts[0].state = TypeInstState::Ready(body);
                    }
                    Fault::DependentRange => generics.type_insts[0].dependents.push(1),
                    Fault::IncompleteRow => {
                        generics.type_insts[0].state = TypeInstState::Filling { staged: None };
                    }
                }
            }
            let before = stable_snapshot(&registry);
            assert_eq!(
                registry.settle_fill_batch(),
                Err(ResolveError::Invariant(GenericInvariant::CacheState(
                    expected
                ))),
                "{}",
                cache_invariant_name(expected)
            );
            assert_eq!(stable_snapshot(&registry), before);
        }
    }

    #[test]
    fn nonsettlement_cache_faults_are_exact_and_read_only() {
        let registry = active_registry();
        registry.generics.borrow_mut().fill_batch_start = None;
        registry.generics.borrow_mut().fill_rows.clear();
        let id = registry.generics.borrow().type_insts[0].id;
        let before = stable_snapshot(&registry);
        let mut draft = ImageDraft::new();
        assert_eq!(
            registry.mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(2),),
            Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::FillingReuseOutsideBatch,
            )))
        );
        assert_eq!(stable_snapshot(&registry), before);

        let missing_before = stable_snapshot(&registry);
        assert_eq!(
            registry.settled_type_result(1, id),
            Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::SettledRowMissing,
            )))
        );
        assert_eq!(stable_snapshot(&registry), missing_before);

        let filling_before = stable_snapshot(&registry);
        assert_eq!(
            registry.settled_type_result(0, id),
            Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::SettledRowStillFilling,
            )))
        );
        assert_eq!(stable_snapshot(&registry), filling_before);

        registry.generics.borrow_mut().fill_stack.push(1);
        let stack_before = stable_snapshot(&registry);
        assert_eq!(
            registry.finish_fill_stack(0),
            Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::FillStackMismatch,
            )))
        );
        assert_eq!(stable_snapshot(&registry), stack_before);
    }

    #[test]
    fn failed_fill_rejects_reverse_dependent_rows_without_poisoning_siblings() {
        let registry = registry(vec![
            template("Good", vec![("value", name("T"))]),
            template(
                "Outer",
                vec![
                    ("good", apply("Good", vec![name("T")])),
                    ("inner", apply("Inner", vec![name("T")])),
                    ("bad", apply("Missing", vec![name("T")])),
                ],
            ),
            template("Inner", vec![("outer", apply("Outer", vec![name("T")]))]),
        ]);
        let mut draft = ImageDraft::new();
        assert_eq!(
            registry.mint_type_instance(&mut draft, 1, &[GArg::Scalar(ScalarType::Int)], site(10),),
            Err(ResolveError::Refusal(ResolveRefusal::Unsupported))
        );

        assert!(matches!(
            row(&registry, "Good").state,
            TypeInstState::Ready(_)
        ));
        assert!(matches!(
            row(&registry, "Outer").state,
            TypeInstState::Rejected(ResolveRefusal::Unsupported)
        ));
        assert!(matches!(
            row(&registry, "Inner").state,
            TypeInstState::Rejected(ResolveRefusal::Unsupported)
        ));
        let (outer_id, before) = {
            let generics = registry.generics.borrow();
            (generics.type_insts[0].id, generics.type_insts.len())
        };
        assert_eq!(
            registry.mint_type_instance(&mut draft, 1, &[GArg::Scalar(ScalarType::Int)], site(20),),
            Err(ResolveError::Refusal(ResolveRefusal::Unsupported))
        );
        let generics = registry.generics.borrow();
        assert_eq!(generics.type_insts.len(), before);
        assert_eq!(generics.type_insts[0].id, outer_id);
        assert!(generics.fill_stack.is_empty());
        assert!(
            generics
                .type_insts
                .iter()
                .all(|inst| !matches!(inst.state, TypeInstState::Filling { .. }))
        );
    }

    #[test]
    fn collection_substitution_edges_reject_dependents_of_a_failed_outer_row() {
        let registry = registry(vec![
            template(
                "Outer",
                vec![
                    (
                        "child",
                        apply(
                            "Child",
                            vec![apply("List", vec![apply("Outer", vec![name("T")])])],
                        ),
                    ),
                    ("bad", apply("Missing", vec![name("T")])),
                ],
            ),
            template("Child", vec![("value", name("T"))]),
        ]);
        let mut draft = ImageDraft::new();
        assert_eq!(
            registry.mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(10),),
            Err(ResolveError::Refusal(ResolveRefusal::Unsupported))
        );
        assert!(matches!(
            row(&registry, "Outer").state,
            TypeInstState::Rejected(ResolveRefusal::Unsupported)
        ));
        assert!(matches!(
            row(&registry, "Child").state,
            TypeInstState::Rejected(ResolveRefusal::Unsupported)
        ));
    }

    #[test]
    fn mixed_fill_refusals_join_to_limit_without_poisoning_an_independent_row() {
        for failures in [
            vec![(0, ResolveRefusal::Unsupported), (1, ResolveRefusal::Limit)],
            vec![(1, ResolveRefusal::Limit), (0, ResolveRefusal::Unsupported)],
        ] {
            let registry = registry(vec![
                template("Outer", vec![("value", name("T"))]),
                template("Dependency", vec![("value", name("T"))]),
                template("Sibling", vec![("value", name("T"))]),
            ]);
            let mut draft = ImageDraft::new();
            for template in 0..3 {
                registry
                    .mint_type_instance(
                        &mut draft,
                        template,
                        &[GArg::Scalar(ScalarType::Int)],
                        site(template as u32 + 1),
                    )
                    .expect("seed row mints ready");
            }

            let outer_id = {
                let mut generics = registry.generics.borrow_mut();
                for inst in &mut generics.type_insts {
                    let prior = std::mem::replace(
                        &mut inst.state,
                        TypeInstState::Rejected(ResolveRefusal::Unsupported),
                    );
                    let TypeInstState::Ready(body) = prior else {
                        panic!("seed row is ready")
                    };
                    inst.state = TypeInstState::Filling { staged: Some(body) };
                }
                generics.fill_batch_start = Some(0);
                generics.fill_rows = generics
                    .type_insts
                    .iter()
                    .enumerate()
                    .map(|(index, inst)| (TypeInstKey::from(inst.id), index))
                    .collect();
                // Outer depends on Dependency; Sibling is in the same batch but has
                // no path to either refusal and must remain Ready.
                generics.type_insts[1].dependents.push(0);
                generics.fill_failures = failures;
                generics.type_insts[0].id
            };

            registry
                .settle_fill_batch()
                .expect("well-formed provisional batch settles");
            assert_eq!(
                registry.settled_type_result(0, outer_id),
                Err(ResolveError::Refusal(ResolveRefusal::Limit)),
                "the settled row, not its local Unsupported, owns the return"
            );
            assert!(matches!(
                row(&registry, "Outer").state,
                TypeInstState::Rejected(ResolveRefusal::Limit)
            ));
            assert!(matches!(
                row(&registry, "Dependency").state,
                TypeInstState::Rejected(ResolveRefusal::Limit)
            ));
            assert!(matches!(
                row(&registry, "Sibling").state,
                TypeInstState::Ready(_)
            ));
            let generics = registry.generics.borrow();
            assert!(generics.fill_batch_start.is_none());
            assert!(generics.fill_rows.is_empty());
            assert!(generics.fill_stack.is_empty());
            assert!(generics.fill_failures.is_empty());
            assert_eq!(generics.fill_failures.capacity(), 0);
            assert!(generics.type_insts.iter().all(|inst| {
                !matches!(inst.state, TypeInstState::Filling { .. })
                    && inst.dependents.is_empty()
                    && inst.dependents.capacity() == 0
            }));
        }
    }

    #[test]
    fn divergent_limit_rejects_dependents_and_reports_once() {
        let registry = registry(vec![template(
            "Grow",
            vec![("next", apply("Grow", vec![apply("List", vec![name("T")])]))],
        )]);
        let mut draft = ImageDraft::new();
        assert_eq!(
            registry.mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(10),),
            Err(ResolveError::Refusal(ResolveRefusal::Limit))
        );
        let (first_row_id, before) = {
            let generics = registry.generics.borrow();
            (generics.type_insts[0].id, generics.type_insts.len())
        };
        assert!(
            registry
                .generics
                .borrow()
                .type_insts
                .iter()
                .all(|inst| matches!(inst.state, TypeInstState::Rejected(ResolveRefusal::Limit)))
        );
        assert!(registry.generics.borrow().fill_stack.is_empty());
        let first = registry.take_generic_diagnostics().into_ordered();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].code, Code::CheckInstantiationLimit.as_str());
        assert_eq!((first[0].line, first[0].column), (10, 9));
        assert_eq!(
            registry.mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(20),),
            Err(ResolveError::Refusal(ResolveRefusal::Limit))
        );
        let generics = registry.generics.borrow();
        assert_eq!(generics.type_insts.len(), before);
        assert_eq!(generics.type_insts[0].id, first_row_id);
        drop(generics);
        assert!(
            registry
                .take_generic_diagnostics()
                .into_ordered()
                .is_empty()
        );
    }

    #[test]
    fn rejected_rows_are_displayable_but_not_semantic_or_anchor_ready() {
        let registry = registry(vec![enum_template(
            "Bad",
            apply("Missing", vec![name("T")]),
        )]);
        let mut draft = ImageDraft::new();
        assert_eq!(
            registry.mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(10),),
            Err(ResolveError::Refusal(ResolveRefusal::Unsupported))
        );
        let id = row(&registry, "Bad").id;
        let TypeInstId::Enum(enum_id) = id else {
            panic!("enum template reserves an enum id")
        };
        assert_eq!(registry.inst_spelling(id).as_deref(), Some("Bad<int>"));
        assert!(registry.instantiation_of(id).unwrap().is_none());
        assert!(registry.type_inst_body(id).unwrap().is_none());
        assert!(registry.enum_variants(enum_id).unwrap().is_none());
        assert!(registry.enum_anchor_spelling(enum_id).unwrap().is_none());
        assert!(
            ValueGraph::build(&registry)
                .unwrap()
                .nodes
                .iter()
                .all(|node| *node != ValueNode::Enum(enum_id))
        );

        registry.generics.borrow_mut().type_insts[0].state =
            TypeInstState::Filling { staged: None };
        assert!(registry.inst_spelling(id).is_none());
        assert!(registry.instantiation_of(id).unwrap().is_none());
        assert!(registry.type_inst_body(id).unwrap().is_none());
        assert!(registry.enum_variants(enum_id).unwrap().is_none());
        assert!(registry.enum_anchor_spelling(enum_id).unwrap().is_none());
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
    }

    #[test]
    fn proof_clone_is_stable_isolated_and_transfers_once() {
        let registry = registry(vec![
            template("Leaf", vec![("value", name("T"))]),
            enum_template("Choice", apply("Leaf", vec![name("T")])),
            template(
                "Composite",
                vec![
                    ("scalar", name("T")),
                    ("record", apply("Leaf", vec![name("T")])),
                    ("enum", apply("Choice", vec![name("T")])),
                    ("collection", apply("List", vec![name("T")])),
                ],
            ),
        ]);
        let mut draft = ImageDraft::new();
        let scalar = GArg::Scalar(ScalarType::Int);
        let leaf_id = registry
            .mint_type_instance(&mut draft, 0, &[scalar], site(2))
            .expect("stable record seed mints");
        let TypeInstId::Record(leaf_record) = leaf_id else {
            panic!("Leaf is a struct template")
        };
        let choice_id = registry
            .mint_type_instance(&mut draft, 1, &[scalar], site(3))
            .expect("stable enum seed mints");
        let TypeInstId::Enum(choice_enum) = choice_id else {
            panic!("Choice is an enum template")
        };
        let collection = registry
            .instantiate_list(&mut draft, scalar)
            .expect("aligned collection owners mint");
        let composite_id = registry
            .mint_type_instance(&mut draft, 2, &[scalar], site(4))
            .expect("representative record seed mints");
        registry.set_fn_base(37);
        let reserved = registry
            .reserve_fn_instance(7, vec![scalar], site(5))
            .expect("stable function row reserves");
        assert_eq!(reserved, 37);
        let before = stable_snapshot(&registry);
        assert_eq!(
            before.rows,
            vec![
                StableRow {
                    template: 0,
                    args: vec![scalar],
                    id: leaf_id,
                    state: StableRowState::Ready,
                    body: Some(StableBody::Struct(vec![("value".to_string(), scalar)])),
                    dependents: Vec::new(),
                },
                StableRow {
                    template: 1,
                    args: vec![scalar],
                    id: choice_id,
                    state: StableRowState::Ready,
                    body: Some(StableBody::Enum(vec![(
                        "value".to_string(),
                        vec![("item".to_string(), GArg::Struct(leaf_record))],
                    )])),
                    dependents: Vec::new(),
                },
                StableRow {
                    template: 2,
                    args: vec![scalar],
                    id: composite_id,
                    state: StableRowState::Ready,
                    body: Some(StableBody::Struct(vec![
                        ("scalar".to_string(), scalar),
                        ("record".to_string(), GArg::Struct(leaf_record)),
                        ("enum".to_string(), GArg::Enum(choice_enum)),
                        ("collection".to_string(), GArg::Collection(collection)),
                    ])),
                    dependents: Vec::new(),
                },
            ]
        );
        assert_eq!(before.collections, vec![CollSpec::List { elem: scalar }]);
        assert_eq!(before.fn_base, 37);
        assert_eq!(before.functions, vec![(7, vec![scalar], reserved)]);
        assert_eq!(before.queue, vec![(7, vec![scalar], reserved)]);
        let draft_before = draft.encode().expect("stable draft encodes");
        let clone = registry
            .clone_for_generic_check()
            .expect("stable open registry clones");
        assert_eq!(stable_snapshot(&clone), before);
        assert_eq!(
            clone.reserve_fn_instance(7, vec![scalar], site(6)),
            Ok(reserved),
            "the clone reuses the exact nonzero function reservation"
        );
        assert_eq!(stable_snapshot(&clone), before);

        let mut local_draft = draft.clone();
        let local_before = local_draft.encode().expect("proof draft clone encodes");
        assert_eq!(local_before.bytes, draft_before.bytes);
        assert_eq!(local_before.image_id, draft_before.image_id);
        let local_id = clone
            .mint_type_instance(
                &mut local_draft,
                0,
                &[GArg::Scalar(ScalarType::Text)],
                site(28),
            )
            .expect("the clone mints a new isolated row");
        let TypeInstId::Record(local_record) = local_id else {
            panic!("Leaf is a struct template")
        };
        let clone_rows = stable_snapshot(&clone).rows;
        assert_eq!(clone_rows.len(), before.rows.len() + 1);
        assert_eq!(clone_rows[before.rows.len()].id, local_id);
        let marker_name = local_draft.intern_string("after-proof-clone");
        let after_local = local_draft.add_record_type(RecordTypeDef {
            name: marker_name,
            fields: Vec::new(),
        });
        assert_eq!(after_local.index(), local_record.index() + 1);

        let local_collection = clone
            .instantiate_list(&mut local_draft, GArg::Scalar(ScalarType::Text))
            .expect("aligned proof-clone collection owners mint");
        assert_eq!(
            stable_snapshot(&clone).collections,
            vec![
                CollSpec::List { elem: scalar },
                CollSpec::List {
                    elem: GArg::Scalar(ScalarType::Text),
                },
            ],
            "the proof clone gains a distinct collection without mutating the real registry",
        );
        clone.record_collection_payload_rejection(site(29), "Payload", "value", local_collection);
        clone.record_limit(site(30), "the proof clone reached its local bound");
        let outcome = clone.take_generic_diagnostics();
        assert_eq!(stable_snapshot(&registry), before);
        let draft_after = draft.encode().expect("real draft still encodes");
        assert_eq!(draft_after.bytes, draft_before.bytes);
        assert_eq!(draft_after.image_id, draft_before.image_id);
        registry.adopt_generic_diagnostics(outcome);
        let adopted = registry.take_generic_diagnostics().into_ordered();
        assert_eq!(adopted.len(), 2);
        assert_eq!(adopted[0].code, Code::CheckInstantiationLimit.as_str());
        assert_eq!(adopted[1].code, Code::CheckUnsupported.as_str());
        assert!(
            registry
                .take_generic_diagnostics()
                .into_ordered()
                .is_empty()
        );
    }

    #[test]
    fn proof_clone_refuses_every_unstable_fill_or_diagnostic_owner_state() {
        let mut registry = registry(vec![template("Good", vec![("value", name("T"))])]);
        let mut draft = ImageDraft::new();
        registry
            .mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(2))
            .expect("stable seed mints");

        let id = registry.generics.borrow().type_insts[0].id;
        registry.build_invariant = Some(GenericInvariant::ReadyBodyMissing(id));
        let before = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
        registry.build_invariant = None;

        registry.generics.borrow_mut().fill_batch_start = Some(0);
        let before = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
        registry.generics.borrow_mut().fill_batch_start = None;

        let key = TypeInstKey::from(registry.generics.borrow().type_insts[0].id);
        registry.generics.borrow_mut().fill_rows.insert(key, 0);
        let before = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
        registry.generics.borrow_mut().fill_rows.clear();

        registry.generics.borrow_mut().fill_stack.push(0);
        let before = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
        registry.generics.borrow_mut().fill_stack.clear();

        registry
            .generics
            .borrow_mut()
            .fill_failures
            .push((0, ResolveRefusal::Unsupported));
        let before = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
        registry.generics.borrow_mut().fill_failures.clear();

        registry.generics.borrow_mut().type_insts[0]
            .dependents
            .push(0);
        let before = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
        registry.generics.borrow_mut().type_insts[0]
            .dependents
            .clear();

        registry.record_limit(site(9), "the real owner is no longer open");
        let pending = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::LimitOwnerNotOpen
            ))
        ));
        assert_eq!(stable_snapshot(&registry), pending);
        let _ = registry.take_generic_diagnostics();
        let reported = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::LimitOwnerNotOpen
            ))
        ));
        assert!(matches!(pending.limit, StableLimit::Pending(_)));
        assert!(matches!(reported.limit, StableLimit::Reported));
        assert_eq!(stable_snapshot(&registry), reported);
        registry.generics.borrow_mut().limit = LimitState::Open;

        let body = {
            let mut generics = registry.generics.borrow_mut();
            let prior = std::mem::replace(
                &mut generics.type_insts[0].state,
                TypeInstState::Rejected(ResolveRefusal::Unsupported),
            );
            let TypeInstState::Ready(body) = prior else {
                panic!("seed row is ready")
            };
            body
        };
        registry.generics.borrow_mut().type_insts[0].state =
            TypeInstState::Filling { staged: Some(body) };
        let before = stable_snapshot(&registry);
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
    }

    /// An active mutable borrow of the generic owner is a private
    /// coherence failure, not a RefCell unwind.
    #[test]
    fn proof_clone_generics_borrow_conflict_fails_without_unwinding() {
        let registry = registry(Vec::new());
        let before = stable_snapshot(&registry);
        let guard = registry.generics.borrow_mut();
        let result = registry.clone_for_generic_check();
        drop(guard);

        assert!(matches!(
            result,
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
    }

    /// Collection-owner contention is classified independently from
    /// the generic owner and cannot unwind through RefCell.
    #[test]
    fn proof_clone_collections_borrow_conflict_fails_without_unwinding() {
        let registry = registry(Vec::new());
        let before = stable_snapshot(&registry);
        let guard = registry.collections.borrow_mut();
        let result = registry.clone_for_generic_check();
        drop(guard);

        assert!(matches!(
            result,
            Err(GenericInvariant::ProofClone(
                ProofCloneError::UnstableFillState
            ))
        ));
        assert_eq!(stable_snapshot(&registry), before);
    }

    /// Committed reserved rows expose their exact arguments through
    /// the dedicated Option/Result readers.
    #[test]
    fn ready_reserved_option_and_result_readers_preserve_arguments() {
        let registry = registry(reserved_templates());
        let mut draft = ImageDraft::new();
        let option = registry
            .instantiate_reserved_option(&mut draft, GArg::Scalar(ScalarType::Int), site(2))
            .expect("ready Option mints");
        let result_template = registry.reserved_template(Reserved::Result);
        let result = registry
            .mint_type_instance(
                &mut draft,
                result_template,
                &[
                    GArg::Scalar(ScalarType::Text),
                    GArg::Scalar(ScalarType::Bool),
                ],
                site(3),
            )
            .expect("ready Result mints");
        let TypeInstId::Enum(result) = result else {
            panic!("the reserved Result template is enum-shaped")
        };

        assert_eq!(
            registry.as_option(option),
            Ok(Some(GArg::Scalar(ScalarType::Int)))
        );
        assert_eq!(
            registry.as_result(result),
            Ok(Some((
                GArg::Scalar(ScalarType::Text),
                GArg::Scalar(ScalarType::Bool)
            )))
        );
        assert!(matches!(
            registry.type_inst_body(TypeInstId::Enum(option)),
            Ok(Some(InstBody::Enum(ref variants)))
                if variants.len() == 2
                    && variants[0].name == "none"
                    && variants[0].payload.is_empty()
                    && variants[1].name == "some"
                    && variants[1].payload
                        == vec![("value".to_string(), GArg::Scalar(ScalarType::Int))]
        ));
        assert!(matches!(
            registry.type_inst_body(TypeInstId::Enum(result)),
            Ok(Some(InstBody::Enum(ref variants)))
                if variants.len() == 2
                    && variants[0].name == "ok"
                    && variants[0].payload
                        == vec![("value".to_string(), GArg::Scalar(ScalarType::Text))]
                    && variants[1].name == "err"
                    && variants[1].payload
                        == vec![("value".to_string(), GArg::Scalar(ScalarType::Bool))]
        ));
        assert_eq!(
            registry.enum_anchor_spelling(option).unwrap().as_deref(),
            Some("Option[int]")
        );
        assert_eq!(
            registry.enum_anchor_spelling(result).unwrap().as_deref(),
            Some("Result[string,bool]")
        );
    }

    /// Provisional and rejected reserved rows expose neither arguments nor body
    /// shape through any semantic reader, for both Option and Result.
    #[test]
    fn filling_and_rejected_reserved_option_and_result_rows_are_hidden() {
        let registry = registry(reserved_templates());
        let mut draft = ImageDraft::new();
        let option = registry
            .instantiate_reserved_option(&mut draft, GArg::Scalar(ScalarType::Int), site(2))
            .expect("ready Option mints");
        let result_template = registry.reserved_template(Reserved::Result);
        let result = registry
            .mint_type_instance(
                &mut draft,
                result_template,
                &[
                    GArg::Scalar(ScalarType::Text),
                    GArg::Scalar(ScalarType::Bool),
                ],
                site(3),
            )
            .expect("ready Result mints");
        let TypeInstId::Enum(result) = result else {
            panic!("the reserved Result template is enum-shaped")
        };

        {
            let mut generics = registry.generics.borrow_mut();
            for id in [option, result] {
                let inst = generics
                    .type_insts
                    .iter_mut()
                    .find(|inst| inst.id == TypeInstId::Enum(id))
                    .expect("minted reserved row exists");
                let prior = std::mem::replace(
                    &mut inst.state,
                    TypeInstState::Rejected(ResolveRefusal::Unsupported),
                );
                let TypeInstState::Ready(body) = prior else {
                    panic!("minted reserved row is ready")
                };
                inst.state = TypeInstState::Filling { staged: Some(body) };
            }
        }
        assert_reserved_rows_hidden(&registry, option, result);

        {
            let mut generics = registry.generics.borrow_mut();
            for id in [option, result] {
                let inst = generics
                    .type_insts
                    .iter_mut()
                    .find(|inst| inst.id == TypeInstId::Enum(id))
                    .expect("minted reserved row exists");
                inst.state = TypeInstState::Rejected(ResolveRefusal::Unsupported);
            }
        }
        assert_reserved_rows_hidden(&registry, option, result);
    }

    fn assert_reserved_rows_hidden(registry: &TypeRegistry, option: EnumId, result: EnumId) {
        assert!(registry.as_option(option).unwrap().is_none());
        assert!(registry.as_result(result).unwrap().is_none());
        for id in [option, result] {
            let id = TypeInstId::Enum(id);
            assert!(registry.instantiation_of(id).unwrap().is_none());
            assert!(registry.type_inst_body(id).unwrap().is_none());
        }
        assert!(registry.enum_variants(option).unwrap().is_none());
        assert!(registry.enum_variants(result).unwrap().is_none());
        assert!(registry.enum_anchor_spelling(option).unwrap().is_none());
        assert!(registry.enum_anchor_spelling(result).unwrap().is_none());
    }

    /// Absence of the reserved template is a typed owner failure, not
    /// an expectation unwind.
    #[test]
    fn missing_reserved_template_fails_without_unwinding() {
        let registry = registry(Vec::new());
        let mut draft = ImageDraft::new();
        let registry_before = stable_snapshot(&registry);
        let draft_before = draft.encode().expect("empty draft encodes");
        let invariant = take_generic_invariant(registry.instantiate_reserved_option(
            &mut draft,
            GArg::Scalar(ScalarType::Int),
            site(2),
        ));
        let draft_after = draft.encode().expect("failed draft still encodes");

        assert_eq!(
            invariant,
            GenericInvariant::ReservedTemplateMissing(Reserved::Option)
        );
        assert_eq!(stable_snapshot(&registry), registry_before);
        assert_eq!(draft_after.bytes, draft_before.bytes);
        assert_eq!(draft_after.image_id, draft_before.image_id);
    }

    /// A corrupted reserved-template kind fails before it can
    /// unwind or expose the record id as an Option enum id.
    #[test]
    fn reserved_option_wrong_kind_fails_without_unwinding() {
        let mut registry = registry(reserved_templates());
        registry.type_templates[0].body =
            TemplateBody::Struct(vec![("value".to_string(), name("T"))]);
        let mut draft = ImageDraft::new();
        let registry_before = stable_snapshot(&registry);
        let draft_before = draft.encode().expect("empty draft encodes");
        let invariant = take_generic_invariant(registry.instantiate_reserved_option(
            &mut draft,
            GArg::Scalar(ScalarType::Int),
            site(2),
        ));
        let draft_after = draft.encode().expect("failed draft still encodes");

        assert_eq!(
            invariant,
            GenericInvariant::TemplateKindMismatch {
                template: 0,
                expected: TypeInstKind::Enum,
                actual: TypeInstKind::Struct,
            }
        );
        assert_eq!(stable_snapshot(&registry), registry_before);
        assert_eq!(draft_after.bytes, draft_before.bytes);
        assert_eq!(draft_after.image_id, draft_before.image_id);
    }

    #[test]
    fn resolve_garg_reports_exact_missing_option_and_result_templates() {
        for (reserved, head) in [(Reserved::Option, "Option"), (Reserved::Result, "Result")] {
            let templates = reserved_templates()
                .into_iter()
                .filter(|template| template.reserved != Some(reserved))
                .collect();
            let registry = registry(templates);
            let args = match reserved {
                Reserved::Option => vec![name("int")],
                Reserved::Result => vec![name("int"), name("string")],
            };
            let annotation = apply(head, args);
            let mut draft = ImageDraft::new();
            let before = stable_snapshot(&registry);
            let draft_before = draft.encode().expect("empty draft encodes");
            assert_eq!(
                registry.resolve_garg(&mut draft, &annotation, site(2)),
                Err(ResolveError::Invariant(
                    GenericInvariant::ReservedTemplateMissing(reserved)
                ))
            );
            assert_eq!(stable_snapshot(&registry), before);
            let draft_after = draft.encode().expect("failed draft still encodes");
            assert_eq!(draft_after.bytes, draft_before.bytes);
            assert_eq!(draft_after.image_id, draft_before.image_id);
        }
    }

    #[test]
    fn resolve_garg_reports_exact_wrong_option_and_result_template_kinds() {
        for (reserved, head) in [(Reserved::Option, "Option"), (Reserved::Result, "Result")] {
            let mut templates = reserved_templates();
            let template = templates
                .iter()
                .position(|candidate| candidate.reserved == Some(reserved))
                .expect("reserved template exists");
            templates[template].body = TemplateBody::Struct(Vec::new());
            let registry = registry(templates);
            let args = match reserved {
                Reserved::Option => vec![name("int")],
                Reserved::Result => vec![name("int"), name("string")],
            };
            let annotation = apply(head, args);
            let expected = ResolveError::Invariant(GenericInvariant::TemplateKindMismatch {
                template,
                expected: TypeInstKind::Enum,
                actual: TypeInstKind::Struct,
            });

            let mut draft = ImageDraft::new();
            let before = stable_snapshot(&registry);
            let draft_before = draft.encode().expect("empty draft encodes");
            assert_eq!(
                registry.resolve_garg(&mut draft, &annotation, site(2)),
                Err(expected)
            );
            assert_eq!(stable_snapshot(&registry), before);
            let draft_after = draft.encode().expect("failed draft still encodes");
            assert_eq!(draft_after.bytes, draft_before.bytes);
            assert_eq!(draft_after.image_id, draft_before.image_id);
        }
    }

    /// A struct template paired with an enum image id fails
    /// before interning field names or mutating either draft table.
    #[test]
    fn struct_body_with_enum_id_fails_before_draft_mutation() {
        let registry = registry(vec![template("Good", vec![("value", name("T"))])]);
        let mut draft = ImageDraft::new();
        let wrong_name = draft.intern_string("Wrong");
        let wrong_id = draft.add_enum_type(EnumTypeDef {
            name: wrong_name,
            variants: Vec::new(),
        });
        let registry_before = stable_snapshot(&registry);
        let draft_before = draft.encode().expect("seeded draft encodes");
        let result = registry.fill_type_body(
            &mut draft,
            0,
            TypeInstId::Enum(wrong_id),
            &[GArg::Scalar(ScalarType::Int)],
            site(2),
        );
        let draft_after = draft.encode().expect("failed draft still encodes");

        assert_eq!(
            take_generic_invariant(result),
            GenericInvariant::TypeBodyKindMismatch {
                id: TypeInstId::Enum(wrong_id),
                body: TypeInstKind::Struct,
            }
        );
        assert_eq!(stable_snapshot(&registry), registry_before);
        assert_eq!(draft_after.bytes, draft_before.bytes);
        assert_eq!(draft_after.image_id, draft_before.image_id);
    }

    /// An enum template paired with a record image id fails
    /// before interning member names or mutating either draft table.
    #[test]
    fn enum_body_with_record_id_fails_before_draft_mutation() {
        let registry = registry(vec![enum_template("Good", name("T"))]);
        let mut draft = ImageDraft::new();
        let wrong_name = draft.intern_string("Wrong");
        let wrong_id = draft.add_record_type(RecordTypeDef {
            name: wrong_name,
            fields: Vec::new(),
        });
        let registry_before = stable_snapshot(&registry);
        let draft_before = draft.encode().expect("seeded draft encodes");
        let result = registry.fill_type_body(
            &mut draft,
            0,
            TypeInstId::Record(wrong_id),
            &[GArg::Scalar(ScalarType::Int)],
            site(2),
        );
        let draft_after = draft.encode().expect("failed draft still encodes");

        assert_eq!(
            take_generic_invariant(result),
            GenericInvariant::TypeBodyKindMismatch {
                id: TypeInstId::Record(wrong_id),
                body: TypeInstKind::Enum,
            }
        );
        assert_eq!(stable_snapshot(&registry), registry_before);
        assert_eq!(draft_after.bytes, draft_before.bytes);
        assert_eq!(draft_after.image_id, draft_before.image_id);
    }

    /// A List cache/draft index mismatch fails at the resolving
    /// owner, before a usable collection index can escape.
    #[test]
    fn list_draft_ahead_misalignment_fails_without_exposing_an_index() {
        let registry = registry(Vec::new());
        let mut draft = ImageDraft::new();
        draft.add_collection_type(CollectionTypeDef::List {
            elem: ImageType::scalar(Scalar::Text),
        });
        let before = stable_snapshot(&registry);
        let draft_before = draft.encode().expect("seeded draft encodes");
        let result = registry.instantiate_list(&mut draft, GArg::Scalar(ScalarType::Int));
        let draft_after = draft.encode().expect("failed draft still encodes");

        assert_eq!(
            take_generic_invariant(result),
            GenericInvariant::CollectionIndexMismatch {
                kind: CollectionKind::List,
                cache_index: 0,
                draft_index: 1,
            }
        );
        assert_eq!(stable_snapshot(&registry), before);
        assert_eq!(draft_after.bytes, draft_before.bytes);
        assert_eq!(draft_after.image_id, draft_before.image_id);
    }

    /// The Map owner has the same no-index-on-misalignment boundary.
    #[test]
    fn map_cache_ahead_misalignment_fails_without_exposing_an_index() {
        let registry = registry(Vec::new());
        let mut draft = ImageDraft::new();
        registry.collections.borrow_mut().push(CollSpec::Map {
            key: GArg::Scalar(ScalarType::Int),
            value: GArg::Scalar(ScalarType::Text),
        });
        let before = stable_snapshot(&registry);
        let draft_before = draft.encode().expect("seeded draft encodes");
        let result = registry.instantiate_map(
            &mut draft,
            GArg::Scalar(ScalarType::Int),
            GArg::Scalar(ScalarType::Text),
        );
        let draft_after = draft.encode().expect("failed draft still encodes");

        assert_eq!(
            take_generic_invariant(result),
            GenericInvariant::CollectionIndexMismatch {
                kind: CollectionKind::Map,
                cache_index: 1,
                draft_index: 0,
            }
        );
        assert_eq!(stable_snapshot(&registry), before);
        assert_eq!(draft_after.bytes, draft_before.bytes);
        assert_eq!(draft_after.image_id, draft_before.image_id);
    }

    /// Owner alignment is checked even on a cache hit, before the prior index can
    /// escape or reach collection_spec.
    #[test]
    fn collection_drift_blocks_a_cache_hit_without_exposing_the_prior_index() {
        let registry = registry(Vec::new());
        let mut draft = ImageDraft::new();
        let list = registry
            .instantiate_list(&mut draft, GArg::Scalar(ScalarType::Int))
            .expect("aligned owners mint the first List");
        assert_eq!(list, 0);
        draft.add_collection_type(CollectionTypeDef::Map {
            key: ImageType::scalar(Scalar::Text),
            value: ImageType::scalar(Scalar::Bool),
        });
        let before = stable_snapshot(&registry);
        let draft_before = draft.encode().expect("drifted draft encodes");

        let result = registry.instantiate_list(&mut draft, GArg::Scalar(ScalarType::Int));
        let draft_after = draft.encode().expect("failed draft still encodes");

        assert_eq!(
            take_generic_invariant(result),
            GenericInvariant::CollectionIndexMismatch {
                kind: CollectionKind::List,
                cache_index: 1,
                draft_index: 2,
            }
        );
        assert_eq!(stable_snapshot(&registry), before);
        assert_eq!(draft_after.bytes, draft_before.bytes);
        assert_eq!(draft_after.image_id, draft_before.image_id);
    }

    #[test]
    fn aligned_collection_wrappers_publish_consecutive_indices() {
        let registry = registry(Vec::new());
        let mut draft = ImageDraft::new();
        let list = registry
            .instantiate_list(&mut draft, GArg::Scalar(ScalarType::Int))
            .expect("aligned List owners mint");
        let map = registry
            .instantiate_map(
                &mut draft,
                GArg::Scalar(ScalarType::Text),
                GArg::Scalar(ScalarType::Bool),
            )
            .expect("aligned Map owners mint");

        assert_eq!((list, map), (0, 1));
        assert_eq!(
            stable_snapshot(&registry).collections,
            vec![
                CollSpec::List {
                    elem: GArg::Scalar(ScalarType::Int),
                },
                CollSpec::Map {
                    key: GArg::Scalar(ScalarType::Text),
                    value: GArg::Scalar(ScalarType::Bool),
                },
            ]
        );
    }

    fn take_generic_invariant<T>(result: Result<T, ResolveError>) -> GenericInvariant {
        match result {
            Err(ResolveError::Invariant(invariant)) => invariant,
            Err(ResolveError::Refusal(_)) => {
                panic!("compiler bookkeeping must not become a semantic refusal")
            }
            Ok(_) => panic!("the incoherent generic state must fail closed"),
        }
    }

    #[test]
    fn record_id_with_enum_body_fails_every_ready_boundary_exactly() {
        let registry = registry(vec![template("Box", vec![("value", name("T"))])]);
        let mut draft = ImageDraft::new();
        let id = registry
            .mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(2))
            .expect("Box row mints ready");
        let TypeInstId::Record(record_id) = id else {
            panic!("Box is record-shaped")
        };
        registry.generics.borrow_mut().type_insts[0].state =
            TypeInstState::Ready(InstBody::Enum(Vec::new()));
        let expected = GenericInvariant::TypeBodyKindMismatch {
            id,
            body: TypeInstKind::Enum,
        };
        let before = stable_snapshot(&registry);

        assert_eq!(
            registry.mint_type_instance(&mut draft, 0, &[GArg::Scalar(ScalarType::Int)], site(3),),
            Err(ResolveError::Invariant(expected)),
            "a cache hit validates Ready before reusing its ID"
        );
        assert_eq!(
            registry.settled_type_result(0, id),
            Err(ResolveError::Invariant(expected))
        );
        assert_eq!(registry.instantiation_of(id), Err(expected));
        assert!(matches!(registry.type_inst_body(id), Err(found) if found == expected));
        assert_eq!(registry.inst_anchor_spelling(id), Err(expected));
        assert!(matches!(ValueGraph::build(&registry), Err(found) if found == expected));
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(found) if found == expected
        ));
        assert_eq!(
            registry.validate_durable_enum_shapes(GArg::Struct(record_id)),
            Err(expected)
        );
        assert_eq!(stable_snapshot(&registry), before);
    }

    #[test]
    fn enum_id_with_struct_body_fails_every_ready_boundary_exactly() {
        let registry = registry(reserved_templates());
        let mut draft = ImageDraft::new();
        let enum_id = registry
            .instantiate_reserved_option(&mut draft, GArg::Scalar(ScalarType::Int), site(2))
            .expect("Option row mints ready");
        let id = TypeInstId::Enum(enum_id);
        registry.generics.borrow_mut().type_insts[0].state =
            TypeInstState::Ready(InstBody::Struct(Vec::new()));
        let expected = GenericInvariant::TypeBodyKindMismatch {
            id,
            body: TypeInstKind::Struct,
        };
        let before = stable_snapshot(&registry);

        assert_eq!(
            registry.instantiate_reserved_option(
                &mut draft,
                GArg::Scalar(ScalarType::Int),
                site(3),
            ),
            Err(ResolveError::Invariant(expected))
        );
        assert_eq!(
            registry.settled_type_result(0, id),
            Err(ResolveError::Invariant(expected))
        );
        assert_eq!(registry.instantiation_of(id), Err(expected));
        assert!(matches!(registry.type_inst_body(id), Err(found) if found == expected));
        assert_eq!(registry.as_option(enum_id), Err(expected));
        assert_eq!(registry.as_result(enum_id), Err(expected));
        assert_eq!(registry.enum_variants(enum_id), Err(expected));
        assert_eq!(registry.enum_anchor_spelling(enum_id), Err(expected));
        assert_eq!(registry.inst_anchor_spelling(id), Err(expected));
        assert_eq!(
            garg_anchor_spelling(&registry, GArg::Enum(enum_id)),
            Err(expected)
        );
        assert!(matches!(ValueGraph::build(&registry), Err(found) if found == expected));
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(found) if found == expected
        ));
        assert_eq!(
            registry.validate_durable_enum_shapes(GArg::Enum(enum_id)),
            Err(expected)
        );
        assert_eq!(stable_snapshot(&registry), before);
    }

    #[test]
    fn ready_template_id_mismatch_is_typed_after_body_id_validation() {
        let mut registry = registry(reserved_templates());
        let mut draft = ImageDraft::new();
        let enum_id = registry
            .instantiate_reserved_option(&mut draft, GArg::Scalar(ScalarType::Int), site(2))
            .expect("Option row mints ready");
        registry.type_templates[0].body = TemplateBody::Struct(Vec::new());
        let expected = GenericInvariant::TemplateKindMismatch {
            template: 0,
            expected: TypeInstKind::Struct,
            actual: TypeInstKind::Enum,
        };
        let before = stable_snapshot(&registry);

        assert_eq!(registry.as_option(enum_id), Err(expected));
        assert!(matches!(
            registry.clone_for_generic_check(),
            Err(found) if found == expected
        ));
        assert_eq!(stable_snapshot(&registry), before);
    }

    #[test]
    fn commit_ready_state_hostile_branches_are_exact_and_read_only() {
        let stable = active_registry();
        {
            let mut generics = stable.generics.borrow_mut();
            let TypeInstState::Filling { staged } = &mut generics.type_insts[0].state else {
                panic!("active helper produces a Filling row")
            };
            let body = staged.take().expect("active helper stages a body");
            generics.type_insts[0].state = TypeInstState::Ready(body);
        }
        let before = stable_snapshot(&stable);
        let result = {
            let mut generics = stable.generics.borrow_mut();
            stable.commit_ready_state(&mut generics.type_insts[0])
        };
        assert_eq!(
            result,
            Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::StableRowInActiveBatch,
            )))
        );
        assert_eq!(stable_snapshot(&stable), before);

        let missing = active_registry();
        missing.generics.borrow_mut().type_insts[0].state = TypeInstState::Filling { staged: None };
        let before = stable_snapshot(&missing);
        let result = {
            let mut generics = missing.generics.borrow_mut();
            missing.commit_ready_state(&mut generics.type_insts[0])
        };
        assert_eq!(
            result,
            Err(ResolveError::Invariant(GenericInvariant::CacheState(
                GenericCacheInvariant::IncompleteRowWithoutRefusal,
            )))
        );
        assert_eq!(stable_snapshot(&missing), before);
    }

    #[test]
    fn durable_prevalidation_reaches_nested_and_phantom_generic_arguments() {
        for fields in [vec![("value", name("T"))], Vec::new()] {
            let mut templates = reserved_templates();
            templates.push(template("Outer", fields));
            let registry = registry(templates);
            let mut draft = ImageDraft::new();
            let inner = registry
                .instantiate_reserved_option(&mut draft, GArg::Scalar(ScalarType::Int), site(2))
                .expect("inner Option mints ready");
            let outer = registry
                .mint_type_instance(&mut draft, 2, &[GArg::Enum(inner)], site(3))
                .expect("outer generic mints ready");
            let TypeInstId::Record(outer) = outer else {
                panic!("Outer is record-shaped")
            };
            registry.generics.borrow_mut().type_insts[0].state =
                TypeInstState::Ready(InstBody::Struct(Vec::new()));
            let expected = GenericInvariant::TypeBodyKindMismatch {
                id: TypeInstId::Enum(inner),
                body: TypeInstKind::Struct,
            };

            assert_eq!(
                registry.validate_durable_enum_shapes(GArg::Struct(outer)),
                Err(expected),
                "phantom arguments are prevalidated as well as body-reachable ones"
            );
            assert_eq!(
                garg_anchor_spelling(&registry, GArg::Struct(outer)),
                Err(expected),
                "durable anchor recursion cannot launder the nested Ready invariant"
            );
        }
    }

    #[test]
    fn durable_build_rejects_nested_and_phantom_ready_corruption_before_effects() {
        for source in [
            r#"struct Outer<T> {
    value: T
}

resource Holder {
    required value: Outer<Option<int>>
}

store ^holders[id: int]: Holder
"#,
            r#"struct Outer<T> {}

resource Holder {
    required value: Outer<Option<int>>
}

store ^holders[id: int]: Holder
"#,
        ] {
            let parsed = parse_source(source);
            assert!(parsed.diagnostics.is_empty());
            let generic_struct = parsed
                .file
                .declarations
                .iter()
                .find_map(|declaration| match declaration {
                    Declaration::Struct(declaration) => Some(declaration),
                    _ => None,
                })
                .expect("generic struct parses");
            let resource = parsed
                .file
                .declarations
                .iter()
                .find_map(|declaration| match declaration {
                    Declaration::Resource(declaration) => Some(declaration),
                    _ => None,
                })
                .expect("resource parses");
            let store = parsed
                .file
                .declarations
                .iter()
                .find_map(|declaration| match declaration {
                    Declaration::Store(declaration) => Some(declaration),
                    _ => None,
                })
                .expect("store parses");
            let structs = vec![("src/main.mw".to_string(), generic_struct)];
            let resources = vec![("src/main.mw".to_string(), resource)];
            let stores = vec![("src/main.mw".to_string(), store)];
            let mut draft = ImageDraft::new();
            let mut diagnostics = Vec::new();
            let registry = TypeRegistry::build(
                &mut draft,
                &[],
                &[],
                &structs,
                &[],
                &resources,
                &mut diagnostics,
            );
            assert!(diagnostics.is_empty());
            let (option_index, option_id) = {
                let generics = registry.generics.borrow();
                generics
                    .type_insts
                    .iter()
                    .enumerate()
                    .find_map(|(index, inst)| {
                        (registry.type_templates[inst.template].reserved == Some(Reserved::Option))
                            .then_some((index, inst.id))
                    })
                    .expect("resource field mints Option")
            };
            let TypeInstId::Enum(option_id) = option_id else {
                panic!("Option is enum-shaped")
            };
            registry.generics.borrow_mut().type_insts[option_index].state =
                TypeInstState::Ready(InstBody::Struct(Vec::new()));
            let expected = GenericInvariant::TypeBodyKindMismatch {
                id: TypeInstId::Enum(option_id),
                body: TypeInstKind::Struct,
            };
            let before = draft.encode().expect("seeded draft encodes");

            assert!(matches!(
                crate::durable::DurableRegistry::build(
                    &mut draft,
                    &registry,
                    &resources,
                    &stores,
                    None,
                    &mut diagnostics,
                ),
                Err(found) if found == expected
            ));
            assert!(diagnostics.is_empty());
            let after = draft.encode().expect("rejected draft still encodes");
            assert_eq!(after.bytes, before.bytes);
            assert_eq!(after.image_id, before.image_id);
        }
    }

    #[test]
    fn value_cycle_invariant_precedes_and_preserves_source_diagnostics() {
        let registry = registry(reserved_templates());
        let mut draft = ImageDraft::new();
        let enum_id = registry
            .instantiate_reserved_option(&mut draft, GArg::Scalar(ScalarType::Int), site(2))
            .expect("Option row mints ready");
        registry.generics.borrow_mut().type_insts[0].state =
            TypeInstState::Ready(InstBody::Struct(Vec::new()));
        let expected = GenericInvariant::TypeBodyKindMismatch {
            id: TypeInstId::Enum(enum_id),
            body: TypeInstKind::Struct,
        };
        let mut diagnostics = vec![SourceDiagnostic::at(
            Code::CheckType.as_str(),
            "src/main.mw",
            SourceSpan::default(),
            "earlier source failure".to_string(),
        )];
        let before = diagnostics.clone();

        assert_eq!(
            reject_value_cycles(&registry, &[], &[], &mut diagnostics),
            Err(expected)
        );
        assert_eq!(diagnostics, before);
    }
}
