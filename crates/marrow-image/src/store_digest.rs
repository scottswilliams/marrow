//! Domain-separated digests for persistent-store durability contracts.
//!
//! Envelopes, logical heads, the export-class binding and its transitions, entry content
//! and complete backup framing have distinct typed 32-byte domain-separated SHA-256 (the
//! identity rule): `SHA-256( kind ‖ u64_be(len(payload)) ‖ payload )`, minted through the
//! shared [`frame_id`](crate::demand::frame_id) framing so the same payload frames to
//! distinct digests under distinct kinds. The mint lives here,
//! beside every other image identity, because `sha2` is this crate's only dependency and
//! the store owner (`marrow-lifecycle`) composes these into its envelope and head without
//! taking a hash dependency of its own.
//!
//! These are store durability identities, disjoint from the image identities
//! ([`ImageId`](crate::ImageId), [`DurableContractId`](crate::DurableContractId), and the
//! rest): the kind byte-strings are pairwise distinct, so no store digest can ever validate
//! image bytes or another store digest's payload.

use crate::ExportId;
use crate::demand::frame_id;

/// The digest kind of the persistent store envelope (writer/engine identity and the
/// store's own instance identity).
pub(crate) const STORE_ENVELOPE_KIND: &[u8] = b"marrow.store.env.v0";

/// The digest kind of the store's logical active head (the active binding, the reserved
/// sequencing/data-digest slots, and the head identity map).
pub(crate) const STORE_HEAD_KIND: &[u8] = b"marrow.store.head.v0";

/// The digest kind used by the logical audit's hash chain over entry cells.
/// Managed indexes, witnesses and backup framing are outside this digest.
pub(crate) const STORE_DATA_KIND: &[u8] = b"marrow.store.data.v0";

/// The digest domain for complete logical backup framing, including image,
/// accepted head, entry/index records and completion. Distinct from entry content.
pub(crate) const STORE_BACKUP_KIND: &[u8] = b"marrow.store.backup.v0";

/// The digest kind of the store's export-class binding: which exports exist and whether
/// each may write.
pub(crate) const STORE_EXPORT_CLASSES_KIND: &[u8] = b"marrow.store.iface.v1";

/// The digest kind of an export-class transition, the identity an operator accepts when a
/// program change lets an export write that could not before.
pub(crate) const STORE_CLASS_DELTA_KIND: &[u8] = b"marrow.store.class_delta.v1";

/// The digest kind of the export-set binding that toolchains before the effect-class
/// binding wrote into the same head slot. Recognized, never written.
pub(crate) const LEGACY_EXPORT_SET_KIND: &[u8] = b"marrow.store.iface.v0";

/// Whether an export may write durable data. A `Writer` export's verified demand contains
/// a write or an erase; every other export is a `Reader`. The store binds each export's
/// class, so a program change that lets an export write is visible to admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EffectClass {
    Reader,
    Writer,
}

impl EffectClass {
    /// The byte this class contributes to an [`ExportClassesDigest`] payload.
    fn byte(self) -> u8 {
        match self {
            Self::Reader => 0,
            Self::Writer => 1,
        }
    }

    /// The class in operator vocabulary.
    pub fn word(self) -> &'static str {
        match self {
            Self::Reader => "reader",
            Self::Writer => "writer",
        }
    }
}

/// The v0 export-set digest over `export_ids`, binding the exports without effect classes:
/// the bytes a head written by an earlier toolchain carries in its export-class slot. Recognition only: its one caller is
/// lifecycle admission, which compares a stored slot with the presented image's legacy
/// digest and never writes this value into a head. It is deleted, with every consumer the
/// assertion below names, when the image format version changes.
pub fn legacy_export_set_digest(export_ids: &[ExportId]) -> [u8; 32] {
    let mut sorted = export_ids.to_vec();
    sorted.sort_unstable();
    let mut payload = Vec::with_capacity(4 + sorted.len() * 32);
    payload.extend_from_slice(&(sorted.len() as u32).to_be_bytes());
    for id in &sorted {
        payload.extend_from_slice(id.bytes());
    }
    frame_id(LEGACY_EXPORT_SET_KIND, &payload)
}

const _: () = assert!(
    crate::IMAGE_FORMAT_VERSION == 0x01,
    "delete the v0 binding bridge: legacy_export_set_digest, LEGACY_EXPORT_SET_KIND, \
     ImageAdmission::legacy, BindingMatch's legacy arms, ChangedFact::LegacyBinding and its \
     rendering, the marrow-lifecycle admission::effect_class::v0_binding tests, the \
     recovery test an_interrupted_adoption_of_a_v0_head_recovers_the_actual_head, the v0 \
     known answer, and every prose site: the ActiveBinding::export_classes doc, the \
     BindingMatch::Exact and ImageAdmission::legacy docs, the attach_observed rebind \
     comment, the settle_writers doc, docs/compatibility.md and docs/operations/README.md. \
     Done when `rg 'without (their )?effect classes|legacy_export_set_digest' crates docs` \
     finds nothing"
);

/// Render 32 identity bytes as their 64-character lowercase hex spelling, for diagnostics
/// and tests. Shared by the store digest newtypes below.
fn to_hex(bytes: &[u8; 32]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        hex.push(char::from_digit(u32::from(byte >> 4), 16).expect("hex nibble"));
        hex.push(char::from_digit(u32::from(byte & 0xf), 16).expect("hex nibble"));
    }
    hex
}

macro_rules! store_digest {
    (@identity $(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; 32]);

        impl $name {
            /// Reconstruct the digest from its 32 raw bytes — for a reader that decodes a
            /// persisted slot or an operator's token and compares it with a recomputation.
            pub fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }

            /// The 32 digest bytes.
            pub fn bytes(&self) -> &[u8; 32] {
                &self.0
            }

            /// The lowercase hex spelling of the digest, for diagnostics and tests.
            pub fn to_hex(self) -> String {
                to_hex(&self.0)
            }
        }
    };
    ($(#[$meta:meta])* $name:ident, $kind:ident) => {
        store_digest!(@identity $(#[$meta])* $name);

        impl $name {
            /// Compute the digest over `payload` under this contract's domain-separated kind.
            pub fn compute(payload: &[u8]) -> Self {
                Self(frame_id($kind, payload))
            }
        }
    };
}

store_digest! {
    /// The persistent store envelope digest (kind [`STORE_ENVELOPE_KIND`]).
    StoreEnvelopeDigest, STORE_ENVELOPE_KIND
}
store_digest! {
    /// The store logical-head digest (kind [`STORE_HEAD_KIND`]).
    StoreHeadDigest, STORE_HEAD_KIND
}
store_digest! {
    /// The logical entry-content digest (kind [`STORE_DATA_KIND`]).
    StoreDataDigest, STORE_DATA_KIND
}

store_digest! {
    /// A backup framing digest, not an entry-only logical-content digest.
    StoreBackupDigest, STORE_BACKUP_KIND
}

store_digest! {
    @identity
    /// The store's export-class binding (kind [`STORE_EXPORT_CLASSES_KIND`]): a digest over
    /// the sorted `(ExportId, EffectClass)` pairs of the bound image. It moves when an export
    /// is added, removed, renamed or relocated, and when an export changes class; a body or
    /// signature edit that keeps every class leaves it still.
    ExportClassesDigest
}

impl ExportClassesDigest {
    /// The binding over `classes`. The pairs are sorted by the whole `(id, class)` tuple, so
    /// the digest does not depend on input order even when an id repeats; repeated pairs
    /// are not deduplicated. The count fits its `u32`: a verified image has at most
    /// `MAX_EXPORTS` exports.
    pub fn of(classes: &[(ExportId, EffectClass)]) -> Self {
        let mut sorted = classes.to_vec();
        sorted.sort_unstable();
        let mut payload = Vec::with_capacity(4 + sorted.len() * 33);
        payload.extend_from_slice(&(sorted.len() as u32).to_be_bytes());
        for (id, class) in &sorted {
            payload.extend_from_slice(id.bytes());
            payload.push(class.byte());
        }
        Self(frame_id(STORE_EXPORT_CLASSES_KIND, &payload))
    }
}

store_digest! {
    @identity
    /// The identity of one export-class transition (kind [`STORE_CLASS_DELTA_KIND`]), over
    /// the old and new [`ExportClassesDigest`]s. An operator accepts a widening by passing
    /// it back. It names the class transition only: it binds no program image and no durable
    /// path, which the ceiling identity binds.
    ClassDeltaId
}

impl ClassDeltaId {
    /// The transition from `old`'s export classes to `new`'s.
    pub fn between(old: ExportClassesDigest, new: ExportClassesDigest) -> Self {
        let mut payload = [0u8; 64];
        payload[..32].copy_from_slice(old.bytes());
        payload[32..].copy_from_slice(new.bytes());
        Self(frame_id(STORE_CLASS_DELTA_KIND, &payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ceiling::CEILING_KIND;
    use crate::demand::DEMAND_SET_KIND;
    use crate::digest::{IMAGE_DIGEST_KIND, image_id};
    use crate::durable_id::DURABLE_CONTRACT_KIND;
    use crate::export_id::EXPORT_ID_KIND;
    use crate::interface::INTERFACE_ID_KIND;

    #[test]
    fn backup_digest_known_answer() {
        // Independently computed SHA-256 of kind, big-endian u64 length, and payload.
        assert_eq!(
            StoreBackupDigest::compute(b"abc").to_hex(),
            "862c67e5908cf574f69240272ca9be154faddffafac522d35cb1d2d3987723b1"
        );
    }

    /// The store digest kinds domain-separate from one another and from every image
    /// identity kind: the same payload frames to a distinct digest under each. This is the
    /// identity-rule recurrence gate — a future kind reusing another's byte-string would
    /// collide two of these and fail here.
    #[test]
    fn store_digest_kinds_domain_separate() {
        let payload = b"the same canonical payload under every kind";

        let envelope = StoreEnvelopeDigest::compute(payload);
        let head = StoreHeadDigest::compute(payload);
        let data = StoreDataDigest::compute(payload);
        let backup = StoreBackupDigest::compute(payload);
        assert_ne!(backup.bytes(), envelope.bytes());
        assert_ne!(backup.bytes(), head.bytes());
        assert_ne!(backup.bytes(), data.bytes());

        // The remaining store digests over one payload are pairwise distinct.
        assert_ne!(envelope.bytes(), head.bytes());
        assert_ne!(envelope.bytes(), data.bytes());
        assert_ne!(head.bytes(), data.bytes());

        // And each is distinct from the image byte digest over the same payload.
        let image = image_id(payload);
        assert_ne!(envelope.bytes(), &image.0);
        assert_ne!(head.bytes(), &image.0);
        assert_ne!(data.bytes(), &image.0);
        assert_ne!(backup.bytes(), &image.0);

        // Every kind byte-string is pairwise distinct from every other identity kind in the
        // crate: domain separation is exactly the distinctness of these strings.
        let kinds: [&[u8]; 13] = [
            STORE_BACKUP_KIND,
            STORE_EXPORT_CLASSES_KIND,
            STORE_CLASS_DELTA_KIND,
            LEGACY_EXPORT_SET_KIND,
            STORE_ENVELOPE_KIND,
            STORE_HEAD_KIND,
            STORE_DATA_KIND,
            IMAGE_DIGEST_KIND,
            DURABLE_CONTRACT_KIND,
            EXPORT_ID_KIND,
            DEMAND_SET_KIND,
            CEILING_KIND,
            INTERFACE_ID_KIND,
        ];
        for (i, left) in kinds.iter().enumerate() {
            for (j, right) in kinds.iter().enumerate() {
                if i != j {
                    assert_ne!(left, right, "identity kinds must be pairwise distinct");
                }
            }
        }
    }

    /// [`ExportClassesDigest`] moves when the export set moves and when an export changes
    /// class, and stands still under reordering, including a list that repeats an id. The
    /// frozen hex, computed independently of this crate, pins the payload end to end: a
    /// reframing changes these bytes here rather than silently moving every store's
    /// persisted slot.
    #[test]
    fn export_classes_digest_moves_with_ids_and_classes() {
        use EffectClass::{Reader, Writer};
        let export = |module: &str, item: &str| crate::ExportId::of_local(module, item);
        let read = export("a.b", "read");
        let write = export("a.b", "write");
        let baseline = ExportClassesDigest::of(&[(read, Reader), (write, Writer)]);

        for (moved, changed) in [
            (
                "an export added",
                ExportClassesDigest::of(&[
                    (read, Reader),
                    (write, Writer),
                    (export("a.b", "erase"), Writer),
                ]),
            ),
            (
                "an export removed",
                ExportClassesDigest::of(&[(read, Reader)]),
            ),
            (
                "an export renamed",
                ExportClassesDigest::of(&[(read, Reader), (export("a.b", "store"), Writer)]),
            ),
            (
                "an export relocated",
                ExportClassesDigest::of(&[(read, Reader), (export("a.c", "write"), Writer)]),
            ),
            (
                "a reader widened to a writer",
                ExportClassesDigest::of(&[(read, Writer), (write, Writer)]),
            ),
            (
                "a writer narrowed to a reader",
                ExportClassesDigest::of(&[(read, Reader), (write, Reader)]),
            ),
        ] {
            assert_ne!(baseline, changed, "{moved} must move the digest");
        }

        assert_eq!(
            baseline,
            ExportClassesDigest::of(&[(write, Writer), (read, Reader)]),
            "the digest is over the sorted pairs, so export order does not move it",
        );
        assert_eq!(
            ExportClassesDigest::of(&[(read, Writer), (write, Writer), (read, Reader)]),
            ExportClassesDigest::of(&[(read, Reader), (write, Writer), (read, Writer)]),
            "a repeated id sorts by its class too, so input order never moves the digest",
        );
        assert_eq!(
            baseline.to_hex(),
            "82a2d7574aad8ca0ca33078ce7732a79a06e69c15b5072711fecdaf2454a92ca",
            "the export-class payload is frozen; a change here moves every store's \
             persisted binding slot",
        );
    }

    /// The class-delta identity binds both sides: the same new classes reached from a
    /// different old set is a different transition, and so is the reverse transition.
    #[test]
    fn class_delta_id_binds_the_old_and_new_classes() {
        use EffectClass::{Reader, Writer};
        let read = crate::ExportId::of_local("a.b", "read");
        let reader = ExportClassesDigest::of(&[(read, Reader)]);
        let writer = ExportClassesDigest::of(&[(read, Writer)]);
        let none = ExportClassesDigest::of(&[]);
        let widened = ClassDeltaId::between(reader, writer);
        assert_eq!(widened, ClassDeltaId::between(reader, writer));
        assert_ne!(widened, ClassDeltaId::between(none, writer));
        assert_ne!(widened, ClassDeltaId::between(writer, reader));
        assert_eq!(ClassDeltaId::from_bytes(*widened.bytes()), widened);
    }

    /// The legacy digest reproduces the v0 export-set bytes that earlier toolchains wrote,
    /// so admission recognizes a head they bound. Deleted with the bridge.
    #[test]
    fn legacy_export_set_digest_is_the_v0_bytes() {
        let read = crate::ExportId::of_local("a.b", "read");
        let write = crate::ExportId::of_local("a.b", "write");
        let legacy = legacy_export_set_digest(&[read, write]);
        assert_eq!(legacy, legacy_export_set_digest(&[write, read]));
        assert_eq!(
            to_hex(&legacy),
            "296d18e25d7808ac8d15c9809151052549877216a56ceb21632f53b125072b03",
            "the v0 export-set bytes are frozen; recognition of an earlier head depends on them",
        );
    }

    /// The digest is a stable, deterministic function of the payload: two computations agree,
    /// a changed payload changes the digest, and a round trip through `from_bytes` preserves
    /// it. A frozen known-answer vector pins the exact bytes so the framing can never drift.
    #[test]
    fn store_data_digest_is_stable_and_reconstructible() {
        let digest = StoreDataDigest::compute(b"abc");
        assert_eq!(digest, StoreDataDigest::compute(b"abc"), "deterministic");
        assert_ne!(
            digest.bytes(),
            StoreDataDigest::compute(b"abd").bytes(),
            "a changed payload changes the digest",
        );
        assert_eq!(
            StoreDataDigest::from_bytes(*digest.bytes()),
            digest,
            "a round trip through from_bytes preserves the digest",
        );

        // Known-answer: SHA-256( "marrow.store.data.v0" ‖ u64_be(3) ‖ "abc" ), frozen.
        assert_eq!(
            digest.to_hex(),
            "f76b881a4ff4a3d209e1d5f9f81316196d90f12cfebcb934cebf8529dcda2c41",
            "the store data digest framing is frozen; a change here is a durability-format \
             break",
        );
    }
}
