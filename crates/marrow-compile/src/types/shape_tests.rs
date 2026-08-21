//! Structural gates over the arena's intern key.
//!
//! These are the gates the byte-level corpus cannot carry. Two spellings that the
//! compiler classifies differently but reports identically are indistinguishable in
//! any artifact made of diagnostic bytes: the corpus pins that both refuse and what
//! each refusal says, and would keep passing if the classifier collapsed the two into
//! one arm. The assertions below read the interned representation instead, where the
//! distinction is the whole point.

use super::*;
use crate::types::spelling::fixture;

fn arena() -> ShapeArena {
    ShapeArena::default()
}

/// The claim: an in-scope type parameter and a name the project never declares are
/// different shapes, though every diagnostic that reaches either renders the same
/// bytes at the same span.
#[test]
fn a_parameter_and_an_absent_name_do_not_share_an_intern_key() {
    let mut arena = arena();
    let param = arena
        .param(TypeParamIndex::from_position(0))
        .expect("the arena is not exhausted");
    let absent = arena.unresolved_name().expect("the arena is not exhausted");
    assert_ne!(
        param, absent,
        "a type parameter and an undeclared name interned to one node",
    );
    assert!(matches!(arena.shape(param), Some(Shape::Param(_))));
    assert!(matches!(arena.shape(absent), Some(Shape::UnresolvedName)));
}

/// The claim: an application over an unresolved head is a different shape from a bare
/// unresolved name, whatever the head was spelled. The head spelling rides on the
/// occurrence anchor, so it must not reach the key — two applications over two
/// different absent heads with the same children are one denotation.
#[test]
fn an_unresolved_head_is_distinct_from_a_bare_unresolved_name_and_ignores_its_spelling() {
    let mut arena = arena();
    let bare = arena.unresolved_name().expect("the arena is not exhausted");
    let child = arena
        .scalar(ScalarType::Int)
        .expect("the arena is not exhausted");
    let applied = arena
        .applied(ShapeHead::Unresolved, vec![child])
        .expect("the arena is not exhausted");
    assert_ne!(
        bare, applied,
        "a bare absent name and an application over one interned to a single node",
    );
    let again = arena
        .applied(ShapeHead::Unresolved, vec![child])
        .expect("the arena is not exhausted");
    assert_eq!(
        applied, again,
        "one denotation interned twice; the key is carrying something it must not",
    );
}

/// The claim: two identity annotations over two different undeclared roots intern to
/// distinct keys. Both report the same sentence and differ only in span, so nothing
/// made of bytes separates them.
#[test]
fn two_distinct_undeclared_roots_do_not_share_an_intern_key() {
    let mut arena = arena();
    let first = arena
        .unresolved_root(fixture::spelling_id("someRoot"))
        .expect("the arena is not exhausted");
    let second = arena
        .unresolved_root(fixture::spelling_id("otherRoot"))
        .expect("the arena is not exhausted");
    assert_ne!(
        first, second,
        "two identities over two different roots interned to one node",
    );
    let repeat = arena
        .unresolved_root(fixture::spelling_id("someRoot"))
        .expect("the arena is not exhausted");
    assert_eq!(first, repeat, "one root spelling minted two nodes");
}

/// The claim: the two collection arities the alphabet refuses are separate reasons,
/// and neither collapses into the other or into an ordinary application.
#[test]
fn the_two_unsupported_arities_are_separate_shapes() {
    let mut arena = arena();
    let list = arena
        .unsupported(UnsupportedShape::ListArity)
        .expect("the arena is not exhausted");
    let map = arena
        .unsupported(UnsupportedShape::MapArity)
        .expect("the arena is not exhausted");
    assert_ne!(list, map, "two refusal reasons interned to one node");
}

/// The claim: identity is structural over the children, so the same head applied to
/// different arguments is a different shape and the same head applied to the same
/// arguments is one — including at differing arities, which the node does not judge.
#[test]
fn applied_identity_is_structural_over_its_children_at_any_arity() {
    let mut arena = arena();
    let int = arena
        .scalar(ScalarType::Int)
        .expect("the arena is not exhausted");
    let text = arena
        .scalar(ScalarType::Text)
        .expect("the arena is not exhausted");
    let one = arena
        .applied(ShapeHead::Reserved(Reserved::Option), vec![int])
        .expect("the arena is not exhausted");
    let other = arena
        .applied(ShapeHead::Reserved(Reserved::Option), vec![text])
        .expect("the arena is not exhausted");
    let wide = arena
        .applied(ShapeHead::Reserved(Reserved::Option), vec![int, text])
        .expect("the arena is not exhausted");
    assert_ne!(one, other, "two argument lists interned to one node");
    assert_ne!(one, wide, "two arities interned to one node");
    assert_eq!(
        arena.children(match arena.shape(wide) {
            Some(Shape::Applied { children, .. }) => children,
            _ => unreachable!("the node just interned is an application"),
        }),
        &[int, text],
        "the child slice is not the order it was interned in",
    );
}

/// The claim: a repeated application appends its children once. Interning is what
/// makes the child table grow per distinct denotation rather than per occurrence, and
/// a key comparison that ran after the append would grow it per occurrence while
/// every other assertion here still passed.
#[test]
fn interning_an_application_twice_appends_one_child_slice() {
    let mut arena = arena();
    let int = arena
        .scalar(ScalarType::Int)
        .expect("the arena is not exhausted");
    let first = arena
        .applied(ShapeHead::Unresolved, vec![int, int])
        .expect("the arena is not exhausted");
    let children_after_first = arena.children.len();
    let second = arena
        .applied(ShapeHead::Unresolved, vec![int, int])
        .expect("the arena is not exhausted");
    assert_eq!(first, second);
    assert_eq!(
        arena.children.len(),
        children_after_first,
        "a repeated application appended a second copy of its children",
    );
}

/// The claim: an anchor is an occurrence, so two occurrences of one shape are two
/// anchors. Deduplicating them would erase the fact the stream exists to carry.
#[test]
fn two_occurrences_of_one_shape_are_two_anchors() {
    let mut arena = arena();
    let int = arena
        .scalar(ScalarType::Int)
        .expect("the arena is not exhausted");
    let file = FileRef::admitted(0);
    // Through the shared table rather than a fabricated row: an anchor's span is a
    // row of the one table the spelling entries index, and a second way to make one
    // would be a second answer to where a coordinate comes from.
    let spellings = fixture::table();
    let span = spellings
        .push_span(marrow_syntax::SourceSpan {
            start_byte: 0,
            end_byte: 3,
            line: 1,
            column: 1,
        })
        .expect("the fixture table is inside the span domain");
    let first = arena
        .anchor_at(int, file, span, None)
        .expect("the arena is not exhausted");
    let second = arena
        .anchor_at(int, file, span, None)
        .expect("the arena is not exhausted");
    assert_ne!(
        first, second,
        "one shape's two occurrences shared an anchor"
    );
    assert_eq!(arena.anchors.len(), 2);
    assert_eq!(arena.nodes.len(), 1, "an anchor minted a node");
}
