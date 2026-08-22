//! The compiler spelling table and the shared span table.
//!
//! A compiler spelling is a name the compiler must compare, hash, and render but
//! must never confuse with an image string. Two kinds exist and this module is the
//! single owner of both:
//!
//! - The **reserved prefix**, ids `1..=9`, is the fixed vocabulary the toolchain
//!   synthesizes without source (`Option`, `Result`, `T`, `E`, `none`, `some`, `ok`,
//!   `err`, `value`). It allocates no row, charges no minted unit, and carries no
//!   file, span, or anchor: those templates have no source to point at, and
//!   fabricating provenance for them would make a diagnostic name a place that does
//!   not exist.
//! - **Dynamic rows**, ids `10..`, store a representative source coordinate
//!   `(file, span row)` and nothing else. The bytes are a slice of the retained
//!   module source, so a spelling costs a coordinate rather than a payload.
//!
//! Every id — reserved or dynamic — projects through exactly one byte view: the
//! source slice with Unicode whitespace removed. Hashing, collision equality, and
//! rendering all consume that one view, so content that renders alike hashes alike
//! and cannot intern twice. The view is scoped to name slots; it is not a rendering
//! law for type expressions, which deliberately space their arguments.
//!
//! A spelling id never names language semantics. `Option` the spelling and
//! [`Reserved::Option`](super::Reserved) the binding are different facts, and the
//! typed binding stays the semantic owner: nothing here may be read as "this is the
//! option type".

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::num::NonZeroU32;

use marrow_project::FileIdentity;
use marrow_syntax::SourceSpan;

use crate::analysis::FileRef;
use crate::types::generation::{
    GenerationBudget, GenerationCrossed, GenerationKind, GenerationSite,
};

/// The reserved vocabulary, in the fixed order that pins ids `1..=9`.
///
/// The order is a contract, not a convenience: an id is stored in template rows and
/// compared against them, so moving an entry re-labels every row that already holds
/// its id. The KAT in this file is what makes a reorder a hard failure.
pub(crate) const RESERVED_SPELLINGS: [&str; 9] = [
    "Option", "Result", "T", "E", "none", "some", "ok", "err", "value",
];

/// The first dynamic id. Ids below it are the reserved prefix.
const DYNAMIC_SPELLING_BASE: u32 = 10;

/// Spelled as a literal and tied to the vocabulary by an assertion rather than
/// derived from it: the base is a contract every stored id is read against, so it
/// must be a fixed number that a change to the vocabulary breaks loudly.
const _: () = assert!(DYNAMIC_SPELLING_BASE as usize == RESERVED_SPELLINGS.len() + 1);

/// A handle onto one compiler spelling.
///
/// Compiler-only by construction: it is never an image `StrId` and never converts to
/// one. Reaching the image goes through the bytes, at the existing emission sites,
/// under the existing charge.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) struct CompilerSpellingId(NonZeroU32);

/// Four bytes here and four in an `Option` position is what the accounting of record
/// prices; a wider handle would move every row that carries one.
const _: () = assert!(size_of::<CompilerSpellingId>() == 4);
const _: () = assert!(size_of::<Option<CompilerSpellingId>>() == 4);

impl CompilerSpellingId {
    /// The reserved id at 1-based position `at` in [`RESERVED_SPELLINGS`].
    const fn reserved(at: u32) -> Self {
        #[expect(
            clippy::unwrap_used,
            reason = "the positions are literal constants in 1..=9, checked by the assertions below"
        )]
        Self(NonZeroU32::new(at).unwrap())
    }

    pub(crate) const OPTION: Self = Self::reserved(1);
    pub(crate) const RESULT: Self = Self::reserved(2);
    pub(crate) const T: Self = Self::reserved(3);
    pub(crate) const E: Self = Self::reserved(4);
    pub(crate) const NONE: Self = Self::reserved(5);
    pub(crate) const SOME: Self = Self::reserved(6);
    pub(crate) const OK: Self = Self::reserved(7);
    pub(crate) const ERR: Self = Self::reserved(8);
    pub(crate) const VALUE: Self = Self::reserved(9);

    /// Whether this id is part of the fixed reserved prefix rather than a source row.
    #[cfg(test)]
    pub(crate) fn is_reserved(self) -> bool {
        self.0.get() < DYNAMIC_SPELLING_BASE
    }

    /// The dynamic row this id addresses, or `None` for a reserved id.
    fn row(self) -> Option<usize> {
        self.0
            .get()
            .checked_sub(DYNAMIC_SPELLING_BASE)
            .map(|row| row as usize)
    }

    /// The id addressing dynamic row `row`, or `None` when the offset leaves the
    /// domain. The offset is checked rather than assumed: an unchecked add would let
    /// a wrapped row alias a reserved id and silently rename a template.
    fn at_row(row: usize) -> Option<Self> {
        let row = u32::try_from(row).ok()?;
        NonZeroU32::new(row.checked_add(DYNAMIC_SPELLING_BASE)?).map(Self)
    }
}

/// A row of the shared span table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SpanRow(u32);

/// The full source spans every coordinate-bearing compiler row references.
///
/// Rows are append-only and are never deduplicated: a row is 24 bytes and two
/// occurrences of one name are two distinct facts, so collapsing them would lose the
/// occurrence the anchor stream exists to carry.
#[derive(Default)]
pub(crate) struct SpanTable {
    rows: Vec<SourceSpan>,
}

const _: () = assert!(size_of::<SourceSpan>() == 24);

impl SpanTable {
    /// Append `span` and return its row, or `None` when the row domain is exhausted.
    fn push(&mut self, span: SourceSpan) -> Option<SpanRow> {
        let row = u32::try_from(self.rows.len()).ok()?;
        self.rows.push(span);
        Some(SpanRow(row))
    }

    /// The span at `row`, or `None` when the row is not this table's.
    pub(crate) fn get(&self, row: SpanRow) -> Option<SourceSpan> {
        self.rows.get(row.0 as usize).copied()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }
}

/// One dynamic spelling row: where the representative occurrence of this content was
/// written. The bytes live in the module source; this is the coordinate that finds
/// them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct SpellingEntry {
    file: FileRef,
    span: SpanRow,
}

/// Eight bytes per dynamic row is the coefficient the accounting of record prices,
/// beside the index share that the hash table contributes.
const _: () = assert!(size_of::<SpellingEntry>() == 8);

/// Why a fresh spelling row could not be minted.
#[derive(Debug)]
pub(crate) enum SpellingRefusal {
    /// The generation budget refused the row before it existed, carrying which bound
    /// the refused charge would have crossed. The located crossing row belongs to
    /// the budget and is recovered from it by the pass that reports the refusal —
    /// copying it here would give one crossing two owners — but the kind travels
    /// with the refusal itself, because the budget's own crossing record is
    /// first-crossing-sticky and a signature owner deciding whether this refusal is
    /// its terminal must read the kind of *this* crossing, not the first one.
    Generation(GenerationKind),
    /// The coordinate names a module this table holds no source for, or the id or
    /// span domain is exhausted. Either is a compiler coherence failure rather than
    /// a property of the program.
    Coordinate,
}

impl From<GenerationCrossed> for SpellingRefusal {
    fn from(crossed: GenerationCrossed) -> Self {
        Self::Generation(crossed.0)
    }
}

/// The bytes of one spelling, projected through the single normalized view.
///
/// Held as the raw slice rather than a filtered copy: filtering is streaming, so a
/// spelling that carries no whitespace — every identifier does not — renders and
/// compares without allocating at all.
#[derive(Clone, Copy)]
pub(crate) struct Spelling<'a> {
    raw: &'a str,
}

impl<'a> Spelling<'a> {
    /// Whether the view drops `ch`.
    ///
    /// The single predicate. The module header states that every id projects through
    /// exactly one byte view; a second copy of this test is how that invariant stops
    /// being true without anything failing, because each copy renders correctly on
    /// its own and only the disagreement between them is a defect.
    fn filtered(ch: char) -> bool {
        ch.is_whitespace()
    }

    /// The normalized characters, streamed. Every other projection is defined over
    /// this one, so hashing, equality, and rendering cannot disagree about what a
    /// spelling says.
    fn chars(self) -> impl Iterator<Item = char> + 'a {
        self.raw.chars().filter(|ch| !Self::filtered(*ch))
    }

    /// The normalized bytes, streamed.
    pub(crate) fn bytes(self) -> impl Iterator<Item = u8> + 'a {
        self.chars().flat_map(CharBytes::of)
    }

    /// Whether this spelling's normalized content equals `other`'s.
    pub(crate) fn content_eq(self, other: Spelling<'_>) -> bool {
        self.bytes().eq(other.bytes())
    }

    /// The normalized content as a string, borrowed when nothing was filtered.
    pub(crate) fn render(self) -> Cow<'a, str> {
        if self.raw.chars().any(Self::filtered) {
            Cow::Owned(self.chars().collect())
        } else {
            Cow::Borrowed(self.raw)
        }
    }

    /// The content hash, over the same view everything else reads. Collisions are
    /// resolved by the byte compare, never trusted.
    fn content_hash(self) -> u64 {
        let mut hasher = DefaultHasher::new();
        for byte in self.bytes() {
            hasher.write_u8(byte);
        }
        hasher.finish()
    }
}

impl std::fmt::Display for Spelling<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for ch in self.chars() {
            write!(f, "{ch}")?;
        }
        Ok(())
    }
}

/// The UTF-8 bytes of one `char`, as an iterator, so the normalized view can stream
/// bytes without materializing the filtered string.
struct CharBytes {
    buf: [u8; 4],
    len: u8,
    at: u8,
}

impl CharBytes {
    fn of(ch: char) -> Self {
        let mut buf = [0_u8; 4];
        let len = ch.encode_utf8(&mut buf).len() as u8;
        Self { buf, len, at: 0 }
    }
}

impl Iterator for CharBytes {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        if self.at >= self.len {
            return None;
        }
        let byte = self.buf[self.at as usize];
        self.at += 1;
        Some(byte)
    }
}

/// A row past this table's own entries.
///
/// In production there is no such row: every id a compilation holds was minted by
/// that compilation's table. In a unit-test build a hand-built fixture registry
/// carries ids from the shared fixture corpus, and its table is a snapshot a later
/// fixture id can outrun, so the corpus resolves the row. Compiled out entirely
/// outside tests, where the answer is unconditionally absent.
#[cfg(test)]
fn beyond_this_table(row: usize) -> Option<&'static str> {
    fixture::raw_at(row)
}

#[cfg(not(test))]
fn beyond_this_table(_row: usize) -> Option<&'static str> {
    None
}

/// The compilation's compiler spellings: the fixed reserved prefix, the dynamic
/// source-coordinate rows, and the shared span table they reference.
///
/// Borrows the decoded module sources for the compilation's length. The bytes are
/// the project snapshot's, which outlives the compile, so a spelling row is a
/// coordinate into memory the compiler did not copy.
pub(crate) struct CompilerSpellings<'src> {
    /// Decoded sources and their identities, indexed by [`FileRef`]. A module that
    /// did not decode holds `None` and can never be the subject of a row: rows are
    /// minted only from declarations, and a module that did not decode was never
    /// parsed.
    files: Vec<Option<(&'src FileIdentity, &'src str)>>,
    rows: RefCell<SpellingRows>,
    generation: GenerationBudget,
}

/// The append-only minting state, behind one cell.
///
/// Interior-mutable for the same reason the collection owner is: normalizing a type
/// expression mints a coordinate on first use, and the passes that normalize hold the
/// registry through a shared reference. One cell rather than three keeps a mint
/// atomic — a span row and the entry that addresses it are written under one borrow,
/// so no reader can observe an entry pointing at a row that does not exist yet.
#[derive(Default)]
struct SpellingRows {
    spans: SpanTable,
    entries: Vec<SpellingEntry>,
    /// Content hash to candidate rows. A lookup-only index: the row it names is
    /// confirmed by the byte compare before it is returned, so a collision costs a
    /// comparison rather than a wrong answer.
    index: HashMap<u64, Vec<u32>>,
}

impl<'src> CompilerSpellings<'src> {
    pub(crate) fn new(
        files: Vec<Option<(&'src FileIdentity, &'src str)>>,
        generation: GenerationBudget,
    ) -> Self {
        Self {
            files,
            rows: RefCell::default(),
            generation,
        }
    }

    /// The number of dynamic rows minted so far. The reserved prefix contributes
    /// none, at any point in any compilation.
    #[cfg(test)]
    pub(crate) fn dynamic_rows(&self) -> usize {
        self.rows.borrow().entries.len()
    }

    /// The number of rows in the shared span table.
    #[cfg(test)]
    pub(crate) fn span_rows(&self) -> usize {
        self.rows.borrow().spans.len()
    }

    /// Append `span` to the shared span table and return its row.
    ///
    /// The occurrence anchors index the same table the spelling rows do, because an
    /// anchor and a spelling row are both coordinates and a second span table would
    /// be a second place for one project's spans to live.
    pub(crate) fn push_span(&self, span: SourceSpan) -> Option<SpanRow> {
        self.rows.borrow_mut().spans.push(span)
    }

    /// The span at `row`, or `None` when the row is not this table's.
    pub(crate) fn span(&self, row: SpanRow) -> Option<SourceSpan> {
        self.rows.borrow().spans.get(row)
    }

    /// The source slice `span` names in `file`, or `None` when the coordinate does
    /// not address decoded source.
    fn slice(&self, file: FileRef, span: SourceSpan) -> Option<&'src str> {
        let (_, source) = (*self.files.get(file.index())?)?;
        source.get(span.start_byte..span.end_byte)
    }

    /// The bytes of dynamic `row`, read from the coordinate its entry holds.
    ///
    /// The one projection both the id reader and the intern probe consume, taken
    /// under a borrow the caller already holds: a second copy of it is how a lookup
    /// and a render stop agreeing about what a row says.
    fn raw_at(&self, rows: &SpellingRows, row: usize) -> &'src str {
        rows.entries
            .get(row)
            .and_then(|entry| self.slice(entry.file, rows.spans.get(entry.span)?))
            .or_else(|| beyond_this_table(row))
            .unwrap_or_default()
    }

    /// The bytes of `id`, projected through the normalized view.
    ///
    /// Reserved ids project their static text; dynamic ids project their source
    /// slice. One projection, so a caller cannot tell the two apart by accident and
    /// cannot render one of them a second way.
    pub(crate) fn spelling(&self, id: CompilerSpellingId) -> Spelling<'src> {
        match id.row() {
            None => Spelling {
                raw: RESERVED_SPELLINGS[(id.0.get() - 1) as usize],
            },
            Some(row) => Spelling {
                raw: self.raw_at(&self.rows.borrow(), row),
            },
        }
    }

    /// The bytes written at `span` in `file`, projected through the normalized view
    /// and **without interning**.
    ///
    /// The reader for a coordinate captured somewhere the compiler must not mint: a
    /// spelling row charges a minted unit against the generation budget, and a
    /// crossing decides which declaration is refused, so interning at a new place or
    /// in a new order changes which diagnostic a program near the budget reports.
    /// A caller that only needs to *render* what a reader wrote pays nothing here.
    ///
    /// An unsliceable coordinate answers the empty view, which is
    /// [`Self::spelling`]'s own answer for a row it cannot address; a second answer
    /// to that question would be a second house rule.
    pub(crate) fn written(&self, file: FileRef, span: SourceSpan) -> Spelling<'src> {
        Spelling {
            raw: self.slice(file, span).unwrap_or_default(),
        }
    }

    /// A view onto arbitrary text through the same normalized projection, so a
    /// comparison against source spelling reads the identical view.
    pub(crate) fn view(text: &str) -> Spelling<'_> {
        Spelling { raw: text }
    }

    /// Whether `id` spells `text`, both normalized.
    pub(crate) fn matches(&self, id: CompilerSpellingId, text: &str) -> bool {
        self.spelling(id).content_eq(Self::view(text))
    }

    /// The id already interned for `text`'s normalized content, if any. Reserved
    /// content answers its static id without a row ever existing.
    #[cfg(test)]
    pub(crate) fn lookup(&self, text: &str) -> Option<CompilerSpellingId> {
        self.lookup_view(Self::view(text))
    }

    fn lookup_view(&self, view: Spelling<'_>) -> Option<CompilerSpellingId> {
        let mut position = 1;
        for reserved in &RESERVED_SPELLINGS {
            if view.content_eq(Self::view(reserved)) {
                return Some(CompilerSpellingId::reserved(position));
            }
            position += 1;
        }
        let rows = self.rows.borrow();
        let candidates = rows.index.get(&view.content_hash())?;
        candidates.iter().copied().find_map(|row| {
            let row = row as usize;
            let id = CompilerSpellingId::at_row(row)?;
            Spelling {
                raw: self.raw_at(&rows, row),
            }
            .content_eq(view)
            .then_some(id)
        })
    }

    /// Intern the name written at `span` in `file`.
    ///
    /// Content that equals a reserved spelling returns the static id and allocates
    /// nothing — that is what keeps one vocabulary rather than two. Content already
    /// interned returns its existing row. Only genuinely fresh content mints, and a
    /// fresh row charges exactly one minted unit: a row is a coordinate, so its cost
    /// does not depend on how many bytes the name has.
    pub(crate) fn intern(
        &self,
        file: FileRef,
        span: SourceSpan,
    ) -> Result<CompilerSpellingId, SpellingRefusal> {
        let raw = self.slice(file, span).ok_or(SpellingRefusal::Coordinate)?;
        let view = Spelling { raw };
        if let Some(existing) = self.lookup_view(view) {
            return Ok(existing);
        }
        let (identity, _) = self
            .files
            .get(file.index())
            .copied()
            .flatten()
            .ok_or(SpellingRefusal::Coordinate)?;
        self.generation.charge_minted(
            1,
            GenerationSite {
                file: identity,
                span,
            },
        )?;
        let hash = view.content_hash();
        let mut rows = self.rows.borrow_mut();
        let span_row = rows.spans.push(span).ok_or(SpellingRefusal::Coordinate)?;
        let row = rows.entries.len();
        let id = CompilerSpellingId::at_row(row).ok_or(SpellingRefusal::Coordinate)?;
        rows.entries.push(SpellingEntry {
            file,
            span: span_row,
        });
        rows.index
            .entry(hash)
            .or_default()
            .push(u32::try_from(row).map_err(|_| SpellingRefusal::Coordinate)?);
        Ok(id)
    }
}

/// The shared fixture spelling corpus.
///
/// A unit-test fixture builds a template before the registry that would own its
/// spellings exists, so it cannot intern into a per-registry table. One process-wide
/// append-only corpus gives every hand-built registry the same id for the same
/// content, which is exactly the property a compilation's own table has within a
/// compilation. The bytes are leaked because a table addresses source it does not
/// own; a fixture corpus is small and bounded, so the leak is a test cost.
#[cfg(test)]
pub(crate) mod fixture {
    use std::sync::{Mutex, OnceLock};

    use super::{
        CompilerSpellingId, CompilerSpellings, RESERVED_SPELLINGS, SpanRow, Spelling, SpellingEntry,
    };
    use crate::analysis::FileRef;
    use crate::types::generation::GenerationBudget;
    use marrow_project::FileIdentity;
    use marrow_syntax::SourceSpan;

    static CORPUS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    static IDENTITY: OnceLock<FileIdentity> = OnceLock::new();

    fn identity() -> &'static FileIdentity {
        IDENTITY.get_or_init(|| crate::test_file_identity("src/main.mw"))
    }

    #[expect(
        clippy::expect_used,
        reason = "a poisoned fixture corpus means a test panicked while holding it; failing loudly is the only correct answer"
    )]
    fn corpus() -> std::sync::MutexGuard<'static, Vec<&'static str>> {
        CORPUS.lock().expect("the fixture corpus is not poisoned")
    }

    /// The id for `name` in the shared corpus, appending it when the content is new.
    pub(crate) fn spelling_id(name: &str) -> CompilerSpellingId {
        let view = CompilerSpellings::view(name);
        let mut position = 1;
        for reserved in &RESERVED_SPELLINGS {
            if view.content_eq(CompilerSpellings::view(reserved)) {
                return CompilerSpellingId::reserved(position);
            }
            position += 1;
        }
        let mut corpus = corpus();
        let row = match corpus
            .iter()
            .position(|held| view.content_eq(CompilerSpellings::view(held)))
        {
            Some(row) => row,
            None => {
                corpus.push(Box::leak(name.to_string().into_boxed_str()));
                corpus.len() - 1
            }
        };
        #[expect(
            clippy::expect_used,
            reason = "the fixture corpus is far inside the id and file domains"
        )]
        CompilerSpellingId::at_row(row).expect("the fixture corpus is inside the id domain")
    }

    /// The corpus text at `row`, for a fixture id past a snapshot table's entries.
    pub(super) fn raw_at(row: usize) -> Option<&'static str> {
        corpus().get(row).copied()
    }

    /// A spelling table over the corpus as it stands. A fixture id minted after this
    /// call still resolves, through [`raw_at`].
    #[expect(
        clippy::expect_used,
        reason = "the fixture corpus is far inside the file-coordinate domain"
    )]
    pub(crate) fn table() -> CompilerSpellings<'static> {
        let corpus = corpus();
        let mut spellings = CompilerSpellings::new(
            corpus
                .iter()
                .map(|held| Some((identity(), *held)))
                .collect(),
            GenerationBudget::default(),
        );
        {
            let rows = spellings.rows.get_mut();
            for (row, held) in corpus.iter().enumerate() {
                let span = SourceSpan {
                    start_byte: 0,
                    end_byte: held.len(),
                    line: 1,
                    column: 1,
                };
                let span_row = rows
                    .spans
                    .push(span)
                    .expect("the fixture corpus is inside the span domain");
                debug_assert_eq!(span_row, SpanRow(row as u32));
                rows.entries.push(SpellingEntry {
                    file: FileRef::at(row).expect("the fixture corpus is inside the file domain"),
                    span: span_row,
                });
                let hash = Spelling { raw: held }.content_hash();
                rows.index.entry(hash).or_default().push(row as u32);
            }
        }
        spellings
    }
}

#[cfg(test)]
#[path = "spelling_tests.rs"]
mod spelling_tests;
