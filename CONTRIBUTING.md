# Contributing

## The parts

The cargo workspace has two crates. Its root is `core/`, so the build output is
in `core/target/`.

| folder | content |
|---|---|
| [`core/`](core/) | the program `panopticode`: all commands, and the analysis `taint`. The commands `scan`, `links`, `ask` and `diff` are in `core/src/scan/`, and all that depends on a language is in `core/src/scan/language/` |
| [`flow/`](flow/) | the engine of `scan`, over Flow IR. Its binary `flow` is for tests and for work on the engine |
| [`rules/`](rules/) | the rule files of `scan`. The build puts them into the program |
| [`proto/`](proto/) | the formats that the frontends write and the engine reads |
| [`testdata/`](testdata/) | prepared facts and test programs |

## Requirements

- Rust stable. CI uses the latest stable.
- `protoc`, the Protocol Buffers compiler. The build compiles `proto/` with
  prost-build, and without `protoc` it fails with
  ``Could not find `protoc`.`` See
  [Build from source](README.md#build-from-source) for how to install it.
- `python3` and `perl`, which `scripts/e2e-core.sh` uses for its assertions.

Building and `cargo test` need no Go, Node, Postgres or Docker.

## Build and test

```bash
cargo build --manifest-path core/Cargo.toml    # binary: core/target/debug/panopticode
cargo test  --workspace --manifest-path core/Cargo.toml
NOBUILD=1 scripts/e2e-core.sh                  # `taint` on testdata/cgf
scripts/determinism.sh                         # `taint` gives the same bytes each time
```

`scripts/e2e-core.sh` runs `cargo build` first unless `NOBUILD=1` is set. It
runs the engine against the golden CGF in [`testdata/cgf/`](testdata/cgf/README.md),
so it needs no frontend. Run all four before you send a change.

`scripts/determinism.sh` builds a release binary, runs `taint` with one thread
and with eight, and compares the output byte for byte. When your change must not
change any result, set `BASE` to a binary from before your change.

CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) has three jobs on
Ubuntu:

- the build, the tests and `e2e-core.sh`, then
  `cargo clippy --workspace --all-targets`, which does not fail the run;
- a scan of `examples/shop` and the exam (see below), with Go and `pc-fe`;
- both Docker images.

The last two use the release of the frontend that the `Dockerfile` names. After
a release of [panoptife-go](https://github.com/panoptiorg/panoptife-go), change
`FRONTEND` in the `Dockerfile` and `PC_FE_VERSION` in `docs/changes.md`.

## The exam: how good is `scan`?

`cargo test` shows that the engine does what the tests say. The exam shows how
many real routes it finds in the test programs of `testdata/exam`, and how many
wrong ones it reports. It needs Go and `pc-fe`:

```bash
cargo build --release --manifest-path core/Cargo.toml
scripts/exam.py --panopticode core/target/release/panopticode
```

Run it before and after a change of the engine or of the rules, and compare.
[testdata/exam/README.md](testdata/exam/README.md) says how to read the table,
how to see the lost and the false pairs, and how to add a program.

## Add a rule row

The built-in rules of `scan` are in [`rules/`](rules/README.md). Only public
libraries belong there.

1. Put the row into the file for its topic, in the folder of its language. [docs/rules.md](docs/rules.md)
   describes the keys.
2. If a row for Go names a new public module, add the module to
   `rules/go/modules.txt`.
3. Test the row on a small service: run `scan` without and with the row, and
   compare the routes.
4. Add a test in `flow/tests/`. [`sink_at_call.rs`](flow/tests/sink_at_call.rs)
   shows the form: build a small program, give it the row, and check the
   findings. Show a call where the row applies and a call where it must not.
5. Run `cargo test`. [`rule_files.rs`](flow/tests/rule_files.rs) checks that
   all files load, that no row is there twice, and that each name belongs to the
   standard library or to a listed module.

## Add a limit test

A limit is a route that the analysis does not find, or a wrong route that it
shows. [docs/limitations.md](docs/limitations.md) lists them with an example
each.

1. Add a function to a package in `testdata/exam` that shows the limit, with a
   value that arrives and a value that does not.
2. Run `scripts/exam.py --write-truth`, and read the new lines of `truth.txt`.
3. Check the result with `scripts/exam.py --show lost <package>` (a route that
   is not found) or `--show false <package>` (a wrong route).
4. Add the example to `docs/limitations.md`. When you remove a limit, remove its
   example there.

## Regenerating testdata

`testdata/cgf/` is extracted from fixtures that live in the frontend
repositories. [`scripts/regen-testdata.sh`](scripts/regen-testdata.sh) rebuilds
it and is the only test script that needs them. It expects
[panoptife-go](https://github.com/panoptiorg/panoptife-go) and
[panoptife-ts](https://github.com/panoptiorg/panoptife-ts) checked out next to
this repository, with both frontends built:

```bash
PC_FE=../panoptife-go/bin/pc-fe PC_FE_TS=../panoptife-ts/bin/pc-fe-ts \
  scripts/regen-testdata.sh
```

The script's header shows how to build the frontends and lists the variables
that override these paths. Afterwards, record the frontend commits in
[`testdata/cgf/README.md`](testdata/cgf/README.md#provenance) and rerun
`scripts/e2e-core.sh`.

`testdata/flow/` has the Flow IR of small Go services, so that the tests of
`scan` need no Go. [Its README](testdata/flow/README.md) says which code each
folder comes from. `pc-fe build --flow-ir <dir>` writes these files.

## Changing the proto

`proto/` here is canonical. Each frontend vendors a copy, records the
panopticode commit it was taken from in `proto/PROTO_VERSION`, and checks for
drift with `scripts/check-proto.sh`.

- `cgf.proto`: copy it into both frontends, and regenerate `testdata/cgf/`.
- `flowir.proto`: copy it into panoptife-go, and regenerate `testdata/flow/`.
- `summary.proto` and `cgstore.proto`: only panoptife-go has a copy.
