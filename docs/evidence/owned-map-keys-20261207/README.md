# Owned keys in generated Rust maps

Generated pbrs maps accept an owned Rust `String` in `h_mut().insert(key, value)`. Both the default map and the selected `btree_map` can keep the allocation of a long key. In the existing `ProtoString` insertion path, eight 96-byte keys saved eight allocation requests and 768 requested bytes per complete message. [Source change](https://github.com/mingley/pure-protobuf/commit/72962a5f097368509a8495f73464814fd52efb6e) · [Map API and ordering](../../guides/maps.md)

## Direct String insertion against Prost

Each operation creates and populates a generated `cases.Headers`, returns owned serialized bytes and drops the message and output. Both libraries receive the same fresh owned keys and values. Producing them by cloning the prepared input strings is inside the measured operation. Keys advance in ascending order and cycle when inserts exceed the number of unique keys. Replacements update the value.

| Unique keys | Inserts | Bytes per key | Default pbrs, ns | Ordered pbrs, ns | Default Prost, ns | Prost / default pbrs | Prost / ordered pbrs |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 1 | 7 | 88 | 124 | 106 | 1.19× | 0.85× |
| 1 | 1 | 96 | 87 | 106 | 122 | 1.40× | 1.15× |
| 8 | 8 | 96 | 542 | 626 | 979 | 1.80× | 1.56× |
| 64 | 64 | 96 | 12,345 | 7,136 | 10,961 | 0.89× | 1.54× |
| 8 | 64 | 96 | 3,162 | 3,470 | 4,092 | 1.29× | 1.18× |
| 8 | 64 | 7 | 3,432 | 3,524 | 3,216 | 0.94× | 0.91× |
| 1 | 1 | 32,768 | 1,224 | 1,198 | 7,182 | 5.87× | 6.00× |

Only the single 32 KiB key met the 2× goal on these per-case medians. On that row the default pbrs map requested 66,000 bytes in five calls, the ordered map 66,656 bytes in five, and Prost 65,772 bytes in four. All results come from one shared host. These generated map construction and encode cases have separate inputs and operations from the [28-fixture codec survey](../codec-candidate-20261207/README.md).

## Allocation ownership and controls

The [previous source](https://github.com/mingley/pure-protobuf/commit/c952272e4878541027c279e0a6845b0cd8f5083b) rejects direct Rust `String` keys for both generated map layouts. A caller could first convert its string with `ProtoString::from(key)`. In that common API, eight 96-byte keys took 680 ns before and 572 ns after the change for default pbrs, with allocation requests falling from 28 to 20 and requested bytes from 3,672 to 2,904. Ordered pbrs took 764 and 585 ns, with requests dropping from 27 to 19 and bytes from 3,560 to 2,792.

The two allocation runs agree for every observed case. The existing owned API saved one request for each 96-byte or 32 KiB key passed to insert, including replacements. Short keys and the borrowed-string controls kept their previous allocation counts. Timing varies with the generated binary. For example, unchanged borrowed default insertion with one 96-byte key went from 88.2 to 76.7 ns. The backup evidence for the copy reduction is the allocation count and the retained key pointer. The report prints every route’s process CPU, allocations, requested bytes and owned output length. [Raw observations](observations.csv.gz) · [Report](report.py)

The timed input clones had capacity equal to their lengths. Moving an over-reserved key can retain excess capacity for the lifetime of the entry. With a 96-byte key in a 4,096-byte allocation, each generated map kept its original pointer and released the full 4,096-byte allocation when the message was dropped. [Allocator lifetime check](consumer/src/bin/capacity.rs) · [Observed capacities](capacity.txt)

## Reproduce

These are six reordered timing blocks on logical CPU 3 of one AMD EPYC 9V74 running Linux 6.18.64. Timing used process CPU, a separate uninstrumented release executable, one codegen unit and thin LTO. Allocation binaries counted allocation, zeroed allocation and reallocation requests for four and eight measured operations after warmup. The cgroup recorded zero additional throttles during the capture. The toolchain was Rust 1.100.0, protoc 35.1 and Prost 0.14.4 with its default HashMap. [Host and source hashes](host.json) · [Exact consumer](consumer/src/main.rs) · [Dependency versions](consumer/Cargo.lock)

From the repository root, display the archived measurements without compiling or starting CI.

```sh
python3 -B docs/evidence/owned-map-keys-20261207/report.py
```

To repeat the measurement, select an available Linux CPU, an unused scratch directory and a checkout containing both source commits. The build uses locally cached Cargo dependencies and the frozen generated outputs for [the same schema](../../../proto/codec_cases.proto). The native plugin emitted the default file and an ordered file with `--pbrs_opt=btree_map=.cases.Headers.h`. The reference uses the default `prost_build::Config`. Each binary verifies cross-decoding before the timing schedule. Each timing and allocation run returns the same output length for its fixture. Use `--build-only` for the compile, cross-decoding and retention checks alone.

```sh
python3 -B docs/evidence/owned-map-keys-20261207/replay.py --cpu 3 /tmp/pbrs-owned-key-run
```
