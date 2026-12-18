# Performance work

Start with the [measured gaps](../../gap-audit.md). Michael Ingley coordinates
ownership and reviews. The [task records](tasks.json) hold dependencies,
status and evidence. Older records use paths from the
[historical checkout](../../benchmarks-history.md).

## Ready query

```sh
python3 scripts/plan-status.py --ready
python3 scripts/plan-status.py --card RX-09
python3 scripts/plan-status.py --lane SB
python3 scripts/plan-status.py --summary
```

The commands apply defaults and reconciliation gates across both plans.
Blocked decisions and work already in progress never appear as unclaimed
ready work. Run `python3 scripts/plan-lint.py` after changing cards.

## Scoreboard

Use the [performance targets](../../scoreboard.md) for per-workload goals,
[benchmark contract](../../benchmark-contract.md) for the comparison rules
and [category register](../../../bench/scoreboard/categories.json) for peers.
Record regressions and negative results. Keep measurements on shared machines
separate from comparisons on dedicated hosts.

[Architecture](../../architecture.md) · [Original milestones and source notes](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/plan/world-class/README.md)

## Worker protocol

Use the [foundation execution contract](../README.md#small-executor-contract)
with the rules below. Authorization already given by the maintainer applies;
do not ask again for the same work. External publication, new spending and
changes outside the assigned scope remain separate decisions.

1. **Pick and claim.** Run the [ready query](#ready-query) and claim one card
   through the coordinator, who sets `status: in_progress` and `implementer`.
   Work from the exact base SHA in a separate worktree, on a branch named
   `<user>/<card-id>-<slug>`.
2. **Check the premise first.** Read the card, its dependencies' artifacts and
   the current source. If the gap is already closed, or a measurement
   disproves the hypothesis, report the evidence and stop. The coordinator
   re-scopes the card. A disproved hypothesis is a useful result.
3. **Measure before editing (every PK, GN, CL, SV, H2 and RX optimization).**
   Capture dev-loop baseline JSON and a flamegraph on the base SHA. State one
   hypothesis and name the target categories. Make one coherent change.
   Capture the after-JSON and compare it. Fill in the perf-PR template
   ([pull_request_template.md](../../../.github/pull_request_template.md),
   SB-14; kit: [profiling.md](../../profiling.md),
   `scripts/profile.sh`). A change that fails the dev-loop win rule does
   not merge as a performance change.
4. **Gates never regress.** Run the card's `checks` plus every gate it can
   affect: conformance (F1) for codec/codegen changes; interop and hostile
   tests (F2/F3) for transport changes; Miri for new `unsafe`. Add a failing
   regression test before fixing a defect.
5. **Scope.** Stay inside the card's `write` list. Change generated files
   only through the regeneration scripts. An `L` card may span several PRs,
   but each PR must leave the tree green. The coordinator may split any `L`
   card into lettered children (for example `XD-04b`) before assigning it.
   If scope grows, split before continuing. Never run two cards listed
   together under one `write_hotspots` path at the same time; that list
   includes open legacy cards. Legacy cards that name a pre-split file (for
   example FL cards on `pbrs-grpc/src/client.rs`) write the matching
   post-split submodule, and must not run while the MX split is in flight.
6. **Dependencies and unsafe.** Get review before adding any dependency;
   shipping profiles must pass QG-04. Every new `unsafe` needs a `SAFETY`
   comment, an entry in [unsafe invariants](../../unsafe-invariants.md) and
   Miri coverage.
7. **Claims.** Label every number `dev-loop` or `claim-grade`. Never write
   "fastest" without a named matrix. Never add a code path that fires only
   under benchmark traffic ([contract §10.3](../../benchmark-contract.md#103-no-benchmark-specific-escape-hatches)).
8. **Return.** Report the diff or commit, the exact commands and results,
   dev-loop JSON paths, pins and remaining limits. A card is `done` only after
   review confirms every `accept` item.
9. **Stop and escalate** on: a public API or crate-name decision; any change
   to protocol semantics or security defaults; a threshold change; a new
   dependency; any external action (upstream PRs or comments, publishing,
   cloud spend, sending data to third parties). Each of these needs explicit
   maintainer approval.

Card fields: `executor` is `small` (one focused worker), `coordinator`
(design or decision; produces a record in `docs/decisions/`) or `operator`
(needs hardware, people or external approval). `size` is S (about one PR),
M (a few PRs) or L (several PRs; split whenever possible). `relates` points
to legacy cards whose intent the card carries. `planned_checks` are commands
that do not exist yet; the card named in `introduced_by` must create and
document them, and every card that cites one depends on that card.
`write_hotspots` lists paths shared by cards with no dependency order
between them; the coordinator serializes those.

## File ownership

The major modules have already been split. Assign current files, not obsolete
monolithic write paths.

| Shared area | Lanes | Coordination |
|---|---|---|
| `src/codegen/` | GN, PK, TC | One writer per emitter module; regenerate affected output with the change. |
| `src/runtime/`, `src/map.rs` | QG-05, UK, PK | Serialize changes to storage and the corresponding raw accessors. |
| `pbrs-grpc/src/client/`, `server/`, `wire/` | RX, CL, SV, QG | Serialize per module; preserve cancellation, limits and stream semantics. |
| `rpc-bench/`, `bench/stack-matrix/` | SB-21, SB-24, SB-25 | Split write sets before parallel assignments. |
| `bench/devloop/`, performance workflow | SB-23, SB-20, optimization authors | One workflow owner; review new measurement cells. |
| Task records and evidence summaries | Coordinator | Update status only after reviewing the actual acceptance evidence. |

## Guardrails

| Gate | Existing entry point | Required for |
|---|---|---|
| Protobuf behavior | `./scripts/conformance.sh`, core/generated tests | Codec and codegen changes |
| Official compatibility | `./scripts/test-rust-out-shared.sh` | Runtime/kernel changes; QG-05 first |
| Cross-peer behavior | `./scripts/grpc-interop.sh`, C++ and tonic runners | Transport changes |
| Malformed HTTP/2 and resource behavior | HTTP/2 interop scripts, hostile/lifecycle tests | Transport and new engines |
| Unsafe correctness | Miri and fuzz workflows; [invariants](../../unsafe-invariants.md) | Unsafe/parser changes |
| Dependency audit | `./scripts/pure-rust-audit.sh` | Shipping dependency/profile changes |
| Documentation and queue | `cargo test --test documentation`, `python3 scripts/plan-lint.py` | Guides, contracts and cards |

Local smoke tests do not replace missing upstream suites, long fuzz
campaigns or a soak. Explicitly record `not_run`, failures and exclusions.

## Decisions required

Read a decision's outcome before scheduling its dependents. In particular:

- H2-01 is **NO-GO** for a new engine. H2-03 records a possible design;
  H2-16 must record a reviewed **GO** before H2-04 can be unblocked.
- SB-20 still needs noise measurements before performance CI can block merges.
- GN-05, UK-02 and XD-01 remain in progress: their design drafts exist, but
  their recorded decision review is unfinished. Dependent implementation
  stays out of the ready queue until that acceptance is met.
- New crates/names, support commitments and public API changes need a
  concrete reviewed proposal. Existing decisions are in
  [the documentation map](../../documentation-map.md).
- UK, frontend and xDS acceptance remain independent of a bounded native
  gRPC release. Release promotion follows [RELEASE.md](../../RELEASE.md).
