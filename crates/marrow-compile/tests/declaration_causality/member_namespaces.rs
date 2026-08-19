//! The member-namespace family of `declaration_causality.rs`: every namespace in
//! which a declaration takes a simple name its siblings address it by, and the
//! repeat each one refuses.
//!
//! One rule with many owners — the type registry's records and templates, the
//! durable walk's layers, the durable key tuples, and the lowering pass's parameter
//! lists — which is why the family is kept together: a guard added to one owner and
//! not to its siblings is the defect these cases exist to make conspicuous.

use super::{diagnostics, diagnostics_of, messages, rows, with_minted_ids};

/// The sibling of the leaf probe, inside an unkeyed group: a nested group repeats a
/// name the group already declares, so it is a name conflict rather than a second
/// entry under one interned name. The nested group is refused either way — the
/// beta line does not admit one — but the repeat is what the reader has to fix.
#[test]
fn a_nested_group_repeating_a_member_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         resource Widget {\n\
         \x20   required name: string\n\
         \x20   notes {\n\
         \x20       required body: string\n\
         \x20       body {\n\
         \x20           required text: string\n\
         \x20       }\n\
         \x20   }\n\
         }\n\n\
         pub fn make(): int {\n\
         \x20   const w = Widget(name: \"a\")\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![
            ("src/main.mw", "check.name_conflict", 7, 1),
            ("src/main.mw", "check.type", 14, 15),
        ],
        "the nested group repeats `body`, which the group already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// The struct member namespace answers by admitted row, not by search: a repeated
/// field name is a conflict at the repeat's own name, the sibling of the enum member
/// rule. Without it both fields intern and both reach the image's `field_defs`, so the
/// namespace holds two rows under one name and a later read resolves to whichever
/// matched first.
#[test]
fn a_struct_field_repeating_a_field_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         struct Bad {\n\
         \x20   v: int\n\
         \x20   v: int\n\
         }\n\n\
         pub fn make(): int {\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 5, 5)],
        "the second `v` repeats a field the struct already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// The enum payload namespace is the struct field namespace one level down: a
/// repeated payload field name has no unambiguous position in the member's payload,
/// and both would otherwise reach the image's scalar list under one name.
#[test]
fn an_enum_payload_repeating_a_field_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         enum E {\n\
         \x20   m(a: int, a: int)\n\
         }\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 4, 15)],
        "the second `a` repeats a payload field the member already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// A resource's top-level slot namespace holds its fields and its unkeyed groups
/// together, because each contributes one slot to the record the resource
/// materializes. A second group of one name is the same conflict a second field is.
#[test]
fn a_resource_group_repeating_a_group_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         resource Widget {\n\
         \x20   required name: string\n\
         \x20   notes {\n\
         \x20       required body: string\n\
         \x20   }\n\
         \x20   notes {\n\
         \x20       required text: string\n\
         \x20   }\n\
         }\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 8, 5)],
        "the second `notes` group repeats a slot the resource already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// The other direction across the same namespace: a group taking a name an earlier
/// field already declared. A guard that watched only its own member kind would
/// admit this one.
#[test]
fn a_resource_group_repeating_a_field_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         resource Widget {\n\
         \x20   required notes: string\n\
         \x20   notes {\n\
         \x20       required body: string\n\
         \x20   }\n\
         }\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 5, 5)],
        "the `notes` group repeats the slot the `notes` field already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// A template's type parameters are a member namespace: a repeat has no
/// unambiguous binding, and argument substitution resolves every use of the name to
/// whichever parameter position matched first.
#[test]
fn a_type_parameter_repeating_a_parameter_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         struct S<T, T> {\n\
         \x20   v: T\n\
         }\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 3, 13)],
        "the second `T` repeats a parameter the template already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// A durable key tuple's columns are a member namespace with an identity
/// consequence: two columns of one name join to one ledger anchor, so the repeat
/// would re-anchor durable identity rather than address a second column.
#[test]
fn a_key_column_repeating_a_column_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        "module main\n\n\
         resource Widget {\n\
         \x20   required name: string\n\
         }\n\n\
         store ^items[id: int, id: int]: Widget\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n"
        .to_string(),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 7, 23)],
        "the second `id` column repeats the anchor the first already takes: {:#?}",
        messages(&diagnostics),
    );
}

/// A keyed `branch` shares its layer's member namespace with the fields and groups
/// beside it, but the materialized record never holds a branch, so the type layer's
/// slot namespace cannot see the collision at all: the durable walk is the only
/// reader that does.
#[test]
fn a_branch_repeating_a_field_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   required name: string\n\
             \x20   name[noteId: string] {\n\
             \x20       required text: string\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 5, 5)],
        "the branch repeats the name the field already takes: {:#?}",
        messages(&diagnostics),
    );
}

/// The same collision written the other way round. A namespace that only looked
/// back from a branch would admit the field that repeats the branch.
#[test]
fn a_field_repeating_a_branch_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   notes[noteId: string] {\n\
             \x20       required text: string\n\
             \x20   }\n\
             \x20   required notes: string\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 7, 14)],
        "the field repeats the name the branch already takes: {:#?}",
        messages(&diagnostics),
    );
}

#[test]
fn a_branch_repeating_a_branch_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   notes[noteId: string] {\n\
             \x20       required text: string\n\
             \x20   }\n\
             \x20   notes[other: string] {\n\
             \x20       required body: string\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 7, 5)],
        "two branch placements of one name address one member path: {:#?}",
        messages(&diagnostics),
    );
}

#[test]
fn a_branch_repeating_a_group_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   details {\n\
             \x20       pages: int\n\
             \x20   }\n\
             \x20   details[noteId: string] {\n\
             \x20       required text: string\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 7, 5)],
        "the branch repeats the name the group already takes: {:#?}",
        messages(&diagnostics),
    );
}

#[test]
fn a_group_repeating_a_branch_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   details[noteId: string] {\n\
             \x20       required text: string\n\
             \x20   }\n\
             \x20   details {\n\
             \x20       pages: int\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 7, 5)],
        "the group repeats the name the branch already takes: {:#?}",
        messages(&diagnostics),
    );
}

/// `docs/language/resources.md`: key parameter names share the member namespace at
/// their layer, so a branch member repeating one of its own key columns has no
/// unambiguous address inside the entry.
#[test]
fn a_branch_member_repeating_a_key_column_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   notes[text: string] {\n\
             \x20       required text: string\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 5, 18)],
        "the member repeats the key column the branch header declares: {:#?}",
        messages(&diagnostics),
    );
}

/// Nothing above the durable walk reads a branch body at all, so every collision
/// inside one is the walk's own.
#[test]
fn a_branch_member_repeating_a_member_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   notes[noteId: string] {\n\
             \x20       required text: string\n\
             \x20       kept: int\n\
             \x20       required text: string\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 7, 18)],
        "the branch entry has one slot per member name: {:#?}",
        messages(&diagnostics),
    );
}

#[test]
fn a_nested_branch_repeating_a_member_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   notes[noteId: string] {\n\
             \x20       required text: string\n\
             \x20       text[k: int] {\n\
             \x20           required deep: string\n\
             \x20       }\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 6, 9)],
        "the nested branch repeats the name its sibling field takes: {:#?}",
        messages(&diagnostics),
    );
}

/// A `group` below a branch is below the record too, so its leaves reach neither
/// the record's slot namespace nor its leaf ledger.
#[test]
fn a_group_leaf_below_a_branch_repeating_a_leaf_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   notes[noteId: string] {\n\
             \x20       inner {\n\
             \x20           a: int\n\
             \x20           a: int\n\
             \x20       }\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 7, 13)],
        "the second leaf repeats the name the first takes: {:#?}",
        messages(&diagnostics),
    );
}

/// `docs/language/traversal-and-indexes.md`: an index name shares the root's source
/// namespace with the identity keys and the stored fields. A key column repeating a
/// member of the resource it addresses collides in that same namespace.
#[test]
fn a_root_key_column_repeating_a_resource_member_name_is_a_name_conflict() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        "module main\n\n\
         resource Widget {\n\
         \x20   required name: string\n\
         }\n\n\
         store ^items[name: int]: Widget\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n"
        .to_string(),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 7, 14)],
        "the root key column repeats a member of the resource it addresses: {:#?}",
        messages(&diagnostics),
    );
}

/// The anti-double-report law of the split: the resource's own slot namespace is
/// the type layer's, so a stored resource repeating a field reports exactly one row
/// however many readers walk it.
#[test]
fn a_stored_resource_repeating_a_field_reports_one_row() {
    let diagnostics = diagnostics_of(&with_minted_ids(&[(
        "src/main.mw",
        stored_widget(
            "\x20   required name: string\n\
             \x20   required name: string\n\
             \x20   notes[noteId: string] {\n\
             \x20       required text: string\n\
             \x20   }\n",
        ),
    )]));

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 5, 1)],
        "one namespace, one owner, one row: {:#?}",
        messages(&diagnostics),
    );
}

/// A resource whose members are `members`, attached to a keyed root so the durable
/// walk reads it.
fn stored_widget(members: &str) -> String {
    format!(
        "module main\n\n\
         resource Widget {{\n\
         {members}}}\n\n\
         store ^items[id: int]: Widget\n\n\
         pub fn keep(): int {{\n\
         \x20   return 1\n\
         }}\n"
    )
}

/// The generic templates carry a second copy of the struct and enum member
/// namespaces, read before any instantiation exists, so each needs the guard its
/// concrete sibling has. A template that admitted the repeat would carry it into
/// every instantiation it stamps out.
#[test]
fn a_generic_struct_field_repeating_a_field_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         struct G<T> {\n\
         \x20   v: T\n\
         \x20   v: T\n\
         }\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 5, 5)],
        "the template's second `v` repeats a field it already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// The template enum's member namespace, the sibling of the concrete one.
#[test]
fn a_generic_enum_member_repeating_a_member_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         enum G<T> {\n\
         \x20   a(x: T)\n\
         \x20   a(y: T)\n\
         }\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 5, 5)],
        "the template's second `a` repeats a member it already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// The template payload namespace, one level below the template enum's members.
#[test]
fn a_generic_enum_payload_repeating_a_field_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         enum G<T> {\n\
         \x20   a(x: T, x: T)\n\
         }\n\n\
         pub fn keep(): int {\n\
         \x20   return 1\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 4, 13)],
        "the template payload's second `x` repeats a field it already declares: {:#?}",
        messages(&diagnostics),
    );
}

/// A function's parameters are a member namespace: a repeat binds two slots to one
/// name, and every use in the body resolves to whichever slot matched first.
#[test]
fn a_parameter_repeating_a_parameter_name_is_a_name_conflict() {
    let diagnostics = diagnostics(
        "module main\n\n\
         pub fn f(a: int, a: int): int {\n\
         \x20   return a\n\
         }\n",
    );

    assert_eq!(
        rows(&diagnostics),
        vec![("src/main.mw", "check.name_conflict", 3, 18)],
        "the second `a` repeats a parameter the signature already declares: {:#?}",
        messages(&diagnostics),
    );
}
