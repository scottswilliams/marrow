# Admission and activation

Admission decides whether a verified program may use a store. Activation makes
an accepted program or data change atomic.

## Today

An identical program opens its store. A code change that keeps the exported
functions and their effect classes rebinds it and leaves every value in place. A
changed durable contract, export set or effect class is refused by ordinary
attachment without mutation; the prior program remains usable. Explicit apply
adds sparse scalar fields while preserving old values and addresses, with exact
acceptance of any standing-ceiling expansion and of any export that gains the
ability to write
([changing the program](../operations/README.md#changing-the-program)).

Sparse-field apply retains an admitted read-only store owner, checks the exact
old binding, validates the proposed metadata and audits the current values.
It rechecks the published state before replacing metadata; old values are not
rewritten. This does not expose a reusable transition witness or implement a
general data-rewriting protocol.

## Direction

Keep compilation, admission and activation separate. Compilation produces an
image without opening data. For broader transitions, read-only admission should
return an already-active verdict, an exact image-and-store-state witness for a
supported transition, or a rejection. It performs no mutation and grants no
application authority.

Activation should consume the witness, check its exact state, and commit data,
accepted schema state and the active-image binding together. A receipt follows
commit. Stale, mismatched and reused witnesses cannot authorize a write.
Body-only and binding-only changes follow the same ownership rule.

General graph evolution, required-field rewriting, enum changes, placement
changes, identity migration and an index build over populated data are deferred. An index
build enters beta scope only if the maintained update journey cannot avoid it;
its input and stored work then need explicit bounds. Every unsupported change
refuses without damaging the prior program or data.

Ordinary attachment stays implicit. A supported contract change is an explicit
review and activation in source vocabulary. Internal witness, identity and hash
bookkeeping is carried by tools, with no hand-edited metadata or fabricated
storeless invocation to prepare an update.

## Recovery and restore

An uncertain outcome remains uncertain until authoritative evidence resolves it;
reopening alone does not guarantee that it can be classified. No automatic
mutation replay is permitted.

Recovery must validate the image, schema and complete logical store, then obtain
a fresh read-only already-active admission verdict before service resumes.
Restore validates a complete logical backup into a fresh store identity and
binding. Neither process evaluates application initializers or silently changes
application values.

## Evidence

A populated application keeps all old values across the selected additive
update. Wrong identity, incompatible shape, insufficient authority and stale
witnesses leave the old application usable. Fault injection at publication,
activation, commit and receipt boundaries distinguishes complete old, complete
new and unresolved outcomes on each supported native platform.
