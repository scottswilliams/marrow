//! The bound-crossing family of `declaration_causality.rs`: what a declaration
//! refused across a public generation bound retains as its cause, and which located
//! row a later refusal may fold.
//!
//! One rule with several owners — the annotation channel, the member channel's two
//! independent consumers, and the budget's own crossing slots — which is why the
//! family is kept together: each owner reaches the covered refusal on its own path,
//! so a fixture over one of them cannot stand for the others.

use super::{
    DeclarationNamespace, RefusalReport, assert_steers_to, diagnostics, full_rows, messages, rows,
};

/// A monomorphic signature refused across the generation bound retains the
/// budget's own cause — not the instantiation limit's — and its uses steer under
/// that same code, beside the budget's one located row.
///
/// The over-bound argument list hides inside a template body, so the crossing is
/// only reachable through the delegated fill the parameter's annotation performs:
/// the declaration compiles clean until `g` mints `Box<int>`, the fill meets the
/// sixty-five-argument member, and the refused charge crosses with the
/// generic-parameters kind. Erasing that kind into `check.instantiation_limit`
/// is exactly the disagreement this pins against.
#[test]
fn a_signature_refused_across_the_generation_bound_steers_under_the_budget_code() {
    let args = vec!["int"; 65].join(",");
    let diagnostics = diagnostics(&format!(
        "module main\n\nstruct Pair<A,B> {{\n    first: A\n    second: B\n}}\n\nstruct Box<T> {{\n    value: Pair<{args}>\n}}\n\nfn g(x: Box<int>): int {{\n    return 0\n}}\n\npub fn run(): int {{\n    return g(0)\n}}\n",
    ));
    assert_eq!(
        rows(&diagnostics),
        vec![
            ("src/main.mw", "check.generation_limit", 17, 12),
            ("src/main.mw", "check.generation_limit", 12, 9),
        ],
        "the use's steer at the call and the budget's one located row at the \
         refused parameter annotation, both under the budget's own code: {:#?}",
        messages(&diagnostics),
    );
    assert_eq!(
        messages(&diagnostics)[0],
        "`g` was declared, but its declaration was refused. A refused declaration \
         keeps its name and binds no value, so this use cannot resolve. Correct \
         the reported `check.generation_limit`.",
        "the steer names the budget's code, not the instantiation limit's",
    );
}

/// A declaration refused at its own crossing never carries a located row belonging
/// to a different declaration.
///
/// Each class's crossing slot keeps its FIRST crossing's location, and the
/// nonterminal annotation channel does not drain it — a monomorphic signature
/// refused across the generation bound leaves its row pending across the whole
/// owner. The next declaration to cross the same bound has no row of its own, and
/// a taker that answered with whatever the slot held handed it `g`'s row, which
/// `refuse_row` then stamped as `wide`'s own `AtDeclaration` cause: one
/// declaration's location published as another declaration's refusal. `wide` is
/// covered by the row that stands, and says so.
#[test]
fn a_second_crossing_is_covered_rather_than_handed_the_first_crossing_row() {
    let args = vec!["int"; 65].join(",");
    let wide = (0..=64)
        .map(|index| format!("T{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let diagnostics = diagnostics(&format!(
        "module main\n\nstruct Pair<A,B> {{\n    first: A\n    second: B\n}}\n\nstruct Box<T> {{\n    value: Pair<{args}>\n}}\n\nfn g(x: Box<int>): int {{\n    return 0\n}}\n\nfn wide<{wide}>(y: int): int {{\n    return y\n}}\n\npub fn run(): int {{\n    return wide(0)\n}}\n",
    ));
    assert_eq!(
        full_rows(&diagnostics),
        vec![
            (
                "src/main.mw",
                "check.generation_limit",
                21,
                12,
                784,
                791,
                "`wide` was declared, but its declaration was refused. A refused \
                 declaration keeps its name and binds no value, so this use cannot \
                 resolve. Correct the reported `check.generation_limit`.",
            ),
            (
                "src/main.mw",
                "check.generation_limit",
                12,
                9,
                366,
                374,
                "compiling this program generates more than 64 type parameters, the \
                 fixed limit",
            ),
        ],
        "the whole ordered outcome: the use's steer first, then the budget's one \
         located row at the annotation that caused it — a fabricated row of any \
         other code, or a located row whose end moved, is a difference here",
    );
    // The steer is the FIRST row, not the last: the located crossing is published by
    // the seam's merge after every owner has run, which is exactly what leaves it at
    // `g` instead of republished at `wide`.
    assert_steers_to(
        &diagnostics[..1],
        DeclarationNamespace::GenericFunction,
        "check.generation_limit",
        RefusalReport::ByCoveringPass,
    );
}

/// A member refused across the generation bound retains that bound as its cause on
/// BOTH member owners, so a sibling naming the declaration steers under the code the
/// terminal actually carries.
///
/// The member channel is the annotation channel's twin and had the same hole: every
/// crossed bound collapsed to one answer with no cause in it, and both callers
/// supplied the instantiation limit's code by hand. The one located row in each of
/// these programs is a `check.generation_limit`, so a sibling told to correct a
/// `check.instantiation_limit` is pointed at a bound the compilation never crossed.
/// The two owners are independent — the struct-field owner accumulates its cause
/// across members, the resource-member owner answers per member — so each has its
/// own fixture rather than one standing for both.
#[test]
fn a_member_refused_across_the_generation_bound_retains_the_budget_code() {
    let args = vec!["int"; 65].join(",");

    let struct_field = diagnostics(&format!(
        "module main\n\nstruct Pair<A,B> {{\n    first: A\n    second: B\n}}\n\nstruct Holder {{\n    value: Pair<{args}>\n}}\n\nstruct Uses {{\n    h: Holder\n}}\n\npub fn run(): int {{\n    return 0\n}}\n",
    ));
    assert_eq!(
        full_rows(&struct_field),
        vec![
            (
                "src/main.mw",
                "check.generation_limit",
                13,
                8,
                379,
                385,
                "`Holder` was declared, but its declaration was refused. A refused \
                 declaration keeps its name and binds no value, so this use cannot \
                 resolve. Correct the reported `check.generation_limit`.",
            ),
            (
                "src/main.mw",
                "check.generation_limit",
                9,
                12,
                89,
                354,
                "compiling this program generates more than 64 type parameters, the \
                 fixed limit",
            ),
        ],
        "the sibling's steer names the bound that refused `Holder`, whole, and the \
         one located row is the crossing itself — a steer citing the instantiation \
         limit would point the reader at a bound nothing here crossed",
    );
    // The steer is the first row; the located crossing is published last, by the
    // merge that runs after every owner.
    assert_steers_to(
        &struct_field[..1],
        DeclarationNamespace::NamedType,
        "check.generation_limit",
        RefusalReport::ByCoveringPass,
    );

    // The resource-member owner is the independent second consumer: it answers per
    // member rather than accumulating, and it reaches `refuse_covered` on its own
    // path. The store gives the refused resource a use, so the retained cause is
    // observable rather than merely stored.
    let resource_member = diagnostics(&format!(
        "module main\n\nstruct Pair<A,B> {{\n    first: A\n    second: B\n}}\n\nresource Widget {{\n    required value: Pair<{args}>\n}}\n\npub fn run(): int {{\n    const w = Widget(value: 1)\n    return 0\n}}\n",
    ));
    assert_eq!(
        full_rows(&resource_member),
        vec![
            (
                "src/main.mw",
                "check.generation_limit",
                13,
                29,
                417,
                418,
                "`value` was declared, but its declaration was refused. A refused \
                 declaration keeps its name and binds no value, so this use cannot \
                 resolve. Correct the reported `check.generation_limit`.",
            ),
            (
                "src/main.mw",
                "check.generation_limit",
                9,
                21,
                100,
                365,
                "compiling this program generates more than 64 type parameters, the \
                 fixed limit",
            ),
        ],
        "the refused member's own retained cause names the bound that refused it — \
         this owner answers per member and reaches the covered refusal on its own \
         path, so the struct fixture above cannot stand for it",
    );
    assert_steers_to(
        &resource_member[..1],
        DeclarationNamespace::ResourceMember,
        "check.generation_limit",
        RefusalReport::ByCoveringPass,
    );
}
