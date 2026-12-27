# I use 0.5.0. What do I have to do?

For `taint` and the other commands of 0.5.0: update the download name and read
about the new facts of the frontend. Nothing else is necessary. For the new
analysis `scan`, read [how-it-works.md](how-it-works.md).

## What is the same

The commands of 0.5.0, their options, the catalog, the output formats and the
exit codes.

## What changed

**Names of the Linux files of a release.** They end in
`-unknown-linux-musl.tar.gz` and not in `-unknown-linux-gnu.tar.gz`. The
program is static. Change the name in your download scripts.

**Go to build the frontend.** `pc-fe` 1.0.0 needs Go 1.26 or later.

**Facts of `pc-fe` 1.0.0.** No option of `pc-fe` 0.3.3 is gone. The CGF of
1.0.0 can differ from the CGF of 0.3.3, so a result of `taint` can differ too:

- more facts about fields of embedded structs, and one more target for a method
  of a generic type;
- two method values of one interface method list the targets of both;
- Kafka callbacks that share one interface method get the topics of both;
- entries of equal rank now have a fixed order (in 0.3.3 it could change from
  run to run);
- only with `--http-seed-request`: the parameters of HTTP middleware are starts
  too.

To see the effect on your code, run `taint` one time with each frontend and
compare the results.

**The summary store** (`taint --store` and `impact`). A store belongs to one
text of the catalog, and comments in the built-in catalog changed. So with the
built-in catalog the first run computes all summaries again. The result is the
same.

**Exit code 4** is new. Only the new commands use it: there is no result,
because a limit was reached or the frontend failed.

## If you want `scan`

`scan` is a second analysis, for services in Go, TypeScript and JavaScript, with
Svelte and JSX. It joins them at gRPC, HTTP, GraphQL and Kafka calls. It is more
exact than `taint`, so start with it when you begin something new. For Go it needs
`pc-fe` 1.0.0 and Go on the `PATH`; for TypeScript `pc-fe-ts` 1.0.0 and Node.js. See
[cli.md](cli.md#scan).

`taint` stays in all versions 1.x, and version 2.0.0 will remove it. Plan your
move to `scan` before that. Use `taint` too when you want React or Svelte pages and
Go services in one program, with your own catalog.

`scan` does not read the catalog of `taint`. It has its own
[rule files](rules.md), and the built-in ones are on by default. If you have a
catalog of your own, write its rows again:

| catalog of `taint` | rule file of `scan` |
|---|---|
| `selector_regex` | `callee`: an exact name, or the start of a name and `*`. No regular expressions |
| `[[sources]]` | `[[source]]` with `callee` and `out` |
| `[[sinks]]` with `class` | `[[sink]]` with `callee`, `arg` and `class` |
| `arg = "any"` | one `[[sink]]` row for each argument |
| `[[propagators]]` | `[[summary]]` with `from`, `to` and `flow` |
| `[[sanitizers]]` | `[[neutral]]` for a function that gives a fixed result; `barrier_types` of a `[[class]]` for a type that is harmless |
| `[[error_wrappers]]` | nothing for `errors`, `fmt` and the [error libraries that the rules know](../rules/README.md#libraries-that-the-rules-know); for another library, one `[[summary]]` row for each argument that goes into the error |
| `[severity]` | nothing: SARIF has `warning` for a strong route and `note` for one with a guess |

Rows for the standard library and many public libraries are built in. Start with
your own libraries. A baseline or a script for the output of `taint` does not
work with the output of `scan`.
