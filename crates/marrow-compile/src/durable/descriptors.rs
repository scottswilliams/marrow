//! The executable descriptor family: the group, branch, and branch-field descriptors
//! a flat-executable root publishes for the function lowerer.
//!
//! Separate from the durable walk that admits a resource. Admission decides whether a
//! declaration is well formed and completes its identity; these three functions read a
//! root the caller has already proven flat-executable and project it into the shape an
//! operation site is emitted against. They share no state with the walk and no state
//! with each other beyond the declaration order both sides read positionally.

use marrow_image::CanonicalDeclarationPathSelector;
use marrow_syntax::{GroupDecl, ResourceDecl, ResourceMember};

use super::{BranchSites, DurableBranch, DurableBranchField, DurableGroup, DurableGroupLeaf};
use crate::analysis::FileRef;
use crate::types::{ParamEnv, TypeRegistry};

/// The executable root-level group descriptors of a flat-executable root, in declaration
/// order. Each group's materialized record and its scalar/widened leaves come from the
/// registry `GroupInfo` (`groups`), and its canonical declaration path from `paths` — both
/// in the same declaration order, so a group descriptor and its path align by position.
/// Called only when the caller has proven the root flat-executable, so every group is a
/// storable-value-field group.
pub(super) fn build_executable_groups(
    groups: &[crate::types::GroupInfo],
    paths: &[CanonicalDeclarationPathSelector],
) -> Vec<DurableGroup> {
    groups
        .iter()
        .zip(paths)
        .map(|(group, path)| DurableGroup {
            name: group.name.clone(),
            record: group.type_id,
            path: path.clone(),
            fields: group
                .fields
                .iter()
                .map(|leaf| DurableGroupLeaf {
                    name: leaf.name.clone(),
                    ty: leaf.ty,
                    required: leaf.required,
                })
                .collect(),
        })
        .collect()
}

/// The executable branch descriptors of a flat-executable root, in declaration order,
/// recursively. Each branch's materialized record type and its whole-payload, per-field,
/// and nested-branch sites come from `top_branches`, and its simple name, key, field plan,
/// and nested branches from the source resource declaration — all in the same declaration
/// order, so a branch path indexes both the sealed branch tree and this one identically.
/// Called only when the caller has proven the root flat-executable, so every branch is a
/// scalar-field keyed branch (its nested members are scalar fields and simple
/// branches).
pub(super) fn build_executable_branches(
    records: &TypeRegistry,
    at: FileRef,
    resource: &ResourceDecl,
    top_branches: &[BranchSites],
) -> Vec<DurableBranch> {
    build_branches(records, at, &resource.members, top_branches)
}

/// Build the [`DurableBranch`] descriptors for the keyed branches among `members`, zipped
/// positionally against their captured `sites`, recursing into each branch's own members
/// and captured nested-branch sites. The source keyed groups and the captured `BranchSites`
/// are both in declaration order, so the zip pairs each branch with its own sites.
fn build_branches(
    records: &TypeRegistry,
    at: FileRef,
    members: &[ResourceMember],
    sites: &[BranchSites],
) -> Vec<DurableBranch> {
    members
        .iter()
        .filter_map(keyed_branch)
        .zip(sites)
        .map(|(group, sites)| {
            #[expect(
                clippy::expect_used,
                reason = "checker-classified type: key columns admitted to an executable branch were classified as orderable key scalars during checking, so expansion yields a scalar"
            )]
            let key = group
                .keys
                .iter()
                .map(|column| {
                    records
                        .intern(&column.ty, at, ParamEnv::default())
                        .ok()
                        .and_then(|shape| records.shape_scalar(shape))
                        .expect("an executable branch key column is an orderable key scalar")
                })
                .collect();
            let fields = group
                .members
                .iter()
                .filter_map(|member| match member {
                    ResourceMember::Field(field) => Some(field),
                    _ => None,
                })
                .zip(&sites.fields)
                .map(|(field, path)| {
                    #[expect(
                        clippy::expect_used,
                        reason = "checker-classified type: fields admitted to an executable branch were classified as scalars during checking, so expansion yields a scalar"
                    )]
                    let scalar = records
                        .intern(&field.ty, at, ParamEnv::default())
                        .ok()
                        .and_then(|shape| records.shape_scalar(shape))
                        .expect("an executable branch field is a scalar");
                    DurableBranchField {
                        name: field.name.clone(),
                        scalar,
                        required: field.required,
                        path: path.clone(),
                    }
                })
                .collect();
            let branches = build_branches(records, at, &group.members, &sites.branches);
            DurableBranch {
                name: group.name.clone(),
                key,
                record: sites.record,
                path: sites.path.clone(),
                fields,
                branches,
            }
        })
        .collect()
}

/// The keyed group a member is, if it is one. A branch is a group that declares a key
/// tuple; an unkeyed group is a pathing construct and carries no branch descriptor.
fn keyed_branch(member: &ResourceMember) -> Option<&GroupDecl> {
    match member {
        ResourceMember::Group(group) if !group.keys.is_empty() => Some(group),
        _ => None,
    }
}
