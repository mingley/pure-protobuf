# Contributing

Thanks for helping. This page takes you from a clone to a tested change.

## Set up

Install [Rust](https://rustup.rs) and
[`protoc` 35.1](https://github.com/protocolbuffers/protobuf/releases/tag/v35.1).
Rustup picks the pinned toolchain for you.

```sh
git clone https://github.com/mingley/pure-protobuf
cd pure-protobuf
cargo test --locked -p pbrs --lib
```

## Make a change

1. **Find your way around.** The [architecture](docs/architecture.md) shows
   where each part lives. The [decisions](docs/decisions/README.md) explain why.
2. **Pick something.** [Open work](TODO.md) lists the most useful improvements.
3. **Test it.** [Check a change](docs/documentation-map.md) gives the commands
   for each area. Read the [unsafe invariants](docs/unsafe-invariants.md) before
   changing ownership or pointers.
4. **Write it down.** Add a line to the [changelog](CHANGELOG.md) when users
   will notice, and update the guide they would read.

## Change performance

Measure before and after with the [benchmark commands](docs/benchmarks/running.md).
Keep the raw samples, one row per block, in a dated folder under
`docs/evidence/`, and add it to the [evidence index](docs/evidence/README.md).
Report what got slower too.

The charts and the tables beside them come from those samples. After changing
which study supplies the published numbers, redraw them:

```sh
python3 docs/benchmarks/charts.py
```

## Write documentation

- Start with what the reader wants to do, then show the code.
- Mark a code block with its file, such as `rust file=build.rs`, in the
  getting-started guides. Tests build and run those files.
- Link to the evidence for any speed claim, and name the peer.

```sh
cargo test --locked -p pbrs --test documentation --test onboarding
```

## Release

Maintainers follow the [release procedure](docs/RELEASE.md). Report security
problems [privately](SECURITY.md).
