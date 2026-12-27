# The taint engine

This folder is the library that finds the flows, and the small program `flow`
for tests and for work on the engine. The user of the product runs
`panopticode`, which calls this library.

**Input.** One or more folders with Flow IR (`proto/flowir.proto`): facts about
the functions of a repository, written by a frontend. One or more rule files
(TOML): sources, sinks, and what library functions do with a value.

**Output.** A findings file (JSON): for each source and sink the best route,
its guesses, and its tier. `flow check-routes` proves each route again from the
facts and the rules. With `--stats`, `flow run` also writes what the solve did.

**How it works.** The solver goes through the call graph from the callees to the
callers. For each function it makes a summary: rows that say which input reaches
which output or sink. A call uses the rows of its callee. Functions that call
each other are solved in rounds until no row changes.

**Settings.** `Settings::product()` is what the product uses, and the default of
`flow run`. `--settings bare` starts from the library defaults: most tests use
it, because they turn on one switch at a time. `flow run --help` has the list.

## Tests

```sh
cd core
cargo test -p panopticode-flow
cargo test -p panopticode-flow --test sink_at_call
```

Most tests build a small program with `ir::FuncBuilder` and read the findings. The
tests of the command line start the program `flow`.

## Source files

| File in `src/` | What it does |
|---|---|
| `main.rs`, `cli.rs` | the commands, the options, the findings file |
| `engine.rs` | load, prepare and solve, for another program |
| `settings.rs` | each switch and limit, and the product settings |
| `run_stats.rs` | the statistics of a run |
| `load.rs`, `ir.rs` | read the Flow IR; the program in memory |
| `catalog.rs`, `keys.rs`, `ports.rs` | the rules; keys in rules; one finding for each part of a source |
| `like.rs` | the rows of a known function for calls with the same types |
| `captures.rs`, `variables.rs` | places of captured variables; variables with one value |
| `one_body.rs`, `uncalled.rs` | one summary for equal functions; records that no call needs |
| `implementers.rs`, `function_types.rs` | targets of interface calls; types that lead to a function |
| `prints.rs`, `format_verbs.rs` | what a printing function shows of a value |
| `algebra/` | paths, ports, weights and labels, and how two rows join |
| `solve/mod.rs` | the order of the functions, the rounds, the findings and their routes |
| `solve/local.rs` | the solve of one function |
| `solve/local/sinks_at_call.rs`, `sink_rows.rs`, `covered.rs` | a sink counts at its call; rows to sinks; facts that a wider fact covers |
| `solve/local/checked.rs`, `overwrites.rs`, `objects.rs`, `structs.rs` | checks, overwritten places, writes into objects, parts of a struct |
| `solve/order.rs`, `places.rs`, `signatures.rs` | when a step runs; functions in shared places; targets by type |
| `solve/walk.rs`, `frames.rs`, `hops.rs` | the way from a source to its sinks, and the steps of a route |
| `solve/parallel.rs`, `shared_arena.rs` | several threads with the result of one |
| `check.rs` | the check of the routes |
| `trace.rs`, `why_not.rs`, `refuted.rs` | show the solve of a function; why there is no flow; leave out refuted steps |
| `alloc.rs`, `mem.rs`, `probe.rs`, `say.rs` | memory, counters and timers, lines on stderr |
