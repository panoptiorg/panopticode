<img src=".github/logo.svg" alt="panopticode logo" width="116" height="116">

# panopticode

**Follows data through code: across functions, repositories and services.**

[![CI](https://github.com/panoptiorg/panopticode/actions/workflows/ci.yml/badge.svg)](https://github.com/panoptiorg/panopticode/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

Yet another security scanner? Yes, but actually no...

The first thing you probably think of is taint analysis: mark the data that
comes from an untrusted source and follow it to the dangerous operations it
reaches. That works well, but most taint analysers stop at the repository
boundary. So what?
A modern large-scale environment is hundreds of services, each with
its own role, talking to each other over the network. A great example is the
backend-for-frontend (BFF) architecture: a frontend (a web app, a mobile app or
whatever) prepares some data, a BFF service applies its own logic to it, and
the data finally travels on to the backend services. How can we answer: "Can
the search term a user puts in the page's `?q=` parameter reach a SQL query in
one of hundreds of services?" In the BFF, the value arrives as the `token` of a
request and leaves in a GraphQL query. In the backend, it simply appears as the
`Number` field of a gRPC request. A scanner that reads one repository sees one
piece of the path, and the trail goes cold at every network hop.

To solve that, panopticode analyses all the repositories together. It matches
each network call to its handler in the other repository by contract name and
treats it as an ordinary function call. A value's path from a web page, through
a BFF, a GraphQL gateway and a gRPC call, to a SQL query two services away comes
out as one finding with one route:

```mermaid
flowchart LR
    A["<b>webapp</b>  Svelte page<br/>?q= read from the URL"]
    D["<b>webapp</b>  BFF endpoint<br/>searchClient"]
    B["<b>federation</b>  Go<br/>GraphQL resolver"]
    C["<b>backend</b>  Go<br/>SQL query"]
    A -- "POST /api/search" --> D
    D -- "GraphQL  Query.searchByToken" --> B
    B -- "gRPC  Account/GetAccount" --> C
```

The same answers help with questions that are not about security. Where does the
email of a customer go? Which API methods bring data to this line? Which data
flows does this merge request add? You can ask, and a coding agent can ask too.
There is no language model in the analysis: the same code gives the same answer.

**More details, with visual explanations: [panopti.org](https://panopti.org)**

## What it looks like

[`examples/shop`](examples/shop) has four small Go services that call each
other. One command scans them and joins them:

```console
$ panopticode scan gateway orders billing mailer
…
orders: 18 routes, 17 strong, 3 API methods

gRPC orders.Server.ListOrders  (server.go:128)
  sql    store.go:49  <- Page.SortBy
  log    server.go:136  <- Status  [checked]
…
billing: 2 routes, 2 strong, 2 API methods

gRPC billing.Server.Charge  (server.go:30)
  log    server.go:49  <- Comment, CustomerEmail, OrderId, AmountCents
…
```

The first route is an SQL injection: `Page.SortBy` of a request goes into the
text of a statement. `Status` can only be one of three values here, and the scan
sees this check.

**Which API methods bring data to that log line of `billing`?** Also methods of
other services, field by field:

```console
$ panopticode ask into billing server.go:49
**billing server.go:49: 3 API methods bring data here.**

1. sure: `AmountCents, Comment, CustomerEmail, OrderId` of `billing.Charge`
2. sure: `CustomerEmail, Note` of `orders.CreateOrder` → field Comment of `billing.Charge`
3. sure: `body` of `gateway.createOrder` → field Note of `orders.CreateOrder` → field Comment of `billing.Charge`
```

**Why?** Each step has a file and a line, so you can check it:

```console
$ panopticode ask why orders ListOrders store.go:49
…
1. **sure** `Page.SortBy` of `orders.Server.ListOrders` -> text of an SQL statement `store.go:49`
   1. `server.go:138` orders.Server.ListOrders: call (*v1.ListOrdersRequest).GetPage
   2. `server.go:144` orders.Server.ListOrders: call (*v1.Page).GetSortBy; call (*orders.Store).List
   3. `store.go:48` orders.Store.List: joins texts
   4. `store.go:49` orders.Store.List: ends in (*sql.DB).QueryContext
…
```

**What does a change do to the data flows?** `diff` scans the code before and
after it. Here a new log line writes the email of a customer:

```console
$ git apply change.patch
$ panopticode diff orders main
…
**New flows: 1. Gone: 1. Moved: 0. Other places for the same flow: 0 more, 0 fewer. Not changed: 18.**

## New

1. `CustomerEmail` of `orders.Server.CreateOrder` -> log line `server.go:85` (a step is on a changed line)
   - path: `Server.CreateOrder` server.go:43 → `newOrder` order.go:36 → `Server.CreateOrder` server.go:54 → `Server.charge` server.go:85
   - other services fill the field with request data: field `body` of `gateway.createOrder`
…
```

A route says how sure it is. A **strong** route has no guess in it. Where a step
cannot be proved, the route has a guess with a name, and `--guesses` shows it.

## Install

You need two programs: `panopticode` and the [frontend](#frontends) of your
language.

**panopticode.** Each
[release](https://github.com/panoptiorg/panopticode/releases) has binaries for
Linux and macOS (x86_64 and aarch64):

<!-- x-release-please-start-version -->
```bash
target=aarch64-apple-darwin   # or x86_64-apple-darwin, x86_64-unknown-linux-musl, aarch64-unknown-linux-musl
base=https://github.com/panoptiorg/panopticode/releases/download/v1.1.0
file=panopticode-1.1.0-$target.tar.gz
curl -fLO $base/$file -O $base/$file.sha256
shasum -a 256 -c $file.sha256
tar -xzf $file
export PATH="$PATH:$PWD/${file%.tar.gz}"
```
<!-- x-release-please-end -->

**The Go frontend.** It needs Go, and `scan` finds it on the `PATH`:

```bash
go install github.com/panoptiorg/panoptife-go/cmd/pc-fe@latest
export PATH="$PATH:$(go env GOPATH)/bin"
```

**The frontend for TypeScript, JavaScript, Svelte and JSX.** It needs Node.js 22
or later, and `scan` finds it on the `PATH`. Install the file of a
[release](https://github.com/panoptiorg/panoptife-ts/releases):

```bash
version=1.0.0
base=https://github.com/panoptiorg/panoptife-ts/releases/download/v$version
file=panoptiorg-panoptife-ts-$version.tgz
curl -fLO $base/$file -O $base/SHA256SUMS
shasum -a 256 -c --ignore-missing SHA256SUMS
npm install -g ./$file
```

For a CI job of a Go service you can build a [Docker image](docs/cli.md#docker)
with `panopticode`, `pc-fe` and Go. A scan runs no code of your service;
[what runs on your machine](docs/cli.md#what-runs-on-your-machine) says what it
starts and what it keeps.

### Build from source

You need Rust and `protoc` (`apt-get install protobuf-compiler` or
`brew install protobuf`, or set `PROTOC` to the path of the program):

```bash
cargo build --release --manifest-path core/Cargo.toml   # core/target/release/panopticode
```

## Quickstart

Go to a service and scan it. A Go service must build. A TypeScript project needs
its installed packages (`npm ci --ignore-scripts`). No code of the service runs:

```bash
cd ~/src/orders
panopticode scan
```

The first lines are the API methods, HTTP handlers and messages of the service,
with the places that their data reaches. Then:

```bash
panopticode scan ~/src/gateway ~/src/orders ~/src/billing    # many services, joined at the calls between them
panopticode scan ~/src/orders ~/src/web                      # a Go module and a TypeScript project
panopticode ask starts orders                                # where does data come in?
panopticode ask from orders CreateOrder                      # where does it go, through all services?
panopticode diff . main                                      # what do my changes do to the data flows?
panopticode scan --format sarif --fail-on sql,exec > out.sarif
```

[`examples/notes`](examples/notes/README.md) is a small TypeScript server with an
SQL injection. Its page shows each command with its output.

The rules for popular open-source libraries are [built in](rules/README.md). Your
own libraries and services need [a few lines](docs/rules.md).

## Two analyses

| | `scan` | `taint` |
|---|---|---|
| for | Go and TypeScript services | Go, TypeScript, Svelte and React in one program |
| joins services at | gRPC, HTTP, GraphQL, Kafka topics | gRPC, GraphQL, HTTP routes, Kafka topics |
| starts and ends | [built in](rules/README.md), and yours | your [catalog](docs/catalog.md) |
| answers | routes with a level; `ask` and `diff` | findings with one route each |
| how it works | [how-it-works.md](docs/how-it-works.md) | [architecture.md](docs/architecture.md) |

Start with `scan`. It is the more exact one: it follows the order of the code,
objects, closures and interfaces, and it has rules for popular libraries. `taint`
is the older analysis. It stays in all versions 1.x, and version 2.0.0 will remove
it, so use `scan` for new work. Until then, `taint` is also there for React or
Svelte pages and Go services in one picture, with your own catalog. The route in
the picture above comes from `taint`.
You can repeat it without a frontend, because this repository
has the extracted facts:

```bash
panopticode taint --catalog catalog.example.toml \
    --cgf testdata/cgf/webapp --cgf testdata/cgf/federation --cgf testdata/cgf/backend > chains.json
```

[docs/example.md](docs/example.md) explains the 15 findings.

## Can I trust a route?

A strong route says: this way exists in the code. It does not say that the way
is dangerous, or that a real request can take it. Some strong routes are wrong,
and some real ones are missing. So read some routes of your own service before a
pipeline fails on them. [limitations.md](docs/limitations.md) shows what goes
wrong.

[`testdata/exam`](testdata/exam/README.md) has small Go test programs with known
answers: a real run of each program says which value arrives in which log line.
The CI runs them for each change.

## Frontends

A frontend reads the source code and writes facts about it. The engine reads
only these facts, so a new language needs a new frontend and no new engine.

| language | repository | analyses | boundaries that it knows |
|---|---|---|---|
| Go | [panoptife-go](https://github.com/panoptiorg/panoptife-go) | `scan`, `taint` | gRPC (`protoc-gen-go-grpc`), GraphQL (`gqlgen`), HTTP (`net/http`, chi, gin, echo, gorilla/mux) servers and clients, Kafka topics (kafka-go, sarama, franz-go) |
| TypeScript, JavaScript, Svelte, JSX | [panoptife-ts](https://github.com/panoptiorg/panoptife-ts) | `scan`, `taint` | Express, Fastify, NestJS, Koa, Hapi, SvelteKit, Next.js, React Router; GraphQL, HTTP and Kafka |

## Documentation

| | |
|---|---|
| [Command line](docs/cli.md) | every command, option and exit code; Docker |
| [Rules](docs/rules.md) | teach `scan` your own libraries |
| [Many services](docs/many-services.md) | join services, and ask across them |
| [Changes](docs/changes.md) | check a merge request |
| [How it works](docs/how-it-works.md) | the analysis `scan`, and when to trust a route |
| [Limitations](docs/limitations.md) | what both analyses miss, and why |
| [Upgrade](docs/upgrade.md) | from 0.x to 1.0 |
| [Catalog](docs/catalog.md) | sources, sinks, sanitizers and propagators for `taint` |
| [Architecture](docs/architecture.md) | how `taint` works |
| [Example system](docs/example.md) | the system in the picture, mapped to its code and its findings |
| [Flow IR](docs/flow-ir.md), [CGF](docs/cgf.md) | the two input formats, for authors of frontends |

## Contributions
Are greatly welcome; see [CONTRIBUTING.md](CONTRIBUTING.md). Licensed under
[Apache-2.0](LICENSE). A part of the rows in `rules/` comes from CodeQL and has
the [MIT license](rules/LICENSE-codeql).
