//! The names the project's type declarations are written under, taken once.
//!
//! Six declare-time predicates ask one question of the same three written
//! declaration lists — is this name already written as a type, and as what — and
//! each used to answer it by scanning those lists again. Every scan was linear in
//! the project's declarations and ran once per checked name, and together they
//! were the reason the declare pass had to keep the parsed declarations borrowed
//! across the whole pass rather than only across the loop that reads them.
//!
//! The table below is taken from those lists once, before the first declaration is
//! admitted, so a predicate reads one row instead of re-deciding what the syntax
//! says. It is a project-wide answer, not a per-module one: two modules of one
//! project may not both write a type under the same name.
//!
//! The table borrows the declaration names rather than copying them. That is what
//! makes it structurally impossible for a row to outlive the declarations it
//! describes, and it is why the table takes no allocation per declared name beyond
//! its own index.

use std::collections::BTreeMap;

use marrow_syntax::{EnumDecl, ResourceDecl, StructDecl};

use crate::analysis::FileRef;
use marrow_project::FileIdentity;

/// What a name is already written as.
///
/// The order of the variants is the order a collision is reported in: a name
/// written in more than one form collides with the first form this list reaches,
/// which is the precedence the alias table's three separate scans used to spell
/// by running in this sequence.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DeclaredKind {
    Resource,
    Struct,
    Enum,
}

impl DeclaredKind {
    /// The subject a name-conflict diagnostic names this form as, article
    /// included, so a caller interpolates one fragment instead of choosing an
    /// article per form.
    pub(super) fn subject(self) -> &'static str {
        match self {
            Self::Resource => "a resource",
            Self::Struct => "a struct",
            Self::Enum => "an enum",
        }
    }
}

/// Which written forms one name is declared in.
///
/// A name may be written more than once and in more than one form — that is
/// precisely the state the conflict predicates exist to report — so the row holds
/// the whole set rather than a single winning declaration. A generic `struct` or
/// `enum` is a template rather than a concrete value type, and two of the
/// predicates distinguish the two, so the row keeps them apart.
#[derive(Clone, Copy, Default)]
struct DeclaredForms {
    resource: bool,
    concrete_struct: bool,
    generic_struct: bool,
    concrete_enum: bool,
    generic_enum: bool,
}

impl DeclaredForms {
    fn kind(self) -> Option<DeclaredKind> {
        if self.resource {
            Some(DeclaredKind::Resource)
        } else if self.concrete_struct || self.generic_struct {
            Some(DeclaredKind::Struct)
        } else if self.concrete_enum || self.generic_enum {
            Some(DeclaredKind::Enum)
        } else {
            None
        }
    }
}

/// Every name the project's `resource`, `struct`, and `enum` declarations are
/// written under, with the forms each is written in.
///
/// Deliberately not `Clone`: a copy would carry the borrowed names past the scope
/// that admitted them, and there is one taking point so there is nothing to copy
/// from.
pub(super) struct DeclaredTypeNames<'a> {
    rows: BTreeMap<&'a str, DeclaredForms>,
}

impl<'a> DeclaredTypeNames<'a> {
    /// Take the table from the project's written declarations.
    ///
    /// Every declaration is read, including one a later pass goes on to refuse: the
    /// question these rows answer is what the source *writes*, not what the compiler
    /// admits, and a conflict with a declaration that is itself defective is still a
    /// conflict.
    pub(super) fn take(
        structs: &[(FileRef, FileIdentity, &'a StructDecl)],
        enums: &[(FileRef, FileIdentity, &'a EnumDecl)],
        resources: &[(FileRef, FileIdentity, &'a ResourceDecl)],
    ) -> Self {
        let mut rows: BTreeMap<&'a str, DeclaredForms> = BTreeMap::new();
        for (_, _, decl) in resources {
            rows.entry(decl.name.as_str()).or_default().resource = true;
        }
        for (_, _, decl) in structs {
            let row = rows.entry(decl.name.as_str()).or_default();
            if decl.type_params.is_empty() {
                row.concrete_struct = true;
            } else {
                row.generic_struct = true;
            }
        }
        for (_, _, decl) in enums {
            let row = rows.entry(decl.name.as_str()).or_default();
            if decl.type_params.is_empty() {
                row.concrete_enum = true;
            } else {
                row.generic_enum = true;
            }
        }
        Self { rows }
    }

    fn forms(&self, name: &str) -> DeclaredForms {
        self.rows.get(name).copied().unwrap_or_default()
    }

    /// What `name` is already written as, or nothing.
    pub(super) fn kind(&self, name: &str) -> Option<DeclaredKind> {
        self.forms(name).kind()
    }

    /// Whether `name` is written as any type declaration.
    pub(super) fn declared(&self, name: &str) -> bool {
        self.kind(name).is_some()
    }

    /// Whether `name` is written as a resource.
    pub(super) fn resource(&self, name: &str) -> bool {
        self.forms(name).resource
    }

    /// Whether `name` is written as a declaration that mints a concrete value type
    /// — a resource, or a `struct`/`enum` carrying no type parameters.
    ///
    /// This is the set a template name may not take. A second template of the same
    /// name is not in it: that repeat is decided against the registered templates,
    /// which the declare pass grows as it runs and this table therefore cannot hold.
    pub(super) fn concrete(&self, name: &str) -> bool {
        let forms = self.forms(name);
        forms.resource || forms.concrete_struct || forms.concrete_enum
    }
}
