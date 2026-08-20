//! What a generic template body monomorphizes to, pinned as one ordered artifact of
//! encoded image bytes.
//!
//! A template body is the one declaration the compiler stores in a representation the
//! reader never wrote. The source says `struct Pair<A, B> { first: A  second: B }`,
//! and every instantiation matches that stored body against an argument list by
//! *position* — so the whole correctness of monomorphization rests on which stored
//! member carries which parameter, a fact no diagnostic ever renders and no name ever
//! spells.
//!
//! Three properties ride on that positional binding, and each of them is invisible in
//! a one-parameter template:
//!
//! 1. **Parameter position, not parameter name.** `Pair<int, string>` and
//!    `Pair<string, int>` are different types built from one body. A body that bound
//!    its members to the wrong positions would still compile, still typecheck, and
//!    still mint two distinct instances — it would simply mint them backwards.
//! 2. **The reserved generics bind positionally too.** `Option`'s and `Result`'s
//!    bodies are synthesized by the toolchain with no source to point at, and
//!    `Result` is the only two-parameter template in the fixed vocabulary: its `ok`
//!    leaf carries the first parameter and its `err` leaf the second.
//! 3. **A member spelled as an alias still resolves through the body.** The stored
//!    body is not alias-expanded while the instance body it is matched against is, so
//!    the two sides disagree by construction and only the matcher's alias hop
//!    reconciles them.
//!
//! **Why it is a committed test.** The tree's existing byte-identity fence over
//! generic monomorphization (`generics.rs`) holds `Held<T>` and `Pair<T>` — both
//! single-parameter — and its alias-hop fence holds a single-parameter template too.
//! No committed artifact distinguishes parameter position 0 from position 1 in any
//! template body, reserved or declared, so a reader that changed how a body stores
//! its members could swap them and turn nothing red. The whole ordered artifact is
//! compared byte for byte here instead, so a body that starts carrying its members in
//! a different representation must produce the same image or say why.

use marrow_compile::{CompileFailure, compile};
use marrow_project::ProjectInput;

#[path = "common/project.rs"]
mod project_capture;

/// What the compiler produced, as one line: the encoded image's id, or the rows it
/// reported instead.
///
/// The id is a hash of the whole encoded image, so a single changed byte anywhere in
/// it changes this line. A refusal renders as its rows rather than as an absence: a
/// case that stopped compiling is exactly the regression this corpus exists to catch,
/// and it must not look like an artifact that lost its digest.
///
/// Total over every outcome the compiler has, deliberately. A body whose members
/// bind to the wrong parameter positions does not report a diagnostic — the ready-body
/// proof rejects the instance and the compile terminates as a diagnostic-free
/// compiler-invariant failure. That is the loudest thing this corpus can catch, so it
/// is a recorded row rather than a panic that stops the artifact at the first case
/// to hit it.
fn outcome(project: &ProjectInput) -> String {
    match compile(project) {
        Ok(compiled) => marrow_image::image_id(&compiled.image.bytes)
            .0
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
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
        Err(CompileFailure::Invariant(_)) => "<COMPILER INVARIANT, NO IMAGE>".to_string(),
        Err(CompileFailure::ResourceLimit(_)) => "<RESOURCE LIMIT, NO IMAGE>".to_string(),
    }
}

/// The corpus, in the order the pinned artifact holds it.
///
/// Each case is a complete single-module project, so every byte of its image is a
/// byte the case caused. The asymmetric pairs are deliberate: each one instantiates
/// the same template at two argument lists that are reverses of each other, so a body
/// that bound its members to the wrong parameter positions would produce the two
/// instances the other way round and move these digests.
fn cases() -> Vec<(&'static str, &'static str)> {
    vec![
        // -- the reserved vocabulary, whose bodies have no source ------------
        (
            "P1-reserved-option-over-three-scalars",
            "module main\n\
             \n\
             pub fn i(n: int): Option<int> {\n\
             \x20   if n == 0 { return none }\n\
             \x20   return some(n)\n\
             }\n\
             \n\
             pub fn s(n: int): Option<string> {\n\
             \x20   if n == 0 { return none }\n\
             \x20   return some(\"x\")\n\
             }\n\
             \n\
             pub fn b(n: int): Option<bool> {\n\
             \x20   if n == 0 { return none }\n\
             \x20   return some(true)\n\
             }\n",
        ),
        (
            "P2-reserved-result-both-orders",
            "module main\n\
             \n\
             pub fn f(n: int): Result<int, string> {\n\
             \x20   if n < 0 { return err(\"neg\") }\n\
             \x20   return ok(n)\n\
             }\n\
             \n\
             pub fn g(n: int): Result<string, int> {\n\
             \x20   if n < 0 { return err(n) }\n\
             \x20   return ok(\"ok\")\n\
             }\n",
        ),
        // -- declared templates, at two and three parameters ------------------
        (
            "P3-declared-struct-two-parameters-both-orders",
            "module main\n\
             \n\
             struct Pair<A, B> {\n\
             \x20   first: A\n\
             \x20   second: B\n\
             }\n\
             \n\
             pub fn run(): int {\n\
             \x20   const p: Pair<int, string> = Pair(first: 1, second: \"x\")\n\
             \x20   const q: Pair<string, int> = Pair(first: \"x\", second: 1)\n\
             \x20   return p.first + q.second\n\
             }\n",
        ),
        (
            "P4-declared-enum-two-parameters-both-orders",
            "module main\n\
             \n\
             enum Either<A, B> {\n\
             \x20   left(value: A)\n\
             \x20   right(value: B)\n\
             \x20   both(first: A, second: B)\n\
             }\n\
             \n\
             pub fn run(): int {\n\
             \x20   const a: Either<int, string> = Either::both(first: 1, second: \"x\")\n\
             \x20   const b: Either<string, int> = Either::both(first: \"x\", second: 1)\n\
             \x20   return 0\n\
             }\n",
        ),
        (
            "P5-declared-struct-three-parameters",
            "module main\n\
             \n\
             struct Triple<A, B, C> {\n\
             \x20   first: A\n\
             \x20   second: B\n\
             \x20   third: C\n\
             }\n\
             \n\
             pub fn run(): int {\n\
             \x20   const t: Triple<int, string, bool> = Triple(first: 1, second: \"x\", third: true)\n\
             \x20   return t.first\n\
             }\n",
        ),
        // -- a reserved body over a declared one, and the other way round -----
        (
            "P6-reserved-over-declared-two-parameters",
            "module main\n\
             \n\
             struct Pair<A, B> {\n\
             \x20   first: A\n\
             \x20   second: B\n\
             }\n\
             \n\
             pub fn f(n: int): Option<Pair<int, string>> {\n\
             \x20   if n == 0 { return none }\n\
             \x20   return some(Pair(first: n, second: \"x\"))\n\
             }\n\
             \n\
             pub fn g(n: int): Result<Pair<int, string>, string> {\n\
             \x20   if n < 0 { return err(\"neg\") }\n\
             \x20   return ok(Pair(first: n, second: \"x\"))\n\
             }\n",
        ),
        (
            "P7-declared-two-parameters-over-reserved",
            "module main\n\
             \n\
             struct Pair<A, B> {\n\
             \x20   first: A\n\
             \x20   second: B\n\
             }\n\
             \n\
             pub fn run(n: int): int {\n\
             \x20   const p: Pair<Option<int>, Option<string>> = Pair(first: some(n), second: some(\"x\"))\n\
             \x20   return 0\n\
             }\n",
        ),
        // -- an alias-spelled member inside a two-parameter body --------------
        (
            "P8-alias-member-in-two-parameter-body",
            "module main\n\
             \n\
             alias Meters = int\n\
             \n\
             struct Pair<A, B> {\n\
             \x20   first: A\n\
             \x20   second: B\n\
             \x20   meters: Meters\n\
             }\n\
             \n\
             pub fn run(): int {\n\
             \x20   const p: Pair<string, bool> = Pair(first: \"x\", second: true, meters: 3)\n\
             \x20   return p.meters\n\
             }\n",
        ),
        (
            "P9-alias-member-in-reserved-argument-position",
            "module main\n\
             \n\
             alias Meters = int\n\
             \n\
             pub fn f(n: int): Option<Meters> {\n\
             \x20   if n == 0 { return none }\n\
             \x20   return some(n)\n\
             }\n",
        ),
    ]
}

/// The corpus rendered as one ordered artifact: the case name, then its outcome.
fn corpus() -> String {
    let mut rendered = String::new();
    for (name, source) in cases() {
        rendered.push_str("## ");
        rendered.push_str(name);
        rendered.push('\n');
        rendered.push_str(&outcome(&project_capture::project(&[(
            "src/main.mw",
            source,
        )])));
        rendered.push_str("\n\n");
    }
    rendered
}

/// The pinned artifact, captured on the tree that precedes the template-body
/// representation change.
const CORPUS_ARTIFACT: &str = "\
## P1-reserved-option-over-three-scalars\n\
08cc4ab8e494e34d090da2e5b6764b993f637e1a7a914305810b19e0348e4293\n\
\n\
## P2-reserved-result-both-orders\n\
fa13cfa7f53627d40581c4f059d04ac51037ebb5a7413f3e8b1c7b1a7ab28916\n\
\n\
## P3-declared-struct-two-parameters-both-orders\n\
1d93825a8938819e9a50f9e430fa06016cc11e5890bbe8b424c6b369b9b497ea\n\
\n\
## P4-declared-enum-two-parameters-both-orders\n\
509e15e94be5478ef3bf8a4c02612466ae1cad7f4809643b5a8590da44a80f80\n\
\n\
## P5-declared-struct-three-parameters\n\
8f7fcd5bf5a2615eeeeac2e34bee38b56fee8ab511e1c474e3b98d4ead2ce859\n\
\n\
## P6-reserved-over-declared-two-parameters\n\
cb45ed49bcb2e110748a311995268027f5144e237621cf8b0c945aee4b736675\n\
\n\
## P7-declared-two-parameters-over-reserved\n\
00261b1512986675ce31750b2872e8d5ebde50a8849c45d84a2dae8e3ad57317\n\
\n\
## P8-alias-member-in-two-parameter-body\n\
4c392ce3607aad68bd7ff3b3bb77de61568bde66ed7a26713943dc17cb8b6561\n\
\n\
## P9-alias-member-in-reserved-argument-position\n\
f7076864157f9fbd5533e4a3e02aec112de77360319ce7f63f7547d78b5b5a75\n\
\n\
";

#[test]
fn the_template_body_corpus_reports_its_exact_ordered_artifact() {
    assert_eq!(
        corpus(),
        CORPUS_ARTIFACT,
        "a generic template body monomorphized to different image bytes",
    );
}
