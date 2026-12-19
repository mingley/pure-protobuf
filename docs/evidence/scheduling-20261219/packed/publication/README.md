# First access to a packed field

Removing synchronized publication alone looks unlikely to close the
short-read gap. For eight fixed `uint32` values, the [one-visit
trial](../reserved/visits.md) took 77.9 ns versus 63.1 ns for Prost.
Here a local cell saved 3.45 ns with default release settings and
0.05 ns with fat LTO. These are paired CPU differences in a narrower
test. The 14.8 ns gap motivates the test. The two binaries do different
work, so their timings cannot be subtracted to predict an RPC result.

[All 24 cases](cases.md) · [384 measurements](samples.csv) · [Builds](binaries.sha256)

| One visit | Default savings (ns) | Local wins | Fat LTO savings (ns) | Local wins |
| --- | ---: | ---: | ---: | ---: |
| Fixed int32 | 0.24 | 5/8 | −0.09 | 4/8 |
| Fixed uint32 | 3.45 | 6/8 | 0.05 | 4/8 |
| Shuffled int32 | 1.88 | 6/8 | 0.84 | 5/8 |
| Shuffled uint32 | 8.02 | 5/8 | 1.22 | 6/8 |

The default build's shuffled unsigned result changed sign with process
order, from +13.26 ns to −3.42 ns. On two fixed unsigned visits the
14.49 ns default saving disappeared with LTO. Keep shared readers.

## Scope

The [driver](driver.rs) constructs a boxed 104-byte field, reserves eight
slots, uses the same shipping decoder for both arms and drops the field
after one, two or eight traversals. `OnceCell` is padded to the size
and alignment of `OnceLock`. Only one thread reads the field. The
unsynchronized version cannot support the production sharing contract.
Differences include code generation and destruction. The timed region
excludes generated parsing, input validation and capacity calculation.
This tests a narrower question than the earlier reserved-space patch.
It uses the shipping codec at b42d5a0b.

## Replay

Run on Linux x86-64 from the repository root. Reserve one CPU. Both
profiles use 16 code generation units, 25,600 warmups and 256,000
iterations per arm. Eight shuffled blocks reverse process order in
alternate blocks. The runner checks order, wire identity and sums.

```sh
d=docs/evidence/scheduling-20261219/packed/publication
out=$(mktemp -d)
python3 -B "$d/run.py" build "$out"
taskset -c 3 python3 -B "$d/run.py" measure "$out"
python3 -B "$d/run.py" render "$out"
python3 -B "$d/run.py" render "$d" | diff -u "$d/cases.md" -
```
