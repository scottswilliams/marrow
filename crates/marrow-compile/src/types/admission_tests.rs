//! The admission directory's gates.
//!
//! Each one proves a property the declare pass is allowed to rely on: that every
//! written occurrence gets its own identity, that a name is taken by exactly one of
//! them, that the settlement table answers the physical row in both directions, and
//! that the priced rows have the widths the accounting of record counts.

use marrow_syntax::{Declaration, parse_source};

use super::super::{DiagnosticCollector, NominalId, TypeRegistry};
use super::*;
use crate::test_main_file_identity;

/// The five declaration lists of one synthetic module, in the shape
/// [`AdmissionDirectory::take`] reads them.
struct Lists {
    aliases: Vec<(FileRef, FileIdentity, &'static marrow_syntax::AliasDecl)>,
    nominals: Vec<(FileRef, FileIdentity, &'static marrow_syntax::NominalDecl)>,
    structs: Vec<(FileRef, FileIdentity, &'static StructDecl)>,
    enums: Vec<(FileRef, FileIdentity, &'static EnumDecl)>,
    resources: Vec<(FileRef, FileIdentity, &'static ResourceDecl)>,
}

/// Parse `source` through the production parser and split its declarations into the
/// five lists, leaked so the borrows are `'static` for the length of the test.
fn lists(source: &str) -> Lists {
    let parsed = parse_source(source);
    let file: &'static marrow_syntax::SourceFile = Box::leak(Box::new(parsed.file));
    let at = FileRef::admitted(0);
    let identity = test_main_file_identity();
    let mut out = Lists {
        aliases: Vec::new(),
        nominals: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        resources: Vec::new(),
    };
    for declaration in &file.declarations {
        match declaration {
            Declaration::Alias(decl) => out.aliases.push((at, identity.clone(), decl)),
            Declaration::Nominal(decl) => out.nominals.push((at, identity.clone(), decl)),
            Declaration::Struct(decl) => out.structs.push((at, identity.clone(), decl)),
            Declaration::Enum(decl) => out.enums.push((at, identity.clone(), decl)),
            Declaration::Resource(decl) => out.resources.push((at, identity.clone(), decl)),
            _ => {}
        }
    }
    out
}

fn directory_over(source: &str) -> AdmissionDirectory {
    let lists = lists(source);
    AdmissionDirectory::take(
        &lists.aliases,
        &lists.nominals,
        &lists.structs,
        &lists.enums,
        &lists.resources,
        &GenerationBudget::default(),
    )
    .expect("the fixture stays inside the generation budget")
}

const TWO_OF_EACH: &str = "module main

resource R {
    v: int
}

struct S {
    v: int
}

struct S {
    v: int
}

enum E {
    a
}

alias A = int

type N: int in 0..10
";

/// Every written occurrence is minted its own dense identity, in the recorded list
/// order — resources, structs, enums, aliases, nominals. Two same-name same-kind
/// declarations are two identities, which is the whole reason the directory is keyed
/// by occurrence rather than by name.
#[test]
fn every_written_occurrence_is_its_own_identity() {
    let directory = directory_over(TWO_OF_EACH);
    let ids: Vec<TypeDeclId> = directory
        .resource_ids()
        .chain(directory.struct_ids())
        .chain(directory.enum_ids())
        .chain(directory.alias_ids())
        .chain(directory.nominal_ids())
        .collect();
    assert_eq!(
        ids.len(),
        6,
        "one resource, two structs, one enum, one alias, one nominal"
    );
    let rows: Vec<usize> = ids.iter().map(|id| id.row()).collect();
    assert_eq!(
        rows,
        vec![0, 1, 2, 3, 4, 5],
        "the identities are dense and ordered"
    );

    let structs: Vec<TypeDeclId> = directory.struct_ids().collect();
    assert_ne!(
        structs[0], structs[1],
        "the two `struct S` declarations are distinguishable occurrences",
    );
}

/// Exactly one occurrence of a name may claim it, and only a claim can be settled.
/// This is the property that closes the gap a per-pass duplicate table could not: the
/// second `struct S` is refused against the first even though the first never
/// reached the table its own duplicate check reads.
#[test]
fn one_occurrence_claims_a_name_and_the_rest_conflict() {
    let mut directory = directory_over(TWO_OF_EACH);
    let structs: Vec<TypeDeclId> = directory.struct_ids().collect();

    let winner = match directory.admit(structs[0]) {
        NameAdmission::Winner(winner) => winner,
        NameAdmission::Conflict => panic!("the first occurrence of a name takes it"),
    };
    assert!(
        matches!(directory.admit(structs[1]), NameAdmission::Conflict),
        "a second occurrence of one name reports against the first",
    );
    assert!(
        matches!(directory.admit(structs[0]), NameAdmission::Winner(_)),
        "the claiming occurrence keeps its claim when the loop asks again",
    );

    // A name only stops resolving when its claim settles refused; before that the
    // reservation is provisional, which is what resource fill reads.
    let ty = TypeId::from_index(3);
    directory.reserve_record(structs[0], ty);
    assert!(
        directory.record_is_resolvable(ty),
        "a reserved row whose declaration has not settled resolves, as today",
    );
    directory.settle(winner, BindingSettlement::Accepted);
    assert!(directory.record_is_resolvable(ty));
}

/// A refused settlement takes the name out of the resolvable set, and a reserved row
/// no declaration wrote is not resolvable either. This is the flip the value-type
/// name lookups read: a refused row answers no source spelling, so a use reaches the
/// ledger's steer instead of a live empty type.
#[test]
fn a_refused_settlement_stops_the_reserved_row_resolving() {
    let mut directory = directory_over(TWO_OF_EACH);
    let structs: Vec<TypeDeclId> = directory.struct_ids().collect();
    let NameAdmission::Winner(winner) = directory.admit(structs[0]) else {
        panic!("the first occurrence of a name takes it");
    };
    let ty = TypeId::from_index(3);
    directory.reserve_record(structs[0], ty);
    directory.settle(
        winner,
        BindingSettlement::Refused(DeclarationRefusalId::detached(
            crate::decl::DeclarationNamespace::NamedType,
            0,
        )),
    );
    assert!(!directory.record_is_resolvable(ty));
    assert!(
        !directory.record_is_resolvable(TypeId::from_index(9)),
        "a row this directory holds no declaration for resolves nothing",
    );
}

/// The reverse arrays agree with the directory in both directions.
///
/// The arrays are how a physical row finds the declaration that reserved it, and the
/// reservation slot is how a declaration finds its row. A single corrupted entry
/// mis-resolves a name, so the gate walks both directions rather than spot-checking
/// one, and falsifies itself by corrupting an entry.
#[test]
fn the_reverse_arrays_agree_with_the_directory() {
    let mut directory = directory_over(TWO_OF_EACH);
    let structs: Vec<TypeDeclId> = directory.struct_ids().collect();
    let resources: Vec<TypeDeclId> = directory.resource_ids().collect();
    let enums: Vec<TypeDeclId> = directory.enum_ids().collect();
    directory.reserve_record(resources[0], TypeId::from_index(0));
    directory.reserve_record(structs[0], TypeId::from_index(1));
    directory.reserve_enum(enums[0], EnumId::from_index(0));

    assert!(
        directory.reservations_agree(),
        "the two directions agree as built"
    );

    // Falsification: one corrupted entry, in each direction.
    let mut forward = directory_over(TWO_OF_EACH);
    let a_struct = forward.struct_ids().next().expect("a struct");
    forward.reserve_record(a_struct, TypeId::from_index(1));
    forward.by_record[1] = None;
    assert!(
        !forward.reservations_agree(),
        "a declaration whose row addresses nothing is caught",
    );

    let mut reverse = directory_over(TWO_OF_EACH);
    reverse.reserve_record(a_struct, TypeId::from_index(1));
    reverse.by_record[2] = Some(a_struct);
    assert!(
        !reverse.reservations_agree(),
        "an array entry addressing a declaration that reserved another row is caught",
    );

    let mut enum_side = directory_over(TWO_OF_EACH);
    let an_enum = enum_side.enum_ids().next().expect("an enum");
    enum_side.reserve_enum(an_enum, EnumId::from_index(0));
    enum_side.by_enum[0] = None;
    assert!(
        !enum_side.reservations_agree(),
        "the enum direction is held too"
    );
}

/// The precedence a cross-form collision is reported in is this module's branch
/// order, and nothing else decides it. A name written as a resource and a struct is
/// reported as the resource; as a struct and an enum, as the struct.
#[test]
fn the_collision_precedence_is_the_branch_order() {
    let directory = directory_over(
        "module main

resource Both {
    v: int
}

struct Both {
    v: int
}

struct Pair {
    v: int
}

enum Pair {
    a
}

enum Solo {
    a
}

struct Generic<T> {
    v: T
}
",
    );
    assert_eq!(directory.kind("Both"), Some(DeclaredKind::Resource));
    assert_eq!(directory.kind("Pair"), Some(DeclaredKind::Struct));
    assert_eq!(directory.kind("Solo"), Some(DeclaredKind::Enum));
    assert_eq!(
        directory.kind("Generic"),
        Some(DeclaredKind::Struct),
        "a generic struct is written as a struct for the collision report, even \
         though it mints no concrete type",
    );
    assert_eq!(directory.kind("Absent"), None);

    assert!(directory.resource("Both"));
    assert!(!directory.resource("Pair"));
    assert!(directory.declared("Solo"));
    assert!(!directory.declared("Absent"));
    assert!(directory.concrete("Pair"));
    assert!(
        !directory.concrete("Generic"),
        "a template name is not a concrete value type, which is what lets a second \
         template of the name be decided by the claim instead",
    );
}

/// The layout coefficients the accounting of record prices. A wider row would move
/// every figure that counts one.
///
/// `BindingSettlement`'s eight bytes are deliberately niche-dependent: the two
/// payloadless variants live in `DeclarationNamespace`'s spare discriminants, so the
/// assertion fails the moment the enum stops fitting them — which is exactly the
/// change that would invalidate the per-occurrence coefficient.
#[test]
fn the_priced_row_layouts_are_pinned() {
    assert_eq!(size_of::<TypeDeclId>(), 4);
    assert_eq!(size_of::<Option<TypeDeclId>>(), 4);
    assert_eq!(size_of::<AdmittedDecl>(), 32);
    assert_eq!(size_of::<ReservationSlot>(), 8);
    assert_eq!(size_of::<BindingSettlement>(), 8);
    assert_eq!(size_of::<DeclaredName>(), 8);
    assert_eq!(size_of::<AdmittedKinds>(), 1);
    // 32 B/occurrence of directory row plus 8 B/occurrence of settlement is the
    // 40 B/occurrence logical payload the accounting counts before growth.
    assert_eq!(
        size_of::<AdmittedDecl>() + size_of::<BindingSettlement>(),
        40
    );
}

/// Every priced row names all of its fields.
///
/// `size_of` sees a heap-owning field as one pointer triple, so a new `Vec` or `Rc`
/// field would widen the real cost while the width assertion above stayed green.
/// Destructuring exhaustively makes adding a field a compile error until the charge
/// is re-derived, which is the only way a size gate can be honest about ownership.
#[test]
fn every_priced_row_names_all_of_its_fields() {
    let row = AdmittedDecl {
        name: Rc::from("name"),
        reservation: ReservationSlot::default(),
        kind: NamedTypeKind::Struct,
    };
    let AdmittedDecl {
        name,
        reservation,
        kind,
    } = &row;
    assert_eq!(&**name, "name");
    assert_eq!(*reservation, ReservationSlot::default());
    assert!(matches!(kind, NamedTypeKind::Struct));

    let declared = DeclaredName {
        kinds: AdmittedKinds::default(),
        winner: Cell::new(None),
    };
    let DeclaredName { kinds, winner } = &declared;
    assert_eq!(*kinds, AdmittedKinds::default());
    assert_eq!(winner.get(), None);
}

/// A name written under one spelling allocates its bytes once, however many times it
/// is written. The index key and every occurrence row share one `Rc`, which is what
/// keeps the owned-name payload bounded by the source rather than by the occurrence
/// count.
#[test]
fn one_allocation_backs_every_occurrence_of_a_name() {
    let directory = directory_over(TWO_OF_EACH);
    let structs: Vec<TypeDeclId> = directory.struct_ids().collect();
    let first = &directory.directory[structs[0].row()].name;
    let second = &directory.directory[structs[1].row()].name;
    assert!(
        Rc::ptr_eq(first, second),
        "two occurrences of one name share the index key's allocation",
    );
    let key = directory
        .rows
        .get_key_value("S")
        .expect("the index holds the name")
        .0;
    assert!(
        Rc::ptr_eq(key, first),
        "the index key is that same allocation"
    );
}

/// The owned-name payload of one directory: the bytes of its unique names, summed.
///
/// Unique, not written: the index key and every occurrence row share one allocation,
/// so a name written ten times contributes its bytes once. That sharing is what the
/// bound below rests on, and it is proved separately above.
fn owned_name_bytes(directory: &AdmissionDirectory) -> usize {
    directory.rows.keys().map(|name| name.len()).sum()
}

/// A project whose declaration names are long enough that charging them per
/// occurrence would already have made the admission kind the costliest thing the
/// compiler mints.
///
/// The margin between the per-unit coefficient and the value-shape node it competes
/// with is 132 bytes, so a corpus whose average name exceeds that is the case where
/// per-unit name charging and aggregate name bounding give different answers. These
/// names are 192 bytes each, half as long again as the margin, so the case does not
/// rest on a byte either way. The third declaration repeats the second's name, so the
/// payload is two names against three occurrences.
const LONG_NAMES: &str = "module main

struct AveryLongDeclarationNameWrittenOutInFullSoThatItsBytesExceedTheGreedyMarginBetweenThisKindAndTheValueShapeNodeTheMintRegionsMaximizerSaturatesByAComfortableDistanceRatherThanByOneByteNumberOne {
    v: int
}

struct AveryLongDeclarationNameWrittenOutInFullSoThatItsBytesExceedTheGreedyMarginBetweenThisKindAndTheValueShapeNodeTheMintRegionsMaximizerSaturatesByAComfortableDistanceRatherThanByOneByteNumberTwo {
    v: int
}

struct AveryLongDeclarationNameWrittenOutInFullSoThatItsBytesExceedTheGreedyMarginBetweenThisKindAndTheValueShapeNodeTheMintRegionsMaximizerSaturatesByAComfortableDistanceRatherThanByOneByteNumberTwo {
    v: int
}
";

/// The bytes a name costs are counted once per unique name, not once per occurrence.
///
/// The KAT half of the measurement: `TWO_OF_EACH` writes six declarations under five
/// distinct names — `S` twice — so the payload is the five names' bytes and not the
/// six occurrences'. Without this a measurement that silently counted occurrences
/// would still satisfy every bound below, because occurrences are the larger figure.
#[test]
fn the_owned_name_payload_counts_each_unique_name_once() {
    let directory = directory_over(TWO_OF_EACH);
    assert_eq!(
        directory.directory.len(),
        6,
        "six written occurrences, `S` among them twice"
    );
    assert_eq!(directory.rows.len(), 5, "five distinct names");
    assert_eq!(
        owned_name_bytes(&directory),
        5,
        "`R`, `S`, `E`, `A` and `N` are one byte each, and `S` is written twice"
    );
}

/// The owned-name payload is bounded in aggregate by the source it was sliced from,
/// and the per-occurrence coefficient stays below the kind it competes with.
///
/// This is the one place the accounting's greedy argument is load-bearing. Every
/// other new row is a fixed width, so the maximizer allocates the admission kind
/// nothing as long as its per-unit coefficient stays under the 276-byte value-shape
/// node. A name has no width bound — `bounds.rs` carries none — so if names were
/// charged per occurrence the coefficient would carry an average name length and
/// would overtake the value-shape node as soon as that average passed the margin.
/// They are not: each unique name is a distinct, non-overlapping slice of some source
/// file, so the whole payload is bounded by a term the accounting already holds.
///
/// `LONG_NAMES` is the case that tells the two readings apart. Its names are far past
/// the margin, so a per-occurrence charge would already have displaced the maximizer;
/// the aggregate bound still holds, and holds by construction rather than by size.
#[test]
fn the_owned_name_payload_is_bounded_by_its_source() {
    // The coefficient, derived from the widths this file pins rather than from the
    // accounting document: the directory row and the settlement row are both
    // element-growing vectors, which reserve up to three times their live bytes, and
    // each unique name adds one index row plus one `Rc` header.
    const GROWTH: usize = 3;
    const RC_HEADER: usize = 16;
    const VALUE_SHAPE_NODE: usize = 276;
    let per_occurrence = GROWTH * (size_of::<AdmittedDecl>() + size_of::<BindingSettlement>());
    let per_unique_name = size_of::<DeclaredName>() + RC_HEADER;
    // Worst case is one unique name per occurrence, which is what makes the two
    // coefficients addable.
    let per_unit = per_occurrence + per_unique_name;
    assert_eq!(per_unit, 144);
    assert!(
        per_unit < VALUE_SHAPE_NODE,
        "the admission kind must not displace the value-shape node the mint region's \
         maximizer saturates: {per_unit} against {VALUE_SHAPE_NODE}",
    );

    for source in [TWO_OF_EACH, LONG_NAMES] {
        let directory = directory_over(source);
        let payload = owned_name_bytes(&directory);
        assert!(
            payload <= source.len(),
            "each unique name is a distinct slice of the source, so the payload cannot \
             exceed it: {payload} against {}",
            source.len(),
        );
    }

    // The discriminating half: on this corpus a per-occurrence charge would already
    // have carried an average name past the margin, so the aggregate bound is doing
    // real work rather than being satisfied by small fixtures.
    let long = directory_over(LONG_NAMES);
    let average_name = owned_name_bytes(&long) / long.rows.len();
    assert!(
        average_name > VALUE_SHAPE_NODE - per_unit,
        "the long-name corpus must exceed the greedy margin, or it proves nothing: \
         {average_name} against {}",
        VALUE_SHAPE_NODE - per_unit,
    );
}

/// The binding column agrees with the per-kind tables in both directions.
///
/// The column is a projection: it exists so a consumer holding a declaration answers
/// "what does this name bind" in one read instead of scanning five tables. A
/// projection that disagrees with what it projects is worse than no projection, and
/// the disagreement is invisible from either side alone — a bound row addressing a
/// table position that no longer exists reads as a live binding, and a table row no
/// declaration binds reads as a live type. Both directions are checked here, over one
/// module that writes all five families.
#[test]
fn every_binding_agrees_with_its_per_kind_table_in_both_directions() {
    const SOURCE: &str = "\
type Small: int in 0..9

struct Dense {
    n: int
}

enum Choice {
    yes
    no
}

struct Boxed<T> {
    held: T
}

resource Row {
    n: int
}

store ^root: Row
";
    let lists = lists(SOURCE);
    let mut owner = marrow_image::ImageDraft::new();
    let mut draft = crate::compile::admitted(&mut owner);
    let mut diagnostics = DiagnosticCollector::new();
    let registry = TypeRegistry::build(
        &mut draft,
        crate::test_spelling_sources(SOURCE),
        &lists.aliases,
        &lists.nominals,
        &lists.structs,
        &lists.enums,
        &lists.resources,
        &mut diagnostics,
        crate::decl::DeclarationBudget::default(),
        GenerationBudget::default(),
    )
    .expect("the fixture module stays within the ledger budget");

    // Forward: every bound declaration addresses a live row of its own family.
    let mut bound: Vec<DeclarationBinding> = Vec::new();
    // The whole domain the two columns are indexed by, read from the directory the
    // gate is about rather than re-derived from the declaration lists.
    let occurrences = (0..registry.admission.directory.len()).filter_map(TypeDeclId::at);
    for occurrence in occurrences {
        let Some(binding) = registry.admission.binding(occurrence) else {
            continue;
        };
        let live = match binding {
            DeclarationBinding::Nominal(id) => (id.0 as usize) < registry.nominals.len(),
            DeclarationBinding::Struct(ty) => registry.struct_by_type(ty).is_some(),
            DeclarationBinding::Enum(id) => registry.enum_by_id(id).is_some(),
            DeclarationBinding::Resource(ty) => registry.record_by_type(ty).is_some(),
            DeclarationBinding::Template(at) => (at as usize) < registry.type_templates.len(),
        };
        assert!(live, "a bound declaration addresses no row: {binding:?}");
        bound.push(binding);
    }

    // Backward: every row of every family is bound by some declaration. The reserved
    // templates are the one exception, and they are named rather than skipped: the
    // toolchain writes no declaration for them, which is exactly why they carry a
    // reserved tag instead of a binding.
    let missing: Vec<String> = registry
        .nominals
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            !bound.contains(&DeclarationBinding::Nominal(NominalId(*index as u32)))
        })
        .map(|(_, info)| format!("nominal {}", info.name))
        .chain(
            registry
                .structs
                .iter()
                .filter(|info| !bound.contains(&DeclarationBinding::Struct(info.type_id)))
                .map(|info| format!("struct {}", info.name)),
        )
        .chain(
            registry
                .enums
                .iter()
                .filter(|info| !bound.contains(&DeclarationBinding::Enum(info.enum_id)))
                .map(|info| format!("enum {}", info.name)),
        )
        .chain(
            registry
                .records
                .iter()
                .filter(|info| !bound.contains(&DeclarationBinding::Resource(info.type_id)))
                .map(|info| format!("resource {}", info.name)),
        )
        .chain(
            registry
                .type_templates
                .iter()
                .enumerate()
                .filter(|(_, template)| template.reserved.is_none())
                .filter(|(index, _)| !bound.contains(&DeclarationBinding::Template(*index as u32)))
                .map(|(index, _)| format!("template {index}")),
        )
        .collect();
    assert!(
        missing.is_empty(),
        "a per-kind row is bound by no declaration: {missing:?}",
    );

    // The gate proves nothing on a registry with no rows to disagree about.
    assert_eq!(bound.len(), 5, "one module writes all five bound families");
    assert!(diagnostics.is_empty());
}
