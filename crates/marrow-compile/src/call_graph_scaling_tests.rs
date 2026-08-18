//! Deterministic operation-count KATs for the call-graph condensation and the
//! closures settled over it, driven through the production `compile` path.
//!
//! The three checks that read the direct-call graph used to walk it once per
//! function (recursion, by a reachability search from every start) and once per
//! repetition (both transaction closures, by sweeping every edge until a pass
//! changed nothing). This suite pins that they now walk it once each, by counting
//! the work the production owners actually perform rather than by arguing from the
//! shape of the code.
//!
//! Exact counts, not bounds: a count that is asserted to be "at most linear" passes
//! for an implementation that is accidentally quadratic on a corpus too small to
//! show it. The corpora below double along one axis, and the assertions are equalities
//! derived from the graph — vertices visited once, edges taken once — so a regression
//! to a repeated sweep fails by an exact margin rather than a judgement call.
//!
//! Counts are observed through the private `capture_call_graph_counts` window; they
//! are neither a public hook nor a canonical fact.

use std::fmt::Write as _;

use marrow_project::{CaptureLimits, CapturedFile, Manifest, ProjectInput};

use crate::compile::compile;
use crate::types::capture_call_graph_counts;

fn project(source: String) -> ProjectInput {
    let manifest = Manifest::parse("edition = \"2026\"\n").expect("valid manifest");
    let files = vec![CapturedFile::new(
        "src/main.mw".to_string(),
        source.into_bytes(),
    )];
    marrow_project::capture(&manifest, files, None, &CaptureLimits::DEFAULT)
        .expect("capture project")
}

/// A chain of `depth` functions, each calling the next, ending in a leaf.
///
/// A chain is the shape that separated the old algorithm from this one most sharply:
/// the per-start reachability search walked the whole remaining chain from every
/// start, so its edge work was quadratic in the depth, while one Tarjan pass takes
/// each edge exactly once.
fn chain_source(depth: usize) -> String {
    let mut source = String::from("module main\n\n");
    for step in 0..depth {
        writeln!(source, "fn step{step:04}(n: int): int {{").expect("write");
        if step + 1 == depth {
            writeln!(source, "    return n").expect("write");
        } else {
            writeln!(source, "    return step{:04}(n)", step + 1).expect("write");
        }
        writeln!(source, "}}\n").expect("write");
    }
    writeln!(source, "pub fn driver(n: int): int {{").expect("write");
    writeln!(source, "    return step0000(n)").expect("write");
    writeln!(source, "}}").expect("write");
    source
}

/// The condensation takes each vertex once and each edge once, whatever the depth.
///
/// The chain has `depth + 1` functions and `depth` call edges (each step calls the
/// next, and the driver calls the head), so the counts are exact rather than
/// asymptotic. Doubling the depth doubles both — the linear law, stated as the two
/// equalities it actually is.
#[test]
fn the_condensation_takes_each_vertex_and_each_edge_exactly_once() {
    for depth in [64usize, 128] {
        let (compiled, counts) =
            capture_call_graph_counts(|| compile(&project(chain_source(depth))));
        assert!(
            compiled.is_ok(),
            "the chain corpus compiles at depth {depth}"
        );

        let functions = depth + 1;
        assert_eq!(
            counts.scc_vertex_visits, functions,
            "each of the {functions} functions is pushed exactly once at depth {depth}",
        );
        assert_eq!(
            counts.scc_edge_visits, depth,
            "each of the {depth} call edges is taken exactly once",
        );
    }
}

/// Doubling the depth doubles the condensation's work rather than quadrupling it.
///
/// Stated as a ratio as well as the equalities above, because the equalities would
/// still hold if a future change made the *closures* quadratic while leaving the
/// Tarjan pass alone; this reads the whole per-compile budget.
#[test]
fn doubling_the_call_depth_doubles_the_graph_work() {
    let (_, small) = capture_call_graph_counts(|| compile(&project(chain_source(64))));
    let (_, large) = capture_call_graph_counts(|| compile(&project(chain_source(128))));

    let small_total = small.scc_edge_visits + small.propagation_edge_visits;
    let large_total = large.scc_edge_visits + large.propagation_edge_visits;
    assert!(small_total > 0, "the corpus must exercise the graph");
    // At depth `d` the chain has `d` call edges, and four relations walk them: the
    // Tarjan pass, the requires-ambient-transaction closure over unwrapped calls
    // (every call here is unwrapped), and the mutate and durable closures over the
    // full callee set. So the total is exactly `4d`, and doubling `d` doubles it.
    assert_eq!(
        small_total,
        4 * 64,
        "the exact per-relation edge budget at depth 64"
    );
    assert_eq!(
        large_total,
        small_total * 2,
        "a doubled chain costs a doubled walk, not a quadrupled one: \
         {small_total} then {large_total}",
    );
}

/// Each closure visits each function once, so the two closures the ownership pass
/// settles cost exactly two visits per function — never a visit per repetition.
///
/// The transaction closures run only over an acyclic graph, so this corpus is
/// acyclic; the recursion report would otherwise withhold the witness they need.
#[test]
fn each_settled_closure_visits_each_function_once() {
    let depth = 64usize;
    let (compiled, counts) = capture_call_graph_counts(|| compile(&project(chain_source(depth))));
    assert!(compiled.is_ok());

    let functions = depth + 1;
    // Three closures are settled over the condensation on a clean compile: the
    // requires-ambient-transaction closure, and the mutate and durable closures the
    // ownership lattice consumes.
    assert_eq!(
        counts.propagation_visits,
        functions * 3,
        "three closures, one visit per function each",
    );
}
