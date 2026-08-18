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
    ParseSyntax => r#"parse.syntax"#, Parse, Active, r#"The source is not well-formed Marrow: a bad token, a missing piece of a declaration, or an unexpected construct. The only `parse.*` code; the `message` says what was expected."#;
    FmtCommentLoss => r#"fmt.comment_loss"#, Fmt, Active, r#"`marrow fmt` would drop a retained comment while rewriting the source, so the command refuses instead of publishing lossy formatted output."#;
    FmtDiagnosticLimit => r#"fmt.diagnostic_limit"#, Fmt, Active, r#"`marrow fmt` requires a complete parse, but the file produced more parse diagnostics than the bounded collector retains — its row-count or owned-byte ceiling discarded them — so the command refuses without formatted output. Repair the source's parse errors before formatting."#;
    CliCommandUnsupported => r#"cli.command_unsupported"#, Cli, Active, r#"A command name is recognized but not yet available on this beta line: its owning capability is being refounded and returns through a later lane. `marrow init`, `marrow fmt`, `marrow check`, `marrow run`, `marrow test`, `marrow client typescript`, and `marrow image` are the currently available commands."#;
    CliCompilerInvariant => r#"cli.compiler_invariant"#, Cli, Internal, r#"The compiler detected an internal state inconsistency and failed closed without producing a program image or source diagnostic."#;
    CliCompilerResourceLimit => r#"cli.compiler_resource_limit"#, Cli, Active, r#"Compilation exhausted a fixed compiler-owned resource bound that no single source construct is at fault for — an aggregate count across the whole program, or the whole-image byte ceiling. No program image or source diagnostic is produced, and the outcome carries no source location. A bound one construct crosses is reported instead as a `check.resource_limit` source diagnostic at that construct."#;
    CliInterfaceUnbuildable => r#"cli.interface_unbuildable"#, Cli, Active, r#"An export's signature cannot be projected into the wire transfer graph: it expands to more structural nodes than the fixed interface budget admits, or it names a type table row that does not exist. The transfer graph is closed over every value type — the seven scalars, records, sums, `List`, `Map`, and entry identities — so a verified program never triggers this; it defends a malformed or over-complex signature set. `marrow client typescript` and the stock runner refuse the whole program rather than serving a partial interface; the message names the offending export."#;
    CliDurableUnsupported => r#"cli.durable_unsupported"#, Cli, Active, r#"`marrow run` resolved a durable export — one whose verified demand reads or writes durable data — without a persistent store to run it against. The export compiled, independently verified, and completed its durable identity, but the CLI never opens a store in process (T01's in-process open ended at D00). Run it against a provisioned store with `marrow run <export> --store <dir>`, which spawns the companion attached session. A storeless export is unaffected."#;
    CliInstallationDamaged => r#"cli.installation_damaged"#, Cli, Active, r#"A persistent `marrow run --store` could not use the companion runner: the release manifest beside the toolchain is missing or malformed, names a different release, or the companion runner binary is absent or does not match its recorded release identity. The terminal refuses to spawn an unverified companion; the store is untouched. Reinstall the toolchain so the terminal and its companion match."#;
    CliCeilingUnaccepted => r#"cli.ceiling_unaccepted"#, Cli, Active, r#"`marrow image` composes a deployment image only against the exact accepted ceiling the owner names: the image's demand union defines its own deployment ceiling, and the command requires `--accept-ceiling <id>` to equal that ceiling's stable id before it writes the image. The argument was absent or named a different id, so no image was written — a mismatch would silently widen or narrow the durable authority a provisioned store admits. The message prints the image's actual ceiling id to accept."#;
    CheckNestingLimit => r#"check.nesting_limit"#, Check, Active, r#"Source nests expressions or statement blocks deeper than the fixed parser limit (256). Raised by the parser at the offending span so pathologically nested source fails closed rather than overflowing the stack; see [execution limits](language/execution-limits.md)."#;
    CheckUnsupported => r#"check.unsupported"#, Check, Active, r#"A parsed construct is well-formed Marrow but outside the subset the beta line currently compiles. Its owning language capability is being refounded lane by lane and returns through a later one; until then the construct is absent by the capability trough, and the checker reports this at its span."#;
    CheckType => r#"check.type"#, Check, Active, r#"An expression or declaration is not well-typed in the compiled subset: a return value whose type does not match the declared return type, an operator applied to the wrong operand type, a use of a name that is not in scope, or a value used where a different type is required."#;
    CheckNameConflict => r#"check.name_conflict"#, Check, Active, r#"Two declarations collide on a name the compiler must resolve uniquely: two functions in one module share a name, or two declarations share an identifier in the same scope. The message names the colliding declarations."#;
    CheckModulePath => r#"check.module_path"#, Check, Active, r#"A file's `module` header does not match the module name derived from its source-root-relative path. The path is the authority for module identity, so `src/shelf/books.mw` must declare `module shelf::books`; the message names the expected path."#;
    CheckImport => r#"check.import"#, Check, Active, r#"A `use` import cannot be resolved: it names a module the project does not contain, or two imports in one module bind the same final segment and are ambiguous. The message names the offending import."#;
    CheckVisibility => r#"check.visibility"#, Check, Active, r#"A call from one module names a function in another module that is not `pub`. A function without `pub` is callable only within its own module; mark it `pub` to expose it across the module boundary."#;
    CheckRecursion => r#"check.recursion"#, Check, Active, r#"A definition is part of a cycle the language requires to be acyclic: a function on a direct or mutual recursion cycle (the compiled subset does not admit recursion), a type alias whose expansion reaches itself, or a value type (struct, record, or enum) that contains itself directly or transitively (an infinite value; recursive nominal values are deferred). The message names the cycle. This is reported at check time so the source, not the image, carries the diagnostic."#;
    CheckRequiresTransaction => r#"check.requires_transaction"#, Check, Active, r#"A durable mutation runs where no ambient transaction is available. A durable write, replacement, or erase executes only inside a `transaction` block: an export that mutates owns one block around its mutations, and a helper that mutates is callable only from within a caller's transaction. The requirement propagates transitively — a function that calls a mutating function itself requires an ambient transaction — so calling a mutating helper, or performing a durable mutation, directly in an export body outside a `transaction` block is refused at check time at the mutation or call-site span. Wrap the mutation or the call in a `transaction` block."#;
    CheckTransactionOwnerCalled => r#"check.transaction_owner_called"#, Check, Active, r#"A function calls an export that owns a `transaction` block. A transaction owner is an invocation boundary: its region begins and commits within its own frame and may not nest inside a caller's. Only a `test` body may drive an owner, where each call is its own transaction. Inline the durable work into the calling export's own `transaction` block, or move it into a helper — a function with no `transaction` block — that the export calls inside its region. Reported at the call site; the verifier reconstructs the same call graph and rejects a tampered image (image.flow)."#;
    CheckTransactionEmpty => r#"check.transaction_empty"#, Check, Active, r#"A `transaction` block performs no durable operation — no durable read, write, replacement, erase, presence probe, or traversal, directly or through a call. Such a region commits nothing and opens no store session, so it cannot run. Remove the empty block, or perform the durable work the transaction is meant to group. Reported at the `transaction` block; the verifier reconstructs the region's durable closure and rejects a tampered image (image.flow)."#;
    CheckTransactionReopened => r#"check.transaction_reopened"#, Check, Active, r#"A mutating export opens more than one `transaction` region. An owning export begins its region exactly once and commits it on every path; a second `transaction` block reopens a region the export already owns. Combine the durable work into one `transaction` block. Reported at the reopening block; the verifier reconstructs the ownership lattice and rejects a tampered image (image.flow)."#;
    CheckTransactionUncommitted => r#"check.transaction_uncommitted"#, Check, Active, r#"A path leaves a `transaction` region without committing it. A region's commit sites are its exits — each `return` written inside the block and the block's closing brace — so an exit that bypasses them leaves staged writes uncommitted: a `return` reached before the region commits, or a prefix `try` or `require` guard whose implicit `err` exit would return from inside the region (`try` and `require` are ordinary control flow, not a transaction abort, and carry no commit). Spell a deliberate failure as an in-region `return` (a commit site), and place a guard that must not commit before the `transaction` block. Reported at the uncommitted exit; the verifier reconstructs the same flow and rejects a tampered image (image.flow)."#;
    CheckDurableAfterCommit => r#"check.durable_after_commit"#, Check, Active, r#"A durable operation follows a `transaction` region's commit on some path. The commit consumes the region's store session, so no durable read or write — direct or through a call — may run after it: a mutating export observes durable data inside its region and returns values it captured there. Move the operation inside the `transaction` block, or capture the value into a local before the block closes and return the local. Reported at the operation after the commit; the verifier reconstructs the same flow and rejects a tampered image (image.flow)."#;
    CheckTransactionMisplaced => r#"check.transaction_misplaced"#, Check, Active, r#"A `transaction` block appears outside an export that owns it — in a non-`pub` helper, or in a `test` body. Only an export owns a transaction region: a mutating helper runs inside its caller's region and carries no `transaction` block of its own, and a `test` drives owning exports or performs direct durable operations against the harness session rather than owning a region. Move the `transaction` block to the export that owns the durable work, and let the helper run inside it. Reported at the misplaced block; the verifier reconstructs the ownership lattice and rejects a tampered image (image.flow)."#;
    CheckAssertOutsideTest => r#"check.assert_outside_test"#, Check, Active, r#"An `assert` statement appears outside a `test` declaration. `assert` is the test-owned assertion: it is legal only inside a `test "name"` body, never in an ordinary function. Move the assertion into a test, or use `unreachable("...")` for an in-program invariant fault."#;
    CheckTestDriverMix => r#"check.test_driver_mix"#, Check, Active, r#"A `test` body both performs a durable operation directly and drives a transaction-owning export. A test body is one of two kinds: it performs durable reads and writes directly, running against the harness session, or it drives the application's exports, where each export call is its own invocation boundary — a mutating export commits and a later reading export observes the committed state. The two cannot be combined in one body, because the driven export's commit would consume the harness session the direct operation needs. Split the direct durable operations and the export driving into separate tests, or reach the durable data through the exports the test drives."#;
    CheckMatchNonexhaustive => r#"check.match_nonexhaustive"#, Check, Active, r#"A `match` over an enum does not cover every selectable member of that enum. A flat enum's `match` must have exactly one arm per member and no wildcard arm; the message names the missing members. Add an arm for each uncovered member."#;
    CheckMatchArm => r#"check.match_arm"#, Check, Active, r#"A `match` arm is not well-formed against its scrutinee enum: it names a member the enum does not declare, repeats a member another arm already covers, binds a number of payload names that does not match the member's payload, or the scrutinee is not an enum value. The message names the offending arm."#;
    CheckInstantiationLimit => r#"check.instantiation_limit"#, Check, Active, r#"Monomorphizing a program requires more distinct generic instantiations, or deeper generic type nesting, than the fixed limit. A well-typed program with acyclic call and value-containment graphs mints finitely many instances; this bound (campaign law 9) fails a divergent monomorphization — a generic function that calls itself, or a generic type that nests inside itself, over an ever-growing type — with a typed error before the instantiation worklist or the minting recursion grows unboundedly."#;
    CheckGenerationLimit => r#"check.generation_limit"#, Check, Active, r#"Compiling the program would generate more than one of the fixed generation bounds admits. A Marrow program can name far more work than it writes: one call to a generic function generates a whole monomorphic body, and one declaration can generate rows, indexes, and spellings. Three bounds hold that generation finite — the generated work a compilation may perform (one unit per emitted instruction, in every pass, plus one per four parsed source bytes), the persistent units it may mint (one per generated row, and one per sixteen bytes of each freshly interned spelling), and the type parameters one declaration may carry. The message names which bound was crossed, and the diagnostic is reported at the declaration or instantiation whose charge crossed it. A charge is checked before the emission or mint it pays for and is not refunded by a later refusal, so the report names the first construct that could not be paid for, not the largest one."#;
    CheckResourceLimit => r#"check.resource_limit"#, Check, Active, r#"One source construct crosses a fixed compiler-owned resource bound that the program image cannot represent: a declaration wider, a stored value or member tree deeper, a key tuple or index projection longer, or a function body or interned string larger than the image admits. Reported at the offending construct's span, before the construct enters the image, so the source carries the diagnostic. Reduce that construct below the bound. An aggregate exhaustion with no single construct at fault is `cli.compiler_resource_limit` instead."#;
    CheckDurableIdentity => r#"check.durable_identity"#, Check, Active, r#"A durable declaration lacks its complete ledger identity: the store root, key column, stored resource, one of its fields, or the application itself has no matching entry in the machine-written `.marrow/ids` identity artifact — or its `(kind, path)` names a retired identity that can never be reused. The message names the identity kind and path. `marrow run` mints missing identities into `.marrow/ids` (commit that file); a retired path stays refused. `.marrow/ids` is machine-written only and is never edited by hand."#;
    ImageEnvelope => r#"image.envelope"#, Image, Active, r#"A program image failed envelope verification (phase 1): a bad magic or version, a digest that does not match the image bytes, a malformed or misordered section frame, a declared length past the input, or trailing bytes. The image is rejected before any table is read."#;
    ImageTable => r#"image.table"#, Image, Active, r#"A program image failed table verification (phase 2): a string, type, durable, constant, function, export, or span table violates its grammar — a duplicate or unsorted entry, an out-of-range index, a bad type tag or flag, or an operation site that does not resolve against the declared roots and records."#;
    ImageFunction => r#"image.function"#, Image, Active, r#"A program image failed per-function verification (phase 3): the bytecode does not decode to instruction boundaries, a jump leaves the function or lands off a boundary, an instruction is unreachable or a path falls off the end without returning, the typed operand stack does not agree at a merge or a return, a local is read before it is initialized, or a per-opcode rule is violated."#;
    ImageClosure => r#"image.closure"#, Image, Active, r#"A program image failed call/effect-closure verification (phase 4): the call graph contains a cycle (recursion is not admitted), or a recorded call or effect does not close consistently across the function set."#;
    ImageFlow => r#"image.flow"#, Image, Active, r#"A program image failed transaction-flow verification (phase 5): a transaction is begun outside an export entry, a mutation or mutating call sits outside the single owned transaction region, the region is not opened exactly once and closed on every path, or a read-only export contains a mutation."#;
    ImageTestEntry => r#"image.test_entry"#, Image, Active, r#"A program image failed test-entry verification: the closed non-wire TEST-ENTRY table is malformed (an out-of-range or duplicate/unsorted name or function index), an `assert` instruction sits in a function that is not a test entry, or a test entry is also an export, takes parameters, does not return unit, reads or writes durable data, or is called by another function. A test entry is a storeless zero-argument entry point, never an export or durable identity."#;
    RunOverflow => r#"run.overflow"#, Run, Active, r#"A checked integer operation overflowed the 64-bit range at runtime: an add, subtract, multiply, negate, or the `i64::MIN / -1` division and `i64::MIN % -1` remainder cases whose result is unrepresentable. The fault is mapped to the source span of the operation and is not catchable inside the program."#;
    RunDivideByZero => r#"run.divide_by_zero"#, Run, Active, r#"A division or remainder operation had a zero divisor at runtime. The fault is mapped to the source span of the operation and is not catchable inside the program."#;
    RunTextLimit => r#"run.text_limit"#, Run, Active, r#"A text concatenation would exceed the fixed 64 KiB result bound, so the operation faults rather than allocating unboundedly. Mapped to the source span of the concatenation and not catchable inside the program."#;
    RunUnreachable => r#"run.unreachable"#, Run, Active, r#"A program reached an `unreachable("...")` statement, the sole application-declared invariant fault. The static text records the invariant the author believed held; reaching the statement means it did not. The fault is mapped to the statement's source span and is not catchable inside the program."#;
    RunTodo => r#"run.todo"#, Run, Active, r#"A program reached a `todo("...")` statement, an unfinished path the author marked as not yet implemented. The static text names the deferred work. Like `unreachable`, `todo` diverges and satisfies return-path analysis; reaching it maps the fault to the statement's source span and is not catchable inside the program."#;
    RunAssert => r#"run.assert"#, Run, Active, r#"A `test`'s `assert` condition was false at runtime, so the test fails. `marrow test` reports the test as failed and maps the fault to the assertion's source span. Only a `test` body can produce this fault; it is not catchable inside the program."#;
    RunCallDepth => r#"run.call_depth"#, Run, Active, r#"Runtime call depth exceeded the fixed limit (64). Static recursion is already rejected at verification, so this guards a pathologically deep non-recursive call chain; mapped to the call site and not catchable inside the program."#;
    RunBudget => r#"run.budget"#, Run, Active, r#"A running program exhausted the fixed per-invocation instruction budget, shared across the whole call tree so total work stays bounded regardless of loop or call structure. A non-terminating loop faults here rather than running forever. The fault stops execution and is not catchable inside the program."#;
    RunAuthority => r#"run.authority"#, Run, Active, r#"An export's verified durable demand is not covered by the deployment ceiling intersected with the invocation grant, so the call is denied before the first engine access. The demand never grants access; it is only checked against it. Not catchable inside the program."#;
    RunRequiredMissing => r#"run.required_missing"#, Run, Active, r#"A durable transaction reached its commit with an entry it created or staged that still leaves a required field unset. Reconciliation aborts before the engine commit, so the transaction is known not to have changed durable state. The invocation reports `incomplete` with durable state `known_old`, mapped to the transaction's source span. Not catchable inside the program."#;
    RunUniqueIndex => r#"run.unique_index"#, Run, Active, r#"A durable write would place two distinct entries into one `unique` managed index — two rows whose unique projection is equal but which name different store identities. Managed-index maintenance detects the collision when it stages the row and faults, rolling the whole transaction back without poisoning the store. The fault is mapped to the operation's source span and is not catchable inside the program."#;
    RunCommit => r#"run.commit"#, Run, Active, r#"A durable transaction commit did not complete normally. A confirmed engine abort reports `incomplete` with `known_old` and leaves the store owner usable. An indeterminate engine result poisons that handle and produces one opaque affine recovery fact; while continuously holding the owner lock, the lifecycle closes the engine, freshly reopens the existing file at the retained path, audits it, and consumes the fact to classify the exact witness state as `known_old`, `known_new`, or `unknown`. Missing or invalid engine files are not created or adopted and classify as `unknown`. A known result preserves a usable freshly opened owner only in that process; irreversible quarantine retains its nonempty owner descriptor and advisory lock through owner drop until process exit. `unknown` retires the owner under the same quarantine. The owner lock does not prove engine-file identity against out-of-band substitution of a structurally valid store or prior snapshot; that remains outside the current guarantee. The invocation never resumes or fabricates a return value, and no case is retried automatically. The code is mapped to the transaction's source span and is not catchable inside the program."#;
    RunOutcomeUnknown => r#"run.outcome_unknown"#, Run, Active, r#"A call was completely dispatched to the attached runner, but the caller could not accept one exact valid reply, so the call's outcome is unknowable from that side: it may have run, wholly or partly. Socket-read failure, malformed wire, a mismatched turn, an unsolicited message, and reply-value decode failure all preserve this outcome and retain their distinct typed cause. The call is never automatically retried — a mutating call whose outcome is unknown must not run twice. Run a read-only export to observe durable state before deciding whether to act again. An ordinary runtime fault remains distinct because it is a valid correlated reply."#;
    RunRange => r#"run.range"#, Run, Active, r#"A value outside a nominal type's declared interval reached a construction or arithmetic result at runtime: `Age(n)` or a `supports`-unlocked operation produced an int the type's `in` range does not admit. The fault is mapped to the source span of the operation and is not catchable inside the program; use `Type.checked(n)` for a fault-free range test."#;
    RunCorruption => r#"run.corruption"#, Run, Active, r#"A verified program hit an internally inconsistent artifact and failed closed rather than reading past it. The path kernel found the durable store inconsistent — a field leaf with no entry marker (an orphan leaf), a cell it could not decode as its typed value, or a stored schema descriptor that does not match the program image — or a bytecode positional collection read (a list element or a map key/value at an index) addressed a position past the collection's length. The compiler keeps every positional read in bounds, so an ordinary compiled program never reaches the collection case; it guards a hand-built or corrupted image whose index the verifier's type check does not bound. The fault is mapped to the operation's source span and is not catchable inside the program."#;
    RunEnumVariant => r#"run.enum_variant"#, Run, Internal, r#"A defense-in-depth guard: a bytecode enum-payload read named a variant the running enum value did not select. The compiler dispatches on the enum tag before extracting a variant's payload, so ordinary compiled programs never reach this; it fails an image closed rather than reading a differently-typed payload leaf when a hand-built or corrupted image extracts the wrong variant. Mapped to the operation's source span and not catchable inside the program."#;
    RunCollectionLimit => r#"run.collection_limit"#, Run, Active, r#"A `List` append or `Map` insert would grow a collection past a fixed representational bound: more than 65536 elements, or an aggregate value size over 1 MiB. The operation faults rather than allocating unboundedly, mapped to its source span, and is not catchable inside the program."#;
    RunTemporalOverflow => r#"run.temporal_overflow"#, Run, Active, r#"A temporal operation produced a result outside its supported domain at runtime: `addDays` or `instant +/- duration` left the supported calendar range (years 0001-9999), or `duration +/- duration` overflowed the signed-nanosecond `i128` range. The fault is mapped to the source span of the operation and is not catchable inside the program. Every `.mw` temporal path shares this 0001-9999 / `i128` envelope, so an out-of-range value never escapes into a stored value or key."#;
    ValueRange => r#"value.range"#, Value, Active, r#"A durable value could not be represented by the canonical store codec. Ordinary checked source can reach this at a durable write when a composite field's individually bounded scalar leaves exceed the dynamic 1 MiB aggregate encoded-value limit. The fault is mapped to the write span and is not catchable inside the program; encoding completes before any store write, so the rejected operation has no store effect. The same code also closes defense-in-depth codec range arms, including a date or instant outside years 0001-9999, although checked temporal source cannot produce those values."#;
    StoreIo => r#"store.io"#, Store, Active, r#"An I/O operation on a persistent backend failed."#;
    StorePermissionDenied => r#"store.permission_denied"#, Store, Active, r#"The process lacks read/write access to the store directory or file. The message names the store path; grant access to that directory, then retry."#;
    StoreLocked => r#"store.locked"#, Store, Active, r#"The store file is held open by another process (a writer or a read-only inspection). Close the other process, then retry."#;
    StoreFormatVersion => r#"store.format_version"#, Store, Active, r#"The store's recorded format version is not the one this build supports."#;
    StoreCorruption => r#"store.corruption"#, Store, Active, r#"The store file or a tree-cell record is corrupt and could not be opened or decoded, including a truncated or torn store body."#;
    StoreRecoveryRequired => r#"store.recovery_required"#, Store, Active, r#"The redb engine found unclean state that its read-only opener cannot repair. A write-capable engine open may perform redb's internal log recovery; this does not replay Marrow bytecode or retry an invocation. If engine recovery cannot produce an openable store, the open fails with `store.corruption`."#;
    StoreLimit => r#"store.limit"#, Store, Active, r#"Marrow exhausted a fixed representational bound: a store framing length/count did not fit its `u32` field, a record/problem/index count overflowed, or the tagged `u128` commit-witness generation was exhausted."#;
    StoreCursor => r#"store.cursor"#, Store, Active, r#"A bounded scan cursor does not belong to the scan being resumed."#;
    StoreTransaction => r#"store.transaction"#, Store, Active, r#"A transaction or snapshot operation was requested in an invalid store state."#;
    StoreReadOnly => r#"store.read_only"#, Store, Active, r#"A write-capability operation was requested through a read-only store handle."#;
    StoreContractChanged => r#"store.contract_changed"#, Store, Active, r#"An attach presented a program image whose durable contract or exported interface differs from the store's active binding, so it is not a binding-only code update. This is not corruption: the store is intact and the prior program remains usable. Run `marrow apply` to review and accept the change (an evolution of the durable contract or the interface) before activating the new program against this store."#;
    StoreDemandExceedsCeiling => r#"store.demand_exceeds_ceiling"#, Store, Active, r#"An attach presented a program image whose verified durable demand exceeds the store's accepted authority ceiling — the separately owned standing maximum the store was provisioned under. The refusal names, for each atom beyond the ceiling, the export that demands it, the new effect (read, write, presence, erase, or iterate), and the durable place, in source vocabulary. Zero engine calls occur and the store is intact: a broadened effect is refused until the deployment authority covers it, rather than the access silently landing. Consciously expand the store's accepted ceiling to admit exactly the named demand before activating the new program against this store."#;
    IoRead => r#"io.read"#, Io, Active, r#"An operational read failed, such as reading a project source file, `marrow.toml`, a runner launch artifact, or a runner protocol frame."#;
    IoThread => r#"io.thread"#, Io, Active, r#"The CLI could not spawn the worker thread it uses for parsing, checking, and running."#;
    IoWrite => r#"io.write"#, Io, Active, r#"An operational write failed, such as creating an initialized project file, publishing a generated client or identity artifact, writing command output, or writing a runner protocol frame."#;
    ConfigInvalid => r#"config.invalid"#, Config, Active, r#"A configuration input or project-setup precondition is invalid: the project manifest `marrow.toml` is malformed TOML, declares an unknown key, or declares no supported `edition`; a command argument is not valid UTF-8; or `marrow init` targets a directory that already exists. A malformed-manifest fault carries its `marrow.toml` line and column in `source_span`; a validation fault with no single source point carries none."#;
    ProjectSourcePath => r#"project.source_path"#, Project, Active, r#"A captured source file path is not a valid contained module identity: it is absolute, escapes the source root with `..`, is not a canonical forward-slash path, contains a NUL or ASCII control character, lives outside the fixed `src` source root, is not a `.mw` file with a non-empty name, or exceeds the 4096-byte canonical-identity limit. A project whose `src` root is itself a symlink is refused with this code before discovery."#;
    ProjectModuleCollision => r#"project.module_collision"#, Project, Active, r#"Two captured source files collide on module identity: they derive the same module name, or their paths differ only in case and would name the same file on a case-insensitive filesystem. The message names both files."#;
    ProjectCaptureLimit => r#"project.capture_limit"#, Project, Active, r#"A project capture exceeded a fixed bound: too many source files, one source file too large, or the source files together too large. The bound guards the compiler against an unbounded project tree."#;
    ProjectIdsCorrupt => r#"project.ids_corrupt"#, Project, Active, r#"The committed `.marrow/ids` identity artifact is corrupt and is rejected whole, never half-read: unresolved Git conflict markers, a malformed or duplicate row, two rows claiming one `(kind, path)` anchor or one id (the signature of a conflicting double-mint on parallel branches), a retired id reissued by a live row, an inconsistent retirement high-water, a truncated (torn) file missing its end marker, or a size past the fixed artifact bound. `.marrow/ids` is machine-written only: restore it from version control rather than editing it."#;
    ProjectIdsMint => r#"project.ids_mint"#, Project, Active, r#"`marrow run` could not admit missing durable identities: a requested anchor was invalid, duplicated, already live, or retired; the successor exceeded the fixed row or canonical-byte bound; the OS entropy source failed; the candidate supplier disagreed with the admitted count; or a candidate collided with a live, retired, or earlier candidate. The `.marrow/ids` artifact is left byte-for-byte unchanged. Correct source, state, capacity, or tool faults before running again; only an entropy-source failure, a candidate collision, or a concurrent change to `.marrow/ids` between admission and publication may differ on another attempt."#;
    ProjectIdsLocation => r#"project.ids_location"#, Project, Active, r#"The durable-identity ledger was found at its retired project-root path `marrow.ids`. The ledger's home is `.marrow/ids`: move the file (`git mv marrow.ids .marrow/ids`) and commit the move. When files exist at both paths, keep the correct ledger at `.marrow/ids` and delete the root `marrow.ids` — a project has exactly one ledger, and capture fails closed rather than choosing between two."#;
    ProjectIdsPublicationPending => r#"project.ids_publication_pending"#, Project, Active, r#"A `.marrow/ids` publication marker is live, so the committed identity ledger is indeterminate and no command reads it. `.marrow/ids.pending` means a publication was durably claimed and interrupted: `marrow run` recovers it before it captures the project or draws entropy, and recovery either completes the interrupted publication or settles it without installing. `.marrow/ids.pending.create` alone means a publication was created and never durably claimed: the ledger is untouched, and because nothing can prove that entry belongs to an interrupted run, it is retained rather than removed — delete it and `.marrow/ids.publish.stage` to continue. A publication state outside the protocol's closed map is retained the same way: the committed ledger is left unchanged and no cooperating writer's distinguishable content is removed. Recovery may first put back an entry an interrupted cleanup had moved aside, or finish a removal its own durable record already authorized, so the directory is not necessarily byte-identical — but the state it leaves is one a later command can still settle."#;
    WireFrameTooLarge => r#"wire.frame_too_large"#, Wire, Active, r#"A local-wire frame declared a payload longer than the fixed maximum frame size, so the framed message is rejected before its body is read or allocated (campaign law 9). The single wire owner rejects an oversized frame rather than buffering unbounded bytes off the socket."#;
    WireDepthLimit => r#"wire.depth_limit"#, Wire, Active, r#"A local-wire message's canonical JSON nests arrays or objects deeper than the fixed maximum depth, so decoding is refused before the structure is fully materialized (campaign law 9). The bound fails a pathologically nested payload closed rather than recursing unboundedly."#;
    WireStringLimit => r#"wire.string_limit"#, Wire, Active, r#"A local-wire message's canonical JSON contains a string longer than the fixed maximum string size (campaign law 9). The bound fails an oversized string closed rather than allocating it."#;
    WireUnsupportedVersion => r#"wire.unsupported_version"#, Wire, Active, r#"A local-wire frame carried a protocol version byte this build does not speak. The runner and the generated client are a matched release pair; a version this build does not recognize is rejected at the frame boundary before the body is interpreted."#;
    WireMalformed => r#"wire.malformed"#, Wire, Active, r#"A local-wire frame body is not a well-formed protocol message: its bytes are not valid JSON, carry a fractional or exponent number Marrow has no value for, name an unknown message kind, omit a required field, use a field of the wrong JSON type, or leave trailing bytes after the value. The single wire owner rejects it rather than acting on a partially understood message."#;
    WireNoncanonical => r#"wire.noncanonical"#, Wire, Active, r#"A local-wire frame body is valid JSON but not in canonical form: it carries insignificant whitespace, object keys that are unsorted or duplicated, a non-minimal number spelling, or a non-canonical string escape. The single wire owner accepts only the one canonical encoding so a message has exactly one byte spelling."#;
    RunnerHandshake => r#"runner.handshake"#, Runner, Active, r#"A local-wire connection failed the runner handshake and was closed fail-closed: the connecting peer did not present the expected launch nonce, spoke an unsupported protocol version, or sent a malformed hello. No session is established and no request is served over the connection."#;
    RunnerUnknownExport => r#"runner.unknown_export"#, Runner, Active, r#"A local-wire request named an export identity the served program image does not carry. The runner dispatches only on a verified export id present in the image it was launched with; an unknown id is rejected without running anything."#;
    RunnerArgMismatch => r#"runner.arg_mismatch"#, Runner, Active, r#"A local-wire request's arguments do not match the target export's verified signature: the argument count differs, or an argument value does not decode into the declared parameter type. The runner rejects the request before running rather than coercing a mismatched value."#;
    RunnerDurableUnsupported => r#"runner.durable_unsupported"#, Runner, Active, r#"A local-wire request named a durable export the runner cannot serve as attached: the storeless serve mode has no store, or the persistent attached session found the program's durable shape not yet executable by the native kernel (a parked shape). A storeless export, and a durable export whose shape the kernel serves over a provisioned store, are unaffected."#;
    RunnerReplyEncode => r#"runner.reply_encode"#, Runner, Internal, r#"A defense-in-depth guard: a served export's return value failed to encode for the wire. Interface build excludes an export whose return shape is not transferable, so ordinary served programs never reach this; the runner fails the request closed rather than emitting a partial reply."#;
    RunnerSpawn => r#"runner.spawn"#, Runner, Active, r#"The terminal could not spawn the companion runner for a persistent run: the release-verified stock runner binary could not be executed. The store is untouched; no session was established."#;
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
