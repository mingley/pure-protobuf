# Write-once pages for short edits

This [disabled experiment](pages.patch) extends [promotion](../promotion/promotion.patch)
in the same export of `353b28fc`. Its target is a half-edited run, where
materializing all slots and allocating a header per edit dominates the
cost of cloning. The original wire and the first two short edits stay in
place. Starting with the third distinct short edit in a run of at least
32 entries, allocate a directory with one entry per 32 values and one
page per touched group. The directory and every cell use `OnceLock`.

Only an exclusive generated setter can fill an empty cell. Cloning
permanently freezes the entire directory before sharing it via `Arc`.
Nested array copies use the same operation. Arena fusion transfers the
array and leaves the directory in place. A repeat, a write after freezing,
a long value, an append or raw access publishes ordinary slots. The
indices still resolve through the original array's immutable edits.
Clones rebind such indices to their own slot storage. No borrowed bytes
move and no raw pointers point into pages.

A single edit retains constant cost. The third pays for the directory,
and scattered writes can leave most of a page unused. The first write
after a paged clone still pays for the full slot vector. Even a fully
edited array retains the original wire. Borrowed byte setters still
allocate their input. Measure all of these costs before considering
production use.

For the [existing replay](../README.md#reproduce), use `pages/build.sh`
in place of the sparse build and `"$out-arm/sparse/raw.sh"` for both
private suites. Require all tests to pass. The wrapper includes the
previous controls plus [page and unwind checks](raw.rs) and
[generated ownership checks](threads.rs).
