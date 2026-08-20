//! The top-level redeclaration family, pinned as one ordered artifact.
//!
//! A type declaration takes its name where it is *written*, not where it survives.
//! Two declare-time predicates once answered that question by scanning a table the
//! pass grows as it runs, so a declaration refused before it reached that table left
//! its name apparently free and a second declaration of the same name was silently
//! accepted. Those two holes are pinned individually beside their causes in
//! `diagnostic_identity_golden.rs` (corpus J).
//!
//! What corpus J cannot show is the *blast radius*: that closing them moved nothing
//! else in the family. The family is every ordered pair of top-level type
//! declarations sharing one name — generic and concrete, struct and enum, alias,
//! nominal and resource, in both orders, with and without a prior refusal — and its
//! observable is not one row but the whole ordered diagnostic artifact each pair
//! produces, because the interesting failure modes are a row that moves, a row that
//! duplicates, and a row that disappears.
//!
//! This suite is that sweep, held as one byte-comparison. Each case names the
//! predicate arm it reaches, and the pinned artifact records what the compiler says
//! today. A change to any conflict predicate, to the collision-report precedence, to
//! the claim point inside a declare loop, or to the prose any of them renders shows
//! up here as a diff against fifteen cases at once rather than as a judgement call
//! about whether some other suite still covers the case.
//!
//! **Why it is a committed test and not a probe.** The sweep was run twice from an
//! uncommitted harness and lost both times, leaving the family's blast radius
//! recorded only as prose. A sweep whose evidence does not survive its session is
//! not evidence.
//!
//! **Non-vacuity.** Every case in the sweep collides, so the sweep alone would be
//! agreed with by a compiler that refused every declaration. Five controls sit
//! beside it: the same declaration *shapes*, with the second declaration renamed,
//! which must compile clean. The pair is what makes the sweep an oracle — the rows
//! come from the shared name and from nothing else about the shapes.

use marrow_compile::{CompileFailure, compile};
use marrow_image::bounds;
use marrow_project::ProjectInput;

#[path = "common/project.rs"]
mod project_capture;

/// What the compiler said, as one line per row in report order.
///
/// A clean compile is a first-class outcome here — three cases in the sweep are
/// pairs that do *not* collide — so it renders as its own token rather than as an
/// empty string, which an artifact that lost every row would also produce.
fn outcome(project: &ProjectInput) -> String {
    match compile(project) {
        Ok(_) => "<COMPILED CLEAN>".to_string(),
        Err(CompileFailure::Diagnostics(diagnostics)) => diagnostics
            .into_iter()
            .map(|row| {
                let span = row.span();
                format!(
                    "{}:{}:{} {} {}",
                    row.file().as_str(),
                    span.line,
                    span.column,
                    row.code(),
                    row.message()
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Err(other) => panic!("a source-triggered failure must stay a diagnostic: {other:?}"),
    }
}

/// An over-wide enum, refused for declaring more members than the image admits,
/// followed by `tail`.
///
/// Built rather than written out because `MAX_VARIANTS` owns the width; a literal
/// corpus would silently stop being over-wide if the bound moved.
fn over_wide_enum_then(tail: &str) -> String {
    let mut source = String::from("module main\n\nenum Wide {\n");
    for member in 0..=bounds::MAX_VARIANTS {
        source.push_str(&format!("    m{member}\n"));
    }
    source.push_str("}\n\n");
    source.push_str(tail);
    source.push_str("\nfn main() {\n    return\n}\n");
    source
}

/// The fifteen cases, in the order the pinned artifact holds them.
///
/// Each is a complete program: one pair of top-level declarations sharing a name,
/// plus the `main` every project needs, and nothing else — so every row the case
/// reports is a row the pair caused.
fn cases() -> Vec<(&'static str, String)> {
    vec![
        // -- the two holes the admission directory closed -------------------
        (
            "generic struct refused for a repeated type parameter, then a generic struct",
            "module main\n\nstruct Box<T, T> {\n    v: T\n}\n\nstruct Box<U> {\n    v: U\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "over-wide enum refused before its reservation, then a concrete enum",
            over_wide_enum_then("enum Wide {\n    a\n    b\n}\n"),
        ),
        // -- generic and concrete, both forms, both orders ------------------
        (
            "generic struct, then a concrete struct of that name",
            "module main\n\nstruct Box<T> {\n    v: T\n}\n\nstruct Box {\n    v: int\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "concrete struct, then a generic struct of that name",
            "module main\n\nstruct Box {\n    v: int\n}\n\nstruct Box<T> {\n    v: T\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "generic enum, then a concrete enum of that name",
            "module main\n\nenum Tone<T> {\n    lit(v: T)\n    dark\n}\n\nenum Tone {\n    lit\n    dark\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "concrete enum, then a generic enum of that name",
            "module main\n\nenum Tone {\n    lit\n    dark\n}\n\nenum Tone<T> {\n    lit(v: T)\n    dark\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        // -- the same form twice --------------------------------------------
        (
            "two concrete structs of one name",
            "module main\n\nstruct Pair {\n    v: int\n}\n\nstruct Pair {\n    w: int\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "two concrete enums of one name",
            "module main\n\nenum Tone {\n    lit\n    dark\n}\n\nenum Tone {\n    warm\n    cool\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "two aliases of one name",
            "module main\n\nalias Meters = int\n\nalias Meters = bool\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        // -- a refusal ahead of the repeat, in two more shapes --------------
        (
            "nominal refused for a non-int base, then a nominal of that name",
            "module main\n\ntype Nom: bool in 0..10\n\ntype Nom: int in 0..10\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "over-wide enum refused before its reservation, then a generic enum",
            over_wide_enum_then("enum Wide<T> {\n    a(v: T)\n    b\n}\n"),
        ),
        // -- across the alias and resource namespaces -----------------------
        (
            "alias, then a struct of that name",
            "module main\n\nalias Meters = int\n\nstruct Meters {\n    v: int\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "struct, then an alias of that name",
            "module main\n\nstruct Meters {\n    v: int\n}\n\nalias Meters = int\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "resource, then a struct of that name",
            "module main\n\nresource Ledger {\n    required v: int\n}\n\nstruct Ledger {\n    v: int\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
        (
            "struct, then a resource of that name",
            "module main\n\nstruct Ledger {\n    v: int\n}\n\nresource Ledger {\n    required v: int\n}\n\nfn main() {\n    return\n}\n".to_string(),
        ),
    ]
}

/// The whole sweep as one document: the case's name, then its rows, then a blank
/// line. Rendering the names into the artifact means a case that is reordered,
/// dropped, or silently rewritten is a diff rather than a coincidence.
fn sweep() -> String {
    let mut rendered = String::new();
    for (name, source) in cases() {
        rendered.push_str("## ");
        rendered.push_str(name);
        rendered.push('\n');
        rendered.push_str(&outcome(&project_capture::project(&[(
            "src/main.mw",
            source.as_str(),
        )])));
        rendered.push_str("\n\n");
    }
    rendered
}

/// The sweep, as the compiler renders it today.
///
/// Two rows in here are worth reading twice. The eleventh case reports the
/// *conflict* at line 263 before the *cause* at line 3, because a generic
/// declaration is registered in an earlier pass than a concrete one, so the pair is
/// reported out of source order — the only case in the family where that happens,
/// and a property a reordering of the two passes would silently change. And the
/// twelfth and thirteenth cases render "already declared as a struct" where their
/// neighbours render "as a type", because the alias arm names the form the
/// admission directory holds while every other arm renders one fixed word.
const SWEEP_ARTIFACT: &str = "\
## generic struct refused for a repeated type parameter, then a generic struct
src/main.mw:3:15 check.name_conflict type parameter `T` is already declared
src/main.mw:7:8 check.name_conflict `Box` is already declared as a type

## over-wide enum refused before its reservation, then a concrete enum
src/main.mw:3:6 check.resource_limit an enum declares 257 members; the fixed limit is 256
src/main.mw:263:6 check.name_conflict `Wide` is already declared as a type

## generic struct, then a concrete struct of that name
src/main.mw:3:8 check.name_conflict `Box` is already declared as a type

## concrete struct, then a generic struct of that name
src/main.mw:7:8 check.name_conflict `Box` is already declared as a type

## generic enum, then a concrete enum of that name
src/main.mw:3:6 check.name_conflict `Tone` is already declared as a type

## concrete enum, then a generic enum of that name
src/main.mw:8:6 check.name_conflict `Tone` is already declared as a type

## two concrete structs of one name
src/main.mw:7:8 check.name_conflict `Pair` is already declared as a type

## two concrete enums of one name
src/main.mw:8:6 check.name_conflict `Tone` is already declared as a type

## two aliases of one name
src/main.mw:5:7 check.name_conflict an alias named `Meters` is already declared

## nominal refused for a non-int base, then a nominal of that name
src/main.mw:3:11 check.unsupported a nominal type over `bool` is not yet supported on the beta line
src/main.mw:5:6 check.name_conflict `Nom` is already declared as a type

## over-wide enum refused before its reservation, then a generic enum
src/main.mw:263:6 check.name_conflict `Wide` is already declared as a type
src/main.mw:3:6 check.resource_limit an enum declares 257 members; the fixed limit is 256

## alias, then a struct of that name
src/main.mw:3:7 check.name_conflict `Meters` is already declared as a struct

## struct, then an alias of that name
src/main.mw:7:7 check.name_conflict `Meters` is already declared as a struct

## resource, then a struct of that name
src/main.mw:7:8 check.name_conflict `Ledger` is already declared as a type

## struct, then a resource of that name
src/main.mw:3:8 check.name_conflict `Ledger` is already declared as a type

";

#[test]
fn the_redeclaration_family_reports_its_exact_ordered_artifact() {
    assert_eq!(
        sweep(),
        SWEEP_ARTIFACT,
        "a top-level redeclaration changed what the compiler reports",
    );
}

/// The same declaration shapes with the second declaration renamed.
///
/// Each must compile clean. Together with the sweep they say that the rows above
/// are caused by the shared name and by nothing else about the shapes: a compiler
/// that refused a generic beside a concrete declaration, or an alias beside a
/// struct, on any ground other than the collision would move these instead.
fn controls() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "a generic struct beside a differently named concrete struct",
            "module main\n\nstruct Box<T> {\n    v: T\n}\n\nstruct Crate {\n    v: int\n}\n\nfn main() {\n    return\n}\n",
        ),
        (
            "a generic enum beside a differently named concrete enum",
            "module main\n\nenum Tone<T> {\n    lit(v: T)\n    dark\n}\n\nenum Shade {\n    lit\n    dark\n}\n\nfn main() {\n    return\n}\n",
        ),
        (
            "two differently named aliases",
            "module main\n\nalias Meters = int\n\nalias Feet = bool\n\nfn main() {\n    return\n}\n",
        ),
        (
            "an alias beside a differently named struct",
            "module main\n\nalias Meters = int\n\nstruct Feet {\n    v: int\n}\n\nfn main() {\n    return\n}\n",
        ),
        (
            "a nominal beside a differently named struct",
            "module main\n\ntype Nom: int in 0..10\n\nstruct Other {\n    v: int\n}\n\nfn main() {\n    return\n}\n",
        ),
    ]
}

#[test]
fn the_redeclaration_sweep_covers_the_family_it_claims() {
    let cases = cases();
    assert_eq!(cases.len(), 15, "the sweep is fifteen cases");

    let mut names = std::collections::BTreeSet::new();
    for (name, _) in &cases {
        assert!(names.insert(*name), "two cases share a name: {name}");
    }

    assert!(
        !SWEEP_ARTIFACT.contains("<COMPILED CLEAN>"),
        "every case in the sweep is a collision; a clean one has stopped colliding",
    );
    assert!(
        !SWEEP_ARTIFACT.contains("parse.syntax"),
        "a parse error would mean the case never reached the declare pass it pins",
    );

    for (name, source) in &cases {
        assert!(
            source.starts_with("module main\n"),
            "{name}: each case is a complete program",
        );
        assert!(
            source.contains("fn main() {"),
            "{name}: each case reaches the whole pipeline, not just the declare pass",
        );
    }
}

#[test]
fn the_renamed_controls_compile_clean() {
    for (name, source) in controls() {
        assert_eq!(
            outcome(&project_capture::project(&[("src/main.mw", source)])),
            "<COMPILED CLEAN>",
            "{name}: renaming the second declaration must remove every row, or the \
             sweep's rows are not caused by the shared name",
        );
    }
}
