# CLI reference

```
panopticode <COMMAND> [OPTIONS]
panopticode --version
```

| command | analysis | what it does | needs |
|---|---|---|---|
| [`scan`](#scan) | Go and TypeScript services | find the routes of one or more services, print them as text, JSON or SARIF | Go and `pc-fe`, or Node.js and `pc-fe-ts` |
| [`links`](#links) | Go and TypeScript services | join scanned services at the calls between them | results |
| [`ask`](#ask) | Go and TypeScript services | answer questions about results | results |
| [`diff`](#diff) | Go and TypeScript services | show what a change does to the data flows | the same as `scan`, and git |
| [`taint`](#taint) | all languages | load CGF, find chains, print them as JSON, text or SARIF | CGF folders |
| [`graph-dump`](#graph-dump) | all languages | counts of what was loaded | CGF folders |
| [`summary`](#summary) | all languages | debug print of computed summaries | CGF folders |
| [`extract`](#extract) | all languages | run the Go frontend | `pc-fe` |
| [`impact`](#impact) | all languages | merge request mode with a warm summary store | git, `pc-fe`, a store folder |
| [`query`](#query) | all languages | questions about a call graph in Postgres | Postgres |

The two analyses are separate. `scan` reads [Flow IR](flow-ir.md) and uses
[rule files](rules.md). `taint` reads [CGF](cgf.md) and uses a
[catalog](catalog.md).

## Exit codes

| code | meaning |
|---|---|
| 0 | done, also when nothing was found |
| 1 | an error, printed as `Error: ...` on stderr. For example: a folder without a service, a wrong rule file, an unknown service, an unreadable catalog, a `--cgf` folder without files, a missing or failed `pc-fe` in `extract` and `impact` |
| 2 | wrong arguments, also a class in `--fail-on` or a kind in `--kinds` that no rule has |
| 3 | `--fail-on` matched. The output was written |
| 4 | `scan` and `diff`: no result, because a limit was reached or the frontend failed. `ask`: the service has no result |

When a service of a `scan` has no result and another has a route that
`--fail-on` names, the code is 4.

## scan

```
panopticode scan [OPTIONS] [FOLDER]...
```

Each folder is a service. Without a folder, `scan` reads the current folder. The
files of the folder tell the language, and one call can have services of both
languages:

| language | the folder has | `scan` needs |
|---|---|---|
| Go | `go.mod` | `go` on the `PATH`, the frontend `pc-fe`, and a module that builds |
| TypeScript, JavaScript, Svelte, JSX | `package.json` or `tsconfig.json`, and no `go.mod` | Node.js, the frontend `pc-fe-ts`, and the installed packages (`node_modules`) |

`--language typescript` scans the TypeScript code of a folder that has `go.mod`
too. No code of the service runs.

```sh
panopticode scan ./orders ./web      # a Go module and a TypeScript project
```

Without `node_modules` in the folder or above it, the types of the libraries are
not known, and many routes are missing. `scan` then prints the command that
installs the packages, for example `npm ci --ignore-scripts`, and `scan.json` has
this command in `missing_packages`.

For a TypeScript repository with several packages, give the root folder. The
scan does not read a package that is outside of the given folder.

The services are joined with each other, and with the results that exist in the
results folder. See [many-services.md](many-services.md). A service that did not change is not
scanned again.

Progress lines go to stderr. The routes go to stdout.

When a result does not have everything because of a limit, the text output says
so at its end. With `json` and `sarif` the sentence goes to stderr.

A scan writes only to its [results folder](#results-folder) and to a temporary
folder that it removes; the program `go` also writes to its own caches. It does
not write into a folder with files that are not from a scan.
[What runs on your machine](#what-runs-on-your-machine) names the programs that
it starts.

| option | default | effect |
|---|---|---|
| `--name <NAME>` | folder name | name of the service (only with one folder) |
| `--jobs <N>` | 1 | services that are scanned at the same time |
| `--join-later` | off | join each scanned service only with the results that are there, and do not join the other services again. For many commands with one results folder: run [`links`](#links) after all of them |
| `--results <DIR>` | `panopti-results` | the results folder |
| `--language <go\|typescript>` | by the files of the folder | language of the services, for a folder with the files of both languages |
| `--go-frontend <PROGRAM>` | `pc-fe` | the frontend for Go |
| `--ts-frontend <PROGRAM>` | `pc-fe-ts` | the frontend for TypeScript, JavaScript, Svelte and JSX |
| `--rules <PATH>` | none | own rule file, or a folder of `*.toml`. Repeatable. See [rules.md](rules.md) |
| `--leave-out <REGEX>` | none | own libraries that stay a black box (import path, or name of the package) |
| `--level <1-4>` | 1 | first level to try, see [memory and time](many-services.md#memory-and-time) |
| `--threads <N>` | 1 | threads of the engine. Same result, more memory |
| `--memory-mb <MB>` | 14000 | memory limit of the engine. The frontend tries to stay below it, and can go over it |
| `--minutes <N>` | 30 | time limit for each level, and also for the frontend and for `go list` |
| `--keep` | off | keep the facts and rule files of the scan in the results folder |
| `--force` | off | scan again, also when nothing changed |
| `--format <text\|json\|sarif>` | `text` | what stdout holds |
| `--guesses` | off | show also the routes that have a guess |
| `--fail-on <class,...\|any>` | none | exit 3 when a shown route ends at one of these classes |

`any` means each class, but not a request to another service. A route with the
mark `[checked]` never fails the run. The classes are these, and the classes of
your own rules:

| class | where the data arrives |
|---|---|
| `sql` | in the text of an SQL statement |
| `exec` | in the name or an argument of a program that the service starts |
| `html` | in the HTML of a page, also as the answer of a server (TypeScript) |
| `redirect` | in the address that a page or an answer leads to (TypeScript) |
| `file` | in the path of a file, or in the key of an object of S3 or MinIO |
| `file_data` | in the content of a file or an object |
| `http` | in the address of an outgoing HTTP request |
| `http_data` | in the headers, the body or the form of an outgoing HTTP request |
| `queue`, `cache`, `search` | in a message, a cache or a search engine |
| `log` | as text in a log line or a tracing span |
| `log_data` | in a log line, not as text: for example a number. The output shows it as `log` |
| `database` | in a value that a statement binds. Only with `rules/go/optional/database-values.toml` |

### Text output

One block for each start, one line for each place:

```text
gRPC orders.Server.ListOrders  (server.go:128)
  sql    store.go:49  <- Page.SortBy
  log    server.go:136  <- Status  [checked]
```

In a TypeScript project, the function has the name of its file, and the address
that a caller uses comes after `of`:

```text
HTTP handler server.ts:$1 of POST /notes  (src/server.ts:11)
  http   src/notes.ts:27  <- body.friend
```

`$1` is a function without a name. `{}` in an address is a parameter:
`GET /notes/{}` is `app.get("/notes/:id", …)`.

`<- Page.SortBy` names the field of the request that arrives. `[likely]` and
`[guess]` give the level of the route; a line without them is `sure`.
`[checked]` says that a check or a conversion on the way makes the data harmless
for this place, for example a number in an SQL statement. A service shows
at most 50 lines; the rest is in the JSON output.

### JSON output

```sh
panopticode scan orders --format json
```

The document has `version` (1) and `services`. When a service has no result, it
is in the list `no_result` with its `name` and the `reason`, and not in
`services`. Each service has:

| key | meaning |
|---|---|
| `name` | name of the service |
| `project` | the origin URL of the repository, or the path of the folder |
| `commit` | the commit that was read; empty without git |
| `changed` | `true` when files with code had changes that are not in the commit (only then) |
| `folder` | the folder of the service below the root of the repository, with `/` at the end; empty for the root |
| `level` | the level of the scan, for example `all values` |
| `too_large` | functions that were too large (only when there are some) |
| `broken_files` | files with a syntax error, with the line: `src/a.ts:4` (only when there are some) |
| `always` | places that get each whole gRPC request through an interceptor (only when there are some) |
| `routes` | the routes |

One route of `examples/shop`:

```json
{
  "id": "9da4d84821f50670aac9c218e9d1fa15",
  "level": "sure",
  "kind": "sql",
  "class": "sql",
  "start": {
    "kind": "grpc",
    "method": "(*example.com/shop/orders.Server).ListOrders",
    "contract": "/shop.orders.v1.OrdersService/ListOrders",
    "fields": ["Page.SortBy"]
  },
  "end": {
    "file": "store.go",
    "line": 49,
    "function": "(*example.com/shop/orders.Store).List",
    "rule": "(*database/sql.DB).QueryContext"
  },
  "steps": [
    …
    {
      "file": "store.go",
      "line": 48,
      "function": "(*example.com/shop/orders.Store).List",
      "what": "joins texts"
    },
    {
      "file": "store.go",
      "line": 49,
      "function": "(*example.com/shop/orders.Store).List",
      "what": "ends in (*database/sql.DB).QueryContext"
    }
  ],
  "guesses": [],
  "checks": [],
  "checked": false
}
```

| key | meaning |
|---|---|
| `id` | the same for the same route in a later scan, also when lines move |
| `level` | `sure`, `likely`, `guess` or `weak`, see [how-it-works.md](how-it-works.md#guesses) |
| `kind` | the kind of the end, or the class of an own rule. `call` is a request to another service |
| `class` | the class of the rule, as `--fail-on` takes it |
| `start.kind` | `grpc`, `graphql`, `http`, `handler`, `message` or `value` |
| `start.method` | the function where the data comes in |
| `start.contract` | the API method: for gRPC its full name on the wire, else a key. Empty for other starts |
| `start.addresses` | the addresses that callers use, for example `["GET /notes/{}"]`. Only when the frontend knows them |
| `start.fields` | fields of the input that arrive; empty for the whole input or one value. For an HTTP handler, a name starts with the part of the request: `query.sort`, `body.text`, `path.id`. When only the part is known, it is alone: `body` |
| `end.file`, `end.line` | the end. The path starts at `folder`; for a file of a library it is absolute (Go), or it goes through `node_modules` (TypeScript) |
| `end.function` | the function that has the end |
| `end.rule` | the function that the rule names, or the called method of another service |
| `end.called` | only for `call`: `contract` of the called method and `field` of its request |
| `steps` | the way of the data: `file`, `line`, `function`, `what` |
| `guesses` | steps that the engine cannot prove |
| `checks` | checks and conversions on the way, for example `number` or `closed_set` |
| `checked` | a check or a conversion on the way makes the data harmless for this place |

The JSON holds only the routes that the text would show: add `--guesses` for all.

### SARIF output

`--format sarif` writes SARIF 2.1.0 with one run for each service.

| SARIF | from |
|---|---|
| `automationDetails.id` | `panopticode/<service>/` |
| `ruleId` | the class |
| `level` | `warning` for a strong route, `note` for one with a guess |
| `locations[0]` | the end |
| `codeFlows` | the steps |
| `partialFingerprints["panopticodeRoute/v2"]` | the `id` of the route |
| `properties` | `level`, `guesses`, `checks`, `checked` |

A request to another service is no SARIF result. A service without a result has
no run: a run without results would tell a platform that all old findings are
repaired. Paths of the repository start at its root (`%SRCROOT%`), also those in
`node_modules`; paths of Go libraries start at the module cache of Go
(`GOMODCACHE`).

### Results folder

```
panopti-results/
  .links/{calls,outside,answers}/<service>.toml   what the join writes
  <service>/
    routes.json.gz     what the engine found
    answers.json.gz    which request field comes back in which answer field
    methods.json       API methods, calls of other services, messages
    scan.json          language, commit, level, time and memory of each tool, too large functions
    failed.json        only after a scan without a result: the reason
    log/               output of the tools
    facts/, rules/     only with --keep
```

Another program can read `scan.json`. For the routes, use the output of
`--format json` or of `ask --json`: the format of the other files can change.

A scan that fails or stops keeps the older result of the service.

A result of another service with the same name is not replaced: the scan stops
and names both. Give one of them another `--name`.

The folder must be a real one. `scan`, `links` and `diff` do not write to a
symbolic link, because a repository from somebody else could lead them to other
folders with it. If your results are behind a link, give the real path with
`--results`.

To remove everything that `scan` and `diff` keep, delete the folder.

### Environment variables

| variable | effect |
|---|---|
| `PANOPTI_RESULTS` | default of `--results` |
| `PANOPTI_GO_FRONTEND` | default of `--go-frontend` |
| `PANOPTI_TS_FRONTEND` | default of `--ts-frontend` |
| `GOOS`, `GOARCH`, `GOFLAGS`, `CGO_ENABLED`, `GOWORK`, `GOEXPERIMENT` | the Go settings. They change which code is read |
| `NODE_OPTIONS` | the frontend for TypeScript gets these options, and its memory limit |

### What runs on your machine

No code of the service runs. `scan` and `diff` start these programs:

| program | why | what to know |
|---|---|---|
| `go env`, `go list` | the Go settings and the packages | as in a build, `go` can download modules, and the Go version that `go.mod` asks for. `GOPROXY`, `GOFLAGS` and `GOTOOLCHAIN` work as always |
| `pc-fe` | reads the code | it starts `go list` and `git status` too. For a package with cgo, `go` runs `pkg-config` and the C compiler |
| `pc-fe-ts` | reads the code of a TypeScript project | a program for Node.js. It installs no package |
| `git` | the commit, the origin and the changed files; for `diff` also the files of both versions | it changes nothing in the repository, and starts no hook and no file monitor. It can start the filters that the git settings name (`filter.<name>.clean` and `smudge`) |
| `panopticode` | the engine, as a program of its own for each service | no network |

So a scan can do what `go vet` in that folder can do. For code that you do not
trust, use the [Docker image](#docker). `git` obeys the settings in
`.git/config`, so clone such a repository yourself, and do not unpack an archive
with a `.git` folder.

## links

```
panopticode links [--results <DIR>]
```

Joins all services of the results folder at the calls between them, and writes
`<results>/.links`. It prints the counts, and the services whose last scan used
other links. Scan these services again:

```text
4 services in panopti-results
calls between scanned services: 2 services, 6 calls, 33 fields
calls to services without results: 0 services, 0 calls, 0 fields
answers of other services: 2 services, 5 calls, 5 fields
No service needs a new scan.
```

One `scan` of all services joins them by itself. You need `links` when each
service has its own scan, or when results come from another place. See
[many-services.md](many-services.md).

## ask

```
panopticode ask [OPTIONS] <QUESTION> ...
```

| question | answers |
|---|---|
| `starts <service>` | where does data come into the service? |
| `api <service> <method>` | where does the data of this API method go, inside of the service? |
| `place <service> <file:line>` | which API methods bring data to this line? |
| `why <service> <method> <file:line>` | why does the data arrive there? Each step, also with a guess |
| `change <service> <base..head>` | which routes go through the functions that a change touches? Needs `--repo` |
| `from <service> <method> [field]` | where does the data go, through all services? |
| `into <service> <file:line>` | which API methods of which services bring data to this line? |
| `path <service> <method> <to service> <file:line>` | each step from a method to a line of another service |
| `borders [kind...]` | each route that crosses a border and ends at this kind of place (default `log`). Several kinds give one answer for each, one after the other, and need little more time than one |

`<file:line>` can be the end of a path: `server.go:49`.

### Names in a question

`ask starts` lists the names that you can use. `<method>` can be:

| language | names |
|---|---|
| Go | `CreateOrder`, `Server.CreateOrder`, or the full name of the API method |
| TypeScript | the address `"GET /notes/:id"` or `/notes/:id`; the function `NotesController.show` or `show`; the file and the function `src/notes.ts:NotesController.show` |

A handler can call a method of your code, as in `app.post("/notes", (req, res) =>
notes.create(req, res))`. When you ask about `NotesController.create`, the answer
has the routes that go through this method, and says so.

When a name fits more than one method, the answer lists them.

The shell reads `$` and spaces, so write such a name in single quotes:
`'server.ts:$1'`.

| option | default | effect |
|---|---|---|
| `--results <DIR>` | `panopti-results` | the results folder |
| `--json` | off | print the answer as JSON |
| `--guesses` | off | show also routes with a guess |
| `--steps` | off | show each step of a route |
| `--code` | off | show the code of the steps. Needs `--repo` |
| `--repo <FOLDER>` | none | git repository of the service |
| `--kinds <KIND,...>` | all | only routes that end at these kinds: `sql`, `exec`, `file`, `file_data`, `http`, `http_data`, `queue`, `cache`, `search`, `log`, `database`, `html`, `redirect`, `call`, or a class of your own rules. Not for `into`, `path` and `borders` |
| `--max <N>` | 20 | routes in the text answer. With `--json` all routes are in the answer |

The answer is Markdown. It ends with `Not in this answer`: what the answer
cannot say.

`ask why` prints the steps:

```text
$ panopticode ask why orders ListOrders store.go:49
…
1. **sure** `Page.SortBy` of `orders.Server.ListOrders` -> text of an SQL statement `store.go:49`
   1. `server.go:138` orders.Server.ListOrders: call (*v1.ListOrdersRequest).GetPage
   2. `server.go:144` orders.Server.ListOrders: call (*v1.Page).GetSortBy; call (*orders.Store).List
   3. `store.go:48` orders.Store.List: joins texts
   4. `store.go:49` orders.Store.List: ends in (*sql.DB).QueryContext
…
```

## diff

```
panopticode diff [OPTIONS] <FOLDER> <BASE[..HEAD]>
panopticode diff [OPTIONS] <RESULT BEFORE> <RESULT AFTER>
panopticode diff [OPTIONS] <RESULTS BEFORE> <RESULTS AFTER>
```

Shows which data flows are new, gone or moved. The first form scans both
versions of a service; without `<HEAD>` it compares with the files as they are
now. The second form compares two results of one service, and the third one two
results folders. See [changes.md](changes.md).

| option | default | effect |
|---|---|---|
| `--name <NAME>` | folder name | name of the service in the results folder (only with a change) |
| `--steps` | off | show each step of a flow, not only the changed lines |
| `--max <N>` | 20 | number of flows of each kind in the text |
| `--results <DIR>` | `panopti-results` | results folder. Other services in it are joined |
| `--language <go\|typescript>` | by the files of the folder | language of the services, for a folder with the files of both languages |
| `--go-frontend <PROGRAM>` | `pc-fe` | the frontend for Go |
| `--ts-frontend <PROGRAM>` | `pc-fe-ts` | the frontend for TypeScript, JavaScript, Svelte and JSX |
| `--rules <PATH>` | none | own rules, as in `scan`. Repeatable |
| `--leave-out <REGEX>` | none | libraries that stay a black box |
| `--level <1-4>` | 1 | first level to try |
| `--threads <N>` | 1 | threads of the engine |
| `--memory-mb <MB>` | 14000 | memory limit of the engine, as in `scan` |
| `--minutes <N>` | 30 | time limit for each level, as in `scan` |
| `--keep` | off | keep the facts and rule files of the scans |
| `--force` | off | scan again, also when nothing changed |
| `--format <text\|json\|sarif>` | `text` | what stdout holds |
| `--guesses` | off | compare also the flows that have a guess |
| `--fail-on <class,...\|any>` | none | exit 3 when a **new** flow ends at one of these classes. A flow that lost its check is new |

| code | meaning |
|---|---|
| 0 | done, also when there are new flows |
| 1 | an error, for example no git repository or an unknown commit |
| 2 | wrong arguments, also a `--fail-on` class that no rule has |
| 3 | `--fail-on` matched a new flow |
| 4 | one side has no result: nothing is known about the flows |

**Text** is a Markdown report, or one line when no flow changed. **JSON** has
`version` and `services`; each service has `before`, `after`, `changed`,
`counts`, and the lists `new`, `gone`, `moved`, `more`, `fewer` and `notes`
(a service without a result has only `name` and `no_result`). In `counts`,
`new_with_a_guess` is the number of new flows that are not shown. A flow with
`checks_before` had these checks before the change and has none now. For two results
folders, `only_before` and `only_after` name the services that one of them does
not have. **SARIF** has only
the new flows, without requests to other services, with
`baselineState: "new"`.

## taint

The analysis over CGF for all languages. `--cgf <dir>` reads every `*.pb` file
directly in that folder (not recursively). Repeat it to load several
repositories into one program. A folder with no `.pb` files is an error
(`no CGF files (*.pb) in <dir>`): it is a wrong path or a failed extraction, and
a run over it would look like a clean one.

Without `--catalog`, `taint`, `summary` and `impact` use a copy of
[`catalog.example.toml`](../catalog.example.toml) built into the binary and say
so on stderr (`catalog: built-in example ...`). It is a starting point, not a
policy for your code; see [catalog.md](catalog.md).

```
panopticode taint --cgf <dir> [--cgf <dir> ...] [--catalog <file>] [flags]
```

stdout is a JSON array of chains, sorted so output is byte-stable across runs
(`--format` selects text or SARIF instead). stderr carries diagnostics, one JSON
line for each phase with its time and memory (`{"phase":"load",…}`), and a final
stats line. For the README quickstart (without the phase lines, the
`route-stats:` line and the end of the `opaque:` line):

```
normalize: 1 by-name callsite(s), 0 arg port(s) moved into contract position, 0 dangling name(s), 0 unknown contract(s)
http-link: sites=0 linked=0 (exact=0 suffix=0 fanout=0) ambiguous=0 unlinked=0 routes=1
catalog-fit: 8/88 rules match at least one call site (55 distinct callees) — inert rules follow; ...
catalog-warn: 80 inert rules match no call site (list them with --verbose)
catalog-fit: 0/23 propagators match at least one call site
opaque: 9 of 84 call sites into a Go module or func value have no loaded body (default leaf: ...) — top modules: ...
functions=58 summaries=66 contracts_linked=8 remote_leaves=0 chains=15 cache_hits=0 cache_misses=58
```

See [catalog.md](catalog.md#diagnostics) for what the `catalog-*` and `opaque`
lines mean.

Since 0.2.0, a corpus with HTTP routes or synthetic HTTP client sites
adds, right after the `normalize:` line:

```
http-link: sites=N linked=K (exact=a suffix=b fanout=f) ambiguous=c unlinked=d routes=R
http-link: top unlinked templates: POST /{}/api/orders ×3, GET /health ×1, …
```

`sites` counts client sites, `routes` the HTTP route contracts loaded. A site
is `exact` when its whole path matched with at least one literal segment in
agreement, `suffix` when only a suffix did (an unresolved base URL or mount
prefix; at least two literal segments must agree),
`fanout` when it was linked to 2 to 4 equally good routes, `ambiguous` when more
than 4 tied (left unlinked), `unlinked` when nothing matched. The second line
lists the commonest templates that were not linked, ambiguous ones marked; it
is where a missing route or an unresolved prefix shows up. Neither line
appears on a corpus without HTTP facts. With `--no-http-link` the census is
replaced by `http-link: off (--no-http-link) — N client site(s) left unlinked`.

| flag | default | effect |
|---|---|---|
| `--cgf <dir>` | required, repeatable | a CGF directory; several compose across contracts |
| `--catalog <file>` | built-in example | the policy file, see [catalog.md](catalog.md) |
| `--format <json\|text\|sarif>` | `json` | what stdout holds, see [Output formats](#output-formats). stderr is the same in all three |
| `--fail-on <class,...\|any>` | none | after writing the output, exit 3 if any chain's sink class is listed (any chain at all for `any`). A class the catalog has no sink rule for is a usage error (exit 2), so a typo cannot make CI pass |
| `-v`, `--verbose` | off | list each inert catalog rule on stderr instead of counting them |
| `--endpoint <substr>` | none | keep only chains whose source function fqn contains the substring |
| `--pg <url>` | none | persist the call graph, contracts and summaries to Postgres, and read contract views for contracts no loaded CGF serves (counted as `remote_leaves`). The schema must already exist, see [Postgres](#postgres) |
| `--threads <N>` | 1 | threads for reading, summaries and chains; 0 = all cores. `PANOPTICODE_THREADS` gives the default. The output has the same bytes with any number. `impact` and `summary` have it too |
| `--store <dir>` | none | filesystem summary cache: reuse cached summaries and write new ones. Warms the cache `impact` reads. Independent of Postgres |
| `--trace <file>` | none | write one line per engine event |
| `--trace-fn <substr>` | none | trace only functions whose fqn contains the substring |
| `--trace-events <csv>` | all | trace only these kinds: `seed summary scc-start scc-iter apply leaf propagate sink-hit heap-hit heap-cell heap-narrow chain widen back back-step back-frame`. With `--trace`, an unknown kind is an error; without it the flag has no effect and is not checked |
| `--no-error-leaf` | off | the default leaf stops tainting error-typed results. Needs CGF from `pc-fe --error-results` (warns if absent); catalog `[[error_wrappers]]` are exempt |
| `--backward` | off | add a backward verdict to every chain; removes nothing |
| `--backward-prune` | off | also drop refuted chains (implies `--backward`). The only flag that removes findings. A refutation whose walk crossed an unviewed contract is kept as `undecided` |
| `--backward-unview` | off | let the backward walk cross contracts whose view is not the handler's own frame (streaming gRPC, GraphQL) instead of stopping `undecided` (implies `--backward`) |
| `--backward-prune-unviewed` | off | let `--backward-prune` also drop refutations that crossed such a contract. Does nothing on its own |
| `--pb-getters` | off | treat an out-of-scope protobuf getter as a projection of exactly its field, forward and backward |
| `--unmodeled <file>` | none | write a JSON report of body-less library calls that tainted data reaches, that could write into another argument, and that no `[[propagators]]` rule covers; the top 15 also go to stderr. stdout is unchanged |
| `--no-http-link` | off | do not link synthetic HTTP client sites to the loaded HTTP routes. Unlinked sites are inert, so the chains are those of a corpus without HTTP facts. Not a store namespace flag: linking leaves phase-1 summaries unchanged |

All flags are off by default, so a default run is the plain analysis and any
difference is attributable to the flag you added. HTTP linking is part of the
plain analysis; `--no-http-link` is the one flag that turns something off. `--no-error-leaf`,
`--pb-getters` and `--unmodeled` change results or add pseudo-sinks, so they
also select a separate namespace in the `--store` cache.

### Chain JSON

The finding pictured in the README, from the quickstart run (the [example
system](example.md#one-finding-hop-by-hop) walks through every hop), trimmed to
its first and last route hops:

```json
{
  "source_repo": "webapp",
  "source_fn": "src/routes/search/+page.svelte:$script",
  "sink_class": "sqli",
  "sink_span": {"file": "src/routes/search/+page.svelte", "line": 11, "col": 15},
  "hops": [...],
  "route": {
    "id": "a956a2f72f24",
    "fingerprint": "43f3a5f6b672",
    "hops": [
      {"repo": "webapp", "func": "src/routes/search/+page.svelte:$script",
       "file": "src/routes/search/+page.svelte", "line": 1, "col": 19, "kind": "source", "confidence": 1.0},
      ...
      {"repo": "example.com/backend", "func": "(*example.com/backend/store.Storage).findBy",
       "file": "store/store.go", "line": 13, "col": 18, "kind": "sink",
       "callee": "(*example.com/backend/store.Storage).Selectx", "confidence": 1.0}
    ],
    "boundaries": 2
  },
  "sanitized": false,
  "confidence": 1.0,
  "route_confidence": 1.0
}
```

- `sink_span` is the call in the source function through which the chain
  reaches its sink: the sink call itself when the sink is local, otherwise the
  first call on the way (here `searchClient.call(...)`). The sink's own
  location is the last entry of `route.hops`.
- `col`, on `sink_span`, on `hops[].span` and on `route.hops[]`, is the column
  of the call, when the frontend recorded one; it is left out when unknown.
  `file` is whatever the frontend stored: relative to the directory it was run
  on, or absolute in older CGF.
- `route.hops[]` is the full route: `repo, func, file, line, col, kind, callee,
  field(s), confidence`, with `kind` one of `source call boundary sink heap`.
  The `source` hop's location is the source function's own, unless the
  frontend placed the tainted value at a more precise one.
- `route.boundaries` counts the contracts the route crosses. A `boundary`
  hop's `callee` is the client's callee name, except across an HTTP route,
  where it names the route actually entered: `http POST /api/users (gin)`
  (method, the path as the server wrote it, the framework). A `heap` hop's
  `callee` names the cell; for a Kafka topic, `kafka topic <name>`.
- `route.incomplete`, when present, says why the route stops early:
  `depth_cap`, `cycle`, `handler_not_loaded`, `callee_body_missing`,
  `not_reproduced`.
- `route.id` names this exact route: a content hash of its class and of every
  hop's repo, function, callee, kind and line, stable across runs. It changes
  when a hop's line moves.
- `route.fingerprint` is the same hash without lines: the shape of the flow
  (class, and per hop repo, function, callee and kind). It survives edits that
  only move code, so use it to deduplicate and to keep baselines across
  commits.
- `route_confidence` is the minimum over the route; the top-level `confidence`
  covers only the source function's own call resolution. Use `route_confidence`.
- `sink_field` / `sink_fields` name the field at the sink, when known.
- The top-level `hops` lists call sites in the source function only; prefer
  `route.hops`. `sanitized` is always `false` (sanitized flows are dropped, not
  reported).

With `--backward` each chain also gets `backward`:
`{"verdict": "confirmed|refuted|undecided", "exact", "source_fields", "terminal", "terminal_fields", "reason", "unviewed"}`.
`source_fields` names every source field that reaches ANY sink of the class
below the chain's call site; `terminal_fields` (present only when `terminal`
is `confirmed`) names the subset that reaches the sink the route ends at —
show that one on the route, not `source_fields`.
For `undecided`, `reason` is `walk_incomplete`, `unview_dropped_slot` or
`unviewed_refutation_not_pruned`; when the walk cannot start it is
`heap_crossing`, `no_route`, `no_terminal` or `route_incomplete:<kind>` (e.g.
`route_incomplete:HandlerNotLoaded`). stderr gets a summary line. On the fixture corpus from the README quickstart:

```
$ panopticode taint ... --backward
backward: confirmed=8 (exact=8, route-terminal-refuted=0) refuted=0 undecided=7 pruned=0 unview-flips=0 in 0.00s
$ panopticode taint ... --backward-unview
backward: confirmed=13 (exact=13, route-terminal-refuted=0) refuted=0 undecided=2 pruned=0 unview-flips=5 in 0.00s
```

### Output formats

`--format` chooses what stdout holds. The analysis, stderr and exit codes are
the same for all three, and `--fail-on` works with each.

`json` (the default) is the array of chains above. `text` is one block per
chain, in output order, then a summary line; columns are aligned and there is no
colour:

```
sqli           webapp src/routes/search/+page.svelte:$script → example.com/backend (*example.com/backend/store.Storage).Selectx
  route a956a2f72f24 · 2 boundaries · confidence 1.00
  source    webapp                  src/routes/search/+page.svelte:1                  src/routes/search/+page.svelte:$script
  call      webapp                  src/routes/search/+page.svelte:10                 URLSearchParams.get
  ...
  boundary  example.com/federation  graph/graph.go:93                                 pb.Account/GetAccount
  ...
  sink      example.com/backend     store/store.go:13                                 (*example.com/backend/store.Storage).Selectx

15 findings: 13 sqli, 1 open_redirect, 1 xss
```

The route line also shows `backward <verdict>` with `--backward`, and
`incomplete: <reason>` for a route that stops early.

#### SARIF

`--format sarif` writes a [SARIF 2.1.0](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html)
log with one run:

| SARIF | from |
|---|---|
| `rules[]` | one per sink class that appears, with the class as `id` and `name`; `defaultConfiguration.level` is its `[severity]` in the [catalog](catalog.md#format) (default `warning`) |
| `results[]` | one per chain; `ruleId` is the sink class, `level` its severity |
| `message` | `<source_fn> (<source_repo>) reaches <class> sink <callee> in <repo>`, plus the number of service boundaries crossed |
| `locations[0]` | the sink, i.e. the last hop of the route (for an incomplete route, its last hop with a file) |
| `codeFlows[0].threadFlows[0].locations[]` | every hop of `route.hops`, in order; `kinds` is the hop kind and the message is `<kind>: <callee or function>` |
| `partialFingerprints["panopticodeRoute/v1"]` | `route.fingerprint` |
| `properties` | `routeId`, `routeConfidence`, `boundaries`, `sourceRepo`, `sourceFunction`, and `backwardVerdict` / `incomplete` when present |

Paths are written as stored in the CGF, with no rewriting. A relative path gets
`uriBaseId` set to the hop's repo id, and `originalUriBaseIds` lists those repo
ids without a `uri`, because the engine does not know where a checkout is. An
absolute path becomes a `file://` URI. A hop without a file is a location with
only its message.

- **GitHub code scanning**: upload the file with
  `github/codeql-action/upload-sarif`. GitHub annotates locations whose path is
  inside the repository, so it helps to extract with paths relative to the
  checkout; it deduplicates results on `partialFingerprints`.
- **VS Code**: open the log with the SARIF Viewer extension, with the
  repositories in one multi-root workspace, and step through a route in the
  code flow view.

## graph-dump

```
panopticode graph-dump --cgf <dir> [--cgf <dir> ...]
```

Prints one line of counts. The quickest check that an extraction produced
contracts. For the three repositories of the README quickstart:

```
$ panopticode graph-dump --cgf testdata/cgf/webapp --cgf testdata/cgf/federation --cgf testdata/cgf/backend
packages=11 functions=58 grpc_methods=4 graphql_fields=3 http_routes=1 endpoints={grpc:4,graphql:3,http:2,message:0} languages={go:8,ts:3}
```

`endpoints` counts `Endpoint` facts by kind; an endpoint kind this core does not
know is added as `unknown:N`. Like `taint`, `graph-dump` links HTTP client sites
first, so its stderr carries the `http-link:` census when there is one.

## summary

```
panopticode summary --cgf <dir> [--cgf <dir> ...] [--catalog <file>] --fn <substr>
```

For every function whose fqn contains the substring, prints its source and sink
call sites, flow pairs and sink hits in Rust debug format. For debugging only:
not JSON, and the order is not stable.

## extract

```
panopticode extract --repo <dir> --out <dir> [--scope <pat>] [--mode main] [--fe pc-fe]
```

Runs `pc-fe build <repo> --out <out> --mode <mode> [--scope <pat>]` and fails if
it fails. If the binary is not found, the error names it
(`pc-fe not found (install panoptife-go or pass --fe <path>)`); `impact` says
the same. It forwards no other flag; call `pc-fe` directly for any extraction
option (see the [panoptife-go](https://github.com/panoptiorg/panoptife-go)
README).

[`scripts/analyze.sh`](../scripts/analyze.sh) is a worked example of a whole
run on real Go repositories: it extracts each one with `pc-fe`, then runs
`taint` over all of them, optionally with `--pg` and `--store`.

## impact

```
panopticode impact --repo <dir> --base <sha> --head <sha> --store <dir> \
  [--scope <pat>] [--cgf <dir> ...] [--catalog <file>] [--out <dir>] [--fe pc-fe] \
  [--fe-arg <arg> ...] [--pg <url>]
```

Re-extracts `--repo` with `pc-fe build --mode mr --base --head` (the working
tree must be checked out at `--head`), reuses cached summaries for unchanged
functions, and prints a JSON report: `repo, base, head, changed_functions,
taint_chains, blast_radius{repos, endpoints, provenance}, cache{hits, misses,
scc_recomputed, reuse_pct}`. `pc-fe` output goes to stderr.

- Warm the store first with `taint --store <dir>` using the same catalog file
  (or the built-in one in both) and none of `--no-error-leaf`, `--pb-getters`, `--unmodeled`; otherwise the
  store namespace differs and every summary is recomputed.
- `--cgf` adds pre-extracted CGF of other repositories so chains compose.
- The report lists a chain only when it passes through a function that the
  MR changed or that the engine re-tabulated. Functions match by identity (iid, or
  repo plus fqn for hops), never by fqn alone: sibling repositories made from
  one template share fqn paths, and a name match would report their chains
  for an MR that does not touch them.
- `--fe-arg <arg>` (repeatable, order kept) appends arguments to the frontend
  command, after the built-in ones. A TypeScript frontend needs
  `--fe-arg --repo-id <id>` — the CGF repo must match the other CGF dirs of
  the run — and `--fe-arg --adapter <name>`.
- `--pg` resolves remote contract views from Postgres (making `--cgf`
  optional) and adds an upstream walk of the persisted call graph to the blast
  radius.
- HTTP client sites are linked to the loaded routes as in `taint` (there is no
  `--no-http-link` here). Postgres lists HTTP routes in `endpoints`, but holds
  no view for them, so a client of a route outside the loaded CGF stays
  unlinked.

## query

Read-only Postgres queries over the call graph a previous `taint --pg` run
persisted. Dataflow is not persisted, so these answer call-reachability
questions only. Output is JSON.

```
panopticode query blast --pg <url> --repo <module> --file <path> [--file <path> ...]
panopticode query reach --pg <url> --fn <substr> [--repo <module>]
panopticode query path  --pg <url> --from <substr> --to <substr> [--limit 5] [--max-depth 30]
```

| query | answers | fails when |
|---|---|---|
| `blast` | upstream repos and boundary endpoints that reach the changed files (repo-relative) | `--repo` is not in the database |
| `reach` | upstream repos and boundary endpoints that reach functions matching `--fn` | nothing matches `--fn` |
| `path` | shortest forward call paths between two fqn or contract substrings; `--max-depth` bounds the cost | `--from` or `--to` matches no function or contract |

`--file` paths are matched against the span files stored in the graph, by
equality or as a suffix after a `/`, so they work for CGF with relative spans
(relative to the directory the frontend was run on) and for older CGF with
absolute ones. `scripts/blast.sh` wraps `query blast` with a `git diff` of a
local checkout; it passes the changed files relative to the checkout directory
it is given, which is the module directory and may be below the git root.

## Docker

The [`Dockerfile`](../Dockerfile) builds two images. No image has the frontend for
TypeScript. The default one holds only
`panopticode` and the example catalog
(`/etc/panopticode/catalog.example.toml`). Use it for `taint` over CGF:

```bash
docker build -t panopticode .
docker run --rm -v "$PWD/testdata/cgf:/cgf" panopticode taint \
  --cgf /cgf/webapp --cgf /cgf/federation --cgf /cgf/backend
```

The image `scan` also holds `pc-fe`, Go and git, so it can read Go code:

```bash
docker build --target scan -t panopticode-scan .
docker run --rm -v "$PWD:/work" panopticode-scan scan ./orders ./billing --results /tmp/results
```

The user in the container has the uid 10001, and it can often not write to the
mounted folder. So the example puts the results into the container. To keep
them, mount a folder that this user can write. Go downloads the modules of the
service inside the container, so it needs access to your module proxy. In
GitLab CI, write `entrypoint: [""]` below the name of the image.

## Postgres

Only `taint --pg`, `impact --pg` and `query` use a database. The binary does
not create tables: apply [`deploy/schema.sql`](../deploy/schema.sql) first.
`deploy/docker-compose.yml` starts Postgres 16 with the schema applied on a
fresh volume:

```bash
docker compose -f deploy/docker-compose.yml up -d
# postgres://panopticode:panopticode@localhost:5433/panopticode
```

What is written: functions and contracts as nodes; call, binds-to and
invokes-remote edges; the entry points of each repo as `endpoints` rows (one
per endpoint and bound handler, every kind — gRPC, GraphQL, HTTP, message
consumers); summaries; contract views (`contract_summaries`, which `--pg`
also reads back). The `summaries` table is written but never read.

A store made by an older version lacks the `endpoints` table; apply
[`deploy/schema.sql`](../deploy/schema.sql) again — every statement is
`CREATE ... IF NOT EXISTS`, so re-applying it adds only what is missing.
