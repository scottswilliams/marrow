//! Explicit-artifact apply has no project capture, listener or service result.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use marrow_image::{CeilingId, ClassDeltaId};
use marrow_lifecycle::{ApplyError, PendingWriters, WidenedExport, WidenedFrom};
use marrow_local_wire::{Id32, Json};

use super::{
    Receipt, ReportFormat, SharedFlag, deliver, load_image, shared_store_flag,
    validate_store_output,
};

pub(super) struct Command {
    old: PathBuf,
    new: PathBuf,
    store: PathBuf,
    accepted_ceiling: Option<CeilingId>,
    accepted_writers: Option<ClassDeltaId>,
    format: ReportFormat,
}

pub(super) fn parse(mut args: impl Iterator<Item = String>) -> Option<Command> {
    let (mut old, mut new, mut store, mut format) = (None, None, None, None);
    let (mut accepted_ceiling, mut accepted_writers) = (None, None);
    while let Some(flag) = args.next() {
        if let SharedFlag::Taken = shared_store_flag(&flag, &mut args, &mut store, &mut format)? {
            continue;
        }
        match flag.as_str() {
            "--old-image" if old.is_none() => old = Some(PathBuf::from(args.next()?)),
            "--new-image" if new.is_none() => new = Some(PathBuf::from(args.next()?)),
            "--accept-ceiling" if accepted_ceiling.is_none() => {
                accepted_ceiling = Some(CeilingId::from_bytes(
                    *Id32::from_hex(&args.next()?)?.bytes(),
                ));
            }
            "--accept-writers" if accepted_writers.is_none() => {
                accepted_writers = Some(ClassDeltaId::from_bytes(
                    *Id32::from_hex(&args.next()?)?.bytes(),
                ));
            }
            _ => return None,
        }
    }
    Some(Command {
        old: old?,
        new: new?,
        store: store?,
        accepted_ceiling,
        accepted_writers,
        format: format.unwrap_or(ReportFormat::Text),
    })
}

/// What apply did to the store, decided once from the lifecycle result and rendered as a
/// word only at the output boundary. A failure that may have changed persistent metadata,
/// and one whose activation outcome is unknown, are each distinct from a refusal that
/// published nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Applied,
    ActivationUncertain,
    MetadataFailed,
    Refused,
}

impl Outcome {
    fn of(result: &Result<marrow_lifecycle::ApplyReceipt, ApplyError>) -> Self {
        match result {
            Ok(_) => Self::Applied,
            Err(ApplyError::Lifecycle(marrow_lifecycle::LifecycleError::ActivationUncertain {
                ..
            })) => Self::ActivationUncertain,
            Err(ApplyError::Lifecycle(marrow_lifecycle::LifecycleError::Metadata(_))) => {
                Self::MetadataFailed
            }
            Err(_) => Self::Refused,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::ActivationUncertain => "activation_uncertain",
            Self::MetadataFailed => "metadata_failed",
            Self::Refused => "refused",
        }
    }
}

pub(super) fn run(command: Command) -> io::Result<ExitCode> {
    validate_store_output(&command.store)?;
    // Each loader drops its raw buffer before the next artifact is read.
    let old = match load_image(&command.old) {
        Ok(image) => marrow_lifecycle::prepare(image),
        Err(code) => return Ok(code),
    };
    let new = match load_image(&command.new) {
        Ok(image) => marrow_lifecycle::prepare(image),
        Err(code) => return Ok(code),
    };
    let result = marrow_lifecycle::apply(
        &command.store,
        old,
        new,
        command.accepted_ceiling,
        command.accepted_writers,
    );
    if let Err(error) = &result {
        let _ = writeln!(io::stderr(), "{}: {error}", error.code().as_str());
    }
    let receipt = apply_receipt(&result);
    deliver(
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
        &receipt.into_json(),
        command.format,
    )?;
    Ok(if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// The receipt one apply result reports: the outcome word, then either the applied
/// identities or the refusal's code and the facts that name it.
fn apply_receipt(result: &Result<marrow_lifecycle::ApplyReceipt, ApplyError>) -> Receipt {
    let receipt = Receipt::kind("apply").text("outcome", Outcome::of(result).word());
    match result {
        Ok(applied) => receipt
            .text("instance", applied.instance.to_hex())
            .text("old_image", applied.old_image.to_hex())
            .text("new_image", applied.new_image.to_hex())
            .text("old_ceiling", applied.old_ceiling.to_hex())
            .text("ceiling", applied.ceiling.to_hex())
            .text("writers_delta", applied.writers_delta.to_hex())
            .field("widened_exports", widened_exports(&applied.widened)),
        Err(error) => {
            let receipt = receipt.text("code", error.code().as_str());
            match error {
                ApplyError::Unsupported(change) => receipt.text("reason", change.as_str()),
                ApplyError::Lifecycle(marrow_lifecycle::LifecycleError::ActivationUncertain {
                    instance,
                    ..
                }) => receipt.text("instance", instance.to_hex()),
                ApplyError::WritersUnaccepted(writers) => pending_writers(receipt, writers),
                ApplyError::CeilingUnaccepted {
                    old,
                    proposed,
                    added,
                    writers,
                } => {
                    let receipt = receipt
                        .text("old_ceiling", old.to_hex())
                        .text("ceiling", proposed.to_hex())
                        .field(
                            "added_effects",
                            Json::Array(
                                added
                                    .iter()
                                    .map(|effect| {
                                        Receipt::default()
                                            .text("export", effect.export.clone())
                                            .text("effect", effect.effect.word())
                                            .field(
                                                "path",
                                                effect.path.clone().map_or(Json::Null, Json::Str),
                                            )
                                            .into_json()
                                    })
                                    .collect(),
                            ),
                        );
                    match writers {
                        Some(writers) => pending_writers(receipt, writers),
                        None => receipt,
                    }
                }
                _ => receipt,
            }
        }
    }
}

/// The writer-acceptance facts of a refusal: the transition to accept and what it widens.
fn pending_writers(receipt: Receipt, writers: &PendingWriters) -> Receipt {
    receipt
        .text("writers_delta", writers.proposed.to_hex())
        .field("widened_exports", widened_exports(&writers.widened))
}

/// Each widened export by name, with its OLD class: `"reader"`, or `null` when it is new.
fn widened_exports(widened: &[WidenedExport]) -> Json {
    Json::Array(
        widened
            .iter()
            .map(|widened| {
                let from = match widened.from {
                    WidenedFrom::New => Json::Null,
                    WidenedFrom::Reader => Json::Str(widened.from.word().to_string()),
                };
                Receipt::default()
                    .text("export", widened.export.clone())
                    .field("from", from)
                    .into_json()
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Failure, Sink};
    use marrow_local_wire::encode;

    fn receipt(outcome: Outcome) -> Json {
        Json::Object(vec![
            ("kind".into(), Json::Str("apply".into())),
            ("outcome".into(), Json::Str(outcome.word().into())),
        ])
    }

    /// Text output is the default, so its spelling is part of the command's contract: one
    /// `key: value` line per field, strings unquoted, structured values in JSON.
    #[test]
    fn text_output_spells_one_line_per_field_without_quoting_strings() {
        let report = Json::Object(vec![
            ("kind".into(), Json::Str("apply".into())),
            (
                "outcome".into(),
                Json::Str("ceiling_unaccepted_outcome".into()),
            ),
            ("code".into(), Json::Str("store.ceiling_unaccepted".into())),
            ("old_ceiling".into(), Json::Str("ab".repeat(32))),
            (
                "added_effects".into(),
                Json::Array(vec![Json::Object(vec![
                    ("export".into(), Json::Str("main.bump".into())),
                    ("effect".into(), Json::Str("write".into())),
                    ("path".into(), Json::Null),
                ])]),
            ),
        ]);
        let mut rendered = Vec::new();
        deliver(&mut rendered, &mut Vec::new(), &report, ReportFormat::Text)
            .expect("text delivery");
        assert_eq!(
            String::from_utf8(rendered).expect("UTF-8"),
            format!(
                "kind: apply\n\
                 outcome: ceiling_unaccepted_outcome\n\
                 code: store.ceiling_unaccepted\n\
                 old_ceiling: {}\n\
                 added_effects: [{{\"effect\":\"write\",\"export\":\"main.bump\",\"path\":null}}]\n",
                "ab".repeat(32)
            )
        );
    }

    /// A refused apply's receipt carries the typed reason beside the code, so a caller can
    /// tell a reinterpreting change from every other refusal without reading prose.
    #[test]
    fn a_refused_apply_names_its_typed_reason() {
        use marrow_lifecycle::UnsupportedChange;
        let refused = Err(ApplyError::Unsupported(UnsupportedChange::StoredValue));
        assert_eq!(
            encode(&apply_receipt(&refused).into_json()),
            r#"{"code":"store.apply_unsupported","kind":"apply","outcome":"refused","reason":"stored_value"}"#,
        );
    }

    fn args(extra: &[&str]) -> impl Iterator<Item = String> {
        [
            "--old-image",
            "old",
            "--new-image",
            "new",
            "--store",
            "store",
        ]
        .iter()
        .chain(extra)
        .map(|arg| (*arg).to_string())
        .collect::<Vec<_>>()
        .into_iter()
    }

    /// `--accept-writers` names one 32-byte id in hex; a second flag or malformed hex is a
    /// usage error rather than a silently chosen token.
    #[test]
    fn accept_writers_is_parsed_once_as_hex() {
        let id = "ab".repeat(32);
        let command = parse(args(&["--accept-writers", &id])).expect("one writers id");
        assert_eq!(
            command.accepted_writers.map(|id| id.to_hex()),
            Some(id.clone())
        );
        assert!(command.accepted_ceiling.is_none());
        assert!(parse(args(&["--accept-writers", &id, "--accept-writers", &id])).is_none());
        assert!(parse(args(&["--accept-writers", "not-hex"])).is_none());
        assert!(parse(args(&["--accept-writers", &"ab".repeat(31)])).is_none());
    }

    fn pending() -> PendingWriters {
        PendingWriters {
            proposed: ClassDeltaId::from_bytes([0xcd; 32]),
            widened: vec![
                WidenedExport {
                    export: "purge".into(),
                    from: WidenedFrom::New,
                },
                WidenedExport {
                    export: "title".into(),
                    from: WidenedFrom::Reader,
                },
            ],
        }
    }

    const WIDENED: &str =
        r#""widened_exports":[{"export":"purge","from":null},{"export":"title","from":"reader"}]"#;

    /// Every receipt that concerns writer acceptance names the transition and each widened
    /// export with its OLD class: a writers refusal, a ceiling refusal with writers pending,
    /// and a published apply.
    #[test]
    fn writer_acceptance_receipts_name_the_transition_and_widened_exports() {
        let delta = "cd".repeat(32);
        let refused = Err(ApplyError::WritersUnaccepted(pending()));
        assert_eq!(
            encode(&apply_receipt(&refused).into_json()),
            format!(
                r#"{{"code":"store.writers_unaccepted","kind":"apply","outcome":"refused",{WIDENED},"writers_delta":"{delta}"}}"#
            ),
        );

        let ceiling = Err(ApplyError::CeilingUnaccepted {
            old: CeilingId::from_bytes([1; 32]),
            proposed: CeilingId::from_bytes([2; 32]),
            added: Vec::new(),
            writers: Some(Box::new(pending())),
        });
        assert_eq!(
            encode(&apply_receipt(&ceiling).into_json()),
            format!(
                r#"{{"added_effects":[],"ceiling":"{}","code":"store.ceiling_unaccepted","kind":"apply","old_ceiling":"{}","outcome":"refused",{WIDENED},"writers_delta":"{delta}"}}"#,
                "02".repeat(32),
                "01".repeat(32),
            ),
        );

        let applied = Ok(marrow_lifecycle::ApplyReceipt {
            instance: marrow_lifecycle::StoreInstanceId::from_bytes([3; 16]),
            old_image: marrow_image::ImageId([4; 32]),
            new_image: marrow_image::ImageId([5; 32]),
            old_ceiling: CeilingId::from_bytes([1; 32]),
            ceiling: CeilingId::from_bytes([1; 32]),
            writers_delta: ClassDeltaId::from_bytes([0xcd; 32]),
            widened: pending().widened,
        });
        assert_eq!(
            encode(&apply_receipt(&applied).into_json()),
            format!(
                r#"{{"ceiling":"{c}","instance":"{}","kind":"apply","new_image":"{}","old_ceiling":"{c}","old_image":"{}","outcome":"applied",{WIDENED},"writers_delta":"{delta}"}}"#,
                "03".repeat(16),
                "05".repeat(32),
                "04".repeat(32),
                c = "01".repeat(32),
            ),
        );
    }

    #[test]
    fn receipt_delivery_failure_retains_the_known_outcome() {
        for outcome in [
            Outcome::Applied,
            Outcome::ActivationUncertain,
            Outcome::MetadataFailed,
            Outcome::Refused,
        ] {
            let report = receipt(outcome);
            for format in [ReportFormat::Text, ReportFormat::Jsonl] {
                for failure in [Failure::WriteAt(0), Failure::Flush] {
                    let mut diagnostic = Vec::new();
                    let error = deliver(&mut Sink::new(failure), &mut diagnostic, &report, format)
                        .expect_err("write or flush fails");
                    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
                    assert!(
                        String::from_utf8(diagnostic)
                            .expect("UTF-8")
                            .lines()
                            .any(|line| line == encode(&report))
                    );
                }
            }
        }
    }
}
