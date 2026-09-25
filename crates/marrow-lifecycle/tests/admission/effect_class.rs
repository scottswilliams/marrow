//! The store binds each export's effect class over the real lifecycle actor.
//!
//! A store records which exports exist and whether each may write. Ordinary attach refuses
//! any change to that binding. `apply` publishes a change that lets no export write that
//! could not before, and requires the operator to accept the exact class transition by
//! identity when one does: a reader that gains a write, directly or through a helper, or a
//! new writer export. A store bound by an earlier toolchain adopts the class binding of the
//! program it already runs, and nothing else ([`v0_binding`]).

use std::path::Path;

use marrow_codes::Code;
use marrow_image::{CeilingId, ClassDeltaId, ExportClassesDigest};
use marrow_lifecycle::{
    AdmissionRefusal, ApplyError, ApplyReceipt, AttachOutcome, ChangedFact, LifecycleError,
    LogicalHead, NativeAttachment, PendingWriters, WidenedExport, WidenedFrom, active_binding,
    apply, prepare,
};
use marrow_verify::VerifiedImage;
use marrow_vm::{DurableRun, Value, run_export};

use crate::support::store::{attach_image, export, provision_approved};
use marrow_test_support::Scratch;

const LEND_IDS: &str = "marrow ids v0\n\
     machine-written by marrow; do not edit\n\
     id application . 5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a\n\
     id product Book 5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b5b\n\
     id field Book.title 5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c\n\
     id field Book.loans 5d5d5d5d5d5d5d5d5d5d5d5d5d5d5d5d\n\
     id product Note 5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e\n\
     id field Note.text 5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f\n\
     id root books 6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a\n\
     id key books.id 6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b\n\
     id root audit 6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c6c\n\
     id key audit.id 6d6d6d6d6d6d6d6d6d6d6d6d6d6d6d6d\n\
     high-water 0\n\
     end\n";

/// The declarations and the reader every variant keeps: `noted` reads back what the audit
/// root holds.
const SHAPE: &str = r#"resource Book {
    required title: string
    loans: int
}

resource Note {
    required text: string
}

store ^books[id: int]: Book
store ^audit[id: int]: Note

pub fn noted(id: int): string {
    return ^audit[id].text ?? ""
}
"#;

/// A writer: it counts a loan and records it in the audit root.
const LEND: &str = r#"
pub fn lend(id: int) {
    transaction {
        ref b = ^books[id] else {
            return
        }
        b.loans = (b.loans ?? 0) + 1
        ^audit[id] = Note(text: "lent")
    }
}
"#;

/// A reader.
const TITLE_READS: &str = r#"
pub fn title(id: int): string {
    return ^books[id].title ?? ""
}
"#;

/// The same export after an edit that makes it write through a helper it calls.
const TITLE_WRITES: &str = r#"
fn note(id: int) {
    ^audit[id] = Note(text: "viewed")
}

pub fn title(id: int): string {
    transaction {
        note(id)
        return ^books[id].title ?? ""
    }
}
"#;

fn program(parts: &[&str]) -> VerifiedImage {
    marrow_test_programs::program::compile(&parts.concat(), LEND_IDS)
}

/// `lend` writes and `title` reads.
fn v1() -> VerifiedImage {
    program(&[SHAPE, LEND, TITLE_READS])
}

/// `title` now writes `^audit` through `note`.
fn v2() -> VerifiedImage {
    program(&[SHAPE, LEND, TITLE_WRITES])
}

/// [`v1`] with both bodies edited and every class kept.
fn v1_body_edit() -> VerifiedImage {
    program(&[
        SHAPE,
        &LEND.replace("\"lent\"", "\"loaned\""),
        &TITLE_READS.replace("?? \"\"", "?? \"?\""),
    ])
}

fn head(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join("head")).expect("read head")
}

fn slot(dir: &Path) -> ExportClassesDigest {
    LogicalHead::decode(&head(dir))
        .expect("decode head")
        .binding
        .export_classes
}

fn attached(dir: &Path, image: &VerifiedImage) -> NativeAttachment {
    match attach_image(dir, image).expect("attach") {
        AttachOutcome::AlreadyActive(attachment) => attachment,
        AttachOutcome::Rebound { attachment, .. } => attachment,
    }
}

/// Run the attachment's export `name` with one integer argument.
fn call(attachment: &mut NativeAttachment, name: &str, id: i64) -> Option<Value> {
    let export = export(attachment.image(), name);
    match run_export(attachment, export, vec![Value::Int(id)]).expect("export in image") {
        DurableRun::Ran(Ok(value)) => value,
        DurableRun::Ran(Err(fault)) => panic!("{name} faulted: {}", fault.code().as_str()),
        DurableRun::Parked => panic!("{name} parked"),
        DurableRun::Failed(code) => panic!("{name} failed: {}", code.as_str()),
    }
}

fn text(value: &str) -> Option<Value> {
    Some(Value::Text(value.into()))
}

fn assert_still_active(dir: &Path, image: &VerifiedImage) {
    assert!(
        matches!(
            attach_image(dir, image),
            Ok(AttachOutcome::AlreadyActive(_))
        ),
        "the bound program must still be active",
    );
}

fn contract_changed(result: Result<AttachOutcome, LifecycleError>) -> ChangedFact {
    match result {
        Err(LifecycleError::Refused(AdmissionRefusal::ContractChanged(refusal))) => {
            assert_eq!(refusal.code(), Code::StoreContractChanged);
            refusal.changed
        }
        Err(other) => panic!("expected a contract refusal, got {}", other.code().as_str()),
        Ok(_) => panic!("the changed binding must be refused at attach"),
    }
}

/// The writer widenings a refused apply still needs accepted.
fn pending_writers(result: Result<ApplyReceipt, ApplyError>) -> PendingWriters {
    let error = result.expect_err("the widening needs acceptance");
    assert_eq!(error.code(), Code::StoreWritersUnaccepted);
    match error {
        ApplyError::WritersUnaccepted(pending) => pending,
        other => panic!("expected a writers refusal, got {other:?}"),
    }
}

fn widened(export: &str, from: WidenedFrom) -> WidenedExport {
    WidenedExport {
        export: export.to_string(),
        from,
    }
}

/// The s10c shape: `title` gains a write through a helper, and attach refuses it instead of
/// letting the former reader commit.
#[test]
fn a_reader_that_gains_a_write_is_refused_at_attach() {
    let scratch = Scratch::new("ecb-attach");
    let store = scratch.store();
    provision_approved(store, &v1());
    let before = head(store);

    assert_eq!(
        contract_changed(attach_image(store, &v2())),
        ChangedFact::ExportClasses
    );
    assert_eq!(head(store), before, "the refusal wrote nothing");
    assert_still_active(store, &v1());
}

/// Apply refuses the widening on a rehearsal copy, naming the export and the transition's
/// identity, and changes nothing there. That identity binds only the two images' export
/// classes, so it accepts the same change on another store bound to the same program.
#[test]
fn apply_publishes_a_widening_with_the_id_printed_on_a_rehearsal_store() {
    let scratch = Scratch::new("ecb-accept");
    let rehearsal = &scratch.path().join("rehearsal");
    let store = scratch.store();
    provision_approved(rehearsal, &v1());
    provision_approved(store, &v1());
    let before = head(rehearsal);

    let pending = pending_writers(apply(rehearsal, prepare(v1()), prepare(v2()), None, None));
    assert_eq!(pending.widened, [widened("title", WidenedFrom::Reader)]);
    assert_eq!(head(rehearsal), before, "the refusal wrote nothing");
    assert_still_active(rehearsal, &v1());

    // A token for another transition refuses, even though a token was given.
    let before = head(store);
    let wrong = pending_writers(apply(
        store,
        prepare(v1()),
        prepare(v2()),
        None,
        Some(ClassDeltaId::from_bytes([7; 32])),
    ));
    assert_eq!(wrong, pending, "the refusal names the same transition");
    assert_eq!(head(store), before, "the refusal wrote nothing");

    let receipt = apply(
        store,
        prepare(v1()),
        prepare(v2()),
        None,
        Some(pending.proposed),
    )
    .expect("the rehearsal's printed id accepts the widening");
    assert_eq!(receipt.writers_delta, pending.proposed);
    assert_eq!(receipt.widened, [widened("title", WidenedFrom::Reader)]);
    assert_eq!(slot(store), active_binding(&v2()).export_classes);

    let mut attachment = match attach_image(store, &v2()) {
        Ok(AttachOutcome::AlreadyActive(attachment)) => attachment,
        Ok(AttachOutcome::Rebound { .. }) => panic!("apply already bound the new program"),
        Err(error) => panic!("the applied program must attach: {}", error.code().as_str()),
    };
    assert_eq!(call(&mut attachment, "title", 1), text(""));
    assert_eq!(
        call(&mut attachment, "noted", 1),
        text("viewed"),
        "the accepted writer committed its write",
    );
}

/// A new writer export needs acceptance like a reader that gains a write, and every widened
/// export is listed by name whatever order the image holds them in. A new reader export
/// lets nothing write, so it applies with no token.
#[test]
fn a_new_writer_export_needs_acceptance() {
    let scratch = Scratch::new("ecb-new-writer");
    let store = scratch.store();
    provision_approved(store, &v1());

    let purge = "\npub fn purge(id: int) {\n    transaction {\n        \
                 ^audit[id] = Note(text: \"purged\")\n    }\n}\n";
    let with_purge = program(&[SHAPE, LEND, TITLE_WRITES, purge]);
    let [title_at, purge_at] = ["title", "purge"].map(|name| {
        let id = export(&with_purge, name);
        with_purge
            .exports()
            .iter()
            .position(|export| export.id() == id)
    });
    assert!(
        title_at < purge_at,
        "the image holds `title` before `purge`"
    );
    let pending = pending_writers(apply(store, prepare(v1()), prepare(with_purge), None, None));
    assert_eq!(
        pending.widened,
        [
            widened("purge", WidenedFrom::New),
            widened("title", WidenedFrom::Reader),
        ]
    );

    let shelved = "\npub fn shelved(id: int): bool {\n    return exists(^books[id])\n}\n";
    let with_reader = program(&[SHAPE, LEND, TITLE_READS, shelved]);
    let receipt = apply(
        store,
        prepare(v1()),
        prepare(with_reader.clone()),
        None,
        None,
    )
    .expect("a new reader export needs no acceptance");
    assert!(receipt.widened.is_empty());
    assert_eq!(slot(store), active_binding(&with_reader).export_classes);
}

/// An edit that widens the ceiling and the writers is refused once, naming both
/// acceptances, so it takes one rehearsal and one accepted run. Each acceptance is checked
/// on its own: an accepted writers id does not excuse a wrong ceiling id, nor the reverse.
#[test]
fn a_ceiling_and_writer_widening_refuse_once_naming_both() {
    let scratch = Scratch::new("ecb-both");
    let store = scratch.store();
    provision_approved(store, &v1());
    let retitle = "\npub fn retitle(id: int) {\n    transaction {\n        \
                   ref b = ^books[id] else {\n            return\n        }\n        \
                   b.title = \"renamed\"\n    }\n}\n";
    let new = program(&[SHAPE, LEND, TITLE_READS, retitle]);

    let error = apply(store, prepare(v1()), prepare(new.clone()), None, None)
        .expect_err("both widenings need acceptance");
    assert_eq!(error.code(), Code::StoreCeilingUnaccepted);
    let ApplyError::CeilingUnaccepted {
        proposed: ceiling,
        writers: Some(pending),
        ..
    } = error
    else {
        panic!("the ceiling refusal must carry the pending writers: {error:?}")
    };
    assert_eq!(pending.widened, [widened("retitle", WidenedFrom::New)]);

    let wrong_ceiling = apply(
        store,
        prepare(v1()),
        prepare(new.clone()),
        Some(CeilingId::from_bytes([9; 32])),
        Some(pending.proposed),
    )
    .expect_err("a wrong ceiling id refuses");
    assert!(
        matches!(
            wrong_ceiling,
            ApplyError::CeilingUnaccepted { writers: None, .. }
        ),
        "{wrong_ceiling:?}"
    );
    pending_writers(apply(
        store,
        prepare(v1()),
        prepare(new.clone()),
        Some(ceiling),
        None,
    ));
    let receipt = apply(
        store,
        prepare(v1()),
        prepare(new.clone()),
        Some(ceiling),
        Some(pending.proposed),
    )
    .expect("both ids publish");
    assert_eq!(receipt.ceiling, ceiling);
    assert_eq!(receipt.writers_delta, pending.proposed);
    assert_still_active(store, &new);
}

/// A body edit that keeps every export's class stays an ordinary rebind. This is the
/// lane's named acceptance case over the effect-class fixture; the actor suite's
/// `a_body_only_edit_is_a_binding_only_rebind` covers the same rule on its own fixture.
#[test]
fn a_class_preserving_body_edit_still_rebinds() {
    let scratch = Scratch::new("ecb-body");
    let store = scratch.store();
    provision_approved(store, &v1());
    let edited = v1_body_edit();
    assert!(matches!(
        attach_image(store, &edited),
        Ok(AttachOutcome::Rebound { .. })
    ));
    assert_eq!(slot(store), active_binding(&edited).export_classes);
    assert_eq!(slot(store), active_binding(&v1()).export_classes);
}

/// Narrowing moves the slot, so attach refuses it, but it widens nothing and applies with
/// no token.
#[test]
fn a_writer_narrowed_to_a_reader_applies_without_acceptance() {
    let scratch = Scratch::new("ecb-narrow");
    let store = scratch.store();
    provision_approved(store, &v1());
    let lend_reads = "\npub fn lend(id: int): int {\n    return ^books[id].loans ?? 0\n}\n";
    let narrowed = program(&[SHAPE, lend_reads, TITLE_READS]);

    assert_eq!(
        contract_changed(attach_image(store, &narrowed)),
        ChangedFact::ExportClasses
    );
    // A supplied writers id must still name this transition, as a ceiling id must.
    let pending = pending_writers(apply(
        store,
        prepare(v1()),
        prepare(narrowed.clone()),
        None,
        Some(ClassDeltaId::from_bytes([7; 32])),
    ));
    assert!(pending.widened.is_empty());
    let receipt = apply(store, prepare(v1()), prepare(narrowed.clone()), None, None)
        .expect("a narrowing needs no acceptance");
    assert_eq!(receipt.writers_delta, pending.proposed);
    assert!(receipt.widened.is_empty());
    assert_eq!(slot(store), active_binding(&narrowed).export_classes);
}

/// A store whose head an earlier toolchain wrote binds its exports without effect classes:
/// the slot holds the v0 export-set digest. These cases are deleted with that bridge.
mod v0_binding {
    use std::io::Cursor;
    use std::path::Path;

    use marrow_codes::Code;
    use marrow_image::{ExportClassesDigest, legacy_export_set_digest};
    use marrow_kernel::durable::InvocationGrant;
    use marrow_lifecycle::{
        ActiveBinding, AdmissionRefusal, AttachOutcome, ChangedFact, ImportError, ImportLimits,
        ImportTarget, LifecycleError, LogicalHead, WidenedFrom, active_binding, apply, audit,
        import_jsonl, prepare,
    };
    use marrow_verify::VerifiedImage;

    use super::{
        assert_still_active, attached, call, head, pending_writers, slot, text, v1, v1_body_edit,
        v2, widened,
    };
    use crate::support::store::{attach_image, head_of, provision_approved, provision_with_head};
    use marrow_test_support::Scratch;

    fn legacy_slot(image: &VerifiedImage) -> ExportClassesDigest {
        let ids: Vec<_> = image.exports().iter().map(|export| export.id()).collect();
        ExportClassesDigest::from_bytes(legacy_export_set_digest(&ids))
    }

    /// A store at `dir` whose head an earlier toolchain wrote for `image`.
    fn provision_v0(dir: &Path, image: &VerifiedImage) {
        let binding = ActiveBinding {
            export_classes: legacy_slot(image),
            ..active_binding(image)
        };
        provision_with_head(
            dir,
            LogicalHead {
                binding,
                ..head_of(image)
            },
        );
    }

    /// Import one book through the exact-admission importer, which writes entries without
    /// touching the binding.
    fn import_book(dir: &Path, image: &VerifiedImage) -> Result<(), ImportError> {
        import_jsonl(
            dir,
            prepare(image.clone()),
            ImportTarget {
                root: 0,
                key_columns: vec!["id".to_string()],
            },
            Cursor::new(b"{\"id\":1,\"title\":\"Dune\"}\n".to_vec()),
            InvocationGrant::full_store(),
            ImportLimits::DEFAULT,
        )
        .map(|_| ())
    }

    #[test]
    fn a_populated_store_moves_to_v1_through_apply_without_acceptance() {
        let scratch = Scratch::new("ecb-v0-apply");
        let store = scratch.store();
        provision_v0(store, &v1());
        import_book(store, &v1()).expect("import under the v0 binding");
        assert_eq!(slot(store), legacy_slot(&v1()), "populating did not adopt");

        let edited = v1_body_edit();
        let receipt = apply(store, prepare(v1()), prepare(edited.clone()), None, None)
            .expect("a v0 store adopts a non-widening edit through apply");
        assert!(receipt.widened.is_empty());
        assert_eq!(slot(store), active_binding(&edited).export_classes);
        let mut attachment = attached(store, &edited);
        assert_eq!(call(&mut attachment, "title", 1), text("Dune"));
    }

    /// The first adoption through apply is not blind: OLD is exactly admitted, so its
    /// classes are known and a widening still needs acceptance.
    #[test]
    fn a_widening_through_apply_needs_acceptance() {
        let scratch = Scratch::new("ecb-v0-widen");
        let store = scratch.store();
        provision_v0(store, &v1());
        import_book(store, &v1()).expect("import under the v0 binding");
        assert_eq!(slot(store), legacy_slot(&v1()), "populating did not adopt");
        let before = head(store);

        let pending = pending_writers(apply(store, prepare(v1()), prepare(v2()), None, None));
        assert_eq!(pending.widened, [widened("title", WidenedFrom::Reader)]);
        assert_eq!(head(store), before);
    }

    /// The program a v0 store already runs is the only one attach adopts: the class delta
    /// is empty and exactly known. Before adoption the exact audit path admits the legacy
    /// slot.
    #[test]
    fn attach_adopts_the_identical_program() {
        let scratch = Scratch::new("ecb-v0-adopt");
        let store = scratch.store();
        provision_v0(store, &v1());
        let report = audit(store, prepare(v1())).expect("the exact path admits the legacy slot");
        assert!(report.is_clean());
        assert_eq!(slot(store), legacy_slot(&v1()));

        match attach_image(store, &v1()) {
            Ok(AttachOutcome::Rebound { receipt, .. }) => {
                assert_eq!(receipt.new_image_id, v1().image_id().0);
            }
            Ok(AttachOutcome::AlreadyActive(_)) => panic!("adoption must rewrite the slot"),
            Err(error) => panic!("adoption refused: {}", error.code().as_str()),
        }
        assert_eq!(slot(store), active_binding(&v1()).export_classes);
        assert_still_active(store, &v1());
    }

    #[test]
    fn a_code_edit_refuses_on_every_path_with_the_legacy_fact() {
        let scratch = Scratch::new("ecb-v0-edit");
        let store = scratch.store();
        provision_v0(store, &v1());
        let before = head(store);
        let edited = v1_body_edit();

        match attach_image(store, &edited) {
            Err(LifecycleError::Refused(AdmissionRefusal::ContractChanged(refusal))) => {
                assert_eq!(refusal.changed, ChangedFact::LegacyBinding);
                assert_eq!(refusal.code(), Code::StoreContractChanged);
            }
            Err(other) => panic!("wrong refusal: {}", other.code().as_str()),
            Ok(_) => panic!("a code edit on a v0 store must refuse attach"),
        }
        match import_book(store, &edited) {
            Err(ImportError::Refused(AdmissionRefusal::ContractChanged(refusal))) => {
                assert_eq!(refusal.changed, ChangedFact::LegacyBinding);
            }
            other => panic!("the exact path must name the legacy fact, got {other:?}"),
        }
        assert_eq!(head(store), before);

        // Control: on a v1-bound store the same edit is a code-only edit to the exact path.
        let control = Scratch::new("ecb-v1-edit");
        provision_approved(control.store(), &v1());
        assert!(matches!(
            import_book(control.store(), &edited),
            Err(ImportError::Refused(AdmissionRefusal::NotActive))
        ));
    }
}
