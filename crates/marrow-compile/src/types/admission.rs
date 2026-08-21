//! The admission directory: one identity per written type declaration, and what
//! each declaration settled as.
//!
//! Six declare-time predicates ask one question of the same five written
//! declaration lists — is this name already written as a type, and as what — and
//! each used to answer it by scanning those lists again. Every scan was linear in
//! the project's declarations and ran once per checked name, and together they
//! were the reason the declare pass had to keep the parsed declarations borrowed
//! across the whole pass rather than only across the loop that reads them.
//!
//! The directory below is taken from those lists once, before the first
//! declaration is admitted, so a predicate reads one row instead of re-deciding
//! what the syntax says. It is a project-wide answer, not a per-module one: two
//! modules of one project may not both write a type under the same name.
//!
//! It carries three facts, each with one owner here:
//!
//! - **Identity.** Every *written occurrence* — not every name — is minted a dense
//!   [`TypeDeclId`], in the declaration lists' existing order. Two same-name
//!   same-kind declarations are two occurrences, which is what lets the second one
//!   be reported against the first.
//! - **What the project writes a name as.** [`AdmittedKinds`] is the set of forms
//!   the name is written in, and [`AdmittedKinds::kind`] is the order a collision
//!   is reported in. That order is this module's alone; no caller re-derives it.
//! - **What each declaration settled as.** A declaration that reaches a
//!   named-ledger write settles [`BindingSettlement`] against its own occurrence,
//!   and the value-type name lookups read that settlement rather than a verdict
//!   duplicated onto each row.
//!
//! The directory **owns** its name bytes. Borrowing them from the parsed
//! declarations is what used to make this table one of the retainers holding the
//! whole AST alive; one `Rc<str>` per unique name, shared between the index key
//! and every occurrence row, costs a header per name and releases the ASTs.
//!
//! A name is *claimed* by the first occurrence that reaches a claim point, and the
//! claim is what a settlement is written against. Which occurrence gets there is
//! decided by the declare pass's own predicates, not here: this module owns
//! identity and settlement, and the pass owns precedence.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::rc::Rc;

use super::generation::MAX_MINTED_UNITS;
use marrow_image::bounds::{MAX_ENUMS, MAX_TYPES};
use marrow_image::{EnumId, TypeId};
use marrow_project::FileIdentity;
use marrow_syntax::{AliasDecl, EnumDecl, NominalDecl, ResourceDecl, StructDecl};

use super::generation::{GenerationBudget, GenerationCrossed, GenerationSite};
use super::{NamedTypeKind, NominalId};
use crate::analysis::FileRef;
use crate::decl::{DeclarationRefusalId, Declared};

/// A handle onto one written type-shaped declaration occurrence.
///
/// Compiler-only by construction: it is never an image id and never converts to
/// one. It addresses what the *source writes*, so it exists for a declaration the
/// compiler goes on to refuse and for one that loses its name to an earlier
/// occurrence.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) struct TypeDeclId(NonZeroU32);

/// Four bytes here and four in an `Option` position is what the accounting of
/// record prices; a wider handle would move every row that carries one.
const _: () = assert!(size_of::<TypeDeclId>() == 4);
const _: () = assert!(size_of::<Option<TypeDeclId>>() == 4);

impl TypeDeclId {
    /// The id addressing dense occurrence `at`, or `None` when the offset leaves
    /// the domain. The offset is checked rather than assumed: an unchecked add
    /// would let a wrapped occurrence alias another declaration's identity.
    fn at(at: usize) -> Option<Self> {
        let at = u32::try_from(at).ok()?;
        NonZeroU32::new(at.checked_add(1)?).map(Self)
    }

    /// The dense row this id addresses.
    fn row(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

/// Proof that this occurrence claimed its name, and so is the one occurrence of
/// that name a settlement may be written against.
///
/// Constructible only by [`AdmissionDirectory::admit`], and only for the first
/// occurrence to reach a claim point. A losing occurrence has nothing to pass to
/// [`AdmissionDirectory::settle`], so double settlement is not a failure this
/// module has to detect — it is not a state a caller can express.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WinnerId(TypeDeclId);

/// Which written forms one name is declared in.
///
/// A name may be written more than once and in more than one form — that is
/// precisely the state the conflict predicates exist to report — so the row holds
/// the whole set rather than a single winning declaration. A generic `struct` or
/// `enum` is a template rather than a concrete value type, and two of the
/// predicates distinguish the two, so the set keeps them apart.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct AdmittedKinds(u8);

impl AdmittedKinds {
    const RESOURCE: u8 = 1 << 0;
    const CONCRETE_STRUCT: u8 = 1 << 1;
    const GENERIC_STRUCT: u8 = 1 << 2;
    const CONCRETE_ENUM: u8 = 1 << 3;
    const GENERIC_ENUM: u8 = 1 << 4;
    const ALIAS: u8 = 1 << 5;
    const NOMINAL: u8 = 1 << 6;

    fn insert(&mut self, bit: u8) {
        self.0 |= bit;
    }

    fn holds(self, bit: u8) -> bool {
        self.0 & bit != 0
    }

    /// What `name` is already written as, or nothing.
    ///
    /// **This branch order is the collision-report precedence.** A name written in
    /// more than one form collides with the first form this sequence reaches,
    /// which is what keeps a resource-and-struct name reported as the resource it
    /// is first written as. Reordering these branches renames every cross-form
    /// conflict the project reports.
    pub(super) fn kind(self) -> Option<DeclaredKind> {
        if self.holds(Self::RESOURCE) {
            Some(DeclaredKind::Resource)
        } else if self.holds(Self::CONCRETE_STRUCT) || self.holds(Self::GENERIC_STRUCT) {
            Some(DeclaredKind::Struct)
        } else if self.holds(Self::CONCRETE_ENUM) || self.holds(Self::GENERIC_ENUM) {
            Some(DeclaredKind::Enum)
        } else {
            None
        }
    }

    /// Whether the name is written as a declaration that mints a concrete value
    /// type — a resource, or a `struct`/`enum` carrying no type parameters.
    fn concrete(self) -> bool {
        self.holds(Self::RESOURCE)
            || self.holds(Self::CONCRETE_STRUCT)
            || self.holds(Self::CONCRETE_ENUM)
    }
}

/// What a name is already written as, in the order a collision is reported in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DeclaredKind {
    Resource,
    Struct,
    Enum,
}

impl DeclaredKind {
    /// The subject a name-conflict diagnostic names this form as, article
    /// included, so a caller interpolates one fragment instead of choosing an
    /// article per form.
    pub(super) fn subject(self) -> &'static str {
        match self {
            Self::Resource => "a resource",
            Self::Struct => "a struct",
            Self::Enum => "an enum",
        }
    }
}

/// The answer one occurrence gets when it reaches its loop's claim point.
pub(crate) enum NameAdmission {
    /// This occurrence took the name. Only it may settle.
    Winner(WinnerId),
    /// An earlier occurrence already took the name, so this one reports against it
    /// and settles nothing. The reporting loop owns the prose, because the form it
    /// is written in is the form the reader is told about.
    Conflict,
}

/// The physical image row one declaration reserved, if its kind reserves one.
///
/// Aliases, nominals, and templates mint no image type row at all, so the slot is
/// empty for them by construction rather than by convention.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PhysicalReservation {
    Record(TypeId),
    Enum(EnumId),
}

/// A set-once reservation: the physical row a declaration reserved, written by the
/// one site that mints it.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct ReservationSlot(Option<PhysicalReservation>);

const _: () = assert!(size_of::<ReservationSlot>() == 8);

impl ReservationSlot {
    /// Write the physical row this declaration reserved, reporting whether the slot
    /// was still empty. A second write would give one declaration two physical
    /// identities, which is the state the reverse arrays could not then describe.
    fn set(&mut self, reservation: PhysicalReservation) -> bool {
        let empty = self.0.is_none();
        if empty {
            self.0 = Some(reservation);
        }
        empty
    }
}

/// One written declaration occurrence: the name it is written under, the form it
/// is written in, and the physical row it reserved.
///
/// It carries no span and no file. Those stay on the `DeclarationSite` each declare
/// loop already constructs, because a diagnostic is reported by the loop that
/// reaches it and a second copy of a coordinate is a second thing to keep true.
struct AdmittedDecl {
    name: Rc<str>,
    reservation: ReservationSlot,
    kind: NamedTypeKind,
}

/// Thirty-two bytes per occurrence is the coefficient the accounting of record
/// prices. `Rc<str>` is two words and is *shared* with this name's index key, so a
/// unique name allocates its bytes once however many times it is written.
const _: () = assert!(size_of::<AdmittedDecl>() == 32);

/// One unique name: what the project writes it as, and which occurrence claimed it.
///
/// The claim is a `Cell` because it is written while the declare loops hold the
/// registry through a shared reference, and because it is the only mutable fact on
/// an otherwise immutable row.
struct DeclaredName {
    kinds: AdmittedKinds,
    winner: Cell<Option<TypeDeclId>>,
}

const _: () = assert!(size_of::<DeclaredName>() == 8);

/// What a declaration settled as.
///
/// `Pending` is a live state, not an error: pass one reserves a struct's or enum's
/// image row before pass two resolves its body, and a name resolving to that
/// reserved row during resource fill is exactly today's behaviour. Only a refusal
/// takes a name out of the resolvable set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BindingSettlement {
    Pending,
    Accepted,
    Refused(DeclarationRefusalId),
}

/// Eight bytes, not twelve. `DeclarationRefusalId` is a `DeclarationNamespace` tag
/// beside a `u32`, and the namespace's unused discriminants are niches this enum's
/// two payloadless variants occupy. The assertion is deliberately niche-dependent:
/// it fails the moment the enum stops fitting those spare discriminants, which is
/// exactly the change that would invalidate the per-occurrence coefficient the
/// accounting of record rests on.
const _: () = assert!(size_of::<BindingSettlement>() == 8);

impl From<Declared> for BindingSettlement {
    /// What the named-type ledger recorded *is* what the declaration settled as.
    /// The two are one fact, so the conversion is total and no caller chooses.
    fn from(declared: Declared) -> Self {
        match declared {
            Declared::Accepted => Self::Accepted,
            Declared::Refused(id) => Self::Refused(id),
        }
    }
}

impl BindingSettlement {
    /// A name resolves unless its declaration was refused. A provisional row is
    /// resolvable exactly as today: the reservation exists and the body is empty.
    fn is_resolvable(self) -> bool {
        !matches!(self, Self::Refused(_))
    }
}

/// What one written declaration's name resolves to, once its owner has minted or
/// reserved it.
///
/// Five families over one dense column. It is not the physical reservation restated:
/// a reservation answers *which image row* a declaration took, exists only for the
/// kinds that take one, and is read backwards through the reverse arrays; a binding
/// answers *what a use of this name resolves to* and exists for all five families,
/// including the nominals and templates that reserve no image row at all. The
/// successor proof and every shape-resolving consumer read this one, which is what
/// replaces the per-kind name searches those consumers used to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DeclarationBinding {
    Nominal(NominalId),
    Struct(TypeId),
    Enum(EnumId),
    Resource(TypeId),
    Template(u32),
}

/// The family tag rides above `MAX_MINTED_UNITS`, which bounds every per-kind row
/// index: `MAX_TYPES` and `MAX_ENUMS` are 4,096, and the nominal and template
/// populations are bounded by the generation budget itself. A packed word therefore
/// costs four bytes per declaration where a tagged pair would cost eight.
const BINDING_FAMILY_SHIFT: u32 = 20;

/// The word an unwritten slot holds. No family tag is zero, so a binding written into
/// the column can never be read back as an absent one.
const UNBOUND_BINDING: u32 = 0;

const _: () = assert!(MAX_MINTED_UNITS == 1_u64 << BINDING_FAMILY_SHIFT);
const _: () = assert!(MAX_TYPES < 1 << BINDING_FAMILY_SHIFT);
const _: () = assert!(MAX_ENUMS < 1 << BINDING_FAMILY_SHIFT);

impl DeclarationBinding {
    /// The packed column word. Never zero: an unbound slot is zero, so a family tag
    /// starts at one and a written binding can never be read as an absent one.
    ///
    /// Total. The image families are bounded by the assertions above, and the nominal
    /// and template rows are positions in lists whose length is the declaration
    /// population, which the generation budget bounds by `MAX_MINTED_UNITS` — the same
    /// number the tag rides above.
    fn packed(self) -> u32 {
        let (family, index) = match self {
            Self::Nominal(id) => (1_u32, id.0),
            Self::Struct(ty) => (2, ty.index()),
            Self::Enum(id) => (3, id.index()),
            Self::Resource(ty) => (4, ty.index()),
            Self::Template(at) => (5, at),
        };
        (family << BINDING_FAMILY_SHIFT) | (index & ((1 << BINDING_FAMILY_SHIFT) - 1))
    }

    /// The binding a packed word addresses, or `None` for an unbound slot.
    fn unpacked(word: u32) -> Option<Self> {
        let index = word & ((1 << BINDING_FAMILY_SHIFT) - 1);
        match word >> BINDING_FAMILY_SHIFT {
            1 => Some(Self::Nominal(NominalId(index))),
            2 => Some(Self::Struct(TypeId::from_index(u16::try_from(index).ok()?))),
            3 => Some(Self::Enum(EnumId::from_index(u16::try_from(index).ok()?))),
            4 => Some(Self::Resource(TypeId::from_index(
                u16::try_from(index).ok()?,
            ))),
            5 => Some(Self::Template(index)),
            _ => None,
        }
    }
}

/// One declaration list's dense span of occurrence ids.
#[derive(Clone, Copy, Default)]
struct ListSpan {
    base: usize,
    len: usize,
}

impl ListSpan {
    fn ids(self) -> impl Iterator<Item = TypeDeclId> {
        (self.base..self.base + self.len).filter_map(TypeDeclId::at)
    }
}

/// Every type-shaped declaration the project writes, keyed by written occurrence,
/// with the settlement each one reached.
///
/// Deliberately not `Clone`: a copy would carry a second claim ledger and a second
/// settlement table for one project, and there is one taking point so there is
/// nothing to copy from.
pub(crate) struct AdmissionDirectory {
    rows: BTreeMap<Rc<str>, DeclaredName>,
    directory: Vec<AdmittedDecl>,
    settlement: Vec<BindingSettlement>,
    /// What each written declaration binds, co-indexed with `settlement`. Written
    /// once, by the occurrence that claimed the name, at the point its owner mints
    /// or reserves the row; a declaration the compiler later refuses keeps its
    /// binding, because the settlement column is what says a use may not resolve
    /// through it.
    bindings: Vec<u32>,
    by_record: Vec<Option<TypeDeclId>>,
    by_enum: Vec<Option<TypeDeclId>>,
    resources: ListSpan,
    structs: ListSpan,
    enums: ListSpan,
    aliases: ListSpan,
    nominals: ListSpan,
}

impl AdmissionDirectory {
    /// Take the directory from the project's written declarations.
    ///
    /// Every declaration is read, including one a later pass goes on to refuse: the
    /// question these rows answer is what the source *writes*, not what the compiler
    /// admits, and a conflict with a declaration that is itself defective is still a
    /// conflict.
    ///
    /// One minted unit is charged per written declaration, **before** the row it
    /// pays for exists, so a crossing leaves no partial row behind. A crossing stops
    /// intake outright: the located row already belongs to the budget, and the
    /// caller refuses its own operation and lets the phase reach its terminal rather
    /// than admitting the prefix that fit.
    pub(crate) fn take(
        aliases: &[(FileRef, FileIdentity, &AliasDecl)],
        nominals: &[(FileRef, FileIdentity, &NominalDecl)],
        structs: &[(FileRef, FileIdentity, &StructDecl)],
        enums: &[(FileRef, FileIdentity, &EnumDecl)],
        resources: &[(FileRef, FileIdentity, &ResourceDecl)],
        generation: &GenerationBudget,
    ) -> Result<Self, GenerationCrossed> {
        let mut taking = Taking {
            rows: BTreeMap::new(),
            directory: Vec::new(),
            generation,
        };
        let resource_span = taking.list(resources.iter().map(|(_, file, decl)| {
            (
                file,
                decl.name.as_str(),
                decl.name_span,
                NamedTypeKind::Resource,
                AdmittedKinds::RESOURCE,
            )
        }))?;
        let struct_span = taking.list(structs.iter().map(|(_, file, decl)| {
            let generic = !decl.type_params.is_empty();
            (
                file,
                decl.name.as_str(),
                decl.name_span,
                if generic {
                    NamedTypeKind::Template
                } else {
                    NamedTypeKind::Struct
                },
                if generic {
                    AdmittedKinds::GENERIC_STRUCT
                } else {
                    AdmittedKinds::CONCRETE_STRUCT
                },
            )
        }))?;
        let enum_span = taking.list(enums.iter().map(|(_, file, decl)| {
            let generic = !decl.type_params.is_empty();
            (
                file,
                decl.name.as_str(),
                decl.name_span,
                if generic {
                    NamedTypeKind::Template
                } else {
                    NamedTypeKind::Enum
                },
                if generic {
                    AdmittedKinds::GENERIC_ENUM
                } else {
                    AdmittedKinds::CONCRETE_ENUM
                },
            )
        }))?;
        let alias_span = taking.list(aliases.iter().map(|(_, file, decl)| {
            (
                file,
                decl.name.as_str(),
                decl.name_span,
                NamedTypeKind::Alias,
                AdmittedKinds::ALIAS,
            )
        }))?;
        let nominal_span = taking.list(nominals.iter().map(|(_, file, decl)| {
            (
                file,
                decl.name.as_str(),
                decl.name_span,
                NamedTypeKind::Nominal,
                AdmittedKinds::NOMINAL,
            )
        }))?;
        let occurrences = taking.directory.len();
        Ok(Self {
            rows: taking.rows,
            directory: taking.directory,
            settlement: vec![BindingSettlement::Pending; occurrences],
            bindings: vec![UNBOUND_BINDING; occurrences],
            by_record: vec![None; MAX_TYPES],
            by_enum: vec![None; MAX_ENUMS],
            resources: resource_span,
            structs: struct_span,
            enums: enum_span,
            aliases: alias_span,
            nominals: nominal_span,
        })
    }

    /// The empty directory, for the compile whose intake crossed the generation
    /// bound. Nothing is admitted, so nothing can be claimed or settled; the
    /// located crossing row belongs to the budget and is reported by the phase's own
    /// terminal.
    pub(crate) fn crossed() -> Self {
        Self {
            rows: BTreeMap::new(),
            directory: Vec::new(),
            settlement: Vec::new(),
            bindings: Vec::new(),
            by_record: vec![None; MAX_TYPES],
            by_enum: vec![None; MAX_ENUMS],
            resources: ListSpan::default(),
            structs: ListSpan::default(),
            enums: ListSpan::default(),
            aliases: ListSpan::default(),
            nominals: ListSpan::default(),
        }
    }

    /// A directory admitting `templates` as generic declarations, one occurrence
    /// each, in the order given, each one accepted and bound to its own template row.
    ///
    /// For the hand-built fixture registries, which construct templates directly
    /// rather than through the declaration passes. A template body's member names are
    /// classified against this directory exactly as a compiled project's are, so a
    /// fixture whose member names another fixture template must admit it here: the
    /// alternative is a fixture whose bodies normalize differently from a project's,
    /// which would make every proof over them a proof about the fixture.
    #[cfg(test)]
    pub(super) fn fixture_templates(base: usize, templates: &[&str]) -> Self {
        let mut directory = Self::crossed();
        for (row, name) in templates.iter().enumerate() {
            let row = base + row;
            let shared: Rc<str> = Rc::from(*name);
            let occurrence = TypeDeclId::at(directory.directory.len());
            directory.directory.push(AdmittedDecl {
                name: Rc::clone(&shared),
                reservation: ReservationSlot::default(),
                kind: NamedTypeKind::Template,
            });
            directory.settlement.push(BindingSettlement::Pending);
            directory.bindings.push(UNBOUND_BINDING);
            let declared = directory.rows.entry(shared).or_insert(DeclaredName {
                kinds: AdmittedKinds::default(),
                winner: Cell::new(None),
            });
            declared.kinds.insert(AdmittedKinds::GENERIC_STRUCT);
            let Some(occurrence) = occurrence else {
                continue;
            };
            declared.winner.set(Some(occurrence));
            let winner = WinnerId(occurrence);
            directory.settle(winner, BindingSettlement::Accepted);
            directory.bind(winner, DeclarationBinding::Template(row as u32));
        }
        directory
    }

    /// The occurrence ids of the resource declarations, in declaration order.
    pub(crate) fn resource_ids(&self) -> impl Iterator<Item = TypeDeclId> {
        self.resources.ids()
    }

    /// The occurrence ids of the `struct` declarations, in declaration order.
    pub(crate) fn struct_ids(&self) -> impl Iterator<Item = TypeDeclId> {
        self.structs.ids()
    }

    /// The occurrence ids of the `enum` declarations, in declaration order.
    pub(crate) fn enum_ids(&self) -> impl Iterator<Item = TypeDeclId> {
        self.enums.ids()
    }

    /// The occurrence ids of the alias declarations, in declaration order.
    pub(crate) fn alias_ids(&self) -> impl Iterator<Item = TypeDeclId> {
        self.aliases.ids()
    }

    /// The occurrence ids of the nominal declarations, in declaration order.
    pub(crate) fn nominal_ids(&self) -> impl Iterator<Item = TypeDeclId> {
        self.nominals.ids()
    }

    /// What `name` is already written as, or nothing.
    pub(super) fn kind(&self, name: &str) -> Option<DeclaredKind> {
        self.kinds(name).kind()
    }

    /// Whether `name` is written as any type declaration whose form the collision
    /// report names.
    pub(super) fn declared(&self, name: &str) -> bool {
        self.kind(name).is_some()
    }

    /// Whether `name` is written as a resource.
    pub(super) fn resource(&self, name: &str) -> bool {
        self.kinds(name).holds(AdmittedKinds::RESOURCE)
    }

    /// Whether `name` is written as a declaration that mints a concrete value type.
    ///
    /// This is the set a template name may not take. A second template of the same
    /// name is not in it: that repeat is decided by the claim below, because the
    /// first template may have been refused before it was registered.
    pub(super) fn concrete(&self, name: &str) -> bool {
        self.kinds(name).concrete()
    }

    fn kinds(&self, name: &str) -> AdmittedKinds {
        self.rows.get(name).map(|row| row.kinds).unwrap_or_default()
    }

    /// The occurrence that claimed `name`, whatever it went on to settle as.
    ///
    /// Settlement is deliberately not consulted. This is the answer shape identity is
    /// interned against, and a declaration's settlement changes during a build: a
    /// classifier that read it would normalize one text to two different shapes
    /// depending on when it was asked.
    pub(super) fn winner_of(&self, name: &str) -> Option<TypeDeclId> {
        self.rows.get(name).and_then(|row| row.winner.get())
    }

    /// Claim `occurrence`'s name for it, or report that an earlier occurrence
    /// already took it.
    ///
    /// The claim is what closes the gap a per-pass table could not: a declaration
    /// refused *before* it reaches the table its own duplicate check reads — a
    /// template dropped for a defective member, an enum dropped for declaring more
    /// members than the image admits — has still taken its name, and a second
    /// declaration of that name is still a conflict. Every claim point sits after
    /// the loop's own predicate, so which occurrence gets here is the declare
    /// pass's decision and this is only the record of it.
    pub(crate) fn admit(&self, occurrence: TypeDeclId) -> NameAdmission {
        let Some(row) = self
            .directory
            .get(occurrence.row())
            .and_then(|decl| self.rows.get(&decl.name))
        else {
            return NameAdmission::Conflict;
        };
        match row.winner.get() {
            Some(prior) if prior != occurrence => NameAdmission::Conflict,
            Some(_) => NameAdmission::Winner(WinnerId(occurrence)),
            None => {
                row.winner.set(Some(occurrence));
                NameAdmission::Winner(WinnerId(occurrence))
            }
        }
    }

    /// Record what the claiming occurrence settled as.
    ///
    /// Infallible and once-per-winner: every declare arm that writes a settlement
    /// leaves its loop immediately afterwards, so a winner reaches exactly one of
    /// them. The assertion records that invariant without a release-path branch.
    /// Record what the claiming occurrence's name binds.
    ///
    /// Winners only, and once: the owner that mints or reserves the row writes it in
    /// the same statement sequence that mints it, so a second write would be two
    /// owners disagreeing about one declaration.
    pub(crate) fn bind(&mut self, winner: WinnerId, binding: DeclarationBinding) {
        let WinnerId(id) = winner;
        if let Some(slot) = self.bindings.get_mut(id.row()) {
            debug_assert!(
                *slot == UNBOUND_BINDING,
                "a winning occurrence binds its name once, where its owner mints the row",
            );
            *slot = binding.packed();
        }
    }

    /// What the declaration at `occurrence` binds, or `None` before its owner has
    /// minted the row.
    pub(crate) fn binding(&self, occurrence: TypeDeclId) -> Option<DeclarationBinding> {
        DeclarationBinding::unpacked(self.bindings.get(occurrence.row()).copied()?)
    }

    /// What the declaration at `occurrence` settled as.
    pub(crate) fn settlement_of(&self, occurrence: TypeDeclId) -> Option<BindingSettlement> {
        self.settlement.get(occurrence.row()).copied()
    }

    pub(crate) fn settle(&mut self, winner: WinnerId, verdict: BindingSettlement) {
        let WinnerId(id) = winner;
        if let Some(slot) = self.settlement.get_mut(id.row()) {
            debug_assert!(
                matches!(slot, BindingSettlement::Pending),
                "a winning occurrence settles once",
            );
            *slot = verdict;
        }
    }

    /// Record the physical record row `occurrence` reserved, in both directions.
    pub(crate) fn reserve_record(&mut self, occurrence: TypeDeclId, ty: TypeId) {
        if let Some(decl) = self.directory.get_mut(occurrence.row()) {
            debug_assert!(
                matches!(decl.kind, NamedTypeKind::Resource | NamedTypeKind::Struct),
                "only a resource or a concrete struct reserves a record row",
            );
            let reserved_once = decl.reservation.set(PhysicalReservation::Record(ty));
            debug_assert!(reserved_once, "a declaration reserves one physical row");
        }
        if let Some(slot) = self.by_record.get_mut(ty.index() as usize) {
            *slot = Some(occurrence);
        }
    }

    /// Record the physical enum row `occurrence` reserved, in both directions.
    pub(crate) fn reserve_enum(&mut self, occurrence: TypeDeclId, id: EnumId) {
        if let Some(decl) = self.directory.get_mut(occurrence.row()) {
            debug_assert!(
                matches!(decl.kind, NamedTypeKind::Enum),
                "only a concrete enum reserves an enum row",
            );
            let reserved_once = decl.reservation.set(PhysicalReservation::Enum(id));
            debug_assert!(reserved_once, "a declaration reserves one physical row");
        }
        if let Some(slot) = self.by_enum.get_mut(id.index() as usize) {
            *slot = Some(occurrence);
        }
    }

    /// The declaration that reserved record row `ty`.
    fn decl_of_record(&self, ty: TypeId) -> Option<TypeDeclId> {
        self.by_record.get(ty.index() as usize).copied().flatten()
    }

    /// The declaration that reserved enum row `id`.
    fn decl_of_enum(&self, id: EnumId) -> Option<TypeDeclId> {
        self.by_enum.get(id.index() as usize).copied().flatten()
    }

    /// Whether the declaration that reserved record row `ty` still resolves.
    ///
    /// A reserved row whose declaration this project refused answers no source
    /// spelling: it is retained so a reference an earlier fill pass minted still
    /// addresses a declaration, not so a later name lookup can bind a live empty
    /// type. A row this directory has no declaration for is not resolvable either —
    /// a name cannot resolve to a reservation nothing wrote.
    pub(crate) fn record_is_resolvable(&self, ty: TypeId) -> bool {
        self.decl_of_record(ty)
            .and_then(|id| self.settlement.get(id.row()).copied())
            .is_some_and(BindingSettlement::is_resolvable)
    }

    /// Whether every reservation is addressable from both ends: each declaration's
    /// slot names a row whose array entry names it back, and each array entry names
    /// a declaration whose slot holds that row.
    #[cfg(test)]
    fn reservations_agree(&self) -> bool {
        let forward = self.directory.iter().enumerate().all(|(row, decl)| {
            let Some(id) = TypeDeclId::at(row) else {
                return false;
            };
            match decl.reservation.0 {
                None => true,
                Some(PhysicalReservation::Record(ty)) => self.decl_of_record(ty) == Some(id),
                Some(PhysicalReservation::Enum(at)) => self.decl_of_enum(at) == Some(id),
            }
        });
        let record_back = self.by_record.iter().enumerate().all(|(row, entry)| {
            let Some(id) = entry else { return true };
            self.directory
                .get(id.row())
                .is_some_and(|decl| match decl.reservation.0 {
                    Some(PhysicalReservation::Record(ty)) => ty.index() as usize == row,
                    _ => false,
                })
        });
        let enum_back = self.by_enum.iter().enumerate().all(|(row, entry)| {
            let Some(id) = entry else { return true };
            self.directory
                .get(id.row())
                .is_some_and(|decl| match decl.reservation.0 {
                    Some(PhysicalReservation::Enum(at)) => at.index() as usize == row,
                    _ => false,
                })
        });
        forward && record_back && enum_back
    }

    /// Whether the declaration that reserved enum row `id` still resolves, for the
    /// reason given at [`Self::record_is_resolvable`].
    pub(crate) fn enum_is_resolvable(&self, id: EnumId) -> bool {
        self.decl_of_enum(id)
            .and_then(|id| self.settlement.get(id.row()).copied())
            .is_some_and(BindingSettlement::is_resolvable)
    }
}

/// The directory under construction, so the per-list walk states the charge, the
/// mint, and the index update once instead of five times.
struct Taking<'g> {
    rows: BTreeMap<Rc<str>, DeclaredName>,
    directory: Vec<AdmittedDecl>,
    generation: &'g GenerationBudget,
}

impl Taking<'_> {
    fn list<'d>(
        &mut self,
        decls: impl Iterator<
            Item = (
                &'d FileIdentity,
                &'d str,
                marrow_syntax::SourceSpan,
                NamedTypeKind,
                u8,
            ),
        >,
    ) -> Result<ListSpan, GenerationCrossed> {
        let base = self.directory.len();
        let mut len = 0usize;
        for (file, name, span, kind, bit) in decls {
            self.generation
                .charge_minted(1, GenerationSite { file, span })?;
            // The index key and every occurrence row share one allocation per
            // unique name, so a name written ten times is stored once.
            let shared = match self.rows.get_key_value(name) {
                Some((key, _)) => Rc::clone(key),
                None => Rc::from(name),
            };
            self.rows
                .entry(Rc::clone(&shared))
                .or_insert(DeclaredName {
                    kinds: AdmittedKinds::default(),
                    winner: Cell::new(None),
                })
                .kinds
                .insert(bit);
            self.directory.push(AdmittedDecl {
                name: shared,
                reservation: ReservationSlot::default(),
                kind,
            });
            len += 1;
        }
        Ok(ListSpan { base, len })
    }
}

#[cfg(test)]
#[path = "admission_tests.rs"]
mod admission_tests;
