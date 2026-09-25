//! The Marrow diagnostic code registry: the single owner of every dotted error
//! code string, its family, documented meaning, and static classification.
//!
//! A [`Code`] variant is the one place a diagnostic code exists. Every crate that
//! emits a code names the variant and renders the wire string through
//! [`Code::as_str`], so a code string is spelled exactly once in the whole
//! toolchain. The reference page `docs/error-codes.md` is generated from this
//! registry by [`generate`]; a drift test keeps the two byte-identical, so the
//! meaning prose lives here as the single source and the page cannot diverge.

mod docs;
pub use docs::generate;

/// A store lifecycle operation whose final durability was not confirmed.
/// This closed classification never denotes an ordinary pre-write refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreUncertainty {
    Publication,
    Activation,
}

impl StoreUncertainty {
    pub const fn code(self) -> Code {
        match self {
            Self::Publication => Code::StorePublicationUncertain,
            Self::Activation => Code::StoreActivationUncertain,
        }
    }
}

/// The durable state of an invocation that did not complete. This is independent of
/// whether the function returned: a commit can be known to have left the store old or
/// new even though instructions after the commit and the function return never ran. The
/// kernel classifies it, the runner carries it on the wire, and the CLI reports it, all
/// through this one definition and its one spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurableCommitState {
    /// The interrupted commit is proven not to have changed durable state.
    KnownOld,
    /// The interrupted commit is proven to have installed its proposed durable state.
    KnownNew,
    /// The durable state cannot be classified.
    Unknown,
}

impl DurableCommitState {
    /// The wire and report spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KnownOld => "known_old",
            Self::KnownNew => "known_new",
            Self::Unknown => "unknown",
        }
    }

    /// The state spelled by [`Self::as_str`], or `None` for any other text.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "known_old" => Some(Self::KnownOld),
            "known_new" => Some(Self::KnownNew),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// The family a code belongs to, named by the first dotted segment of its string.
/// The family fixes the tooling [`Family::kind`] a code reports.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Family {
    Parse,
    Fmt,
    Cli,
    Check,
    Image,
    Run,
    Value,
    Store,
    Io,
    Config,
    Project,
    Wire,
    Runner,
}

impl Family {
    /// The first dotted segment codes in this family carry.
    pub const fn segment(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Fmt => "fmt",
            Self::Cli => "cli",
            Self::Check => "check",
            Self::Image => "image",
            Self::Run => "run",
            Self::Value => "value",
            Self::Store => "store",
            Self::Io => "io",
            Self::Config => "config",
            Self::Project => "project",
            Self::Wire => "wire",
            Self::Runner => "runner",
        }
    }

    /// The broad `kind` a tooling envelope reports for codes in this family. The
    /// first segment is not always the kind name (`value.*` is `runtime`), so the
    /// mapping is explicit.
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Check => "check",
            Self::Image => "artifact",
            Self::Run => "runtime",
            Self::Value => "runtime",
            Self::Store => "storage",
            Self::Io => "io",
            Self::Fmt | Self::Cli | Self::Config | Self::Project | Self::Wire | Self::Runner => {
                "tooling"
            }
        }
    }
}

/// Whether a code is emitted by the current build, and how it reaches a user. An
/// `Active` code is emitted and has a public product surface: a CLI or tooling
/// path an ordinary Marrow user can reach. An `Internal` code is emitted only by
/// an implementation-maintainer surface or as a defense-in-depth fail-closed
/// guard over an invariant the surrounding layers already close. The reference
/// renders internal codes separately from ordinary user-facing diagnostics.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lifecycle {
    Active,
    Internal,
}

macro_rules! codes {
    ($($variant:ident => $string:expr, $family:ident, $life:ident, $meaning:expr);* $(;)?) => {
        /// A diagnostic code: the single typed identity for one dotted error-code
        /// string. Construct the wire string with [`Code::as_str`].
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
        pub enum Code {
            $($variant),*
        }

        impl Code {
            /// Every registered code, in `docs/error-codes.md` order.
            pub const ALL: &'static [Code] = &[$(Code::$variant),*];

            /// The canonical dotted string, spelled once here for the whole toolchain.
            pub const fn as_str(self) -> &'static str {
                match self { $(Code::$variant => $string),* }
            }

            /// The family this code belongs to.
            pub const fn family(self) -> Family {
                match self { $(Code::$variant => Family::$family),* }
            }

            /// Whether the current build emits this code or reserves it.
            pub const fn lifecycle(self) -> Lifecycle {
                match self { $(Code::$variant => Lifecycle::$life),* }
            }

            /// The documented meaning, the single source of the code's reference prose.
            pub const fn meaning(self) -> &'static str {
                match self { $(Code::$variant => $meaning),* }
            }

            /// The registered code for a wire string, if any.
            pub fn from_code(string: &str) -> Option<Code> {
                match string { $($string => Some(Code::$variant),)* _ => None }
            }
        }
    };
}

codes! {
    ParseSyntax => r#"parse.syntax"#, Parse, Active, r#"The source is not well-formed Marrow: a bad token, a missing piece of a declaration, or an unexpected construct. The only `parse.*` code; the message says what was expected."#;
    FmtCommentLoss => r#"fmt.comment_loss"#, Fmt, Active, r#"`marrow fmt` would drop a comment while rewriting the file, so it writes nothing."#;
    FmtDiagnosticLimit => r#"fmt.diagnostic_limit"#, Fmt, Active, r#"`marrow fmt` needs a complete parse, and the file produced more parse diagnostics than the collector keeps (4096 diagnostics or 1 MiB of text), so it writes nothing. Fix the parse errors, then format."#;
    CliCompilerInvariant => r#"cli.compiler_invariant"#, Cli, Internal, r#"The compiler detected an internal state inconsistency and failed closed without producing a program image or source diagnostic."#;
    CliCompilerResourceLimit => r#"cli.compiler_resource_limit"#, Cli, Active, r#"Compilation crossed a fixed bound that no single construct is at fault for: an aggregate count across the whole program, or the image byte ceiling. No image is produced and the outcome carries no source location. When the image byte ceiling is crossed, checking stops at that bound, so other diagnostics the program carries are not reported until it fits. A bound one construct crosses is `check.resource_limit` at that construct."#;
    CliInterfaceUnbuildable => r#"cli.interface_unbuildable"#, Cli, Active, r#"An export's signature cannot be projected onto the wire: it expands past the fixed interface budget, which a recursive type always does, or it names a type the image does not declare. `marrow client typescript`, whose message names the export, and a storeless runner refuse the whole program ([type projection](tools/typescript-client.md#type-projection))."#;
    CliDurableUnsupported => r#"cli.durable_unsupported"#, Cli, Active, r#"`marrow run` resolved an export that reads or writes durable data, and no store was given. `marrow` itself opens no store; the companion runner does. Run the export against a provisioned store: `marrow run <export> --store <dir>`. A storeless export is unaffected. `marrow import` and `marrow doctor` report it for a program that declares no durable path the store executes."#;
    CliInstallationDamaged => r#"cli.installation_damaged"#, Cli, Active, r#"`marrow run --store` could not use the companion runner: the release manifest beside the toolchain is missing or malformed, names another release, or the runner binary is absent or does not match its recorded identity. The store is untouched. Reinstall the toolchain."#;
    CliCeilingUnaccepted => r#"cli.ceiling_unaccepted"#, Cli, Active, r#"`marrow image` writes an image only when `--accept-ceiling <id>` names the image's own deployment ceiling. The argument was absent or named a different id, so no image was written. The message prints the id to accept."#;
    CliArgumentLimit => r#"cli.argument_limit"#, Cli, Active, r#"A `marrow run` argument's text is longer than the 65,536-byte text bound listed under [execution limits](language/execution-limits.md). The terminal admits arguments against that bound before it decodes them, so a storeless run and a `--store` run refuse the same argument alike and nothing runs. The bound counts the argument's canonical text: UTF-8 bytes for a `string`, and the `0x`-prefixed hexadecimal spelling for `bytes`."#;
    CheckNestingLimit => r#"check.nesting_limit"#, Check, Active, r#"Source nests expressions or blocks deeper than the parser limit (256). Reported at the offending span. The limit is listed under [execution limits](language/execution-limits.md)."#;
    CheckUnsupported => r#"check.unsupported"#, Check, Active, r#"The construct is well-formed Marrow that this compiler does not implement today. Reported at the construct's span. [Status](status.md) lists what is available."#;
    CheckType => r#"check.type"#, Check, Active, r#"An expression or declaration is not well-typed: a return value of the wrong type, an operator applied to the wrong operand type, a name that is not in scope, or a value used where another type is required."#;
    CheckNameConflict => r#"check.name_conflict"#, Check, Active, r#"Two declarations share a name in one scope: two functions in one module, two declarations with one identifier, or a member, parameter, type parameter, or key column declared twice in one layer. The message names the owner and the repeated name."#;
    CheckModulePath => r#"check.module_path"#, Check, Active, r#"A file's `module` header does not match the name derived from its path under `src`. `src/shelf/books.mw` declares `module shelf::books`; the message names the expected path."#;
    CheckImport => r#"check.import"#, Check, Active, r#"A `use` import names a module the project does not contain, or two imports in one module bind the same final segment. The message names the import."#;
    CheckVisibility => r#"check.visibility"#, Check, Active, r#"A call from one module names a function in another module that is not `pub`. A function without `pub` is callable only within its own module; mark it `pub` to call it from elsewhere."#;
    CheckRecursion => r#"check.recursion"#, Check, Active, r#"A definition is part of a cycle: a function that calls itself directly or through other functions, a type alias that expands to itself, or a struct or enum that contains itself other than inside a `List` or `Map` ([recursive types](language/types-and-values.md#recursive-types)). The message names the cycle."#;
    CheckRequiresTransaction => r#"check.requires_transaction"#, Check, Active, r#"A durable write, replacement, delete, or mutating helper call has no ambient transaction. A mutating export opens a `transaction` block around its writes; a helper joins its caller's block. Reported at the write or call. In an export, wrap the work in a `transaction` block. A test instead calls an export that owns the transaction."#;
    CheckRequiresPresence => r#"check.requires_presence"#, Check, Active, r#"A field or group write has no live entry-presence proof, or a required field/group-leaf read uses a proof invalidated within its lexical scope. Direct untested reads remain optional. Bind an entry with `ref m = ^root[key] else { return }`, handling absence with a diverging block. A proof ends at lexical exit, at an entry erase in its exact family, or at a call that erases that family. A protected use inside a loop entered after the proof also requires the proof to survive the repeating region. Bind a fresh reference or recheck presence after invalidation. To create an entry, assign the whole record to a direct path. See [entry references](language/durable-data.md#entry-references)."#;
    CheckTransactionOwnerCalled => r#"check.transaction_owner_called"#, Check, Active, r#"A function calls an export that owns a `transaction` block. An owner's block begins and commits in its own frame and does not nest inside a caller's. Only a `test` body drives an owner, one transaction per call. Move the durable work into a helper without a block and call it inside the export's own block."#;
    CheckTransactionEmpty => r#"check.transaction_empty"#, Check, Active, r#"A `transaction` block performs no durable operation, directly or through a call. Such a block commits nothing. Remove it, or move the durable work inside it."#;
    CheckTransactionReopened => r#"check.transaction_reopened"#, Check, Active, r#"A mutating export begins its `transaction` region more than once on some path: a second block after the first, a block inside another, or a block in a loop body that a later iteration begins again. An export begins its region at most once on any path and commits on every normal exit after begin. Combine the durable work into one block, or move the loop inside the block."#;
    CheckTransactionUncommitted => r#"check.transaction_uncommitted"#, Check, Active, r#"A path leaves its `transaction` block without committing: a `break` or `continue` that jumps out of the block, or a return while the region is still open. Every normal exit from an entered region commits its staged writes after evaluating the exit value and before returning; a loop that exits early belongs inside the block."#;
    CheckTransactionConditional => r#"check.transaction_conditional"#, Check, Active, r#"A `transaction` block runs on some paths through a mutating export and not on others that meet them later, such as a block in one arm of an `if` or `match` whose arm continues past it. Paths that meet agree on whether the export's block has run. Return before the block when its work does not apply, or end the arm with `return` after the block. Reported at the block."#;
    CheckDurableAfterCommit => r#"check.durable_after_commit"#, Check, Active, r#"A durable read follows the commit of a `transaction` block on some path, directly or through a call. Move the read inside the block, or capture the value into a local before the block closes and return the local. A write or mutating call after the commit has no transaction and is `check.requires_transaction`."#;
    CheckTransactionMisplaced => r#"check.transaction_misplaced"#, Check, Active, r#"A `transaction` block appears in a function that is not an export of this compilation: a helper that is not `pub`, a `test` body, or a dependency's `pub fn`, which takes no export slot in the consuming project. Only an export owns a block. Move the block to the export that owns the durable work, or offer that work as a helper the owning export calls inside its own block."#;
    CheckAssertOutsideTest => r#"check.assert_outside_test"#, Check, Active, r#"An `assert` statement appears outside a `test` body. Move it into a test, or use `unreachable("...")` for an invariant inside a function."#;
    CheckTestDurableOperation => r#"check.test_durable_operation"#, Check, Active, r#"A `test` body performs a durable operation directly. Tests use ordinary values and calls. Read durable data through an ordinary function and mutate it through an export that owns a `transaction` block. Each call uses its own invocation session; a test supplies no ambient transaction."#;
    CheckMatchNonexhaustive => r#"check.match_nonexhaustive"#, Check, Active, r#"A `match` over an enum does not cover every member. A `match` has exactly one arm per member and no wildcard arm. The message names the missing members."#;
    CheckMatchArm => r#"check.match_arm"#, Check, Active, r#"A `match` arm names a member the enum does not declare, repeats a member another arm covers, or binds the wrong number of payload names; or the value matched is not an enum. The message names the arm."#;
    CheckInstantiationLimit => r#"check.instantiation_limit"#, Check, Active, r#"Instantiating the program's generic functions and types needs more distinct instances, or deeper type nesting, than the fixed limit. A generic function that calls itself, or a generic type that nests inside itself, over an ever-growing type reaches it."#;
    CheckResourceLimit => r#"check.resource_limit"#, Check, Active, r#"One construct crosses a fixed bound of the program image: a declaration too wide, a stored value or member tree too deep, a key tuple or index too long, or a function body or string too large. Reported at the construct; the bounds are listed under [execution limits](language/execution-limits.md). An aggregate exhaustion with no single construct at fault is `cli.compiler_resource_limit`."#;
    CheckDurableIdentity => r#"check.durable_identity"#, Check, Active, r#"A durable declaration has no identity in `.marrow/ids`: the store root, a key component, the stored resource, one of its fields, or the application itself has no entry there, or names a retired one. The message names the kind and path; `marrow check` reports one diagnostic per store root naming each missing declaration. A storeless `marrow run` or `marrow test` mints missing identities into `.marrow/ids`; commit that file. A retired path stays refused. The file is machine-written."#;
    ImageEnvelope => r#"image.envelope"#, Image, Active, r#"A program image failed envelope verification (phase 1): a bad magic or version, a digest that does not match the bytes, a malformed or misordered section, a length past the input, or trailing bytes. Nothing else is read."#;
    ImageTable => r#"image.table"#, Image, Active, r#"A program image failed table verification (phase 2): the string, type, durable, constant, function, export, or span table breaks its grammar with a duplicate or unsorted entry, an out-of-range index, a bad type tag or flag, or a durable operation that does not resolve against the declared roots."#;
    ImageFunction => r#"image.function"#, Image, Active, r#"A program image failed function verification (phase 3): bytecode that does not decode to instruction boundaries, a jump that leaves the function or targets a non-boundary, an unreachable instruction, a path that falls off the end, an operand stack that disagrees at a merge or return, a local read before it is set, or a broken per-opcode rule."#;
    ImageClosure => r#"image.closure"#, Image, Active, r#"A program image failed call and effect closure (phase 4): the call graph contains a cycle, or a recorded call or effect does not close consistently across the functions."#;
    ImageFlow => r#"image.flow"#, Image, Active, r#"A program image failed transaction-flow verification (phase 5): a transaction begun outside an export, a write outside the export's one owned block, a block not opened once and closed on every path, or a read-only export that writes. These are the rules `check.transaction_*` reports at source."#;
    ImageTestEntry => r#"image.test_entry"#, Image, Active, r#"A program image failed test-entry verification: the test-entry table is malformed, an `assert` sits in a function that is not a test, a test entry is an export, takes parameters, returns a value, or is called by another function, or a test body performs a durable operation directly or calls a mutating function without its own transaction."#;
    RunOverflow => r#"run.overflow"#, Run, Active, r#"A checked integer operation overflowed 64 bits: an add, subtract, multiply, or negate, or the `i64::MIN / -1` division and `i64::MIN % -1` remainder."#;
    RunDivideByZero => r#"run.divide_by_zero"#, Run, Active, r#"A division or remainder had a zero divisor."#;
    RunTextLimit => r#"run.text_limit"#, Run, Active, r#"A text concatenation, join, or conversion would exceed the 64 KiB result bound."#;
    RunUnreachable => r#"run.unreachable"#, Run, Active, r#"The program reached an `unreachable("...")` statement. The text records the invariant the author believed held."#;
    RunTodo => r#"run.todo"#, Run, Active, r#"The program reached a `todo("...")` statement. The text names the deferred work."#;
    RunAssert => r#"run.assert"#, Run, Active, r#"A `test`'s `assert` condition was false, so the test fails. Only a test body produces this fault."#;
    RunCallDepth => r#"run.call_depth"#, Run, Active, r#"The call chain grew deeper than the fixed limit (64). A function cannot call itself, directly or through other functions, so this guards a very deep chain of distinct calls."#;
    RunBudget => r#"run.budget"#, Run, Active, r#"The invocation exhausted its fixed instruction budget (2^26 instructions), which is shared across the whole call tree. A loop that never terminates faults here."#;
    RunAuthority => r#"run.authority"#, Run, Active, r#"An export's durable demand is not covered by the store's ceiling intersected with the invocation grant, so the call is denied before the first store access. Demand never grants access; it is only checked against it."#;
    RunUniqueIndex => r#"run.unique_index"#, Run, Active, r#"A write would place two entries whose indexed values are equal but whose identities differ into one `unique` index. The whole transaction rolls back and the store is unchanged."#;
    RunCommit => r#"run.commit"#, Run, Active, r#"A commit did not complete. A confirmed abort leaves durable state unchanged (`known_old`). An indeterminate result is classified after the store is reopened and audited as `known_old`, `known_new`, or `unknown`. The invocation returns no value and is never retried. Reported at the block's span."#;
    RunOutcomeUnknown => r#"run.outcome_unknown"#, Run, Active, r#"A call was dispatched to the runner, but the caller could not accept one exact valid reply: a socket-read failure, a malformed frame, a mismatched turn, an unsolicited message, or a reply that did not decode. The call may have run, wholly or partly, and is never retried. Run a read-only export to observe durable state before acting again."#;
    RunRange => r#"run.range"#, Run, Active, r#"A value outside a nominal type's declared interval reached a construction or arithmetic result: `Age(n)` or a `supports` operation produced an int the type's `in` range does not admit. `Age.checked(n)` tests the range without faulting."#;
    RunCorruption => r#"run.corruption"#, Run, Active, r#"A verified program found the store or the image inconsistent and stopped: a field leaf with no entry marker, a cell that does not decode as its type, a stored schema that does not match the image, a positional collection read past the collection's length, or a write that would leave a present entry incomplete — an entry or group value missing a required field, or an erase of a required field or of a group holding a required leaf. The compiler proves every write complete and every positional read in bounds, so the last cases guard a hand-built or corrupted image."#;
    RunEnumVariant => r#"run.enum_variant"#, Run, Internal, r#"A bytecode enum-payload read named a member the value did not select. The compiler dispatches on the tag before reading a payload, so a compiled program does not reach this; it guards a hand-built or corrupted image."#;
    RunCollectionLimit => r#"run.collection_limit"#, Run, Active, r#"A `List` append or `Map` insert would grow a collection past 65,536 elements or 1 MiB."#;
    RunTemporalOverflow => r#"run.temporal_overflow"#, Run, Active, r#"A temporal operation left its supported domain: `addDays` or an `instant` plus or minus a `duration` left the years 0001-9999, or a `duration` sum overflowed the signed nanosecond range. Every temporal value shares this envelope, so an out-of-range value never reaches a stored value or key."#;
    ValueRange => r#"value.range"#, Value, Active, r#"A durable value cannot be represented by the store codec: at a durable write, a composite field's individually bounded scalar leaves exceed the dynamic 1 MiB aggregate encoded-value limit. Encoding completes before any store write, so the rejected write has no store effect. The same code closes codec range arms, such as a date outside 0001-9999, that checked source cannot produce."#;
    StoreIo => r#"store.io"#, Store, Active, r#"An I/O operation on a store failed."#;
    StorePublicationUncertain => r#"store.publication_uncertain"#, Store, Active, r#"A complete store or backup file was published, but its destination mapping or parent-directory synchronization could not be confirmed. Preserve the destination; publication durability is unconfirmed."#;
    StoreRestoreCommit => r#"store.restore_commit"#, Store, Active, r#"A private restore batch aborted or has an indeterminate completion. The reported batch_outcome distinguishes them. Earlier confirmed batches may remain in the unpublished stage. Head is not installed, ordinary admission and explicit recovery refuse the stage, and the restore does not retry the batch. Preserve the reported stage."#;
    StoreActivationUncertain => r#"store.activation_uncertain"#, Store, Active, r#"A lifecycle activation did not receive its final durability acknowledgment. Preserve the store and inspect its current state through explicit recovery; this is not permission to replay the operation."#;
    StoreActivationRequired => r#"store.activation_required"#, Store, Active, r#"A pending lifecycle transition or legacy envelope requires explicit validated activation. Ordinary service is refused before engine opening."#;
    StorePermissionDenied => r#"store.permission_denied"#, Store, Active, r#"The process lacks read/write access to the store directory or file. The message names the store path; grant access to that directory, then retry."#;
    StoreLocked => r#"store.locked"#, Store, Active, r#"The store file is held open by another process (a writer or a read-only inspection). Close the other process, then retry."#;
    StoreFormatVersion => r#"store.format_version"#, Store, Active, r#"The store records a format version this build does not support."#;
    StoreCorruption => r#"store.corruption"#, Store, Active, r#"The store file or one of its cells is corrupt and could not be opened or decoded, including a truncated or torn store body."#;
    StoreRecoveryRequired => r#"store.recovery_required"#, Store, Active, r#"The store was left unclean by an interrupted shutdown, and a read-only open cannot repair it. A writing open recovers it; recovery replays no Marrow code and retries no invocation. If recovery cannot produce an openable store, the open reports `store.corruption`."#;
    StoreLimit => r#"store.limit"#, Store, Active, r#"A fixed bound of the store's representation is exhausted: a framing length or count that does not fit its field, an entry, problem, or index count that overflowed, or an exhausted commit-witness generation."#;
    StoreCursor => r#"store.cursor"#, Store, Active, r#"A traversal cursor does not belong to the traversal being resumed."#;
    StoreTransaction => r#"store.transaction"#, Store, Active, r#"A transaction or snapshot operation was requested in an invalid store state."#;
    StoreReadOnly => r#"store.read_only"#, Store, Active, r#"A write was requested through a read-only store handle."#;
    StoreContractChanged => r#"store.contract_changed"#, Store, Active, r#"The supplied image does not match the binding required by this operation. Ordinary attachment refuses a changed durable contract, a changed set of exports, or an export whose effect class changed between reader and writer; explicit apply requires the exact OLD binding, and recovery requires the image named by the actual stored Head. On a store whose binding an earlier toolchain recorded without effect classes, every code edit refuses until one `marrow apply` names the store's active program as OLD. This refusal does not change the binding or establish store integrity or service readiness. [Changing the program](operations/README.md#changing-the-program) describes the outcomes."#;
    StoreApplyUnsupported => r#"store.apply_unsupported"#, Store, Active, r#"Explicit apply publishes a new program only when every old durable representation is unchanged and the only additions are sparse scalar fields. The refusal's `reason` names the first change outside that scope; [`marrow apply`](tools/cli.md#marrow-apply) lists the reasons. Stored values are never converted. No store metadata was published."#;
    StoreCeilingUnaccepted => r#"store.ceiling_unaccepted"#, Store, Active, r#"Explicit apply requires acceptance of the exact union of the store's standing ceiling and the new image's demand when that union expands authority. A supplied identity must match even without expansion. When writer widenings also need acceptance, the refusal names them too. No store metadata was published."#;
    StoreWritersUnaccepted => r#"store.writers_unaccepted"#, Store, Active, r#"Explicit apply requires acceptance of the exact export-class transition when the new program lets an export write that could not before: a reader that became a writer, or a new writer export. The refusal names each such export and the transition's identity. A supplied identity must match even when nothing widened. No store metadata was published."#;
    StoreProvisionUnapproved => r#"store.provision_unapproved"#, Store, Internal, r#"Provisioning was refused because the presented approval was accepted for a different program image or destination spelling. The runner's `provision` command and `marrow import` accept the report they build for the same image and destination, so they do not reach this; it fails closed before any store is written. An approval records consent and does not authenticate."#;
    StoreDemandExceedsCeiling => r#"store.demand_exceeds_ceiling"#, Store, Active, r#"The program image's durable demand exceeds the store's standing ceiling. The message names, for each path beyond the ceiling, the export, the effect (read, write, presence, delete, or iterate), and the path. No store call is made and the store is intact. Expand the store's accepted ceiling to cover the named demand before running the new program."#;
    StoreImageNotActive => r#"store.image_not_active"#, Store, Active, r#"The program is a code edit of the store's active program that keeps its exports and their effect classes, and the requested operation does not rebind. Import, doctor, recovery and backup require the active program. Present that program and retry. A deliberate code update through `marrow run --store` is a separate operation. The store is intact."#;
    StoreAuditUndecodable => r#"store.audit_undecodable"#, Store, Active, r#"`marrow doctor` found a cell whose key or value does not decode under the store's layout or the declared shape of its field. The finding names the field or, for a key the layout cannot place, the raw cell."#;
    StoreAuditOutsideSchema => r#"store.audit_outside_schema"#, Store, Active, r#"`marrow doctor` found a well-formed cell that belongs to no declared root, field, group, branch, or index of the active program. The finding names an undeclared index by its identity when possible, or the raw cell."#;
    StoreAuditRequiredMissing => r#"store.audit_required_missing"#, Store, Active, r#"`marrow doctor` found a present entry without one of its required fields. The finding names the entry and the field."#;
    StoreAuditOrphanLeaf => r#"store.audit_orphan_leaf"#, Store, Active, r#"`marrow doctor` found a field or group leaf stored under an entry that has no presence marker. The finding names the entry; a read of it faults `run.corruption`."#;
    StoreAuditMarkerInvalid => r#"store.audit_marker_invalid"#, Store, Active, r#"`marrow doctor` found an entry marker whose stored value is not the presence record. The finding names the entry."#;
    StoreAuditIndexOrphan => r#"store.audit_index_orphan"#, Store, Active, r#"`marrow doctor` found an index cell whose source entry does not exist. The finding names the index by its ledger identity and the projected values."#;
    StoreAuditIndexStale => r#"store.audit_index_stale"#, Store, Active, r#"`marrow doctor` found an index cell whose projected values disagree with the source entry it names. The finding names the index and the projected values."#;
    StoreAuditIndexMissing => r#"store.audit_index_missing"#, Store, Active, r#"`marrow doctor` found a present entry with complete projected values but no corresponding index cell naming it: the cell is absent or names another entry. The finding names the index and the expected projected values."#;
    StoreAuditWitnessInvalid => r#"store.audit_witness_invalid"#, Store, Active, r#"`marrow doctor` found the store's commit witness cell holding bytes no witness encoding this build reads. The next transaction against the store would refuse with `store.corruption`."#;
    IoRead => r#"io.read"#, Io, Active, r#"An operational read failed, such as reading a project source file, `marrow.toml`, the entropy source for a `marrow run` identity mint, a runner launch artifact, or a runner protocol frame."#;
    IoThread => r#"io.thread"#, Io, Active, r#"The CLI could not spawn the worker thread it uses for parsing, checking, and running."#;
    IoWrite => r#"io.write"#, Io, Active, r#"An operational write failed, such as creating an initialized project file, publishing a generated client or identity artifact, writing command output, or writing a runner protocol frame."#;
    ConfigInvalid => r#"config.invalid"#, Config, Active, r#"The project manifest `marrow.toml` is malformed TOML, declares an unknown key, or declares no supported `edition`; a command argument is not valid UTF-8; or `marrow init` targets a directory that already exists. A malformed manifest reports its line and column."#;
    ProjectSourcePath => r#"project.source_path"#, Project, Active, r#"A source file path is not a valid module identity: it is absolute, escapes `src` with `..`, is not a canonical forward-slash path, contains a NUL or control character, lives outside `src`, is not a `.mw` file with a non-empty name, or exceeds 4096 bytes. A project whose `src` is a symlink reports this before discovery."#;
    ProjectModuleCollision => r#"project.module_collision"#, Project, Active, r#"Two source files collide on module identity: they derive the same module name, or their paths differ only in case and would name the same file on a case-insensitive filesystem. The message names both files."#;
    ProjectCaptureLimit => r#"project.capture_limit"#, Project, Active, r#"A project capture exceeded a fixed bound: too many source files, one source file too large, or the source files together too large."#;
    ProjectDependencyAlias => r#"project.dependency_alias"#, Project, Active, r#"A `[dependencies]` alias cannot name a dependency: it is not an identifier (a letter or `_` followed by letters, digits, or `_`), it is longer than 64 bytes, or it collides with the first segment of a module the root project already declares. The consumer chooses the alias; the dependency's directory name and its own manifest supply none."#;
    ProjectDependencyPath => r#"project.dependency_path"#, Project, Active, r#"A `[dependencies]` path does not name a usable local project: it is absolute, not a canonical relative path, or longer than 4096 bytes; it is absent, is not a directory, or holds no `marrow.toml`; it reaches through a symbolic link; it names the consuming project itself; or it declares `[dependencies]` of its own, which this build does not admit."#;
    ProjectIdsCorrupt => r#"project.ids_corrupt"#, Project, Active, r#"`.marrow/ids` is corrupt and is rejected whole: unresolved Git conflict markers, a malformed or duplicate line, two lines claiming one `(kind, path)` or one id (a double mint on parallel branches), a retired id reissued, an inconsistent retirement high-water, a truncated file missing its end marker, or a size past the fixed bound. Restore the file from version control."#;
    ProjectIdsMint => r#"project.ids_mint"#, Project, Active, r#"A storeless `marrow run` or `marrow test` could not mint missing identities: an anchor was invalid, duplicated, live, or retired; the ledger would exceed its fixed size; or a candidate id collided. `.marrow/ids` is unchanged. Fix the source or the ledger state, then run again; a collision may pass on another attempt."#;
    ProjectIdsLocation => r#"project.ids_location"#, Project, Active, r#"The identity ledger was found at the retired path `marrow.ids`. Its home is `.marrow/ids`: move it with `git mv marrow.ids .marrow/ids` and commit the move. When both exist, keep `.marrow/ids` and delete the root file; a project has exactly one ledger."#;
    ProjectIdsPublicationPending => r#"project.ids_publication_pending"#, Project, Active, r#"A `.marrow/ids` publication marker is live, so no command reads the ledger. `.marrow/ids.pending` means a publication was interrupted; `marrow run` settles it before it reads the project. A stray `.marrow/ids.pending.create` is not settled automatically: delete it and `.marrow/ids.publish.stage`, then run again."#;
    WireFrameTooLarge => r#"wire.frame_too_large"#, Wire, Active, r#"A frame declared a payload longer than the maximum frame size. It is rejected before its body is read."#;
    WireDepthLimit => r#"wire.depth_limit"#, Wire, Active, r#"A message's JSON nests deeper than the maximum depth. Decoding stops before the structure is built."#;
    WireStringLimit => r#"wire.string_limit"#, Wire, Active, r#"A message's JSON contains a string longer than the maximum string size."#;
    WireUnsupportedVersion => r#"wire.unsupported_version"#, Wire, Active, r#"A frame carried a protocol version this build does not speak. The runner and the generated client are a matched release pair."#;
    WireMalformed => r#"wire.malformed"#, Wire, Active, r#"A frame body is not a well-formed message: not valid JSON, a fractional or exponent number, an unknown message kind, a missing or mistyped field, or trailing bytes."#;
    WireNoncanonical => r#"wire.noncanonical"#, Wire, Active, r#"A frame body is valid JSON but not canonical: insignificant whitespace, unsorted or duplicate keys, a non-minimal number, or a non-canonical escape. A message has exactly one byte spelling."#;
    RunnerHandshake => r#"runner.handshake"#, Runner, Active, r#"A connection failed the handshake: the peer did not present the launch nonce, spoke an unsupported version, or sent a malformed hello. No session is established."#;
    RunnerUnknownExport => r#"runner.unknown_export"#, Runner, Active, r#"A request named an export the served image does not carry. Nothing runs."#;
    RunnerArgMismatch => r#"runner.arg_mismatch"#, Runner, Active, r#"A request's arguments do not match the export's signature: the count differs, or a value does not decode as the parameter type. Nothing runs."#;
    RunnerDurableUnsupported => r#"runner.durable_unsupported"#, Runner, Active, r#"A request named a durable export the runner cannot serve: the storeless serve mode has no store, or the program's durable shape is one the runner does not execute today. A storeless export, and a durable export over a provisioned store, are unaffected."#;
    RunnerReplyEncode => r#"runner.reply_encode"#, Runner, Internal, r#"A served export's return value failed to encode for the wire. Interface build excludes an export whose return shape is not transferable, so a served program does not reach this; the request fails closed."#;
    RunnerSpawn => r#"runner.spawn"#, Runner, Active, r#"The `marrow` process could not start the companion runner. The store is untouched."#;
    RunnerTerminated => r#"runner.terminated"#, Runner, Active, r#"The companion runner was terminated by a signal before it reported, so the command has no result of its own. Whatever the interrupted operation had already committed stands; `marrow doctor` reports the store's actual state."#;
}

impl Code {
    /// The tooling `kind` for this code, derived from its family.
    pub const fn kind(self) -> &'static str {
        self.family().kind()
    }
}

/// The tooling `kind` for any dotted code string, including ones the registry
/// does not name (reserved look-alikes or codes minted outside the toolchain).
/// A registered code resolves through its typed family; an unknown string falls
/// back to first-segment classification so the mapping stays total. Generic
/// string consumers, such as the language server, call this.
pub fn kind_for_code(code: &str) -> &'static str {
    if let Some(code) = Code::from_code(code) {
        return code.kind();
    }
    match code.split('.').next().unwrap_or("") {
        "parse" => "parse",
        "check" => "check",
        "image" => "artifact",
        "run" => "runtime",
        "value" => "runtime",
        "store" => "storage",
        "io" => "io",
        _ => "tooling",
    }
}

#[cfg(test)]
mod tests {
    use super::Family;
    use super::{Code, Lifecycle, kind_for_code};

    #[test]
    fn strings_are_unique_and_round_trip() {
        let mut seen = std::collections::BTreeSet::new();
        for &code in Code::ALL {
            assert!(
                seen.insert(code.as_str()),
                "duplicate code string {}",
                code.as_str()
            );
            assert_eq!(Code::from_code(code.as_str()), Some(code));
        }
    }

    #[test]
    fn string_starts_with_family_segment() {
        for &code in Code::ALL {
            let prefix = format!("{}.", code.family().segment());
            assert!(
                code.as_str().starts_with(&prefix),
                "code {} does not start with family segment {}",
                code.as_str(),
                code.family().segment()
            );
        }
    }

    #[test]
    fn kind_for_code_matches_family() {
        for &code in Code::ALL {
            assert_eq!(kind_for_code(code.as_str()), code.kind());
        }
        assert_eq!(kind_for_code("unknown.family"), "tooling");
        assert_eq!(kind_for_code("value.range"), "runtime");
    }

    #[test]
    fn retained_runtime_codes_describe_their_actual_source_channels() {
        let value_range = Code::ValueRange.meaning();
        assert!(
            value_range.contains("1 MiB") && value_range.contains("aggregate"),
            "value.range must document the source-reachable aggregate durable-value bound"
        );
        assert!(
            !value_range.contains("no ordinary checked program reaches"),
            "value.range is reachable through an ordinary checked durable write"
        );

        for code in [Code::IoRead, Code::IoWrite] {
            let meaning = code.meaning();
            assert!(
                !meaning.contains("std::io") && !meaning.contains("catchable"),
                "{} is an operational tooling code, not a source Error channel",
                code.as_str()
            );
        }
    }

    /// Every registered code renders into the generated reference, in the section
    /// its lifecycle names. Without this, a variant added to the table but dropped
    /// from the generator's layout would vanish from the page while the byte-exact
    /// drift gate stayed green.
    #[test]
    fn generated_reference_covers_every_code_in_its_section() {
        let generated = crate::generate();
        let (active_part, internal_part) = generated
            .split_once(crate::docs::INTERNAL_HEADING)
            .expect("generated reference has the internal-codes section");
        for &code in Code::ALL {
            let row_prefix = format!("| `{}` |", code.as_str());
            let (section, name) = match code.lifecycle() {
                Lifecycle::Active => (active_part, "active"),
                Lifecycle::Internal => (internal_part, "internal"),
            };
            assert!(
                section.contains(&row_prefix),
                "{} is missing from the {name} section of the generated reference",
                code.as_str()
            );
        }
    }

    #[test]
    fn compiler_invariant_is_one_internal_cli_error() {
        let code = Code::CliCompilerInvariant;
        assert_eq!(code.as_str(), "cli.compiler_invariant");
        assert_eq!(code.family(), Family::Cli);
        assert_eq!(code.lifecycle(), Lifecycle::Internal);
        assert_eq!(
            code.meaning(),
            "The compiler detected an internal state inconsistency and failed closed without \
             producing a program image or source diagnostic."
        );
    }
}
