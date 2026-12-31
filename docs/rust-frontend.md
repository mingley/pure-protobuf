# Can pbrs compile .proto files without protoc?

Not directly. `Config::compile_protos` runs `protoc`. No Rust parser reviewed so
far supports everything that `pbrs` needs, so none is a dependency.

You can still build without `protoc` on the machine. Compile your schema once,
commit the descriptor set, and
[generate from that](guides/codegen.md#build-without-protoc).

The rest of this page records the search for a Rust parser. It describes the
source of three libraries on September 23, 2026. They may have changed since.

**On this page**

- [What a parser must support](#what-a-parser-must-support)
- [Libraries reviewed](#libraries-reviewed)
- [The plan](#the-plan)

<a id="contract-for-a-full-profile-frontend"></a>

## What a parser must support

It must turn `.proto` files into a complete `FileDescriptorSet`, with all
imports, source locations and custom options, and produce the same result every
time. That includes:

- proto2, proto3, Edition 2023 and Edition 2024
- public imports and `import option`
- file names relative to the include directory, also when two files share a name
- visibility, naming rules and inherited features
- acceptance and rejection of the
  [Edition 2024 test schemas](../tests/fixtures/edition2024/README.md)

Its output, and the Rust code generated from it, must match `protoc` for
[multi-file layouts](codegen-layout.md) and the
[generator tests](../tests/pbrs_build.rs).

As a build dependency of `pbrs`, it must also support Rust 1.85, have a
compatible license, and contain no C code, including in its own dependencies.

<a id="reviewed-source-not-an-integration-proof"></a>

## Libraries reviewed

None supports Editions. Two accept proto2 and proto3, and `protofish` accepts
proto3 only. We read
their source and did not install or run them, and we did not check the licenses
or Rust versions of their dependencies.

### protox

Version [0.9.1](https://github.com/andrewhickman/protox/tree/8a9e5a9b80e76a406c67c37b5ba08f321f851bd0),
December 2, 2025. MIT or Apache-2.0, Rust 1.74 ([manifest](https://github.com/andrewhickman/protox/blob/8a9e5a9b80e76a406c67c37b5ba08f321f851bd0/protox/Cargo.toml#L1-L43)).
This is the closest match.

- Its [compiler](https://github.com/andrewhickman/protox/blob/8a9e5a9b80e76a406c67c37b5ba08f321f851bd0/protox/src/compile/mod.rs#L93-L109)
  includes imports and source locations.
- It can [encode the raw descriptors](https://github.com/andrewhickman/protox/blob/8a9e5a9b80e76a406c67c37b5ba08f321f851bd0/protox/src/compile/mod.rs#L186-L240),
  and an [upstream test](https://github.com/andrewhickman/protox/blob/8a9e5a9b80e76a406c67c37b5ba08f321f851bd0/protox/tests/compiler.rs#L278-L335)
  shows that custom options survive.
- **Missing:** the [grammar](https://github.com/andrewhickman/protox/blob/8a9e5a9b80e76a406c67c37b5ba08f321f851bd0/protox-parse/src/parse/mod.rs#L62-L76)
  accepts proto2 and proto3 only, also in a
  [July 2026 revision](https://github.com/andrewhickman/protox/blob/3e33003f90ba0708e996d9d95a9efaeeca2ca320/protox-parse/src/ast/mod.rs#L11-L16).
- **Missing:** [imports](https://github.com/andrewhickman/protox/blob/8a9e5a9b80e76a406c67c37b5ba08f321f851bd0/protox-parse/src/parse/mod.rs#L205-L240)
  do not support `option`.
- **Not checked:** complete import sets, and files that share a name.

### protobuf-parse

Version [3.7.2](https://github.com/stepancheg/rust-protobuf/tree/4cb84f305c05f0376ff51b555a2740c5251c1280),
March 10, 2025. MIT, no minimum Rust version declared ([manifest](https://github.com/stepancheg/rust-protobuf/blob/4cb84f305c05f0376ff51b555a2740c5251c1280/protobuf-parse/Cargo.toml#L1-L26)).

- Its [pure Rust parser](https://github.com/stepancheg/rust-protobuf/blob/4cb84f305c05f0376ff51b555a2740c5251c1280/protobuf-parse/src/parser.rs#L26-L68)
  does not use `protoc`, and it records
  [public imports and extensions](https://github.com/stepancheg/rust-protobuf/blob/4cb84f305c05f0376ff51b555a2740c5251c1280/protobuf-parse/src/pure/convert/mod.rs#L608-L656).
- **Missing:** the [grammar](https://github.com/stepancheg/rust-protobuf/blob/4cb84f305c05f0376ff51b555a2740c5251c1280/protobuf-parse/src/pure/parser.rs#L479-L519)
  accepts proto2 and proto3 only, and the
  [bundled descriptor](https://github.com/stepancheg/rust-protobuf/blob/4cb84f305c05f0376ff51b555a2740c5251c1280/protobuf-parse/src/proto/google/protobuf/descriptor.proto#L61-L91)
  has no editions.
- **Missing:** the [descriptor set API](https://github.com/stepancheg/rust-protobuf/blob/4cb84f305c05f0376ff51b555a2740c5251c1280/protobuf-parse/src/parser.rs#L100-L125)
  leaves out imports. The lower-level API is
  [marked unstable](https://github.com/stepancheg/rust-protobuf/blob/4cb84f305c05f0376ff51b555a2740c5251c1280/protobuf-parse/src/lib.rs#L1-L12).
- **Missing:** source locations.

### protofish

Version [0.5.3](https://github.com/Rantanen/protofish/tree/858e54fe68571bf02d85ebeb7117b9e23a196d49),
from an untagged commit of December 6, 2025. MIT or Apache-2.0, no minimum Rust
version declared ([manifest](https://github.com/Rantanen/protofish/blob/858e54fe68571bf02d85ebeb7117b9e23a196d49/Cargo.toml#L1-L20)).

- It decodes messages at runtime. It does not produce descriptor sets.
- **Missing:** the [grammar](https://github.com/Rantanen/protofish/blob/858e54fe68571bf02d85ebeb7117b9e23a196d49/src/proto.pest#L50-L97)
  requires proto3.
- **Missing:** the [parser](https://github.com/Rantanen/protofish/blob/858e54fe68571bf02d85ebeb7117b9e23a196d49/src/context/parse.rs#L14-L63)
  ignores imports and file options.

<a id="bounded-route-if-a-reduced-profile-is-approved"></a>

## The plan

The [current proposal](decisions/rust-frontend-route.md) is to add the missing
features to `protox` in its own project, in small steps, and not to write a
parser in this repository. The maintainer has not approved it yet, and no code
exists.

An optional method for proto2 and proto3 alone could come first. It would have
to follow these rules:

- It has its own name. `compile_protos` keeps using `protoc`, and neither falls
  back to the other.
- It fails with an error on Editions and on options it cannot resolve.
- It keeps file names, atomic writes, Cargo rebuild tracking and all stub modes.
- Its results match `protoc` on nested and public imports, files that share a
  name, custom options, comments and malformed input.

A [fixed set of schemas](../tests/frontend_corpus/README.md) is ready to compare
a candidate with `protoc`. Without a candidate, a pass only checks the reference
output.

## Next steps

- [Generate from a saved descriptor set](guides/codegen.md#build-without-protoc).
- [Check Edition 2024 support](edition-2024.md) in the generator.
- [Read the decision record](decisions/rust-frontend-route.md).
