//! The direct-call graph's strongly connected components, and monotone propagation
//! over their condensation.
//!
//! Three checks read this graph: recursion-cycle membership, the
//! requires-ambient-transaction closure, and the mutate/durable closure the
//! ownership lattice consumes. Each previously answered its own question by
//! re-walking the whole graph — recursion by a fresh reachability search from every
//! function, the two closures by sweeping every edge repeatedly until a pass changed
//! nothing. Both shapes do work proportional to the graph on each repetition, so a
//! program with many functions paid for the graph many times over.
//!
//! One condensation answers all three. [`condense`] runs a single iterative Tarjan
//! pass, visiting each vertex once and each edge once, and yields the components in
//! reverse topological order — every component appears after all components it can
//! reach. A monotone property whose base case is per-function and whose inductive
//! case unions its callees' values is then settled in one walk of that order, since
//! a component's successors are already final when it is reached.
//!
//! The traversal is iterative rather than recursive: the graph is bounded only by
//! the function count, and a deep call chain must not consume native stack in
//! proportion to its depth.
//!
//! **What this owner does not decide.** It computes membership and closures; it
//! reports nothing. Which functions are named, at which spans, and in what order
//! remain each caller's own decision, made by walking its own function set and
//! consulting this owner per function. That separation is what lets the traversal
//! change without moving a diagnostic — the property `tests/diagnostic_identity_golden.rs`
//! pins.

#[cfg(test)]
use crate::types::bump_call_graph;

/// The strongly connected components of one direct-call graph.
pub(crate) struct CallGraphCondensation {
    /// Component members as positions in the graph the condensation was built over,
    /// the components themselves in reverse topological order: a component appears
    /// only after every component reachable from it.
    ///
    /// The vertex domain is the slice's own `usize`, not the image's `u16` function
    /// index. A traversal that narrowed to the image carrier would be narrowing for
    /// no reason — it never emits an index, it only visits positions — and the cast
    /// would have to be justified against a bound this owner does not enforce.
    components: Vec<Vec<usize>>,
    /// Whether the function at this index participates in a call cycle — its
    /// component has more than one member, or it calls itself directly.
    on_cycle: Vec<bool>,
}

impl CallGraphCondensation {
    /// Whether the function at `index` can reach itself by following direct calls.
    pub(crate) fn on_cycle(&self, index: u16) -> bool {
        self.on_cycle
            .get(usize::from(index))
            .copied()
            .unwrap_or(false)
    }

    /// Whether any function participates in a cycle.
    #[cfg(test)]
    pub(crate) fn has_cycle(&self) -> bool {
        self.on_cycle.iter().any(|&on| on)
    }

    /// Settle a monotone boolean property over this condensation in one walk.
    ///
    /// `base` is the property a function has on its own; `edges` is the relation the
    /// property propagates along, from callee to caller. The result is the least
    /// fixpoint: a function has the property when it has it directly, or when any
    /// function it reaches through `edges` has it.
    ///
    /// `edges` may be a subrelation of the graph this condensation was built from —
    /// the requires-ambient-transaction closure propagates along unwrapped calls
    /// only — because a topological order of a graph orders every subgraph of it.
    ///
    /// Members of one component share their value: each can reach the others, so the
    /// least fixpoint cannot distinguish them. Reading a member's slot while the
    /// component is being settled therefore loses nothing, since every member's base
    /// has already been unioned in.
    pub(crate) fn propagate<S: Fn(usize, &mut dyn FnMut(usize))>(
        &self,
        mut base: impl FnMut(usize) -> bool,
        successors: S,
    ) -> Vec<bool> {
        let mut value = vec![false; self.on_cycle.len()];
        for component in &self.components {
            let mut settled = false;
            for &member in component {
                #[cfg(test)]
                bump_call_graph(|counts| counts.propagation_visits += 1);
                if base(member) {
                    settled = true;
                }
                successors(member, &mut |callee| {
                    #[cfg(test)]
                    bump_call_graph(|counts| counts.propagation_edge_visits += 1);
                    if value.get(callee).copied().unwrap_or(false) {
                        settled = true;
                    }
                });
            }
            for &member in component {
                if let Some(slot) = value.get_mut(member) {
                    *slot = settled;
                }
            }
        }
        value
    }
}

/// One iterative Tarjan pass over `callees`, indexed by function index.
///
/// Each vertex is pushed once and each edge examined once, so the pass is linear in
/// the graph. The explicit frame stack replaces recursion: a chain of calls as deep
/// as the function count must not consume native stack in proportion to it.
pub(crate) fn condense(callees: &[&[u16]]) -> CallGraphCondensation {
    let count = callees.len();
    // `usize::MAX` marks a vertex the pass has not reached; Tarjan's indices start
    // at zero, so a sentinel outside the domain is what distinguishes unvisited from
    // "discovered first".
    const UNVISITED: usize = usize::MAX;
    let mut index_of = vec![UNVISITED; count];
    let mut lowlink = vec![0usize; count];
    let mut on_stack = vec![false; count];
    let mut component_stack: Vec<usize> = Vec::new();
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut next_index = 0usize;

    // Each frame is (vertex, how many of its edges have been taken).
    let mut frames: Vec<(usize, usize)> = Vec::new();

    for root in 0..count {
        if index_of[root] != UNVISITED {
            continue;
        }
        frames.push((root, 0));
        index_of[root] = next_index;
        lowlink[root] = next_index;
        next_index += 1;
        component_stack.push(root);
        on_stack[root] = true;
        #[cfg(test)]
        bump_call_graph(|counts| counts.scc_vertex_visits += 1);

        while let Some(&mut (vertex, ref mut cursor)) = frames.last_mut() {
            let v = vertex;
            let edges = callees.get(v).copied().unwrap_or(&[]);
            if *cursor < edges.len() {
                let callee = edges[*cursor];
                *cursor += 1;
                #[cfg(test)]
                bump_call_graph(|counts| counts.scc_edge_visits += 1);
                let c = usize::from(callee);
                if c >= count {
                    continue;
                }
                if index_of[c] == UNVISITED {
                    index_of[c] = next_index;
                    lowlink[c] = next_index;
                    next_index += 1;
                    component_stack.push(c);
                    on_stack[c] = true;
                    frames.push((c, 0));
                    #[cfg(test)]
                    bump_call_graph(|counts| counts.scc_vertex_visits += 1);
                } else if on_stack[c] {
                    lowlink[v] = lowlink[v].min(index_of[c]);
                }
                continue;
            }
            // Every edge of `vertex` is taken: close it, fold its lowlink into its
            // parent, and emit a component when it is a root.
            frames.pop();
            if lowlink[v] == index_of[v] {
                let mut members = Vec::new();
                while let Some(member) = component_stack.pop() {
                    on_stack[member] = false;
                    members.push(member);
                    if member == vertex {
                        break;
                    }
                }
                components.push(members);
            }
            if let Some(&mut (parent, _)) = frames.last_mut() {
                lowlink[parent] = lowlink[parent].min(lowlink[v]);
            }
        }
    }

    // A component of more than one member is a cycle; a lone member is a cycle only
    // when it calls itself. Tarjan does not distinguish the two, so the self-edge is
    // read from the graph.
    let mut on_cycle = vec![false; count];
    for component in &components {
        if component.len() > 1 {
            for &member in component {
                on_cycle[member] = true;
            }
        } else if let Some(&only) = component.first() {
            let calls_itself = callees
                .get(only)
                .copied()
                .unwrap_or(&[])
                .iter()
                .any(|&callee| usize::from(callee) == only);
            on_cycle[only] = calls_itself;
        }
    }

    CallGraphCondensation {
        components,
        on_cycle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Components come back in reverse topological order, so a monotone property is
    /// settled in one walk: every component appears after the components it reaches.
    #[test]
    fn components_are_emitted_after_everything_they_reach() {
        // 0 -> 1 -> 2, plus 3 -> 1.
        let edges: Vec<&[u16]> = vec![&[1], &[2], &[], &[1]];
        let condensation = condense(&edges);
        let position = |target: usize| {
            condensation
                .components
                .iter()
                .position(|members| members.contains(&target))
                .expect("every vertex lands in a component")
        };
        assert!(
            position(2) < position(1),
            "a callee settles before its caller"
        );
        assert!(position(1) < position(0));
        assert!(position(1) < position(3));
    }

    /// A self-loop is a cycle; a lone vertex with no self-edge is not. Tarjan reports
    /// both as singleton components, so conflating them would report every function.
    #[test]
    fn a_self_loop_is_a_cycle_and_a_lone_vertex_is_not() {
        let edges: Vec<&[u16]> = vec![&[0], &[]];
        let condensation = condense(&edges);
        assert!(condensation.on_cycle(0));
        assert!(!condensation.on_cycle(1));
        assert!(condensation.has_cycle());
    }

    /// Disjoint cycles of different lengths are each found whole, and vertices
    /// between them are left off.
    #[test]
    fn disjoint_cycles_are_each_found_whole() {
        // 0<->1, 2 alone, 3 -> 4 -> 5 -> 3.
        let edges: Vec<&[u16]> = vec![&[1], &[0], &[], &[4], &[5], &[3]];
        let condensation = condense(&edges);
        let flags: Vec<bool> = (0..6).map(|i| condensation.on_cycle(i)).collect();
        assert_eq!(flags, vec![true, true, false, true, true, true]);
    }

    /// A graph with no edges has no cycle, and an out-of-range callee is ignored
    /// rather than panicking: the index domain is the function table's, and a
    /// dangling target is a different check's report.
    #[test]
    fn an_empty_graph_and_a_dangling_edge_are_both_cycle_free() {
        assert!(!condense(&[]).has_cycle());
        let edges: Vec<&[u16]> = vec![&[9]];
        assert!(!condense(&edges).has_cycle());
    }

    /// Propagation reaches transitively, not one hop: a property based only at the
    /// deepest vertex reaches the shallowest.
    #[test]
    fn a_monotone_property_propagates_the_whole_depth_in_one_walk() {
        // 0 -> 1 -> 2 -> 3, base only at 3.
        let edges: Vec<Vec<u16>> = vec![vec![1], vec![2], vec![3], vec![]];
        let condensation = condense(&[&edges[0], &edges[1], &edges[2], &edges[3]]);
        let value = condensation.propagate(
            |v| v == 3,
            |v, visit| {
                for &callee in &edges[v] {
                    visit(usize::from(callee));
                }
            },
        );
        assert_eq!(value, vec![true, true, true, true]);
    }

    /// Members of one cycle share the property, and a vertex that reaches none of
    /// them does not acquire it.
    #[test]
    fn a_cycle_shares_one_value_and_does_not_leak_to_unrelated_vertices() {
        // 0<->1, 1 -> 2 (base), 3 isolated.
        let edges: Vec<Vec<u16>> = vec![vec![1], vec![0, 2], vec![], vec![]];
        let condensation = condense(&[&edges[0], &edges[1], &edges[2], &edges[3]]);
        let value = condensation.propagate(
            |v| v == 2,
            |v, visit| {
                for &callee in &edges[v] {
                    visit(usize::from(callee));
                }
            },
        );
        assert_eq!(value, vec![true, true, true, false]);
    }
}
