//! The key-tuple scalar resolver, shared by root and branch placements.
//!
//! A durable key is a scalar from one closed orderable set, and deciding that for a
//! written column is the same question at both placements — so it has one owner
//! rather than a copy at each. Split from `durable.rs` at that seam when the file
//! reached its line cap.

use super::*;

/// Resolve each key column's scalar in declared tuple order, rejecting a key type
/// outside the closed orderable durable-key set. A singleton placement has no columns
/// and yields an empty vector. Shared by root and branch key tuples.
///
/// The rejection row is returned rather than pushed: both callers refuse a store with
/// it, and a refusal is summarized from the row that reports it in one statement, so
/// the row cannot be spent here and the summary invented separately. It is boxed
/// because a diagnostic is wide next to a key-scalar vector and this path runs once
/// per refused store, never per admitted column.
pub(super) fn resolve_key_scalars(
    file: &FileIdentity,
    at: FileRef,
    keys: &KeyTable<'_>,
    records: &TypeRegistry,
) -> Result<Vec<ScalarType>, KeyScalarRefusal> {
    let span = keys.span();
    let mut scalars = Vec::with_capacity(keys.rows().len());
    for column in keys.rows() {
        // A key column is a scalar spelling or it is not a key — and which of those
        // it is, and why, are separate answers. A column naming a declaration this
        // project refused is steered to that declaration's cause; a crossed budget
        // reaches the reader as the bound it crossed; only the normalization owner
        // failing is a coherence failure.
        let key = match records.classify_scalar(column.ty, at) {
            ScalarClassification::Scalar(scalar) => scalar,
            ScalarClassification::RefusedDeclaration(id) => {
                let summary = records
                    .refusal(id)
                    .map_err(|_| KeyScalarRefusal::Invariant(GenericInvariant::Normalization))?;
                return Err(KeyScalarRefusal::Row(Box::new(declaration_refused(
                    file, span, summary,
                ))));
            }
            ScalarClassification::Crossed(LimitCause::Generation(GenerationKind::MintedUnits)) => {
                return Err(KeyScalarRefusal::CrossedMintedUnits);
            }
            ScalarClassification::Crossed(cause) => {
                return Err(KeyScalarRefusal::Row(Box::new(SourceDiagnostic::at(
                    cause.code(),
                    file,
                    span,
                    "this key type could not be normalized within the compilation's \
                     generation bounds"
                        .to_string(),
                ))));
            }
            ScalarClassification::Invariant(invariant) => {
                return Err(KeyScalarRefusal::Invariant(invariant));
            }
            ScalarClassification::NotAScalar => {
                return Err(KeyScalarRefusal::Row(Box::new(unsupported(
                    file,
                    span,
                    "this key type",
                ))));
            }
        };
        // The closed orderable durable-key scalar set (frozen at C04): int, string,
        // bool, bytes, date, and instant. `duration` is a span, not an identity, so
        // it is not a durable key.
        if !matches!(
            key,
            ScalarType::Int
                | ScalarType::Text
                | ScalarType::Bool
                | ScalarType::Bytes
                | ScalarType::Date
                | ScalarType::Instant
        ) {
            return Err(KeyScalarRefusal::Row(Box::new(SourceDiagnostic::at(
                Code::CheckType.as_str(),
                file,
                span,
                "a durable key column must be an orderable durable-key scalar (int, string, bool, bytes, date, or instant)"
                    .to_string(),
            ))));
        }
        scalars.push(key);
    }
    Ok(scalars)
}

/// Why a key tuple's scalars could not be resolved.
///
/// The two arms report at different boundaries and must not be collapsed: a row is a
/// statement about the program at the tuple's span, while a normalization failure is
/// the compiler running out of room and belongs at the compile-invariant boundary,
/// where it aborts the durable build instead of describing a key type.
pub(super) enum KeyScalarRefusal {
    Row(Box<SourceDiagnostic>),
    Invariant(GenericInvariant),
    /// The column's normalization crossed the minted-units bound. Terminal for the
    /// compilation, so it routes to the owner's seam rather than becoming a row: the
    /// budget already holds the located one.
    CrossedMintedUnits,
}
