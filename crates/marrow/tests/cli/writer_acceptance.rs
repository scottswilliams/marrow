//! An export that gains a write, through the built binaries.
//!
//! A store binds each export's effect class. When an edit makes a reader write, `run
//! --store` refuses the edited program as a contract change and leaves the store as it
//! was. `marrow apply` names the widened export and the acceptance id, and publishes the
//! edit only when that id is passed back. The edited program then runs against the store.

use std::path::Path;

use crate::common::{
    deployment_image, marrow_in, provision_with_runner, stage_toolchain, staged_marrow_in,
    write_project,
};
use marrow_test_support::{Scratch, store_files};

const DECLARATIONS: &str = r#"resource Book {
    required title: string
    loans: int
}

resource Note {
    required text: string
}

store ^books[id: int]: Book
store ^audit[id: int]: Note

pub fn shelve(id: int, title: string) {
    transaction {
        ^books[id] = Book(title: title)
    }
}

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

const TITLE_READS: &str = r#"
pub fn title(id: int): string {
    return ^books[id].title ?? ""
}
"#;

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

const IDS: &str = "marrow ids v0\n\
     machine-written by marrow; do not edit\n\
     id application . 3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a\n\
     id product Book 3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b\n\
     id field Book.title 3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c\n\
     id field Book.loans 3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d\n\
     id product Note 3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e\n\
     id field Note.text 3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f\n\
     id root books 4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a\n\
     id key books.id 4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b\n\
     id root audit 4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c\n\
     id key audit.id 4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d\n\
     high-water 0\n\
     end\n";

#[test]
fn a_reader_that_gains_a_write_needs_an_accepted_apply() {
    let toolchain = stage_toolchain();
    let toolchain = toolchain.path();
    let temp = Scratch::new("writer-acceptance");
    let old = write_project(
        &temp.path().join("old"),
        &format!("{DECLARATIONS}{TITLE_READS}"),
        IDS,
    );
    let new = write_project(
        &temp.path().join("new"),
        &format!("{DECLARATIONS}{TITLE_WRITES}"),
        IDS,
    );
    let store = temp.path().join("store");
    let store_arg = store.to_str().expect("store path");

    let old_image = deployment_image(toolchain, &old);
    let new_image = deployment_image(toolchain, &new);
    provision_with_runner(toolchain, &old_image, &store);
    let run = |project: &Path, args: &[&str]| {
        let mut argv = vec!["run", args[0], "--store", store_arg, "--"];
        argv.extend_from_slice(&args[1..]);
        staged_marrow_in(toolchain, project, &argv)
    };
    run(&old, &["main.shelve", "1", "Dune"]).expect_success("shelve");
    run(&old, &["main.lend", "1"]).expect_success("lend");
    let read = run(&old, &["main.title", "1"]).expect_success("title");
    assert_eq!(read.stdout_text(), "Dune\n");
    let before = store_files(&store);

    // The edited reader now writes: attach refuses it as a contract change.
    let widened = run(&new, &["main.title", "1"]);
    let refusal = widened.stderr_text();
    assert_eq!(widened.code(), Some(1), "{refusal}");
    assert_eq!(
        refusal.split_once(':').map(|(code, _)| code),
        Some("store.contract_changed"),
        "{refusal}"
    );
    assert!(
        store_files(&store) == before,
        "a refused attach changes no store file"
    );

    // Apply without acceptance names the widened export and the id to accept.
    let apply = |extra: &[&str]| {
        let mut argv = vec![
            "apply",
            "--store",
            store_arg,
            "--old-image",
            old_image.to_str().expect("old image"),
            "--new-image",
            new_image.to_str().expect("new image"),
            "--format",
            "jsonl",
        ];
        argv.extend_from_slice(extra);
        staged_marrow_in(toolchain, temp.path(), &argv)
    };
    let refused = apply(&[]);
    assert_eq!(refused.code(), Some(1), "{}", refused.stderr_text());
    let receipt: serde_json::Value =
        serde_json::from_str(&refused.stdout_text()).expect("apply receipt");
    assert_eq!(receipt["outcome"], "refused");
    assert_eq!(receipt["code"], "store.writers_unaccepted");
    assert_eq!(
        receipt["widened_exports"],
        serde_json::json!([{"export": "title", "from": "reader"}]),
    );
    assert!(
        refused.stderr_text().contains("title: reader → writer"),
        "{}",
        refused.stderr_text()
    );
    let accept = receipt["writers_delta"]
        .as_str()
        .expect("the refusal names the acceptance id")
        .to_string();
    assert!(
        store_files(&store) == before,
        "a refused apply changes no store file"
    );

    // Passing the printed id publishes the edit, and the edited program runs.
    let applied = apply(&["--accept-writers", &accept]).expect_success("accepted apply");
    let receipt: serde_json::Value =
        serde_json::from_str(&applied.stdout_text()).expect("apply receipt");
    assert_eq!(receipt["outcome"], "applied");
    assert_eq!(receipt["writers_delta"], accept.as_str());
    let read = run(&new, &["main.title", "1"]).expect_success("title");
    assert_eq!(read.stdout_text(), "Dune\n");
}

/// An acceptance ID that is not 64 lowercase hex digits is a usage error naming its flag,
/// decided before any artifact or store is read.
#[test]
fn a_malformed_acceptance_id_is_a_usage_error_naming_its_flag() {
    let temp = Scratch::new("writer-acceptance-usage");
    let upper = "A".repeat(64);
    let short = "a".repeat(63);
    let long = "a".repeat(65);
    let non_hex = "g".repeat(64);
    for flag in ["--accept-ceiling", "--accept-writers"] {
        for id in [upper.as_str(), &short, &long, &non_hex, ""] {
            let refused = marrow_in(
                temp.path(),
                &[
                    "apply",
                    "--store",
                    "store",
                    "--old-image",
                    "old.image",
                    "--new-image",
                    "new.image",
                    flag,
                    id,
                ],
            );
            let stderr = refused.stderr_text();
            assert_eq!(refused.code(), Some(2), "{flag} {id:?}: {stderr}");
            assert!(
                stderr.starts_with(&format!("`{flag}` must be")),
                "{flag} {id:?}: {stderr}"
            );
        }
    }
    assert!(
        !temp.path().join("store").exists(),
        "a usage error touches no store"
    );
}
