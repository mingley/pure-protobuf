# Fresh and reused Google-generated Rust messages

A six-scalar message parsed 16 times with one owner used **four allocation requests and 310 requested bytes for the entire group**. Fresh parsing used four requests and 310 bytes each time. With all six typed getters and the final drop included, fresh parsing took 1.491× and 1.461× the CPU of the grouped calls in two local captures. Direct Google C/upb benefited from reuse too and still used about 65% of Rust's CPU at group size 16. The fresh-parse kernel target remains open.

For generated messages whose input is known to contain only scalar fields, a caller can retain the owned message, consume its fields, and replace its contents with the next input:

~~~rust
use protobuf::{ClearAndParse, Parse};

let mut message = Scalars::parse(first_payload)?;
consume(&message);
for payload in remaining_payloads {
    message.clear_and_parse(payload)?;
    consume(&message);
}
~~~

**Group size matters for nested and collection fields.** For 256 identical parses of a nested child, one owner retained 33,522 bytes just before drop. The string map retained 71,905 bytes. All measured live bytes were freed when the owner dropped. Use bounded ownership when inputs can create new children or collections. The generated API still exposes just the most recent fields. [Arena ownership](https://github.com/mingley/pure-protobuf/blob/c952272e4878541027c279e0a6845b0cd8f5083b/src/runtime/arena.rs#L136-L184) · [Message clearing](https://github.com/mingley/pure-protobuf/blob/c952272e4878541027c279e0a6845b0cd8f5083b/src/runtime/layout.rs#L187-L193)

## CPU and allocations

Each group starts by constructing and strictly parsing one owned message, reads its typed values after every parse, and drops the owner at the end. The 16-use group calls strict `clear_and_parse` for its remaining 15 inputs. Google C/upb uses one arena and message per group, calls `upb_Message_Clear` before each reuse, and passes `kUpb_DecodeOption_CheckRequired` on every decode. Its six field pointers are resolved before timing. C/upb was measured on the six-scalar fixture only.

| Fixture and backend | Repeat median ns/input, fresh / group of 16 | Paired fresh / grouped CPU, first and repeat | Rust live requested bytes before final drop, after 1 / 16 / 256 parses |
| --- | ---: | ---: | ---: |
| Six scalars, pbrs | 180.19 / 122.19 | 1.491× / 1.461× | 310 / 310 / 310 |
| Same six typed reads, C/upb | 95.01 / 80.15 | 1.186× / 1.182× | One 360-byte arena request at every group size |
| Empty message, pbrs | 47.94 / 15.82 | 3.176× / 3.023× | 208 / 208 / 208 |
| Required ID plus field 64, pbrs | 182.79 / 129.05 | 1.469× / 1.430× | 1,364 / 1,364 / 1,364 |
| Oneof replacement and repeated scalar, pbrs | 404.79 / 396.41 | 1.070× / 1.010× | 1,532 / 3,668 / 38,228 |
| Nested required child, pbrs | 163.21 / 117.34 | 1.334× / 1.392× | 372 / 2,322 / 33,522 |
| One string map entry, pbrs | 221.85 / 198.00 | 1.158× / 1.148× | 553 / 4,705 / 71,905 |

All 24 Rust six-scalar pairs favored reuse. The oneof/repeated control varied most: in the second half of the repeat the fresh/grouped ratio fell to 0.940×. The C/upb-to-Rust paired CPU ratio was 0.526× and 0.528× at group size 1, and 0.655× and 0.653× at group size 16. Compare endpoint lifetimes consistently when using this result. The caller must finish consuming the current message before overwriting it. Measurements cover one host and do not measure sustained concurrent traffic or allocator RSS.

The Rust allocator meter measures both cumulative requested bytes and requested bytes still live after the last parse, before dropping the owner. Reallocation contributes its new size to cumulative requests and its net change to live bytes. The C allocator hook counts requests and free calls. These meters run separately from timing. Each mode warmed up for 4,096 operations, then measured 80,000 calls per process on one CPU. Each capture rotated fixture order and balanced arms over 12 blocks; the repeat reversed their order. Both captures recorded zero cgroup throttle events. CPU medians per mode and medians of paired ratios are computed separately.

The generated-caller controls verified that scalar fields absent from the next input return to defaults, clearing a map removes the prior key, and prior oneof, repeated and nested fields disappear. They also rejected a missing required field, an incomplete required child, and malformed scalar wire data. C/upb verified the typed digest and rejected a truncated fixed64 after a clear. [Rust probe](probe.rs) · [Direct C peer](peer.c) · [Build records](builds.json)

## Replay

Check the archive and regenerate both reports from this directory.

~~~sh
sha256sum -c SHA256SUMS
tar -xzf observations.tar.gz
python3 -B report.py first second
~~~

Use Rust/Cargo 1.100.0, protoc 35.1, a Linux host and cached Cargo dependencies for a new offline build. Set `REPO` to a checkout of `c952272e4878541027c279e0a6845b0cd8f5083b`, `WORK` to a new directory and `CPU` to an available logical core. The builder needs the pinned Google 4.35.1-release C archive and include directory, and checks both hashes. The earlier lifecycle fixture documents how to prepare them. [Google peer preparation](../README.md#replay-locally)

~~~sh
python3 build.py --repo "$REPO" --crate "$REPO" --work "$WORK" --headers "$UPB_HEADERS" --archive "$UPB_ARCHIVE"
python3 capture.py --work "$WORK" --cpu "$CPU" --output "$WORK/first"
python3 capture.py --reverse --work "$WORK" --cpu "$CPU" --output "$WORK/second"
python3 -B report.py "$WORK/first" "$WORK/second"
~~~
