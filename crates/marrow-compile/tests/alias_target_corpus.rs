//! What an alias declaration reports about a target it cannot resolve, pinned as
//! one ordered artifact.
//!
//! An alias is the one declaration whose diagnostic is rendered from two different
//! places at once. The row is *anchored* at the alias declaration the reader wrote,
//! but the target text it *renders* comes from the end of an expansion chain that
//! may have been written somewhere else entirely — a different declaration, and,
//! across modules, a different file. Every other declaration reports about bytes it
//! owns; this one reports about bytes it borrowed.
//!
//! That split is the whole reason the family is delicate. Three separate properties
//! ride on it, and none of them is visible from any single case:
//!
//! 1. **The outer span with the terminal spelling.** A chain of aliases reports one
//!    row per alias, each at its own declaration, and every one of them renders the
//!    *same* terminal text — the target the chain bottoms out at, not the name the
//!    next hop was spelled as.
//! 2. **The terminal text is whitespace-free.** `nowhere :: Missing` in source
//!    renders as `nowhere::Missing`. A reader who changed where that normalization
//!    happens would move these bytes and nothing else.
//! 3. **Only the first alias of a repeated name enters the table**, so both rows of
//!    a duplicated alias render the *winner's* target even when the loser's own
//!    target would have resolved.
//!
//! Beside those sit the refused-declaration steers: when a target names a
//! declaration this project wrote but refused, the reader is told that rather than
//! being told the name is unknown, and the steer survives an arbitrary number of
//! alias hops between the two.
//!
//! **Why it is a committed test.** This corpus existed for four sessions as an
//! evidence file plus a harness copied into `tests/` and deleted — so an arena
//! cutover that moved any of these bytes would have moved them silently. The whole
//! ordered artifact is compared byte for byte here instead, on the tree that
//! precedes the cutover, which is the only tree on which it is a baseline rather
//! than a description.

use marrow_compile::{CompileFailure, compile};
use marrow_project::ProjectInput;

#[path = "common/project.rs"]
mod project_capture;

/// What the compiler said, as one line per row in report order.
///
/// A clean compile renders as its own token: an alias whose target silently started
/// resolving is exactly the regression this corpus exists to catch, and it must not
/// look like an artifact that lost its rows.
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

/// The corpus, in the order the pinned artifact holds it.
///
/// Each case is a complete project, so every row it reports is a row the case
/// caused. All but the last are single-file; the last is the cross-file multi-hop
/// case, which is the only one where the anchored file and the rendered file differ.
fn cases() -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    vec![
        // -- the terminal spelling, and its normalization --------------------
        (
            "G1-direct-whitespace-unknown-target",
            vec![(
                "src/main.mw",
                "module main\n\nalias A = nowhere :: Missing\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G2-multihop-whitespace-unknown-target",
            vec![(
                "src/main.mw",
                "module main\n\nalias A = B\nalias B = C\nalias C = nowhere :: Missing\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G3-optional-unknown-target",
            vec![(
                "src/main.mw",
                "module main\n\nalias A = nowhere :: Missing?\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G4-optional-multihop-unknown-target",
            vec![(
                "src/main.mw",
                "module main\n\nalias A = B?\nalias B = nowhere :: Missing\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G5-dependent-into-cycle",
            vec![(
                "src/main.mw",
                "module main\n\nalias A = B\nalias B = C\nalias C = B\n\nfn main() {\n    return\n}\n",
            )],
        ),
        // -- the refused-declaration steers, across every refusal shape ------
        (
            "G6a-refused-declaration-steering-unsupported-field",
            vec![(
                "src/main.mw",
                "module main\n\nstruct Bad {\n    v: List<int>\n}\n\nalias A = Bad\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G6b-refused-declaration-steering-duplicate-struct",
            vec![(
                "src/main.mw",
                "module main\n\nstruct Dup {\n    v: int\n}\n\nstruct Dup {\n    w: int\n}\n\nalias A = Dup\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G6c-refused-declaration-steering-multihop",
            vec![(
                "src/main.mw",
                "module main\n\nstruct Bad {\n    v: List<int>\n}\n\nalias A = B\nalias B = Bad\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G6d-refused-declaration-steering-unknown-field-type",
            vec![(
                "src/main.mw",
                "module main\n\nstruct Bad {\n    v: Nope\n}\n\nalias A = Bad\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G6e-refused-declaration-steering-unknown-field-multihop",
            vec![(
                "src/main.mw",
                "module main\n\nstruct Bad {\n    v: Nope\n}\n\nalias A = B\nalias B = Bad\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G6f-refused-enum-steering",
            vec![(
                "src/main.mw",
                "module main\n\nenum Bad {\n    one(v: Nope)\n}\n\nalias A = Bad\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G6g-refused-declaration-steering-duplicate-field",
            vec![(
                "src/main.mw",
                "module main\n\nstruct Bad {\n    v: int\n    v: int\n}\n\nalias A = Bad\n\nfn main() {\n    return\n}\n",
            )],
        ),
        // -- the outer span against the terminal spelling --------------------
        (
            "G7-outer-span-vs-terminal-spelling",
            vec![(
                "src/main.mw",
                "module main\n\nalias Outer   =   Middle\nalias Middle = nowhere  ::  Missing\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G8-applied-arg-whitespace-unknown",
            vec![(
                "src/main.mw",
                "module main\n\nalias A = Option< nowhere :: Missing >\n\nfn main() {\n    return\n}\n",
            )],
        ),
        (
            "G9-duplicate-and-unknown-mixed",
            vec![(
                "src/main.mw",
                "module main\n\nalias A = nowhere :: Missing\nalias A = int\nalias B = alsoNowhere\n\nfn main() {\n    return\n}\n",
            )],
        ),
        // -- the cross-file hop ----------------------------------------------
        (
            "K-cross-file-multihop-whitespace-terminal",
            vec![
                (
                    "src/main.mw",
                    "module main\n\nalias A = B\n\nfn main() {\n    return\n}\n",
                ),
                (
                    "src/other.mw",
                    "module other\n\nalias B = nowhere :: Missing\n",
                ),
            ],
        ),
    ]
}

/// The whole corpus as one document: the case's name, then its rows, then a blank
/// line. Rendering the names means a case that is reordered, dropped, or silently
/// rewritten is a diff rather than a coincidence.
fn corpus() -> String {
    let mut rendered = String::new();
    for (name, files) in cases() {
        rendered.push_str("## ");
        rendered.push_str(name);
        rendered.push('\n');
        rendered.push_str(&outcome(&project_capture::project(&files)));
        rendered.push_str("\n\n");
    }
    rendered
}

/// The corpus, as the compiler renders it today.
const CORPUS_ARTIFACT: &str = "\
## G1-direct-whitespace-unknown-target\n\
src/main.mw:3:1 check.type alias `A` does not name a known type: `nowhere::Missing`\n\
\n\
## G2-multihop-whitespace-unknown-target\n\
src/main.mw:3:1 check.type alias `A` does not name a known type: `nowhere::Missing`\n\
src/main.mw:4:1 check.type alias `B` does not name a known type: `nowhere::Missing`\n\
src/main.mw:5:1 check.type alias `C` does not name a known type: `nowhere::Missing`\n\
\n\
## G3-optional-unknown-target\n\
src/main.mw:3:1 check.type alias `A` does not name a known type: `nowhere::Missing`\n\
\n\
## G4-optional-multihop-unknown-target\n\
src/main.mw:3:1 check.type alias `A` does not name a known type: `nowhere::Missing`\n\
src/main.mw:4:1 check.type alias `B` does not name a known type: `nowhere::Missing`\n\
\n\
## G5-dependent-into-cycle\n\
src/main.mw:4:7 check.recursion alias `B` is part of a cyclic alias chain\n\
src/main.mw:5:7 check.recursion alias `C` is part of a cyclic alias chain\n\
src/main.mw:3:1 check.recursion `B` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.recursion` report at the declaration of `B`.\n\
\n\
## G6a-refused-declaration-steering-unsupported-field\n\
<COMPILED CLEAN>\n\
\n\
## G6b-refused-declaration-steering-duplicate-struct\n\
src/main.mw:7:8 check.name_conflict `Dup` is already declared as a type\n\
\n\
## G6c-refused-declaration-steering-multihop\n\
<COMPILED CLEAN>\n\
\n\
## G6d-refused-declaration-steering-unknown-field-type\n\
src/main.mw:4:8 check.unsupported this struct field type is not yet supported on the beta line\n\
src/main.mw:7:1 check.unsupported `Bad` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.unsupported` report at the declaration of `Bad`.\n\
\n\
## G6e-refused-declaration-steering-unknown-field-multihop\n\
src/main.mw:4:8 check.unsupported this struct field type is not yet supported on the beta line\n\
src/main.mw:7:1 check.unsupported `Bad` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.unsupported` report at the declaration of `Bad`.\n\
src/main.mw:8:1 check.unsupported `Bad` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.unsupported` report at the declaration of `Bad`.\n\
\n\
## G6f-refused-enum-steering\n\
src/main.mw:4:12 check.unsupported this enum payload field type is not yet supported on the beta line\n\
src/main.mw:7:1 check.unsupported `Bad` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.unsupported` report at the declaration of `Bad`.\n\
\n\
## G6g-refused-declaration-steering-duplicate-field\n\
src/main.mw:5:5 check.name_conflict struct field `v` is already declared\n\
src/main.mw:8:1 check.name_conflict `Bad` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.name_conflict` report at the declaration of `Bad`.\n\
\n\
## G7-outer-span-vs-terminal-spelling\n\
src/main.mw:3:1 check.type alias `Outer` does not name a known type: `nowhere::Missing`\n\
src/main.mw:4:1 check.type alias `Middle` does not name a known type: `nowhere::Missing`\n\
\n\
## G8-applied-arg-whitespace-unknown\n\
src/main.mw:3:1 check.unsupported the target type of alias `A` is not yet supported on the beta line\n\
\n\
## G9-duplicate-and-unknown-mixed\n\
src/main.mw:4:7 check.name_conflict an alias named `A` is already declared\n\
src/main.mw:3:1 check.type alias `A` does not name a known type: `nowhere::Missing`\n\
src/main.mw:4:1 check.type alias `A` does not name a known type: `nowhere::Missing`\n\
src/main.mw:5:1 check.type alias `B` does not name a known type: `alsoNowhere`\n\
\n\
## K-cross-file-multihop-whitespace-terminal\n\
src/main.mw:3:1 check.type alias `A` does not name a known type: `nowhere::Missing`\n\
src/other.mw:3:1 check.type alias `B` does not name a known type: `nowhere::Missing`\n\
\n\
";

#[test]
fn the_alias_target_corpus_reports_its_exact_ordered_artifact() {
    assert_eq!(
        corpus(),
        CORPUS_ARTIFACT,
        "an alias target diagnostic changed what the compiler reports",
    );
}
