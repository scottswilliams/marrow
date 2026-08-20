//! Diagnostic identity across a representation or algorithm change — the pattern of
//! record.
//!
//! Three checks read the direct-call graph to decide what to report: recursion-cycle
//! membership, the requires-ambient-transaction closure, and the mutate/durable
//! closure the ownership lattice consumes. A fourth, the value-containment cycle
//! report, decides *where* to report from declaration coordinates the declare pass
//! owns. Their *answers* are a property of the graph, but the diagnostics a reader
//! sees are more than the answers: which
//! functions are named, at which spans, with which prose, and above all **in what
//! order**. An algorithm that computes the same closure while emitting the same rows
//! in a different sequence has changed the product, because a compiler's first
//! reported error is the one a person acts on.
//!
//! This suite pins that whole surface as one ordered artifact per corpus, so a
//! rewrite of the underlying traversal is a byte-comparison rather than a judgement
//! call. It is deliberately not a set comparison and deliberately not a code-only
//! comparison: both would pass a reordering.
//!
//! **Pattern of record.** No diagnostic-identity golden existed in this tree before
//! this suite; the shapes it composes are the ordered `(file, code, line, column)`
//! tuple of `declaration_causality.rs` and the exact `codes()` vector of
//! `semantic_availability.rs`, extended with the rendered message because cycle
//! *membership* is carried in the prose ("`name` is part of a recursive call
//! cycle") and nowhere else. A later diagnostic-preserving conversion of a
//! whole-program analysis should cite this file rather than invent a fourth shape.
//!
//! **What a corpus must contain to be worth pinning.** Each fixture below is built
//! so that a plausible wrong answer is observable: several disjoint cycles rather
//! than one (so a traversal that reports components in discovery order instead of
//! function order is caught), cycles of length one, two, and three (so a self-loop
//! is not conflated with a component), non-participating functions interleaved
//! between them (so "report everything" passes nothing), a transitive transaction
//! requirement three calls deep through a generic instantiation (so a propagation
//! that stops at depth one is caught), and — for the coordinate corpus — cycles in
//! two different modules (so an owner returning one module for every row is caught,
//! which a single-file corpus cannot see).

use marrow_compile::{CompileFailure, SourceDiagnostic, compile};
use marrow_image::bounds;
use marrow_project::ProjectInput;

#[path = "common/ids.rs"]
mod ids;
#[path = "common/project.rs"]
mod project_capture;

/// Every row a compilation reports, as the ordered artifact this suite compares:
/// `(file, code, line, column, message)`.
///
/// The message is part of the shape rather than context. Recursion-cycle membership
/// is spelled only in the prose, so a tuple without it would pass a rewrite that
/// reported the right number of rows at the right spans naming the wrong functions.
fn rows(diagnostics: &[SourceDiagnostic]) -> Vec<(String, String, u32, u32, String)> {
    diagnostics
        .iter()
        .map(|row| {
            let span = row.span();
            (
                row.file().as_str().to_string(),
                row.code().to_string(),
                span.line,
                span.column,
                row.message().to_string(),
            )
        })
        .collect()
}

fn refused(project: &ProjectInput) -> Vec<SourceDiagnostic> {
    match compile(project) {
        Ok(_) => panic!("the corpus is built to be refused; it compiled"),
        Err(CompileFailure::Diagnostics(diagnostics)) => diagnostics.into_iter().collect(),
        Err(other) => panic!("source-triggered failures must remain diagnostics: {other:?}"),
    }
}

/// Render an artifact as one line per row, so a mismatch prints as a readable diff
/// rather than a wall of tuple syntax.
fn artifact(diagnostics: &[SourceDiagnostic]) -> String {
    rows(diagnostics)
        .into_iter()
        .map(|(file, code, line, column, message)| {
            format!("{file}:{line}:{column} {code} {message}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Corpus A — cycle-heavy.
// ---------------------------------------------------------------------------

/// Disjoint recursion cycles of length one, two, and three, with acyclic functions
/// interleaved between them and a generic instantiated from inside a cycle.
///
/// `reject_recursion` reports one row per function that can reach itself, walking
/// the lowered set in image-index order. The interleaved acyclic functions are what
/// make the *order* of the reported rows observable: a traversal that emitted whole
/// components together would group `mutualA`/`mutualB` differently from a walk that
/// visits functions in index order.
const CYCLE_HEAVY: &str = r#"module main

fn selfLoop(n: int): int {
    return selfLoop(n)
}

fn quiet(n: int): int {
    return n
}

fn mutualA(n: int): int {
    return mutualB(n)
}

fn mutualB(n: int): int {
    return mutualA(n)
}

fn alsoQuiet(n: int): int {
    return quiet(n)
}

fn identity<T>(value: T): T {
    return value
}

fn triangleA(n: int): int {
    return triangleB(identity(n))
}

fn triangleB(n: int): int {
    return triangleC(n)
}

fn triangleC(n: int): int {
    return triangleA(n)
}

pub fn driver(n: int): int {
    return alsoQuiet(n)
}
"#;

#[test]
fn the_cycle_heavy_corpus_reports_its_exact_ordered_artifact() {
    let project = project_capture::project(&[("src/main.mw", CYCLE_HEAVY)]);
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        "src/main.mw:3:1 check.recursion `selfLoop` is part of a recursive call cycle\n\
         src/main.mw:11:1 check.recursion `mutualA` is part of a recursive call cycle\n\
         src/main.mw:15:1 check.recursion `mutualB` is part of a recursive call cycle\n\
         src/main.mw:27:1 check.recursion `triangleA` is part of a recursive call cycle\n\
         src/main.mw:31:1 check.recursion `triangleB` is part of a recursive call cycle\n\
         src/main.mw:35:1 check.recursion `triangleC` is part of a recursive call cycle",
        "the cycle-heavy artifact moved",
    );
}

/// The corpus earns its name: it holds three disjoint cycles, of three distinct
/// lengths, and at least as many functions that are on no cycle at all.
///
/// A golden over a corpus that had quietly become trivial — every function on one
/// cycle, or none — would keep passing while proving nothing, so the shape is
/// asserted rather than assumed.
#[test]
fn the_cycle_heavy_corpus_is_actually_cycle_heavy() {
    let project = project_capture::project(&[("src/main.mw", CYCLE_HEAVY)]);
    let reported = rows(&refused(&project)).len();
    assert_eq!(reported, 6, "one row per function on a cycle");
    assert!(
        CYCLE_HEAVY.matches("\nfn ").count() + CYCLE_HEAVY.matches("\npub fn ").count() > reported,
        "the corpus must contain functions on no cycle, or reporting everything passes",
    );
}

// ---------------------------------------------------------------------------
// Corpus B — transaction-closure-heavy, acyclic.
// ---------------------------------------------------------------------------

/// A transitive mutating chain three calls deep, reached through a generic, beside a
/// correctly wrapped export and a read-only export.
///
/// `reject_recursion` yields the acyclic witness the transaction closures require,
/// so this corpus exercises the requires-ambient-transaction propagation rather than
/// the cycle report. `outerCaller` mutates only through `middle` -> `inner`, so a
/// propagation that stopped at depth one would report nothing for it.
const TRANSACTION_HEAVY: &str = r#"module main

resource Counter {
    required value: int
}

store ^counters[id: int]: Counter

fn inner(id: int, v: int) {
    ^counters[id] = Counter(value: v)
}

fn middle(id: int, v: int) {
    inner(id, v)
}

fn outerCaller(id: int, v: int) {
    middle(id, v)
}

fn identity<T>(value: T): T {
    return value
}

pub fn unwrapped(id: int, v: int) {
    outerCaller(identity(id), v)
}

pub fn wrapped(id: int, v: int) {
    transaction {
        outerCaller(id, v)
    }
}

pub fn readOnly(id: int): int? {
    return ^counters[id].value
}
"#;

#[test]
fn the_transaction_heavy_corpus_reports_its_exact_ordered_artifact() {
    let project = ids::minted(|ledger| {
        project_capture::project_with_ids(&[("src/main.mw", TRANSACTION_HEAVY)], ledger)
    });
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        "src/main.mw:26:5 check.requires_transaction calling `outerCaller` here has no ambient \
         transaction. A durable write, replacement, or erase executes only inside a \
         `transaction` block. Wrap the call in a `transaction { … }` block.",
        "the transaction-heavy artifact moved",
    );
}

/// The transitive depth is real: the reported call is three edges from the mutation,
/// so a depth-one propagation cannot produce this artifact.
#[test]
fn the_transaction_heavy_corpus_requires_transitive_propagation() {
    assert!(
        TRANSACTION_HEAVY.contains("fn outerCaller")
            && TRANSACTION_HEAVY.contains("    middle(id, v)")
            && TRANSACTION_HEAVY.contains("    inner(id, v)"),
        "the mutating chain must stay three deep for this corpus to bind",
    );
}

// ---------------------------------------------------------------------------
// Corpus C — value-containment cycles across two modules.
// ---------------------------------------------------------------------------

/// The value-cycle report names a declaration, so its artifact is a *coordinate*
/// artifact: the module the type was written in and the exact name span.
///
/// The corpus spans two modules on purpose. The declare pass owns one identity per
/// module and each declaration's span, and a single-module corpus would keep
/// passing if that owner returned the wrong module for every row. Acyclic
/// declarations are interleaved so "report everything" proves nothing, and the
/// cycle set mixes a self-cycle and a two-step cycle so a walk that conflated a
/// self-loop with a component is observable, and the second module carries a cycle
/// of its own so a wrong module coordinate cannot hide behind a single-file corpus.
///
/// Only struct cycles appear because a record cycle is not expressible in the
/// admitted subset: a resource field typed as a resource, and a struct field typed
/// as a resource, are both `check.unsupported` on the beta line, so the record arm
/// of the report has no source that reaches it today. That predates this suite.
const VALUE_CYCLE_MAIN: &str = r#"module main

use shapes

struct Settled {
    value: int
}

struct Knot {
    me: Knot
}

struct StepA {
    next: StepB
}

struct StepB {
    back: StepA
}

pub fn driver(n: int): int {
    return n
}
"#;

const VALUE_CYCLE_SHAPES: &str = r#"module shapes

struct Calm {
    value: int
}

struct Coil {
    me: Coil
}
"#;

#[test]
fn the_value_cycle_corpus_reports_its_exact_ordered_artifact() {
    let project = ids::minted(|ledger| {
        project_capture::project_with_ids(
            &[
                ("src/main.mw", VALUE_CYCLE_MAIN),
                ("src/shapes.mw", VALUE_CYCLE_SHAPES),
            ],
            ledger,
        )
    });
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        "src/main.mw:9:8 check.recursion value type `Knot` contains itself through the cycle \
         Knot -> Knot\n\
         src/main.mw:13:8 check.recursion value type `StepA` contains itself through the cycle \
         StepA -> StepB -> StepA\n\
         src/main.mw:17:8 check.recursion value type `StepB` contains itself through the cycle \
         StepB -> StepA -> StepB\n\
         src/shapes.mw:7:8 check.recursion value type `Coil` contains itself through the cycle \
         Coil -> Coil",
        "the value-cycle artifact moved",
    );
}

/// The corpus earns its name: cycles of two distinct shapes in two distinct
/// modules, with acyclic declarations in both. A corpus that had drifted to a
/// single module, or to no acyclic declaration, would keep passing while proving
/// neither the module coordinate nor the interleaving.
#[test]
fn the_value_cycle_corpus_spans_two_modules_and_stays_interleaved() {
    assert!(
        VALUE_CYCLE_MAIN.contains("struct Settled")
            && VALUE_CYCLE_MAIN.contains("struct Knot")
            && VALUE_CYCLE_MAIN.contains("struct StepA")
            && VALUE_CYCLE_MAIN.contains("struct StepB"),
        "the main module must keep an acyclic struct beside its cyclic ones",
    );
    assert!(
        VALUE_CYCLE_SHAPES.contains("struct Calm") && VALUE_CYCLE_SHAPES.contains("struct Coil"),
        "the second module must keep an acyclic struct beside its cyclic one",
    );
}

// ---------------------------------------------------------------------------
// Corpus D — store resource bindings.
// ---------------------------------------------------------------------------

/// Store declarations whose written resource spelling binds four different ways:
/// an admitted resource, a name declared as another kind, a name declared nowhere,
/// and a second admitted resource in another module.
///
/// The binding a `store` resolves is decided once, before any store is built, and
/// the rows a reader sees depend on *which* stores refuse and in what order. A
/// corpus with one bad store would keep passing an owner that refused every store,
/// and a single-module corpus would keep passing one that resolved every spelling
/// against the first module's declarations. The admitted stores interleaved between
/// the refused ones are what make "refuse everything" observable, and they are also
/// what carries the identity gaps that follow an admitted binding — so the artifact
/// pins the refusals *and* their precedence against the rows an accepted binding
/// goes on to produce.
const STORE_BINDING_MAIN: &str = r#"module main

use other

struct NotAResource {
    value: int
}

resource Kept {
    required title: string
}

store ^kept[id: int]: Kept

store ^shaped[id: int]: NotAResource

store ^nowhere[id: int]: NeverDeclared

pub fn driver(n: int): int {
    return n
}
"#;

/// The artifact this corpus reported before the store binding became a typed row,
/// captured from the pre-conversion tree and unchanged by it.
const STORE_BINDING_ARTIFACT: &str = "src/main.mw:13:7 check.durable_identity durable identity for application `.` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/main.mw:13:7 check.durable_identity durable identity for root `kept` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/main.mw:13:7 check.durable_identity durable identity for product `Kept` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/main.mw:13:7 check.durable_identity durable identity for key `kept.id` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/main.mw:13:7 check.durable_identity durable identity for field `Kept.title` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/main.mw:15:1 check.type `NotAResource` is not a resource in this project\n\
src/main.mw:17:1 check.type `NeverDeclared` is not a resource in this project\n\
src/other.mw:7:7 check.durable_identity durable identity for root `elsewhere` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/other.mw:7:7 check.durable_identity durable identity for product `Elsewhere` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/other.mw:7:7 check.durable_identity durable identity for key `elsewhere.id` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/other.mw:7:7 check.durable_identity durable identity for field `Elsewhere.label` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
src/other.mw:9:1 check.type `StillNeverDeclared` is not a resource in this project";

const STORE_BINDING_OTHER: &str = r#"module other

resource Elsewhere {
    required label: string
}

store ^elsewhere[id: int]: Elsewhere

store ^alsoNowhere[id: int]: StillNeverDeclared
"#;

#[test]
fn the_store_binding_corpus_reports_its_exact_ordered_artifact() {
    let project = project_capture::project_with_ids(
        &[
            ("src/main.mw", STORE_BINDING_MAIN),
            ("src/other.mw", STORE_BINDING_OTHER),
        ],
        None,
    );
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        STORE_BINDING_ARTIFACT,
        "the store-binding artifact moved",
    );
}

/// The corpus earns its name: every binding class is present, in two modules, with
/// admitted stores interleaved between the refused ones.
#[test]
fn the_store_binding_corpus_covers_every_binding_class() {
    assert!(
        STORE_BINDING_MAIN.contains("resource Kept")
            && STORE_BINDING_MAIN.contains("struct NotAResource")
            && STORE_BINDING_MAIN.contains(": NeverDeclared"),
        "the main module must keep an admitted, a wrong-kind, and an undeclared binding",
    );
    assert!(
        STORE_BINDING_OTHER.contains("resource Elsewhere")
            && STORE_BINDING_OTHER.contains(": StillNeverDeclared"),
        "the second module must keep an admitted and an undeclared binding of its own",
    );
}

// ---------------------------------------------------------------------------
// Corpus E — managed-index admission.
// ---------------------------------------------------------------------------

/// Store roots whose managed indexes violate one admission rule each: the per-root
/// count cap, the projection width cap, a name collision with a stored field, a name
/// collision with an earlier index, and a singleton root that has no identity to point
/// at.
///
/// Every rule `build_indexes` enforces reads the index's *declaration* — its name, its
/// argument count, its span — and every one of them renders that name into the row a
/// reader sees. Admitted indexes are declared first and interleaved between the refused
/// roots, so an owner that refused every index would not pass, and the count-cap root
/// carries nine otherwise-valid indexes so the cap is observed on a body that is wrong
/// only in its length.
const INDEX_ADMISSION_MAIN: &str = r#"module main

use other

resource Book {
    required title: string
    required isbn: string
    shelf: string

    details {
        pages: int
    }
}

resource Single {
    required label: string
}

store ^books[id: int]: Book {
    index byIsbn[isbn] unique
    index byShelf[shelf, id]
}

store ^only: Single {
    index byLabel[label]
}

store ^collide[id: int]: Book {
    index title[isbn] unique
    index sameName[isbn] unique
    index sameName[shelf] unique
}

store ^many[id: int]: Book {
    index a1[isbn] unique
    index a2[shelf, id]
    index a3[title, id]
    index a4[isbn, id]
    index a5[shelf, title, id]
    index a6[title, isbn, id]
    index a7[isbn, shelf, id]
    index a8[shelf, isbn, id]
    index a9[title, shelf, id]
}
"#;

/// The component-resolution half of the same surface, in a second module: a component
/// repeated within one index, a component reaching through a nested member, a component
/// naming nothing, a component whose stored value is not an orderable durable key, and
/// a non-unique index that does not end with the root's identity keys.
///
/// It is a second module because a table keyed by declaration must answer for the
/// module its row came from; a single-file corpus would keep passing an owner that
/// resolved every index against the first module's declarations.
const INDEX_ADMISSION_OTHER: &str = r#"module other

resource Note {
    required text: string
    required tag: string
    weight: Option<duration>

    body {
        line: int
    }
}

store ^notes[id: int]: Note {
    index repeatArg[tag, tag, id]
    index nestedArg[body.line, id]
    index absentArg[missing, id]
    index unorderedArg[weight, id]
    index noSuffix[tag]
}
"#;

/// A third module whose single index crosses the fixed projection width, generated
/// rather than written out: the cap is 72 components and a source that states it
/// literally would be unreadable. The components deliberately name nothing — the width
/// is checked before any leaf is resolved, so this reports the width and only the
/// width.
fn index_width_module() -> String {
    let components = (1..=bounds::MAX_INDEX_COMPONENTS + 1)
        .map(|at| format!("c{at}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "module wide\n\nresource Wide {{\n    required label: string\n}}\n\n\
         store ^wide[id: int]: Wide {{\n    index tooWide[{components}]\n}}\n"
    )
}

/// The artifact this corpus reported before the index declarations became typed
/// rows, captured from the pre-conversion tree and unchanged by it.
const INDEX_ADMISSION_ARTIFACT: &str = "src/main.mw:19:7 check.durable_identity durable identity for application `.` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for root `books` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for product `Book` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for key `books.id` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for field `Book.title` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for field `Book.isbn` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for field `Book.shelf` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for group `Book.details` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for field `Book.details.pages` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for index `books.byIsbn` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:19:7 check.durable_identity durable identity for index `books.byShelf` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:24:7 check.durable_identity durable identity for root `only` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:24:7 check.durable_identity durable identity for product `Single` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:24:7 check.durable_identity durable identity for field `Single.label` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:25:1 check.type index `byLabel` requires a keyed store root\n\
         src/main.mw:28:7 check.durable_identity durable identity for root `collide` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:28:7 check.durable_identity durable identity for key `collide.id` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:29:1 check.type index `title` collides with an identity key, a stored field, or another index of `collide`\n\
         src/main.mw:28:7 check.durable_identity durable identity for index `collide.sameName` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:31:1 check.type index `sameName` collides with an identity key, a stored field, or another index of `collide`\n\
         src/main.mw:34:7 check.durable_identity durable identity for root `many` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:34:7 check.durable_identity durable identity for key `many.id` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/main.mw:43:1 check.type store root `many` declares 9 managed indexes; at most 8 are allowed\n\
         src/other.mw:13:7 check.durable_identity durable identity for root `notes` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for product `Note` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for key `notes.id` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for field `Note.text` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for field `Note.tag` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for field `Note.weight` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for sum `Option[duration]` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for member `Option[duration].none` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for member `Option[duration].some` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for group `Note.body` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:13:7 check.durable_identity durable identity for field `Note.body.line` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/other.mw:14:26 check.type index `repeatArg` repeats component `tag`; each projection component appears at most once\n\
         src/other.mw:15:21 check.type index `nestedArg` component `body.line` reaches through a nested member; an index projects only top-level fields and identity keys\n\
         src/other.mw:16:21 check.type index `absentArg` component `missing` names no identity key or stored field of this root\n\
         src/other.mw:17:24 check.type index `unorderedArg` component `weight` is not an orderable durable-key scalar\n\
         src/other.mw:18:1 check.type non-unique index `noSuffix` must end with the store's identity keys in declaration order\n\
         src/wide.mw:7:7 check.durable_identity durable identity for root `wide` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/wide.mw:7:7 check.durable_identity durable identity for product `Wide` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/wide.mw:7:7 check.durable_identity durable identity for key `wide.id` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/wide.mw:7:7 check.durable_identity durable identity for field `Wide.label` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
         src/wide.mw:8:1 check.resource_limit a managed index projects 73 components; the fixed limit is 72";

#[test]
fn the_index_admission_corpus_reports_its_exact_ordered_artifact() {
    let wide = index_width_module();
    let project = project_capture::project_with_ids(
        &[
            ("src/main.mw", INDEX_ADMISSION_MAIN),
            ("src/other.mw", INDEX_ADMISSION_OTHER),
            ("src/wide.mw", &wide),
        ],
        None,
    );
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        INDEX_ADMISSION_ARTIFACT,
        "the index-admission artifact moved",
    );
}

/// The corpus earns its name: the pinned artifact carries one row for every managed-
/// index admission rule the durable builder enforces, and admitted indexes beside them.
///
/// A golden over a corpus that had quietly stopped reaching a rule would keep passing
/// while proving nothing about it, and a corpus with no admitted index would keep
/// passing an owner that refused every index. Both are asserted rather than assumed.
#[test]
fn the_index_admission_corpus_reaches_every_admission_rule() {
    for rule in [
        "declares 9 managed indexes; at most 8 are allowed",
        "a managed index projects 73 components; the fixed limit is 72",
        "index `title` collides with an identity key, a stored field, or another index",
        "index `sameName` collides with an identity key, a stored field, or another index",
        "index `byLabel` requires a keyed store root",
        "index `repeatArg` repeats component `tag`",
        "index `nestedArg` component `body.line` reaches through a nested member",
        "index `absentArg` component `missing` names no identity key or stored field",
        "index `unorderedArg` component `weight` is not an orderable durable-key scalar",
        "non-unique index `noSuffix` must end with the store's identity keys",
    ] {
        assert!(
            INDEX_ADMISSION_ARTIFACT.contains(rule),
            "the corpus no longer reaches this rule: {rule}",
        );
    }
    for admitted in ["index `books.byIsbn`", "index `books.byShelf`"] {
        assert!(
            INDEX_ADMISSION_ARTIFACT.contains(admitted),
            "the corpus must keep admitted indexes beside the refused ones: {admitted}",
        );
    }
}

// ---------------------------------------------------------------------------
// Corpus F — durable key-tuple width.
// ---------------------------------------------------------------------------

/// The two durable key tuples a program can declare, each one column past the fixed
/// width: a keyed `branch` placement's tuple, and a `store` root's own.
///
/// The two are the same shape under the same limit, declared in two different places
/// and reported with two different subjects. A corpus carrying only one of them would
/// keep passing an owner that had collapsed the two subjects into whichever one it
/// still reached, which is exactly the failure a shared renderer can introduce. The
/// over-wide branch hangs off an admitted root so the branch refusal is reached at all,
/// and the over-wide root is declared second so both rows are observable in one run.
const KEY_WIDTH_MAIN: &str = r#"module main

resource Slim {
    required label: string

    deep[a: int, b: int, c: int, d: int, e: int, f: int, g: int, h: int, i: int] {
        required note: string
    }
}

resource Plain {
    required label: string
}

store ^branchy[id: int]: Slim

store ^wide[k1: int, k2: int, k3: int, k4: int, k5: int, k6: int, k7: int, k8: int, k9: int]: Plain
"#;

/// The artifact this corpus reported before the two key tuples became one row table,
/// captured from the pre-conversion tree and unchanged by it.
const KEY_WIDTH_ARTIFACT: &str = "src/main.mw:15:7 check.durable_identity durable identity for application `.` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
     src/main.mw:15:7 check.durable_identity durable identity for root `branchy` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
     src/main.mw:15:7 check.durable_identity durable identity for product `Slim` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
     src/main.mw:15:7 check.durable_identity durable identity for key `branchy.id` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
     src/main.mw:15:7 check.durable_identity durable identity for field `Slim.label` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
     src/main.mw:15:7 check.durable_identity durable identity for root `Slim.deep` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
     src/main.mw:6:1 check.resource_limit a branch key tuple has 9 columns; the fixed limit is 8\n\
     src/main.mw:15:7 check.durable_identity durable identity for field `Slim.deep.note` is missing from .marrow/ids; `marrow run` mints missing identities (commit the updated .marrow/ids)\n\
     src/main.mw:17:7 check.resource_limit a store root key tuple has 9 columns; the fixed limit is 8";

#[test]
fn the_key_width_corpus_reports_its_exact_ordered_artifact() {
    let project = project_capture::project_with_ids(&[("src/main.mw", KEY_WIDTH_MAIN)], None);
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        KEY_WIDTH_ARTIFACT,
        "the key-width artifact moved",
    );
}

/// Both key-tuple subjects are present, and both tuples really are one column past the
/// fixed width — so the corpus cannot go vacuous by the limit moving underneath it.
#[test]
fn the_key_width_corpus_carries_both_tuple_subjects() {
    assert_eq!(
        bounds::MAX_KEY_COLUMNS + 1,
        9,
        "the corpus declares nine-column tuples because the fixed limit is eight",
    );
    assert!(
        KEY_WIDTH_ARTIFACT.contains("a branch key tuple has 9 columns")
            && KEY_WIDTH_ARTIFACT.contains("a store root key tuple has 9 columns"),
        "the artifact must carry both key-tuple subjects",
    );
}

// ---------------------------------------------------------------------------
// Corpus G — declare-time name conflicts.
// ---------------------------------------------------------------------------

/// The declarations a second module collides with, plus the admitted ones a
/// conflict must not disturb.
const NAME_CONFLICT_MAIN: &str = r#"module main

resource Ledger {
    required label: string
}

resource Both {
    required label: string
}

struct Both {
    value: int
}

resource Twin {
    required label: string
}

resource Trip {
    required label: string
}

resource Gen {
    required label: string
}

resource Nom {
    required label: string
}

struct Solo {
    value: int
}

enum Tone {
    warm
    cool
}

struct Kept {
    value: int
}

struct Base {
    value: int
}
"#;

/// Every declare-time conflict predicate, reached from a module other than the one
/// the colliding declaration is written in.
///
/// The two modules are what make the answer's scope observable. These predicates
/// are project-wide — two modules of one project may not both write a type under
/// the same name — so a per-module table would report nothing here while a
/// single-module corpus kept passing. `Holder`'s `known: Kept` is the same property
/// read the other way: a member naming a type declared in the *other* module must
/// stay known, so a narrowed table cannot pass by reporting one row too many.
const NAME_CONFLICT_OTHER: &str = r#"module other

alias Ledger = int

alias Both = int

alias Solo = int

alias Tone = int

alias Shelf = int

type Nom: int in 0..10

struct Twin {
    value: int
}

enum Trip {
    calm
}

struct Gen<T> {
    value: T
}

struct Base<T> {
    value: T
}

struct Holder<T> {
    value: T
    known: Kept
    missing: Absent
}
"#;

/// The artifact this corpus reported before the declare pass read one declared-name
/// table, captured from the pre-conversion tree and unchanged by it.
const NAME_CONFLICT_ARTIFACT: &str = "src/other.mw:3:7 check.name_conflict `Ledger` is already declared as a resource\n\
     src/other.mw:5:7 check.name_conflict `Both` is already declared as a resource\n\
     src/other.mw:7:7 check.name_conflict `Solo` is already declared as a struct\n\
     src/other.mw:9:7 check.name_conflict `Tone` is already declared as an enum\n\
     src/other.mw:13:6 check.name_conflict `Nom` is already declared as a type\n\
     src/other.mw:23:8 check.name_conflict `Gen` is already declared as a type\n\
     src/other.mw:27:8 check.name_conflict `Base` is already declared as a type\n\
     src/other.mw:34:14 check.type `Absent` does not name a known type\n\
     src/main.mw:11:8 check.name_conflict `Both` is already declared as a type\n\
     src/other.mw:15:8 check.name_conflict `Twin` is already declared as a type\n\
     src/other.mw:19:6 check.name_conflict `Trip` is already declared as a type";

#[test]
fn the_name_conflict_corpus_reports_its_exact_ordered_artifact() {
    let project = project_capture::project_with_ids(
        &[
            ("src/main.mw", NAME_CONFLICT_MAIN),
            ("src/other.mw", NAME_CONFLICT_OTHER),
        ],
        None,
    );
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        NAME_CONFLICT_ARTIFACT,
        "the name-conflict artifact moved",
    );
}

/// The corpus earns its name: the artifact carries one row for every declare-time
/// conflict predicate, each of the three collision subjects the alias table renders,
/// and the precedence between them.
///
/// A golden over a corpus that had quietly stopped reaching a predicate would keep
/// passing while proving nothing about it, and one with no admitted declaration
/// would keep passing an owner that refused every name.
#[test]
fn the_name_conflict_corpus_reaches_every_declare_time_predicate() {
    for row in [
        "`Ledger` is already declared as a resource",
        "`Solo` is already declared as a struct",
        "`Tone` is already declared as an enum",
        "`Both` is already declared as a resource",
        "`Nom` is already declared as a type",
        "`Gen` is already declared as a type",
        "`Twin` is already declared as a type",
        "`Trip` is already declared as a type",
        "`Base` is already declared as a type",
        "`Absent` does not name a known type",
    ] {
        assert!(
            NAME_CONFLICT_ARTIFACT.contains(row),
            "the corpus no longer reaches this predicate: {row}",
        );
    }
    assert!(
        !NAME_CONFLICT_ARTIFACT.contains("`Shelf`")
            && !NAME_CONFLICT_ARTIFACT.contains("`Kept`")
            && !NAME_CONFLICT_ARTIFACT.contains("`Both` is already declared as a struct"),
        "the corpus must keep admitted declarations beside the refused ones, and `Both` \
         must report the first form it is written in rather than a later one",
    );
}

// ---------------------------------------------------------------------------
// Corpus H — cyclic alias coordinates.
// ---------------------------------------------------------------------------

/// One half of each cross-module cycle, plus a self-loop and an admitted alias.
const ALIAS_CYCLE_MAIN: &str = r#"module main

alias Loop = Loop

alias Ping = Pong

alias Ring = Chain

alias Plain = int

fn keep(n: int): int {
    return n
}
"#;

/// The other half of each cycle, written in a different module from its partner.
///
/// The split is what makes the reported coordinate observable. `build_alias_table`
/// reports every member of a cyclic component at its own declaration, and the
/// alias table is keyed by name across the whole project, so a coordinate recovered
/// from the wrong row would still name the right alias — the module and the line
/// are the only places the error shows. A single-module corpus cannot see it, and
/// a corpus whose cycles sat entirely inside one module could not see it either.
const ALIAS_CYCLE_OTHER: &str = r#"module other

alias Pong = Ping

alias Chain = Coil

alias Coil = Ring

alias Calm = int
"#;

/// The artifact this corpus reported before the alias row carried its own
/// declaration site, captured from the pre-conversion tree and unchanged by it.
///
/// The rows follow the alias table's sorted key order, not declaration order and
/// not component order, and the file alternates between the two modules down the
/// list: `Chain` and `Coil` in `other`, `Loop` and `Ping` in `main`, `Pong` in
/// `other`, `Ring` in `main`.
const ALIAS_CYCLE_ARTIFACT: &str = "src/other.mw:5:7 check.recursion alias `Chain` is part of a cyclic alias chain\n\
     src/other.mw:7:7 check.recursion alias `Coil` is part of a cyclic alias chain\n\
     src/main.mw:3:7 check.recursion alias `Loop` is part of a cyclic alias chain\n\
     src/main.mw:5:7 check.recursion alias `Ping` is part of a cyclic alias chain\n\
     src/other.mw:3:7 check.recursion alias `Pong` is part of a cyclic alias chain\n\
     src/main.mw:7:7 check.recursion alias `Ring` is part of a cyclic alias chain";

#[test]
fn the_alias_cycle_corpus_reports_its_exact_ordered_artifact() {
    let project = project_capture::project_with_ids(
        &[
            ("src/main.mw", ALIAS_CYCLE_MAIN),
            ("src/other.mw", ALIAS_CYCLE_OTHER),
        ],
        None,
    );
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        ALIAS_CYCLE_ARTIFACT,
        "the cyclic-alias artifact moved",
    );
}

/// The corpus earns its name: it holds a self-loop, a two-member cycle and a
/// three-member cycle, both multi-member cycles are split across the two modules,
/// and the acyclic aliases beside them are admitted rather than reported.
///
/// A corpus that had quietly collapsed to one cycle in one module would keep
/// passing an owner that reported one module for every row.
#[test]
fn the_alias_cycle_corpus_splits_every_cycle_across_two_modules() {
    for row in [
        "src/main.mw:3:7 check.recursion alias `Loop`",
        "src/main.mw:5:7 check.recursion alias `Ping`",
        "src/other.mw:3:7 check.recursion alias `Pong`",
        "src/other.mw:5:7 check.recursion alias `Chain`",
        "src/other.mw:7:7 check.recursion alias `Coil`",
        "src/main.mw:7:7 check.recursion alias `Ring`",
    ] {
        assert!(
            ALIAS_CYCLE_ARTIFACT.contains(row),
            "the corpus no longer reaches this cycle member at this coordinate: {row}",
        );
    }
    assert!(
        !ALIAS_CYCLE_ARTIFACT.contains("`Plain`") && !ALIAS_CYCLE_ARTIFACT.contains("`Calm`"),
        "the corpus must keep admitted aliases beside the refused ones, so an owner \
         that refused every alias cannot pass",
    );
}

// ---------------------------------------------------------------------------
// Corpus I — member-namespace duplicates.
// ---------------------------------------------------------------------------

/// Every member namespace the compiler admits, each repeating one name once, with
/// an admitted sibling member beside every repeat.
///
/// A member namespace is one rule over many owners, and the owners are spread across
/// four files — `types/build.rs` for the type members, `durable/rows.rs` for the key
/// tuple, and `lower/mod.rs` for the parameter list — so a guard added to one and not
/// to the others is the defect this corpus exists to make conspicuous. Each repeat is
/// the *last* member of its namespace with an admitted member between the two
/// occurrences, so a coordinate recovered from the first occurrence rather than from
/// the repeat reports a different line.
const MEMBER_DUPLICATE_MAIN: &str = r#"module main

struct Twice {
    v: int
    kept: string
    v: int
}

enum Tone {
    calm
    loud
    calm
}

enum Payload {
    m(a: int, b: int, a: int)
}

struct Tmpl<T, U, T> {
    v: T
}

resource Widget {
    required name: string
    required name: string
    notes {
        required body: string
    }
    notes {
        required text: string
    }
}

resource Clean {
    required label: string
}

store ^items[id: int, tag: string, id: int]: Clean

pub fn f(a: int, b: int, a: int): int {
    return b
}

struct GenTwice<T> {
    v: T
    kept: T
    v: T
}

enum GenTone<T> {
    a(x: T, y: T, x: T)
    b(z: T)
    a(w: T)
}
"#;

/// Each member namespace reports its repeat exactly once, at the repeat's own name.
///
/// The one row not at a name is the resource field's, which reports at the whole
/// member span its owner has always used; it is pinned as it stands rather than
/// moved alongside the others.
const MEMBER_DUPLICATE_ARTIFACT: &str = "src/main.mw:19:19 check.name_conflict type parameter `T` is already declared\n\
     src/main.mw:47:5 check.name_conflict struct field `v` is already declared\n\
     src/main.mw:51:19 check.name_conflict enum payload field `x` is already declared\n\
     src/main.mw:53:5 check.name_conflict enum member `a` is already declared\n\
     src/main.mw:25:1 check.name_conflict `Widget` already declares a member `name`\n\
     src/main.mw:29:5 check.name_conflict `Widget` already declares a member `notes`\n\
     src/main.mw:6:5 check.name_conflict struct field `v` is already declared\n\
     src/main.mw:12:5 check.name_conflict enum member `calm` is already declared\n\
     src/main.mw:16:23 check.name_conflict enum payload field `a` is already declared\n\
     src/main.mw:38:36 check.name_conflict a store root key tuple repeats the key column `id`\n\
     src/main.mw:40:26 check.name_conflict parameter `a` is already declared";

// ---------------------------------------------------------------------------
// Corpus J — the durable layer member namespace.
// ---------------------------------------------------------------------------

/// Every collision the durable walk owns rather than the type layer, with an
/// admitted member beside each repeat.
///
/// The split is the thing this corpus pins. A resource's own slot namespace belongs
/// to the materialized record, and a keyed `branch` is the one member that record
/// never holds — so the walk refuses exactly the collisions naming a branch, the
/// collisions inside a branch body, and a root key column repeating a member of the
/// resource it addresses. `Once` is the control: its repeated field is the type
/// layer's, and a walk that guarded the whole layer would report it twice.
const LAYER_NAMESPACE_MAIN: &str = r#"module main

resource Slots {
    required title: string
    kept: int
    title[k: string] {
        required body: string
    }
    details {
        pages: int
    }
    details[j: string] {
        required note: string
    }
    tail[t: string] {
        required leaf: string
    }
    required tail: string
    notes[a: string] {
        required one: string
    }
    notes[b: string] {
        required two: string
    }
}

resource Inside {
    required label: string
    notes[text: string] {
        required kept: string
        spare: int
        required kept: string
        required text: string
        seen: int
        seen[q: int] {
            required deep: string
        }
        inner {
            a: int
            b: int
            a: int
        }
        inner {
            c: int
        }
    }
}

resource Once {
    required only: string
    required only: string
    spare: int
}

resource Anchor {
    required name: string
    other: int
}

store ^slots[id: int]: Slots
store ^inside[id: int]: Inside
store ^once[id: int]: Once
store ^anchor[name: int]: Anchor

pub fn keep(): int {
    return 1
}
"#;

/// The type layer reports first, over the whole project, and the durable walk then
/// reports store by store in declaration order — so `Once`'s single row leads, and
/// each store's rows follow in the order its layers are walked. A nested layer's
/// rows arrive after its container's because the container's namespace is taken
/// whole before the walk descends.
const LAYER_NAMESPACE_ARTIFACT: &str = "src/main.mw:51:1 check.name_conflict `Once` already declares a member `only`\n\
     src/main.mw:6:5 check.name_conflict `Slots` already declares a member `title`\n\
     src/main.mw:12:5 check.name_conflict `Slots` already declares a member `details`\n\
     src/main.mw:18:14 check.name_conflict `Slots` already declares a member `tail`\n\
     src/main.mw:22:5 check.name_conflict `Slots` already declares a member `notes`\n\
     src/main.mw:32:18 check.name_conflict `Inside.notes` already declares a member `kept`\n\
     src/main.mw:33:18 check.name_conflict `Inside.notes` already declares a key column `text`\n\
     src/main.mw:35:9 check.name_conflict `Inside.notes` already declares a member `seen`\n\
     src/main.mw:43:9 check.name_conflict `Inside.notes` already declares a member `inner`\n\
     src/main.mw:41:13 check.name_conflict `Inside.notes.inner` already declares a member `a`\n\
     src/main.mw:63:15 check.name_conflict `Anchor` already declares a member `name`";

#[test]
fn the_layer_namespace_corpus_reports_its_exact_ordered_artifact() {
    let project = ids::minted(|ledger| {
        project_capture::project_with_ids(&[("src/main.mw", LAYER_NAMESPACE_MAIN)], ledger)
    });
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        LAYER_NAMESPACE_ARTIFACT,
        "the durable layer-namespace artifact moved",
    );
}

/// The corpus earns its name on both sides of the split: every collision the
/// durable walk owns is reached, and the one collision it does not own is reported
/// exactly once.
///
/// A guard that widened to the whole layer would keep the artifact test failing
/// only by one added row, which is easy to re-pin without noticing; the count
/// assertion below is what makes a second reader of `Once.only` a hard failure.
#[test]
fn the_layer_namespace_corpus_reaches_every_collision_the_walk_owns() {
    for row in [
        // A keyed branch against each of the slot kinds beside it.
        "src/main.mw:6:5 check.name_conflict `Slots` already declares a member `title`",
        "src/main.mw:12:5 check.name_conflict `Slots` already declares a member `details`",
        "src/main.mw:18:14 check.name_conflict `Slots` already declares a member `tail`",
        "src/main.mw:22:5 check.name_conflict `Slots` already declares a member `notes`",
        // Inside a branch body, which no other reader reaches at all.
        "src/main.mw:32:18 check.name_conflict `Inside.notes` already declares a member `kept`",
        "src/main.mw:33:18 check.name_conflict `Inside.notes` already declares a key column `text`",
        "src/main.mw:35:9 check.name_conflict `Inside.notes` already declares a member `seen`",
        "src/main.mw:43:9 check.name_conflict `Inside.notes` already declares a member `inner`",
        "src/main.mw:41:13 check.name_conflict `Inside.notes.inner` already declares a member `a`",
        // A root's key column against a member of the resource it addresses.
        "src/main.mw:63:15 check.name_conflict `Anchor` already declares a member `name`",
    ] {
        assert!(
            LAYER_NAMESPACE_ARTIFACT.contains(row),
            "the corpus no longer reaches this collision at this coordinate: {row}",
        );
    }
    assert_eq!(
        LAYER_NAMESPACE_ARTIFACT
            .lines()
            .filter(|row| row.contains("`only`"))
            .count(),
        1,
        "the resource's own slot namespace has one owner, so its repeat has one row",
    );
    for admitted in [
        "`pages`", "`body`", "`note`", "`leaf`", "`one`", "`two`", "`spare`", "`label`", "`deep`",
        "`b`", "`c`", "`other`",
    ] {
        assert!(
            !LAYER_NAMESPACE_ARTIFACT.contains(admitted),
            "the corpus must keep an admitted member beside every repeat, so a guard \
             that refused every member cannot pass: {admitted}",
        );
    }
}

#[test]
fn the_member_duplicate_corpus_reports_its_exact_ordered_artifact() {
    let project = ids::minted(|ledger| {
        project_capture::project_with_ids(&[("src/main.mw", MEMBER_DUPLICATE_MAIN)], ledger)
    });
    let diagnostics = refused(&project);

    assert_eq!(
        artifact(&diagnostics),
        MEMBER_DUPLICATE_ARTIFACT,
        "the member-duplicate artifact moved",
    );
}

/// The corpus earns its name: every member namespace is reached, each at the
/// repeat's own coordinate, and the admitted members beside them are not reported.
///
/// A corpus that had quietly lost one namespace would keep passing a tree in which
/// that namespace answers by search rather than by admitted row, which is exactly
/// the state seven of these eight were in.
#[test]
fn the_member_duplicate_corpus_reaches_every_member_namespace() {
    for row in [
        // The concrete member namespaces.
        "src/main.mw:6:5 check.name_conflict struct field `v` is already declared",
        "src/main.mw:12:5 check.name_conflict enum member `calm` is already declared",
        "src/main.mw:16:23 check.name_conflict enum payload field `a` is already declared",
        "src/main.mw:25:1 check.name_conflict `Widget` already declares a member `name`",
        "src/main.mw:29:5 check.name_conflict `Widget` already declares a member `notes`",
        // The template copies of the struct and enum member namespaces, which are
        // read before any instantiation exists and so are separate owners.
        "src/main.mw:47:5 check.name_conflict struct field `v` is already declared",
        "src/main.mw:51:19 check.name_conflict enum payload field `x` is already declared",
        "src/main.mw:53:5 check.name_conflict enum member `a` is already declared",
        // The namespaces owned outside `types/build.rs`.
        "src/main.mw:19:19 check.name_conflict type parameter `T` is already declared",
        "src/main.mw:38:36 check.name_conflict a store root key tuple repeats the key column `id`",
        "src/main.mw:40:26 check.name_conflict parameter `a` is already declared",
    ] {
        assert!(
            MEMBER_DUPLICATE_ARTIFACT.contains(row),
            "the corpus no longer reaches this member namespace at this coordinate: {row}",
        );
    }
    for admitted in [
        "`kept`", "`loud`", "`U`", "`b`", "`tag`", "`label`", "`Clean`", "`y`", "`z`", "`w`",
    ] {
        assert!(
            !MEMBER_DUPLICATE_ARTIFACT.contains(admitted),
            "the corpus must keep an admitted member beside every repeat, so an owner \
             that refused every member cannot pass: {admitted}",
        );
    }
}

// ---------------------------------------------------------------------------
// Corpus J — a name taken by a declaration refused before it reaches the table
// its own duplicate check reads.
// ---------------------------------------------------------------------------

/// Two generic templates of one name, the first refused for repeating a type
/// parameter.
///
/// The template duplicate check scans the *registered* templates, and a template
/// refused for a defective member, a repeated type parameter, or a type-parameter
/// list wider than the generation bound is never registered — so before the
/// admission directory the second declaration of the name passed the check and was
/// accepted, and the project silently held two templates called `Box` with the
/// reader told about neither. The name is taken when it is written, not when the
/// declaration survives, so the repeat is now reported at its own span under the
/// prose that loop already renders.
const TEMPLATE_REFUSED_BEFORE_REGISTRATION: &str = r#"module main

struct Box<T, T> {
    v: T
}

struct Box<U> {
    v: U
}

fn main() {
    return
}
"#;

const TEMPLATE_REFUSED_BEFORE_REGISTRATION_ARTIFACT: &str = "src/main.mw:3:15 check.name_conflict type parameter `T` is already declared\n\
     src/main.mw:7:8 check.name_conflict `Box` is already declared as a type";

#[test]
fn a_template_refused_before_registration_still_holds_its_name() {
    let project =
        project_capture::project(&[("src/main.mw", TEMPLATE_REFUSED_BEFORE_REGISTRATION)]);
    assert_eq!(
        artifact(&refused(&project)),
        TEMPLATE_REFUSED_BEFORE_REGISTRATION_ARTIFACT,
        "the second `Box` must be reported against the first, which was refused \
         before it could be registered",
    );
}

/// Two concrete enums of one name, the first refused for declaring more members
/// than the image admits.
///
/// The enum duplicate check scans the *reserved* rows, and the width refusal
/// precedes the reservation — so before the admission directory the second `Wide`
/// passed the check, reserved a row, and was accepted. The width refusal is
/// deliberately reported at the first declaration and the conflict at the second,
/// which is what makes the two rows a pair rather than one cause reported twice.
fn over_wide_enum_redeclared() -> String {
    let mut source = String::from("module main\n\nenum Wide {\n");
    for member in 0..=marrow_image::bounds::MAX_VARIANTS {
        source.push_str(&format!("    m{member}\n"));
    }
    source.push_str("}\n\nenum Wide {\n    a\n    b\n}\n\nfn main() {\n    return\n}\n");
    source
}

#[test]
fn an_over_wide_enum_refused_before_reservation_still_holds_its_name() {
    let source = over_wide_enum_redeclared();
    let project = project_capture::project(&[("src/main.mw", source.as_str())]);
    assert_eq!(
        artifact(&refused(&project)),
        "src/main.mw:3:6 check.resource_limit an enum declares 257 members; the fixed \
         limit is 256\n\
         src/main.mw:263:6 check.name_conflict `Wide` is already declared as a type",
        "the second `Wide` must be reported against the first, which was refused \
         before it could reserve its row",
    );
}

/// The corpus earns its name: each fixture holds exactly one *admitted* declaration
/// beside the refused pair, so a directory that refused every occurrence — or one
/// that claimed nothing at all — cannot pass either test by reporting more or fewer
/// rows than the two each is built to produce.
#[test]
fn the_pre_table_redeclaration_corpus_pairs_a_cause_with_its_conflict() {
    assert_eq!(
        TEMPLATE_REFUSED_BEFORE_REGISTRATION_ARTIFACT
            .lines()
            .count(),
        2,
        "the template fixture reports the first declaration's own defect and the \
         second's conflict, and nothing else",
    );
    assert!(
        TEMPLATE_REFUSED_BEFORE_REGISTRATION_ARTIFACT.contains("3:15")
            && TEMPLATE_REFUSED_BEFORE_REGISTRATION_ARTIFACT.contains("7:8"),
        "the two rows are reported at the two declarations, not both at one",
    );
    assert!(
        over_wide_enum_redeclared().contains("enum Wide {\n    a\n    b\n}"),
        "the width fixture's second declaration must itself be well formed, so the \
         conflict is the only thing wrong with it",
    );
}
