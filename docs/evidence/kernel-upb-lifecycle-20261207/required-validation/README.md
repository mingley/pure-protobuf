# Required-field checks in the Google-generated Rust kernel

On a six-scalar message with no required fields, public strict parsing used 1.023× and 1.011× the process CPU of partial parsing in two paired captures. The second capture’s final six pairs favored strict parsing at 0.980×. Both modes requested four allocations totaling 310 bytes. This local difference accounts for little of the previously observed gap to Google's kernels. Keep strict validation in the production comparison. [Earlier comparison with C/upb and C++](../borrowed-fields/README.md)

Both calls used shipping pbrs at `3c86a3d`, unmodified protoc 35.1 Rust bindings, identical bytes and typed getters, and created and dropped an owned message. The primary `cases.Scalars` fixture contains six proto3 fields with implicit presence and occupies 23 bytes. The other two are valid proto2 controls from the [schema](controls.proto).

| Fixture | First median ns, strict / partial | Repeat median ns, strict / partial | Paired median strict / partial, first and repeat | Pairs favoring partial | Allocation requests / requested bytes per call in either mode |
| --- | ---: | ---: | ---: | ---: | ---: |
| Six scalar fields, all six getters | 169.52 / 166.24 | 170.30 / 171.94 | 1.023× / 1.011× | 11/12 and 8/12 | 4 / 310 |
| Required and optional scalar, both getters | 83.76 / 81.80 | 84.02 / 81.95 | 1.014× / 1.017× | 9/12 and 8/12 | 4 / 242 |
| Parent with present required child field, three scalar reads | 154.88 / 147.46 | 156.00 / 147.85 | 1.047× / 1.038× | 11/12 and 9/12 | 7 / 372 |

For nonempty input the generated message enters the same arena decoder in both modes. Strict parsing also walks present messages and checks required fields. The two required-field fixtures explain why simply skipping that work would change public behavior. The benchmark times whole calls and cannot assign every nanosecond to one function. [Public parse entries](https://github.com/mingley/pure-protobuf/blob/3c86a3d78bef8e9ffedd9012045aa7c24d258be4/src/message.rs#L26-L51) · [Completion checks](https://github.com/mingley/pure-protobuf/blob/3c86a3d78bef8e9ffedd9012045aa7c24d258be4/src/runtime/decode.rs#L42-L70)

| Untimed public check | Strict `parse` | `parse_dont_enforce_required` |
| --- | --- | --- |
| Complete six scalars, required scalar, parent with complete child | All typed values and re-encoded bytes match | Same |
| Nonempty root with only its optional marker | Error | Preserves marker, required field absent |
| Optional child absent in nonempty parent | Accepts, child absent | Same |
| Child present but empty or carrying only an optional marker | Error | Preserves child with required field absent |
| Two occurrences of the same child, later occurrence supplies required field | Accepts both merged child values | Same |
| Truncated scalar fixed64, root varint or nested varint | Error | Error |

Each capture rotates the three fixtures over 12 blocks, alternating which mode runs first. The repeat reverses the mode order and shifts fixture order. Each child process warms up 20,000 parses and measures 200,000 on CPU 2. The same compiled loop calls the selected operation through a black-boxed function pointer on every iteration, hides the input from constant folding, and checks the sum of getter digests. The optimized loop contains the indirect call inside its back edge. Paired ratios use each block’s strict/partial CPU time before taking their median. The separate nanosecond columns are independent medians. A separate allocator-instrumented binary checks 256 and 512 calls per shape and mode. Both captures recorded zero new cgroup throttles on one shared Linux x86-64 host. [Probe and control assertions](probe.rs) · [Build identities](builds.json)

## Replay

Inspect and reproduce the recorded summaries from this directory.

~~~sh
sha256sum -c SHA256SUMS
tar -xzf observations.tar.gz
python3 report.py first second
~~~

For fresh captures, set `REPO` to a checkout of the pinned source, `WORK` to a new directory, and `CPU` to an available Linux logical core. Use Rust/Cargo 1.100.0, protoc 35.1 and cached dependencies from `probe.lock` for the offline release build. The builder verifies the scalar input and binding hashes, regenerates the required-field control bindings and runs both binaries’ control assertions.

~~~sh
python3 build.py --repo "$REPO" --crate "$REPO" --work "$WORK"
python3 capture.py --binary "$WORK/cpu" --meter "$WORK/meter" --cpu "$CPU" --output "$WORK/first"
python3 capture.py --reverse --binary "$WORK/cpu" --meter "$WORK/meter" --cpu "$CPU" --output "$WORK/second"
python3 report.py "$WORK/first" "$WORK/second"
~~~
