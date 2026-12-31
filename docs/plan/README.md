# Foundation tasks

This page is for contributors who work from the task queue. It explains how to
find a task and what one must deliver. To choose something by its value, start
with [open work](../../TODO.md) and the [gap audit](../gap-audit.md).

The [foundation tasks](tasks.json) and [performance tasks](world-class/tasks.json)
share one queue. The [worker protocol](world-class/README.md#worker-protocol)
covers ownership, review and testing.

List the ready tasks, or print one in full:

```sh
python3 scripts/plan-status.py --ready
python3 scripts/plan-status.py --card BM-03
```

See the [September assessment](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/plan/README.md)
for the original scope and source pins. For old evidence paths,
use the [historical checkout](../benchmarks-history.md).

## Small-executor contract

`tasks.json` has a shared default of `pending` and `small` executor; a task may
override either. Missing a `status` is not completion. `coordinator` tasks
produce approved designs or decisions, and `operator` tasks require real
resources/people or explicit external-action approval. Their dependents remain
blocked until those artifacts exist. File paths are repository-relative;
`read` gives starting context, not permission to skip applicable instructions.
`write` is the ownership boundary, including proposed files not yet created.

Every assignment must include one task object, this contract, the dependency
outputs and an exact base SHA. A small executor must not reconstruct the whole
roadmap or independently choose an architecture.

1. Check status, dependency evidence, current source and active PR ownership.
   If the claimed gap is already fixed, report that evidence and stop rather
   than rewriting it. The coordinator decides whether to close or re-scope.
2. Read the listed sources and relevant tests. Restate the one acceptance
   behavior. Add a regression fixture before repairing an observed defect.
3. Make one coherent change, normally at most three hand-edited implementation
   files plus routine module/build wiring and focused tests/docs, all within
   the listed scope. Generated output may fan out only through the existing
   regeneration path. Do not hand-edit generated files.
4. Run the listed existing checks and add/run the new behavioral assertions in
   `accept`. A command reference is a starting regression check, not proof that
   a future harness exists. New commands must be implemented and documented by
   the task that introduces them.
5. Return the diff/commit, exact commands/results, source/tool pins, evidence
   paths and any remaining limitation. Mark `done` only after review confirms
   every acceptance condition. `checks` are not allowed to silently skip.
6. Stop and escalate when the patch crosses ownership boundaries, needs a new
   dependency or public API decision, changes protocol semantics/unsafe
   invariants, changes a threshold, or exceeds one focused patch. Split first;
   do not let a cheap executor turn a task into a subsystem rewrite.

For measurement tasks, a result that disproves the optimization hypothesis is
a useful outcome, but not a performance gate pass. Keep measured no-change
decisions; do not create an artificial code diff to close a task.

Use separate worktrees for concurrent implementations. Two tasks touching
`src/codegen.rs`, `pbrs-grpc/src/client.rs`, shared fixtures, the CI workflow, or
the same benchmark harness must be serialized even if the dependency graph
would otherwise allow them. Claims/state updates go through the coordinator.
New dependency manifests must be reviewed before installation; cloud use,
deployment, posting, pushing and publication need separate approval. This plan
authorizes none of those actions.

The coordinator adds `status`, `implementer`, `reviewer`, `commit`, `evidence`
and `blocked_reason` as work proceeds. Evidence records include exact pins,
commands, profile/matrix cells, actual results and artifacts. A design task
cannot close an implementation task. A local pass cannot close a required
cross-peer, hardware, adopter or cloud measurement.

When a decision discovers additional required work, add its bounded cards to
`tasks.json` and attach them to the affected implementation/qualification
dependencies **before** closing the decision. This is mandatory for unresolved
Edition 2024 features, a missing Rust frontend/ALTS provider, extra xDS cases,
or an applicable cacheable-unary implementation. Do not hide these leaves in a
prose note while allowing QL-04 to become dependency-ready.

### Check prerequisites

The `checks` map lists existing regression entry points, not installation
instructions or approval to run downloaded code. Add the smallest new targeted
check as part of each implementation and report its actual command.

| Check family | Required environment |
|---|---|
| Cargo consumers/codegen | Supported Rust, current documented `protoc` until the Rust-only tasks land, and reviewed manifest dependencies. Do not install unrelated tools to make a test green. |
| `conformance` | The existing script assumes Linux (`nproc`), CMake and a C++ toolchain for the pinned external runner; use the approved CI lane rather than claiming a macOS skip as a pass. |
| `interop` | Current script needs Go and `protoc`; GT makes pins/preflight strict. Additional C++/tonic/HTTP2/backoff commands are deliverables, not commands that already exist. |
| `codec-bench`, `shape-bench`, `rpc-bench` | Existing excluded crates have their own manifests/lockfiles. Local runs are smoke/evidence only; leadership gates need BM-12's approved isolated hosts. |
| Empty `checks` list | The card introduces its own harness or requires documentary/operator proof. Its acceptance criteria still need evidence; this never means automatic completion. |

For compatible plugin, versioned-stub and generated JSON/text, WKT, scalar and
oneof consumer tests, use the shared `target/integration-consumers` Cargo
cache. Each scratch
consumer has a distinct package/binary name, so parallel test cases cannot
replace one another's executable. Plugin tests also serialize the entire
nested Cargo command through doctests: Cargo's build lock alone can release
while rustdoc still needs dependency artifacts. Nested builds use at most
two jobs. Keep fresh-build/no-`protoc`
proofs and incompatible toolchain or sanitizer flags in separate targets
only when isolation is part of the check.
