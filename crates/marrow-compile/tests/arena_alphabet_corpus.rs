//! The type-annotation forms a normalized shape representation must keep telling
//! apart, pinned as one ordered artifact of exact diagnostic bytes and spans.
//!
//! A shape arena replaces the parsed type expression with an interned key. Two
//! annotations that intern to the same key become the same type, and two that intern
//! to different keys stay different — so the arena's alphabet decides, once and
//! globally, which distinctions in the surface language survive normalization. Every
//! case below is a distinction the tree draws **today**, captured before the
//! representation that would have to preserve it exists.
//!
//! Four families of distinction are at stake, and none of them is pinned anywhere
//! else in the tree:
//!
//! 1. **Head classification.** A generic application's head is a collection, a
//!    reserved built-in, a written declaration, an in-scope type parameter, or
//!    nothing at all — and those five answers are consulted in a fixed order, so a
//!    name that could be two of them resolves to exactly one. The collision cases
//!    below write each such name deliberately.
//! 2. **Per-route precedence.** The same malformed application reaches resolution
//!    through five different owners, and they do not check its parts in the same
//!    order: an annotation resolved directly refuses a wrong arity before it looks at
//!    a single argument, while the same annotation in a stored member position
//!    resolves every argument first. A compound whose arity *and* whose child are both
//!    wrong therefore reports different bytes on the two routes, and a representation
//!    that normalized one order into the other would move them.
//! 3. **Unresolvable spellings.** A name no table answers, an application whose head
//!    no table answers, and an identity over an undeclared root are three distinct
//!    outcomes that a single "unresolved" node would flatten. The bare-versus-applied
//!    pair and the two-distinct-root pair are the cases that would flatten first.
//! 4. **Malformed arity.** `List` and `Map` are fixed-arity, but `List<int,int>`
//!    parses, so the resolver — not the parser — is what refuses it. That refusal has
//!    a span, and the span is on the whole application.
//!
//! **Why these are captured now.** The corpus records what the tree does before the
//! representation change, not what a specification says it should do. A pin taken
//! after a cutover cannot tell a preserved distinction from a lost one.
//!
//! **What this file cannot reach, and what does.** Two of these distinctions are
//! real but not byte-observable, and no fixture written against diagnostics can
//! close them. A bare unresolvable name and an application over the same spelling
//! report the same sentence and differ only in span; two identities over two
//! *different* undeclared roots report the same sentence too. The cases are pinned
//! here anyway, because their spans are what a flattening change would move first —
//! but the assertion that the two spellings intern to two distinct keys is a
//! structural one over the interned representation, and it belongs beside that
//! representation rather than here.

use marrow_compile::{CompileFailure, compile};
use marrow_project::ProjectInput;
use marrow_syntax::{Declaration, ParsedSource, TypeExpr};

#[path = "common/project.rs"]
mod project_capture;

/// One diagnostic row, rendered with its whole span rather than its start point.
///
/// The location reads `line:column..end`, where `end` is the 1-based column the
/// span's last byte occupies — the projection is exact for a single-line span, which
/// every construct in this corpus is, and a span that ever grew past its line would
/// show up here as an end column smaller than its start. A zero-width span renders
/// with `end` equal to `column`.
///
/// The whole span matters and the start point alone does not: a resolver that
/// refused an application at its head rather than at the application would keep the
/// same line and column and change only the width.
fn row(diagnostic: &marrow_compile::SourceDiagnostic) -> String {
    let span = diagnostic.span();
    let width = span.end_byte.saturating_sub(span.start_byte);
    let end = span.column + u32::try_from(width.max(1) - 1).unwrap_or(0);
    format!(
        "{}:{}:{}..{} {} {}",
        diagnostic.file().as_str(),
        span.line,
        span.column,
        end,
        diagnostic.code(),
        diagnostic.message()
    )
}

/// What the compiler produced for one case, as text.
///
/// Total over every outcome the compiler has. A clean compile is recorded as such
/// rather than as an absence, because several cases below exist precisely to pin
/// that a form which refuses when it is used compiles clean when it is only
/// declared — and an outcome that vanished would otherwise be indistinguishable
/// from one that never reported.
fn outcome(project: &ProjectInput) -> String {
    match compile(project) {
        Ok(_) => "<COMPILED CLEAN>".to_string(),
        Err(CompileFailure::Diagnostics(diagnostics)) => {
            diagnostics.iter().map(row).collect::<Vec<_>>().join("\n")
        }
        Err(CompileFailure::Invariant(_)) => "<COMPILER INVARIANT, NO IMAGE>".to_string(),
        Err(CompileFailure::ResourceLimit(limit)) => format!("<RESOURCE LIMIT {limit:?}>"),
    }
}

/// The 65-parameter declaration whose width is over the generic-parameter bound,
/// built rather than written out: the bound is a number, and a fixture that spelled
/// its 65 parameters as a literal would silently stop testing the bound if the bound
/// moved.
fn over_bound_declaration() -> String {
    let params = (0..=64)
        .map(|index| format!("T{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("\n\nstruct Wide<{params}> {{\n    value: T0\n}}")
}

/// The crossing compound: a declaration wide enough to cross the generic-parameter
/// bound, followed verbatim by the committed refused-declaration steering case.
///
/// The two halves are independent — neither names the other — and the compound
/// exists to pin that they stay independent: the crossing must not suppress the
/// later declaration's own refusal, and the later refusal must not be reordered
/// ahead of the crossing. Both halves are byte-exact so the compound's own bytes are
/// determined by its two parts and nothing else.
fn crossing_compound() -> String {
    format!(
        "module main{}{}",
        over_bound_declaration(),
        "\n\nstruct Bad {\n    v: Nope\n}\n\nalias A = Bad\n\nfn main() {\n    return\n}\n"
    )
}

/// An identifier that charges exactly `units` minted units when a generic type
/// template bearing it is instantiated: the instantiation's spelling charge is
/// `ceil(bytes / 16)`, so the name is spelled at exactly `16 * units` bytes.
/// `tag` keeps the per-module names distinct, so each is fresh content.
///
/// This is the one lever a fixture has for reaching the minted-units bound at
/// test-viable cost: every other live charge is a flat single unit, so crossing
/// `2^20` through them would take a million declarations, while a wide name
/// carries tens of thousands of units in one charge. The 16-byte step is also the
/// tuning knob: one step is one unit, so the brim can be hit exactly.
fn spelling_weighted_name(tag: usize, units: usize) -> String {
    let mut name = format!("P{tag}z");
    while name.len() < units * 16 {
        name.push('x');
    }
    name
}

/// One priming module: a template whose name weighs `units` and the one local
/// instantiation that makes a mint render it. The module spends `units + 4` minted
/// units at the type phase — the weighted spelling and the mint's row unit, plus
/// one admission row per type declaration and the template's own name-spelling
/// row — and reports nothing.
fn priming_module(tag: usize, units: usize) -> (String, String) {
    let giant = spelling_weighted_name(tag, units);
    (
        format!("src/prime{tag:02}.mw"),
        format!(
            "module prime{tag:02}\n\nstruct {giant}<T> {{\n    value: T\n}}\n\nstruct S{tag} {{\n    value: {giant}<int>\n}}\n"
        ),
    )
}

/// The flat minted units one priming module spends beside its weighted spelling.
const PRIMING_MODULE_FLAT_UNITS: usize = 4;

/// The weighted units each full-size priming module carries. The name is spelled
/// twice per module (declaration and instantiation), so the compiler's admitted
/// per-file length — `MAX_PARSED_FILE_BYTES`, 802,889 on this tree — caps a module
/// near this weight.
const FULL_PRIMING_UNITS: usize = 25_000;

/// The number of full-size priming modules.
const FULL_PRIMING_MODULES: usize = 41;

/// The minted units spent outside the priming modules' own charges before the
/// crossing site: the reserved-prefix debit of 11. Measured on this tree; a drift
/// in any charge on this path moves the pinned rows below, loudly.
const BRIM_BASE_UNITS: usize = 11;

/// The priming modules that leave the compilation's minted-unit budget spent to
/// exactly its bound before `main`'s signature owners run, minus `main_units` —
/// the units `main`'s own type declarations will spend. 32 modules near the
/// per-file byte cap carry the bulk, and one last module is sized to land the sum
/// exactly on the bound.
fn brim_modules(main_units: usize) -> Vec<(String, String)> {
    let bound: usize = 1 << 20;
    let spent = BRIM_BASE_UNITS
        + main_units
        + FULL_PRIMING_MODULES * (FULL_PRIMING_UNITS + PRIMING_MODULE_FLAT_UNITS);
    let last = bound - spent - PRIMING_MODULE_FLAT_UNITS;
    let mut files: Vec<(String, String)> = (0..FULL_PRIMING_MODULES)
        .map(|tag| priming_module(tag, FULL_PRIMING_UNITS))
        .collect();
    files.push(priming_module(FULL_PRIMING_MODULES, last));
    files
}

/// A brim case: the priming modules plus the given `main` module.
fn brim_case(name: &str, main_units: usize, main: &str) -> (String, Vec<(String, String)>) {
    let mut files = brim_modules(main_units);
    files.push(("src/main.mw".to_string(), main.to_string()));
    (name.to_string(), files)
}

/// The 65-type-parameter generic function declaration, built like
/// [`over_bound_declaration`] so the bound stays tested if it moves.
fn over_bound_function() -> String {
    let params = (0..=64)
        .map(|index| format!("T{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("\nfn wide<{params}>(x: T0): int {{\n    return x\n}}\n")
}

/// The corpus, in the order the pinned artifact holds it. Each case is a complete
/// project, so every byte it reports is a byte it caused.
fn cases() -> Vec<(String, Vec<(String, String)>)> {
    let single =
        |name: &str, source: String| (name.to_string(), vec![("src/main.mw".to_string(), source)]);
    let s = |name: &str, source: &str| single(name, source.to_string());

    vec![
        // -- the parse-recovery leaf, which resolution must never invent a type for --
        s(
            "A1-incomplete-field-annotation",
            "module main\n\nstruct S {\n    value:\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "A2-incomplete-parameter-annotation",
            "module main\n\npub fn run(x: ): int {\n    return 0\n}\n",
        ),
        s(
            "A3-incomplete-return-annotation",
            "module main\n\npub fn run(): {\n    return 0\n}\n",
        ),
        // -- fixed-arity collections written at the wrong arity, per route ---------
        s(
            "B1-list-two-arguments-direct",
            "module main\n\npub fn run(x: List<int,int>): int {\n    return 0\n}\n",
        ),
        s(
            "B2-list-zero-arguments-direct",
            "module main\n\npub fn run(x: List<>): int {\n    return 0\n}\n",
        ),
        s(
            "B3-map-one-argument-direct",
            "module main\n\npub fn run(x: Map<int>): int {\n    return 0\n}\n",
        ),
        s(
            "B4-map-three-arguments-direct",
            "module main\n\npub fn run(x: Map<int,int,int>): int {\n    return 0\n}\n",
        ),
        s(
            "B5-list-two-arguments-stored",
            "module main\n\nstruct S {\n    value: List<int,int>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "B6-map-one-argument-stored",
            "module main\n\nstruct S {\n    value: Map<int>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // The refusal is anchored on the whole application, not on its head: this
        // case exists so the pinned span is one a narrower anchor would move.
        s(
            "B7-list-two-undeclared-arguments-stored",
            "module main\n\nstruct S {\n    value: List<A,B>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // -- the same malformed arity inside a template body: declared, then used --
        s(
            "C1-malformed-list-in-generic-struct-uninstantiated",
            "module main\n\nstruct Box<A,B> {\n    value: List<A,B>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "C2-malformed-list-in-generic-struct-instantiated",
            "module main\n\nstruct Box<A,B> {\n    value: List<A,B>\n}\n\npub fn run(): int {\n    const b: Box<int,string> = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "C3-malformed-map-in-generic-struct-instantiated",
            "module main\n\nstruct Box<A,B> {\n    value: Map<A>\n}\n\npub fn run(): int {\n    const b: Box<int,string> = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "C4-malformed-list-in-generic-enum-uninstantiated",
            "module main\n\nenum Holder<A,B> {\n    one(value: List<A,B>)\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "C5-malformed-list-in-generic-enum-instantiated",
            "module main\n\nenum Holder<A,B> {\n    one(value: List<A,B>)\n}\n\npub fn run(): int {\n    const h: Holder<int,string> = Holder::one(value: 0)\n    return 0\n}\n",
        ),
        s(
            "C6-malformed-map-in-generic-enum-instantiated",
            "module main\n\nenum Holder<A,B> {\n    one(value: Map<A>)\n}\n\npub fn run(): int {\n    const h: Holder<int,string> = Holder::one(value: 0)\n    return 0\n}\n",
        ),
        s(
            "C7-malformed-list-in-generic-struct-inferred",
            "module main\n\nstruct Box<A,B> {\n    value: List<A,B>\n}\n\npub fn run(): int {\n    const b = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "C8-malformed-list-in-generic-enum-inferred",
            "module main\n\nenum Holder<A,B> {\n    one(value: List<A,B>)\n}\n\npub fn run(): int {\n    const h = Holder::one(value: 0)\n    return 0\n}\n",
        ),
        s(
            "C9-malformed-list-in-generic-struct-stored-use",
            "module main\n\nstruct Box<A,B> {\n    value: List<A,B>\n}\n\nstruct S {\n    held: Box<int,string>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // -- per-route precedence: arity and a failing child, both wrong ----------
        s(
            "D1-direct-route-wrong-arity-plus-failing-child",
            "module main\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\npub fn run(x: Pair<Absent,Absent,Absent>): int {\n    return 0\n}\n",
        ),
        s(
            "D2-stored-route-wrong-arity-plus-failing-child",
            "module main\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\nstruct S {\n    value: Pair<Absent,Absent,Absent>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "D3-struct-inference-wrong-arity-plus-failing-child",
            "module main\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\nstruct Outer<A,B> {\n    inner: Pair<Absent,Absent,Absent>\n}\n\npub fn run(): int {\n    const o: Outer<int,string> = Outer(inner: 0)\n    return 0\n}\n",
        ),
        s(
            "D4-enum-inference-wrong-arity-plus-failing-child",
            "module main\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\nenum Outer<A,B> {\n    one(inner: Pair<Absent,Absent,Absent>)\n}\n\npub fn run(): int {\n    const o: Outer<int,string> = Outer::one(inner: 0)\n    return 0\n}\n",
        ),
        s(
            "D5-function-inference-wrong-arity-plus-failing-child",
            "module main\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\nfn take<A,B>(p: Pair<Absent,Absent,Absent>): int {\n    return 0\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // The child that tells the two orders apart: a *refused* child renders bytes
        // of its own, where a merely undeclared one collapses into the same
        // unsupported row the arity refusal produces. Only this compound can show
        // which of the two the route reached first.
        s(
            "D1r-direct-route-wrong-arity-plus-refused-child",
            "module main\n\nstruct Dup {\n    v: int\n}\n\nstruct Dup {\n    w: int\n}\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\npub fn run(x: Pair<Dup,Dup,Dup>): int {\n    return 0\n}\n",
        ),
        s(
            "D2r-stored-route-wrong-arity-plus-refused-child",
            "module main\n\nstruct Dup {\n    v: int\n}\n\nstruct Dup {\n    w: int\n}\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\nstruct S {\n    value: Pair<Dup,Dup,Dup>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "D1c-direct-route-correct-arity-refused-child",
            "module main\n\nstruct Dup {\n    v: int\n}\n\nstruct Dup {\n    w: int\n}\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\npub fn run(x: Pair<Dup,Dup>): int {\n    return 0\n}\n",
        ),
        s(
            "D2c-stored-route-correct-arity-refused-child",
            "module main\n\nstruct Dup {\n    v: int\n}\n\nstruct Dup {\n    w: int\n}\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\nstruct S {\n    value: Pair<Dup,Dup>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // -- the generic-parameter bound, and the bound with a refused head -------
        (
            "D6-over-bound-application-stored".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main{}\n\nstruct S {{\n    value: Wide<{}>\n}}\n\npub fn run(): int {{\n    return 0\n}}\n",
                    over_bound_declaration(),
                    vec!["int"; 65].join(",")
                ),
            )],
        ),
        (
            "D7-over-bound-application-direct".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main{}\n\npub fn run(x: Wide<{}>): int {{\n    return 0\n}}\n",
                    over_bound_declaration(),
                    vec!["int"; 65].join(",")
                ),
            )],
        ),
        (
            "D8-over-bound-application-with-refused-head".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main\n\nstruct S {{\n    value: Absent<{}>\n}}\n\npub fn run(): int {{\n    return 0\n}}\n",
                    vec!["int"; 65].join(",")
                ),
            )],
        ),
        // An argument list wider than the bound, applied to a head that *does*
        // resolve and whose arity it also violates. The bound and the arity are
        // consulted in opposite orders on the two routes, so this is the pair whose
        // bytes carry the order.
        (
            "D9-over-bound-argument-list-stored".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main\n\nstruct Pair<A,B> {{\n    first: A\n    second: B\n}}\n\nstruct S {{\n    value: Pair<{}>\n}}\n\npub fn run(): int {{\n    return 0\n}}\n",
                    vec!["int"; 65].join(",")
                ),
            )],
        ),
        (
            "D10-over-bound-argument-list-direct".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main\n\nstruct Pair<A,B> {{\n    first: A\n    second: B\n}}\n\npub fn run(x: Pair<{}>): int {{\n    return 0\n}}\n",
                    vec!["int"; 65].join(",")
                ),
            )],
        ),
        (
            "D11-at-bound-argument-list-stored".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main\n\nstruct Pair<A,B> {{\n    first: A\n    second: B\n}}\n\nstruct S {{\n    value: Pair<{}>\n}}\n\npub fn run(): int {{\n    return 0\n}}\n",
                    vec!["int"; 64].join(",")
                ),
            )],
        ),
        // -- head collisions: a name that could classify two ways -----------------
        s(
            "E1-type-parameter-named-Option",
            "module main\n\nstruct Box<Option> {\n    value: Option\n}\n\npub fn run(): int {\n    const b: Box<int> = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "E2-type-parameter-named-Result",
            "module main\n\nstruct Box<Result> {\n    value: Result\n}\n\npub fn run(): int {\n    const b: Box<int> = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "E3-type-parameter-named-List-applied",
            "module main\n\nstruct Box<List> {\n    value: List<int>\n}\n\npub fn run(): int {\n    const b: Box<int> = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "E4-type-parameter-named-Map-applied",
            "module main\n\nstruct Box<Map> {\n    value: Map<string,int>\n}\n\npub fn run(): int {\n    const b: Box<int> = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "E5-type-parameter-shadowing-a-declared-template",
            "module main\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\nstruct Box<Pair> {\n    value: Pair\n}\n\npub fn run(): int {\n    const b: Box<int> = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "E6-type-parameter-shadowing-a-refused-declaration",
            "module main\n\nstruct Dup {\n    v: int\n}\n\nstruct Dup {\n    w: int\n}\n\nstruct Box<Dup> {\n    value: Dup\n}\n\npub fn run(): int {\n    const b: Box<int> = Box(value: 0)\n    return 0\n}\n",
        ),
        s(
            "E7-written-declaration-named-Option",
            "module main\n\nstruct Option {\n    value: int\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "E8-written-declaration-named-List",
            "module main\n\nstruct List {\n    value: int\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "E9-written-template-named-Option",
            "module main\n\nstruct Option<T> {\n    value: T\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // The pairs that locate the classifier's boundary. A *bare* colliding name
        // is answered by the substitution environment — E1, E2 and E5 above compile
        // clean because the parameter wins there — while the same name written as a
        // head is answered by the built-in or the written declaration instead. Each
        // case here binds its colliding parameter from a bare member so the applied
        // member beside it is the only thing left for head classification to decide;
        // without the bare member the case stops at "a field value must determine
        // it" and never reaches a head at all.
        s(
            "E10-head-Option-colliding-with-a-type-parameter",
            "module main\n\nstruct Box<Option> {\n    tag: Option\n    value: Option<int>\n}\n\npub fn run(): int {\n    const b = Box(tag: 1, value: some(0))\n    return 0\n}\n",
        ),
        s(
            "E11-head-Result-colliding-with-a-type-parameter",
            "module main\n\nstruct Box<Result> {\n    tag: Result\n    value: Result<int,string>\n}\n\npub fn run(): int {\n    const b = Box(tag: 1, value: ok(0))\n    return 0\n}\n",
        ),
        s(
            "E12-head-declared-template-colliding-with-a-type-parameter",
            "module main\n\nstruct Pair<A,B> {\n    first: A\n    second: B\n}\n\nstruct Box<Pair> {\n    tag: Pair\n    value: Pair<int,string>\n}\n\npub fn run(): int {\n    const b = Box(tag: 1, value: Pair(first: 1, second: \"x\"))\n    return 0\n}\n",
        ),
        s(
            "E13-head-refused-declaration-colliding-with-a-type-parameter",
            "module main\n\nstruct Dup<T> {\n    v: T\n}\n\nstruct Dup<T> {\n    w: T\n}\n\nstruct Box<Dup> {\n    value: Dup<int>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "E14-head-absent-colliding-with-a-type-parameter",
            "module main\n\nstruct Box<Absent> {\n    value: Absent<int>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // -- malformed alias targets, which mint no alias row ---------------------
        s(
            "F1-alias-target-list-two-arguments",
            "module main\n\nalias A = List<int,int>\n\nstruct S {\n    value: A\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "F2-alias-target-map-one-argument",
            "module main\n\nalias A = Map<int>\n\nstruct S {\n    value: A\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "F3-alias-target-applied-absent-head",
            "module main\n\nalias A = Absent<int>\n\nstruct S {\n    value: A\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "F4-alias-target-list-two-arguments-unused",
            "module main\n\nalias A = List<int,int>\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // -- identity over an undeclared root: two distinct roots stay distinct ---
        s(
            "G1-two-distinct-absent-roots",
            "module main\n\npub fn run(a: Id(^alpha), b: Id(^beta)): int {\n    return 0\n}\n",
        ),
        s(
            "G2-one-absent-root-written-twice",
            "module main\n\npub fn run(a: Id(^alpha), b: Id(^alpha)): int {\n    return 0\n}\n",
        ),
        // -- a bare unresolvable name against the same spelling applied ----------
        s(
            "H1-bare-unresolved-name",
            "module main\n\npub fn run(x: Absent): int {\n    return 0\n}\n",
        ),
        s(
            "H2-applied-unresolved-name",
            "module main\n\npub fn run(x: Absent<int>): int {\n    return 0\n}\n",
        ),
        s(
            "H3-bare-and-applied-same-spelling",
            "module main\n\npub fn run(x: Absent, y: Absent<int>): int {\n    return 0\n}\n",
        ),
        s(
            "H4-bare-unresolved-name-stored",
            "module main\n\nstruct S {\n    value: Absent\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        s(
            "H5-applied-unresolved-name-stored",
            "module main\n\nstruct S {\n    value: Absent<int>\n}\n\npub fn run(): int {\n    return 0\n}\n",
        ),
        // -- the crossing compound ------------------------------------------------
        single("I1-crossing-compound", crossing_compound()),
        // -- the signature owners' minted-units terminal --------------------------
        //
        // Three crossings and one continuation, each pinning where the compile
        // stops. A body cannot fence the terminal — a body that starts after any
        // crossing already refuses silently — so the fences are the phases the
        // terminal must actually stop: a later declaration of the same owner's
        // loop (a refused signature at M, a repeated type parameter at G) and a
        // refused constant, which registers after both owners and consults no
        // budget. Each fence's row appears exactly when its phase runs, so a
        // terminal that leaked prints it and a continuation that over-stopped
        // loses it. The brim cases' priming modules spend the budget to exactly
        // its bound at the type phase, silently, so the crossing lands on the
        // first fresh charge after them.
        // `main_units` nets out what main itself spends before the crossing site:
        // here the fence function's phase-B name spelling.
        brim_case(
            "J1-signature-owner-fresh-spelling-crossing",
            1,
            "module main\n\npub fn run(): int {\n    return 0\n}\n\nfn f<Zq>(x: int): int {\n    return x\n}\n\nfn dup<Tq, Tq>(x: int): int {\n    return x\n}\n\nconst fence: int = run()\n",
        ),
        // `main` declares one small template and one clean fence function, so Q's
        // two type-declaration units and the fence's phase-B name spelling are
        // netted out and the budget is exactly full when the monomorphic owner's
        // parameter resolution asks for the mint's first unit.
        brim_case(
            "J2-signature-owner-delegated-instance-crossing",
            3,
            "module main\n\nstruct Q<T> {\n    value: T\n}\n\npub fn run(): int {\n    return 0\n}\n\nfn g(value: Q<int>): int {\n    return value\n}\n\nfn h(x: Nope): int {\n    return x\n}\n\nfn dup<Tq, Tq>(x: int): int {\n    return x\n}\n\nconst fence: int = run()\n",
        ),
        // The fence function's name spelling plus the refused wide declaration's
        // refused-row spelling, both spent before the masked crossing.
        brim_case(
            "J3-signature-owner-crossing-masked-by-earlier-generic-params",
            2,
            &format!(
                "module main\n\npub fn run(): int {{\n    return 0\n}}\n{}\nfn f<Zq>(x: int): int {{\n    return x\n}}\n\nfn dup<Tq, Tq>(x: int): int {{\n    return x\n}}\n\nconst fence: int = run()\n",
                over_bound_function()
            ),
        ),
        // The return-only case: nothing but the template's return charges after
        // the brim — the parameter name's phase-B spelling is netted beside the
        // fence's — so the crossing lands inside the return's committed walk, at
        // the identity root's own spelling compound. A signature owner that
        // prepared parameters but never the return would compile this clean and
        // leave the crossing to a later phase.
        brim_case(
            "J5-signature-owner-return-only-crossing",
            2,
            "module main

pub fn run(): int {
    return 0
}

fn f<T>(x: T): Id(^zzz) {
    return x
}

fn dup<Tq, Tq>(x: int): int {
    return x
}

const fence: int = run()
",
        ),
        (
            "J4-generic-params-crossing-continues-to-later-phases".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main\n\npub fn run(): int {{\n    return 0\n}}\n{}\nfn p<T>(x: T): Nope {{\n    return x\n}}\n\nfn q<T>(x: T): Nope {{\n    return x\n}}\n\nconst fence: int = run()\n",
                    over_bound_function()
                ),
            )],
        ),
        // Both crossing classes located in ONE compilation, each keeping its own row:
        // a declared name's fresh spelling crosses the minted bound in a priming
        // module, and an over-bound generic struct crosses the continued bound in
        // `main`. Each row reports at its own site.
        //
        // This is NOT W6's fold case, and the difference is the point. A fold can only
        // be handed another class's row while that class's row is still PENDING, and
        // no source reaches that state: every minted crossing inside the type phase is
        // folded by the site that caused it — the declared-name interner here — which
        // leaves the slot Reported, and the sites that do not fold either terminate
        // their owner (durable, constants, the signature owners) or short-circuit the
        // build before any Step 0 runs (admission). W6's invariant is held at unit
        // level, where both slots can be put in the Pending state a source program
        // cannot produce.
        brim_case(
            "J11-both-crossing-classes-located-in-one-compilation",
            0,
            &format!(
                "module main\n\nstruct Wide<{}> {{\n    value: T0\n}}\n\npub fn run(): int {{\n    return 0\n}}\n",
                (0..=64)
                    .map(|index| format!("T{index}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
        // The durable owner's own minted-units terminal. A store key column's
        // annotation interns a fresh root spelling, so the crossing happens INSIDE the
        // durable builder — which had been turning it into an ordinary store refusal
        // and handing the compile to the monomorphic owner, whose annotations resolve
        // through the very registry that stopped filling. The body error is the fence.
        brim_case(
            "J10-durable-owner-minted-units-terminal",
            1,
            "module main\n\nresource Widget {\n    required name: string\n}\n\nstore ^items[id: Id(^zzz)]: Widget\n\npub fn run(): int {\n    return \"x\"\n}\n",
        ),
        // The constant owner's own minted-units terminal. The annotation interns a
        // fresh root spelling — the one charge a constant's type can make — so the
        // crossing happens INSIDE the constant owner, which had been turning it into
        // an ordinary refusal row and walking on into the template proof. The later
        // constant and the body error behind it are the fence.
        brim_case(
            "J9-constant-owner-minted-units-terminal",
            1,
            "module main\n\npub fn run(): int {\n    return \"x\"\n}\n\nconst limit: Id(^zzz) = 1\n\nconst fence: int = run()\n",
        ),
        // The continued crossing does not fence body lowering either: the same
        // over-bound template beside a body whose own error must still report.
        (
            "J6-generic-params-crossing-continues-to-body-diagnostics".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main\n\npub fn run(): int {{\n    return \"x\"\n}}\n{}",
                    over_bound_function()
                ),
            )],
        ),
        // J4's and J6's crossings are met by the FUNCTION owner, which runs after
        // the type phase's seam. The same bound crossed at the generic STRUCT owner
        // is recorded inside the type phase, before that seam — the only place a
        // continued crossing can reach it — so these two are what hold the seam to
        // the crossing's class rather than to the fact that something crossed.
        (
            "J7-type-phase-generic-params-crossing-continues-to-later-phases".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main\n\npub fn run(): int {{\n    return 0\n}}{}\n\nfn p<T>(x: T): Nope {{\n    return x\n}}\n\nfn q<T>(x: T): Nope {{\n    return x\n}}\n\nconst fence: int = run()\n",
                    over_bound_declaration()
                ),
            )],
        ),
        (
            "J8-type-phase-generic-params-crossing-continues-to-body-diagnostics".to_string(),
            vec![(
                "src/main.mw".to_string(),
                format!(
                    "module main\n\npub fn run(): int {{\n    return \"x\"\n}}{}\n",
                    over_bound_declaration()
                ),
            )],
        ),
    ]
}

/// The corpus rendered as one ordered artifact: the case name, then its outcome.
fn corpus() -> String {
    let mut rendered = String::new();
    for (name, files) in cases() {
        rendered.push_str("## ");
        rendered.push_str(&name);
        rendered.push('\n');
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str()))
            .collect();
        rendered.push_str(&outcome(&project_capture::project(&borrowed)));
        rendered.push_str("\n\n");
    }
    rendered
}

/// The pinned artifact, captured on the tree that precedes the shape-arena cutover.
const CORPUS_ARTIFACT: &str = "\
## A1-incomplete-field-annotation\n\
src/main.mw:4:5..10 parse.syntax expected field type after `:`\n\
\n\
## A2-incomplete-parameter-annotation\n\
src/main.mw:3:13..13 parse.syntax expected parameter type annotation\n\
\n\
## A3-incomplete-return-annotation\n\
src/main.mw:3:13..13 parse.syntax expected return type after `:`\n\
\n\
## B1-list-two-arguments-direct\n\
src/main.mw:3:15..27 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## B2-list-zero-arguments-direct\n\
src/main.mw:3:15..20 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## B3-map-one-argument-direct\n\
src/main.mw:3:15..22 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## B4-map-three-arguments-direct\n\
src/main.mw:3:15..30 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## B5-list-two-arguments-stored\n\
src/main.mw:4:12..24 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## B6-map-one-argument-stored\n\
src/main.mw:4:12..19 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## B7-list-two-undeclared-arguments-stored\n\
src/main.mw:4:12..20 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## C1-malformed-list-in-generic-struct-uninstantiated\n\
<COMPILED CLEAN>\n\
\n\
## C2-malformed-list-in-generic-struct-instantiated\n\
src/main.mw:8:14..28 check.unsupported this type annotation is not yet supported on the beta line\n\
\n\
## C3-malformed-map-in-generic-struct-instantiated\n\
src/main.mw:8:14..28 check.unsupported this type annotation is not yet supported on the beta line\n\
\n\
## C4-malformed-list-in-generic-enum-uninstantiated\n\
<COMPILED CLEAN>\n\
\n\
## C5-malformed-list-in-generic-enum-instantiated\n\
src/main.mw:8:14..31 check.unsupported this type annotation is not yet supported on the beta line\n\
\n\
## C6-malformed-map-in-generic-enum-instantiated\n\
src/main.mw:8:14..31 check.unsupported this type annotation is not yet supported on the beta line\n\
\n\
## C7-malformed-list-in-generic-struct-inferred\n\
src/main.mw:8:26..26 check.type `List` takes one type argument\n\
\n\
## C8-malformed-list-in-generic-enum-inferred\n\
src/main.mw:8:34..34 check.type `List` takes one type argument\n\
\n\
## C9-malformed-list-in-generic-struct-stored-use\n\
src/main.mw:8:11..25 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## D1-direct-route-wrong-arity-plus-failing-child\n\
src/main.mw:8:15..40 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## D2-stored-route-wrong-arity-plus-failing-child\n\
src/main.mw:9:12..37 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## D3-struct-inference-wrong-arity-plus-failing-child\n\
src/main.mw:9:17..22 check.type `Absent` does not name a known type\n\
src/main.mw:13:14..30 check.type `Outer` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.type` report at the declaration of `Outer`.\n\
\n\
## D4-enum-inference-wrong-arity-plus-failing-child\n\
src/main.mw:9:21..26 check.type `Absent` does not name a known type\n\
src/main.mw:13:14..30 check.type `Outer` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.type` report at the declaration of `Outer`.\n\
\n\
## D5-function-inference-wrong-arity-plus-failing-child\n\
src/main.mw:8:17..42 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## D1r-direct-route-wrong-arity-plus-refused-child\n\
src/main.mw:7:8..10 check.name_conflict `Dup` is already declared as a type\n\
src/main.mw:16:15..31 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## D2r-stored-route-wrong-arity-plus-refused-child\n\
src/main.mw:7:8..10 check.name_conflict `Dup` is already declared as a type\n\
src/main.mw:17:12..28 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## D1c-direct-route-correct-arity-refused-child\n\
src/main.mw:7:8..10 check.name_conflict `Dup` is already declared as a type\n\
\n\
## D2c-stored-route-correct-arity-refused-child\n\
src/main.mw:7:8..10 check.name_conflict `Dup` is already declared as a type\n\
\n\
## D6-over-bound-application-stored\n\
src/main.mw:3:8..11 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/main.mw:8:12..276 check.generation_limit `Wide` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.generation_limit` report at the declaration of `Wide`.\n\
\n\
## D7-over-bound-application-direct\n\
src/main.mw:3:8..11 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/main.mw:7:15..279 check.generation_limit `Wide` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.generation_limit` report at the declaration of `Wide`.\n\
\n\
## D8-over-bound-application-with-refused-head\n\
src/main.mw:4:12..278 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## D9-over-bound-argument-list-stored\n\
src/main.mw:9:12..276 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
\n\
## D10-over-bound-argument-list-direct\n\
src/main.mw:8:15..279 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## D11-at-bound-argument-list-stored\n\
src/main.mw:9:12..272 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## E1-type-parameter-named-Option\n\
<COMPILED CLEAN>\n\
\n\
## E2-type-parameter-named-Result\n\
<COMPILED CLEAN>\n\
\n\
## E3-type-parameter-named-List-applied\n\
src/main.mw:8:36..36 check.type expected a List, found `int`\n\
\n\
## E4-type-parameter-named-Map-applied\n\
src/main.mw:8:36..36 check.type expected a Map, found `int`\n\
\n\
## E5-type-parameter-shadowing-a-declared-template\n\
<COMPILED CLEAN>\n\
\n\
## E6-type-parameter-shadowing-a-refused-declaration\n\
src/main.mw:7:8..10 check.name_conflict `Dup` is already declared as a type\n\
\n\
## E7-written-declaration-named-Option\n\
src/main.mw:3:8..13 check.name_conflict `Option` is a built-in generic type and cannot be redeclared\n\
\n\
## E8-written-declaration-named-List\n\
src/main.mw:3:8..11 check.name_conflict `List` is a built-in generic type and cannot be redeclared\n\
\n\
## E9-written-template-named-Option\n\
src/main.mw:3:8..13 check.name_conflict `Option` is a built-in generic type and cannot be redeclared\n\
\n\
## E10-head-Option-colliding-with-a-type-parameter\n\
<COMPILED CLEAN>\n\
\n\
## E11-head-Result-colliding-with-a-type-parameter\n\
src/main.mw:9:34..38 check.type the Result type of `ok` cannot be inferred here; use it where a Result is expected\n\
\n\
## E12-head-declared-template-colliding-with-a-type-parameter\n\
<COMPILED CLEAN>\n\
\n\
## E13-head-refused-declaration-colliding-with-a-type-parameter\n\
src/main.mw:7:8..10 check.name_conflict `Dup` is already declared as a type\n\
\n\
## E14-head-absent-colliding-with-a-type-parameter\n\
<COMPILED CLEAN>\n\
\n\
## F1-alias-target-list-two-arguments\n\
src/main.mw:6:12..12 check.unsupported this struct field type is not yet supported on the beta line\n\
src/main.mw:3:1..23 check.unsupported the target type of alias `A` is not yet supported on the beta line\n\
\n\
## F2-alias-target-map-one-argument\n\
src/main.mw:6:12..12 check.unsupported this struct field type is not yet supported on the beta line\n\
src/main.mw:3:1..18 check.unsupported the target type of alias `A` is not yet supported on the beta line\n\
\n\
## F3-alias-target-applied-absent-head\n\
src/main.mw:6:12..12 check.unsupported this struct field type is not yet supported on the beta line\n\
src/main.mw:3:1..21 check.unsupported the target type of alias `A` is not yet supported on the beta line\n\
\n\
## F4-alias-target-list-two-arguments-unused\n\
src/main.mw:3:1..23 check.unsupported the target type of alias `A` is not yet supported on the beta line\n\
\n\
## G1-two-distinct-absent-roots\n\
src/main.mw:3:15..24 check.unsupported this parameter type is not yet supported on the beta line\n\
src/main.mw:3:30..38 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## G2-one-absent-root-written-twice\n\
src/main.mw:3:15..24 check.unsupported this parameter type is not yet supported on the beta line\n\
src/main.mw:3:30..39 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## H1-bare-unresolved-name\n\
src/main.mw:3:15..20 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## H2-applied-unresolved-name\n\
src/main.mw:3:15..25 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## H3-bare-and-applied-same-spelling\n\
src/main.mw:3:15..20 check.unsupported this parameter type is not yet supported on the beta line\n\
src/main.mw:3:26..36 check.unsupported this parameter type is not yet supported on the beta line\n\
\n\
## H4-bare-unresolved-name-stored\n\
src/main.mw:4:12..17 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## H5-applied-unresolved-name-stored\n\
src/main.mw:4:12..22 check.unsupported this struct field type is not yet supported on the beta line\n\
\n\
## I1-crossing-compound\n\
src/main.mw:3:8..11 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/main.mw:8:8..11 check.unsupported this struct field type is not yet supported on the beta line\n\
src/main.mw:11:1..13 check.unsupported `Bad` was declared, but its declaration was refused. A refused declaration keeps its name and binds no value, so this use cannot resolve. Correct the `check.unsupported` report at the declaration of `Bad`.\n\
\n\
## J1-signature-owner-fresh-spelling-crossing\n\
src/main.mw:7:6..7 check.generation_limit compiling this program generates more than 1048576 generated units, the fixed limit\n\
\n\
## J2-signature-owner-delegated-instance-crossing\n\
src/main.mw:11:13..18 check.generation_limit compiling this program generates more than 1048576 generated units, the fixed limit\n\
\n\
## J3-signature-owner-crossing-masked-by-earlier-generic-params\n\
src/main.mw:7:4..7 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/main.mw:11:6..7 check.generation_limit compiling this program generates more than 1048576 generated units, the fixed limit\n\
\n\
## J5-signature-owner-return-only-crossing\n\
src/main.mw:7:20..22 check.generation_limit compiling this program generates more than 1048576 generated units, the fixed limit\n\
\n\
## J4-generic-params-crossing-continues-to-later-phases\n\
src/main.mw:7:4..7 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/main.mw:19:20..24 check.unsupported a constant must be a scalar literal on the beta line\n\
src/main.mw:11:16..19 check.unsupported this return type is not yet supported on the beta line\n\
src/main.mw:15:16..19 check.unsupported this return type is not yet supported on the beta line\n\
\n\
## J11-both-crossing-classes-located-in-one-compilation\n\
src/main.mw:3:8..11 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/prime41.mw:8:12..374368 check.generation_limit compiling this program generates more than 1048576 generated units, the fixed limit\n\
\n\
## J10-durable-owner-minted-units-terminal\n\
src/main.mw:7:22..24 check.generation_limit compiling this program generates more than 1048576 generated units, the fixed limit\n\
\n\
## J9-constant-owner-minted-units-terminal\n\
src/main.mw:7:18..20 check.generation_limit compiling this program generates more than 1048576 generated units, the fixed limit\n\
\n\
## J6-generic-params-crossing-continues-to-body-diagnostics\n\
src/main.mw:7:4..7 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/main.mw:4:12..14 check.type found string where int is required\n\
\n\
## J7-type-phase-generic-params-crossing-continues-to-later-phases\n\
src/main.mw:7:8..11 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/main.mw:19:20..24 check.unsupported a constant must be a scalar literal on the beta line\n\
src/main.mw:11:16..19 check.unsupported this return type is not yet supported on the beta line\n\
src/main.mw:15:16..19 check.unsupported this return type is not yet supported on the beta line\n\
\n\
## J8-type-phase-generic-params-crossing-continues-to-body-diagnostics\n\
src/main.mw:7:8..11 check.generation_limit compiling this program generates more than 64 type parameters, the fixed limit\n\
src/main.mw:4:12..14 check.type found string where int is required\n\
\n\
";

#[test]
fn the_arena_alphabet_corpus_reports_its_exact_ordered_artifact() {
    assert_eq!(
        corpus(),
        CORPUS_ARTIFACT,
        "a type-annotation form the arena alphabet must keep distinct moved",
    );
}

/// The crossing compound is byte-exact, and its two halves are too.
///
/// The compound's whole point is that its bytes are determined by its parts: the
/// over-bound declaration and the committed steering case are concatenated with
/// nothing between them, so a fixture that drifted in either half would report
/// different diagnostics for a reason the artifact above could not name. The digests
/// pin all three.
#[test]
fn the_crossing_compound_is_the_exact_program_its_recipe_defines() {
    let compound = crossing_compound();
    assert_eq!(compound.len(), 427, "the compound is 427 bytes");
    assert_eq!(
        over_bound_declaration().len(),
        346,
        "the over-bound insertion is 346 bytes",
    );
    assert!(
        compound.starts_with("module main\n\nstruct Wide<T0, T1, T2, "),
        "the compound opens with the module header and the wide declaration",
    );
    assert!(
        compound.ends_with(
            "\n\nstruct Bad {\n    v: Nope\n}\n\nalias A = Bad\n\nfn main() {\n    return\n}\n"
        ),
        "the compound closes with the committed steering case verbatim",
    );
    assert!(
        compound.contains("T64> {\n    value: T0\n}"),
        "the wide declaration ends at parameter 64 and carries one member",
    );
}

/// A scalar spelling reaches resolution as an ordinary name, and no scalar can ever
/// reach it as an application head.
///
/// This is the absence half of head classification. A classifier over an application
/// head enumerates the answers a head can have, and a scalar is not among them — but
/// "is not among them" is a claim about the parser, not about the classifier, and it
/// has never been pinned. It holds for two separate reasons, and this gate records
/// both because they would fail independently:
///
/// 1. A bare scalar is a `TypeExpr::Name` and nothing else, so it reaches the same
///    arm `Absent` does and only the spelling table tells them apart.
/// 2. A scalar written *with* type arguments does not produce an application at all.
///    The parser does not open a generic argument list after a scalar spelling; the
///    whole of `int<int>` arrives as a single `Name` whose text carries the angle
///    brackets, so there is no head to classify and no argument list to walk. A
///    classifier that grew a scalar arm would be describing a node the parser cannot
///    build, and an argument list nested under one would be unreachable.
///
/// The contrast case is the point: `Absent<int>` — a non-scalar spelling, identical
/// in shape — *does* parse as an application, so the difference is the scalar
/// spelling itself and not the syntax around it.
#[test]
fn no_scalar_spelling_can_reach_head_classification() {
    let parsed = marrow_syntax::parse_source(
        "module main\n\npub fn run(a: int, b: string, c: bool, d: int<int>, e: Absent<int>): int {\n    return 0\n}\n",
    );
    let annotations = parameter_annotations(&parsed);
    assert_eq!(annotations.len(), 5, "five parameters were written");

    for (index, spelling) in ["int", "string", "bool"].iter().enumerate() {
        match annotations[index] {
            TypeExpr::Name { text, .. } => assert_eq!(text, spelling),
            other => panic!("a scalar spelling parses as a name, got {other:?}"),
        }
    }

    match annotations[3] {
        TypeExpr::Name { text, .. } => assert_eq!(
            text, "int<int>",
            "an applied scalar stays one name, brackets and all, so it forms no head",
        ),
        other => panic!("an applied scalar must not parse as an application, got {other:?}"),
    }

    match annotations[4] {
        TypeExpr::Apply { head, args, .. } => {
            assert_eq!(head, "Absent", "a non-scalar spelling does form a head");
            assert_eq!(args.len(), 1, "and does open its argument list");
        }
        other => panic!("a non-scalar application must parse as one, got {other:?}"),
    }
}

/// The written parameter annotations of the file's first function, in order.
fn parameter_annotations(parsed: &ParsedSource) -> Vec<&TypeExpr> {
    parsed
        .file
        .declarations
        .iter()
        .find_map(|declaration| match declaration {
            Declaration::Function(decl) => Some(decl),
            _ => None,
        })
        .expect("the fixture declares one function")
        .params
        .iter()
        .map(|param| &param.ty)
        .collect()
}
