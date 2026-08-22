//! The compiler's one door onto the image string pool.
//!
//! Two calls put a compiler-side spelling into the image: `intern_string`, which mints
//! a name, and `intern_text`, which mints a text constant. They reach the same pool
//! and both deduplicate before it, so a repeated crossing returns the existing row and
//! appends nothing; encoding then sorts the pool and rewrites every reference. The
//! consequence is that neither the image's bytes nor the pool's own rows can say which
//! compiler sites crossed, or in what order — a crossing that is a duplicate leaves no
//! trace at all, and two distinct crossings swapped leave the same bytes as before.
//!
//! That fact exists only at the call. This seam is where every compiler crossing is
//! made, which is what lets the set of crossing sites be censused and their order be
//! observed; without it both are unobservable, and a spelling table that grew a second
//! path into the image would arrive silently. Nothing else in this crate may call the
//! draft's interners directly — an absence gate holds that.

use std::cell::RefCell;

use marrow_image::{ConstId, DraftStateError, DraftTxn, StrId};

/// Which door a crossing came through.
///
/// The two mint different image domains from the same pool, so a trace that recorded
/// only the bytes could not tell a name minted as a constant from one minted as a
/// name, which is exactly the substitution a swap would make.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ImageStringDoor {
    Name,
    Text,
}

/// One recorded crossing, as made and before deduplication decides whether it
/// becomes a pool row.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ImageStringCall {
    pub(crate) door: ImageStringDoor,
    pub(crate) text: String,
}

/// The compiler's crossings into the image string pool.
pub(crate) trait ImageStrings {
    /// Mint the image name for `text`.
    fn image_name(&mut self, text: &str) -> Result<StrId, DraftStateError>;

    /// Mint the image text constant for `text`.
    fn image_text(&mut self, text: &str) -> Result<ConstId, DraftStateError>;
}

impl ImageStrings for DraftTxn<'_> {
    fn image_name(&mut self, text: &str) -> Result<StrId, DraftStateError> {
        record(ImageStringDoor::Name, text);
        self.intern_string(text)
    }

    fn image_text(&mut self, text: &str) -> Result<ConstId, DraftStateError> {
        record(ImageStringDoor::Text, text);
        self.intern_text(text)
    }
}

thread_local! {
    /// The armed trace, or `None` when nothing is observing. A disarmed window costs
    /// one thread-local read and a discriminant test per crossing and allocates
    /// nothing, so the observation cannot be paid for by programs nobody is measuring.
    static CALLS: RefCell<Option<Vec<ImageStringCall>>> = const { RefCell::new(None) };
}

fn record(door: ImageStringDoor, text: &str) {
    CALLS.with(|calls| {
        if let Some(calls) = calls.borrow_mut().as_mut() {
            calls.push(ImageStringCall {
                door,
                text: text.to_string(),
            });
        }
    });
}

/// Run `run` with a fresh trace window and restore the prior window after, returning
/// its result paired with every crossing made, in call order and before deduplication.
///
/// Pre-deduplication is the whole point: the pool cannot report a crossing it
/// discarded, so a trace taken from the pool would be blind to exactly the repeated
/// crossings a new caller is most likely to make.
#[cfg(test)]
pub(crate) fn capture_image_strings<T>(run: impl FnOnce() -> T) -> (T, Vec<ImageStringCall>) {
    let previous = CALLS.with(|calls| calls.borrow_mut().replace(Vec::new()));
    let result = run();
    let calls = CALLS
        .with(|calls| std::mem::replace(&mut *calls.borrow_mut(), previous).unwrap_or_default());
    (result, calls)
}

#[cfg(test)]
mod tests {
    use super::{ImageStringDoor, capture_image_strings};
    use crate::compile::compile;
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

    /// A program whose crossings cover both doors, both orders of owner, and one
    /// repeat: `label` is written as a struct field and as a function, so it crosses
    /// twice and deduplicates to one pool row.
    const SOURCE: &str = "\
module main

struct Pair {
    label: int
    right: string
}

pub fn label(): string {
    return \"hi\"
}
";

    fn crossings(source: &str) -> Vec<String> {
        let (compiled, calls) = capture_image_strings(|| compile(&project(source)));
        compiled.expect("the fixture compiles");
        calls
            .iter()
            .map(|call| {
                let door = match call.door {
                    ImageStringDoor::Name => "name",
                    ImageStringDoor::Text => "text",
                };
                format!("{door} {}", call.text)
            })
            .collect()
    }

    /// The compiler's crossings into the image string pool, in call order.
    ///
    /// The order is an owner order, not an alphabet: the type registry names a struct
    /// and its fields while declaring it, body lowering mints a literal where the
    /// literal is written, and a lowered function names itself and its source file
    /// only once its body has been emitted. Reordering two owners, or moving a mint
    /// inside one, moves a line here — which is the whole reason to pin it, since the
    /// image cannot show it: the pool sorts at encode and rewrites every reference.
    #[test]
    fn the_image_string_crossings_hold_their_order() {
        assert_eq!(
            crossings(SOURCE),
            vec![
                "name Pair",
                "name label",
                "name right",
                "text hi",
                "name label",
                "name src/main.mw",
            ],
        );
    }

    /// Crossings are recorded before deduplication, so a repeat is two crossings.
    ///
    /// This is what a pool-side observer cannot see and why the trace sits at the
    /// call: a second crossing of content already interned returns the existing row
    /// and appends nothing, so a new caller that only ever repeats an existing
    /// spelling would be invisible to every downstream check.
    #[test]
    fn a_repeated_crossing_is_recorded_twice() {
        let crossings = crossings(SOURCE);
        assert_eq!(
            crossings
                .iter()
                .filter(|crossing| crossing.as_str() == "name label")
                .count(),
            2,
            "the fixture writes `label` as a field and as a function",
        );
    }

    /// A disarmed window records nothing and leaves the compile unchanged, so the
    /// observation is not a cost every program pays.
    #[test]
    fn an_unobserved_compile_is_the_same_compile() {
        let observed = capture_image_strings(|| compile(&project(SOURCE)))
            .0
            .expect("the fixture compiles");
        let plain = compile(&project(SOURCE)).expect("the fixture compiles");
        assert_eq!(observed.image.bytes, plain.image.bytes);
    }
}
