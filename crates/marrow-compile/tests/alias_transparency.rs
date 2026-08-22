//! An alias is transparent: writing its name where its target could be written
//! produces the same program.
//!
//! This is the property the alias-expansion bridge used to deliver by rebuilding a
//! type expression with every alias name replaced, and that normalization delivers by
//! interning the chain's terminal once and projecting it at each use. The two
//! implementations cannot be compared to each other across the cutover that removes
//! one of them, so the contract is stated intrinsically instead: for each annotation
//! position the language admits, a program written with the alias and the same
//! program written with the target compile to identical image bytes and identical
//! diagnostics.
//!
//! Byte equality is what makes this a transparency test rather than a smoke test. An
//! alias that resolved to a *different* value type, or that lost an optional, or that
//! bound a generic parameter to the wrong argument, would still compile; it would not
//! produce the target program's image.
//!
//! The corpus does not reach here. No tracked fixture and no documented source writes
//! an alias in a signature, so every case below is the only cover its position has.

use marrow_compile::compile;
use marrow_project::{CaptureLimits, CapturedFile, Manifest, ProjectInput};

fn project(source: &str) -> ProjectInput {
    let manifest = Manifest::parse("edition = \"2026\"\n").expect("valid manifest");
    let files = vec![CapturedFile::new(
        "src/main.mw".to_string(),
        source.as_bytes().to_vec(),
    )];
    marrow_project::capture(&manifest, files, None, &CaptureLimits::DEFAULT)
        .expect("capture project")
}

/// The image a source compiles to, or the diagnostics it reports, rendered so the two
/// programs are compared on whichever they produce.
fn outcome(source: &str) -> Result<Vec<u8>, String> {
    match compile(&project(source)) {
        Ok(compiled) => Ok(compiled.image.bytes),
        Err(failure) => Err(format!("{failure:#?}")),
    }
}

/// `aliased` and `direct` are the same program.
///
/// Both sources declare the alias and only the *use* differs, and every alias here
/// is spelled at its target's own byte length. An image carries the line and column
/// a statement was written at, so a declaration removed from one side would move
/// every line under it and a shorter spelling would move every column after it —
/// either would show up here as a difference that says nothing about aliases. With
/// the layout held fixed the only variable left is what the name resolves to. An
/// alias nothing uses contributes no image row of its own, so the byte streams are
/// equal rather than merely equivalent.
fn transparent(case: &str, aliased: &str, direct: &str) {
    let aliased = outcome(aliased);
    let direct = outcome(direct);
    assert!(
        aliased.is_ok(),
        "{case}: the aliased program must compile, got {:#?}",
        aliased.unwrap_err(),
    );
    assert_eq!(aliased, direct, "{case}: the alias is not transparent");
}

#[test]
fn an_alias_is_transparent_in_every_annotation_position() {
    transparent(
        "a parameter and a return",
        "alias Amt = int\n\npub fn twice(value: Amt): Amt {\n    return value + value\n}\n",
        "alias Amt = int\n\npub fn twice(value: int): int {\n    return value + value\n}\n",
    );

    transparent(
        "an optional return over an alias",
        "alias Amt = int\n\npub fn maybe(held: Map<string, Amt>): Amt? {\n    return held[\"k\"]\n}\n",
        "alias Amt = int\n\npub fn maybe(held: Map<string, int>): int? {\n    return held[\"k\"]\n}\n",
    );

    transparent(
        "an alias whose own target is optional",
        "alias Mayb = int?\n\npub fn pass(held: Map<string, int>): Mayb {\n    return held[\"k\"]\n}\n",
        "alias Mayb = int?\n\npub fn pass(held: Map<string, int>): int? {\n    return held[\"k\"]\n}\n",
    );

    transparent(
        "an alias inside a collection",
        "alias Amt = int\n\npub fn total(values: List<Amt>): Map<string, Amt> {\n    var out: Map<string, Amt> = Map()\n    return out\n}\n",
        "alias Amt = int\n\npub fn total(values: List<int>): Map<string, int> {\n    var out: Map<string, int> = Map()\n    return out\n}\n",
    );

    transparent(
        "an alias as a Map key",
        "alias Key = int\n\npub fn get(held: Map<Key, string>): string? {\n    return held[3]\n}\n",
        "alias Key = int\n\npub fn get(held: Map<int, string>): string? {\n    return held[3]\n}\n",
    );

    transparent(
        "an alias in a body annotation",
        "alias Amt = int\n\npub fn run(): int {\n    var held: Amt = 3\n    return held\n}\n",
        "alias Amt = int\n\npub fn run(): int {\n    var held: int = 3\n    return held\n}\n",
    );

    transparent(
        "an alias to a declared struct",
        "struct Point {\n    x: int\n}\n\nalias Place = Point\n\npub fn hold(value: Place): Place {\n    return value\n}\n",
        "struct Point {\n    x: int\n}\n\nalias Place = Point\n\npub fn hold(value: Point): Point {\n    return value\n}\n",
    );

    transparent(
        "a chain of aliases, resolved to its terminal",
        "alias Aaa = Bbb\nalias Bbb = Ccc\nalias Ccc = int\n\npub fn hop(value: Aaa): Aaa {\n    return value\n}\n",
        "alias Aaa = Bbb\nalias Bbb = Ccc\nalias Ccc = int\n\npub fn hop(value: int): int {\n    return value\n}\n",
    );
}

/// The same, at a generic call site: the callee's parameter is written with an alias
/// and the inference that binds its type argument must see through it.
///
/// This is the position the signature normalization moved. A template's parameter is
/// normalized once where it registers, so the shape the call site infers against is
/// the callee's own — and an alias in it is the terminal the chain bottomed out at,
/// not a name the caller has to resolve again.
#[test]
fn an_alias_in_a_generic_parameter_is_transparent_at_the_call_site() {
    transparent(
        "a bare alias parameter beside a type parameter",
        "alias Amt = int\n\nfn pick<T>(left: T, right: Amt): T {\n    return left\n}\n\npub fn run(): string {\n    return pick(\"a\", 1)\n}\n",
        "alias Amt = int\n\nfn pick<T>(left: T, right: int): T {\n    return left\n}\n\npub fn run(): string {\n    return pick(\"a\", 1)\n}\n",
    );

    transparent(
        "an alias beside a generic collection parameter",
        "alias Amt = int\n\nfn floor<T>(values: List<T>, low: Amt): int {\n    return low\n}\n\npub fn run(): int {\n    var values: List<string> = List()\n    return floor(values, 0)\n}\n",
        "alias Amt = int\n\nfn floor<T>(values: List<T>, low: int): int {\n    return low\n}\n\npub fn run(): int {\n    var values: List<string> = List()\n    return floor(values, 0)\n}\n",
    );
}
