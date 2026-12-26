# How do I scan a system of many services?

Give `panopticode scan` the folders of all services, and one results folder for
all of them. This page is about `scan`. The other analysis, `taint`, joins
services in one run: give it one `--cgf` folder for each repository (see
[cli.md](cli.md#taint)).

## A few services on one machine

Each folder is a Go module with a `go.mod` file. In
[`examples/shop`](../examples/shop/README.md):

```sh
panopticode scan gateway orders billing mailer
```

```text
gateway: 2 routes, 2 strong, level 1 (all values), 3 s
orders: 9 routes, 8 strong, level 1 (all values), 3 s
billing: 2 routes, 2 strong, level 1 (all values), 3 s
mailer: 2 routes, 2 strong, level 1 (all values), 3 s
round 2: new links for gateway, orders
gateway: 22 routes, 22 strong, level 1 (all values), 3 s
orders: 15 routes, 14 strong, level 1 (all values), 4 s
round 3: new links for gateway
gateway: 22 routes, 22 strong, level 1 (all values), 5 s
…
```

The name of a service is the name of its folder. Two services must not have the
same name. Use `--name` when you scan one folder whose name is taken.

## What the join does

After the first round, `scan` reads all results in the results folder. For each
service it writes small rule files into `<results>/.links`:

- which request fields go into which request field of another service;
- which of them come back in the answer or in the error text.

A service with new links is scanned again. This goes on until no links change,
at most four rounds. In the first round above, `gateway` has only its own two
routes. After the last one it has 22: the data goes on into `orders`.

A scan of **one** folder joins the service with all results that exist in the
results folder. So routes into the other services show at once. When that
changes the links of a service that was not in the command, the last line says
so:

```text
the links of these services changed too, scan them again: orders
```

`panopticode links` joins the results without a scan, and names the services
whose last scan used other links. You need it when each service has its own
scan, or when results come from another place.

## When only one service changed

Run the same command again. A service is not scanned again (`unchanged`) when
all of these are true:

- its folder is in a git repository, with no uncommitted changes;
- the Go files that git ignores did not change, for example generated code;
- the commit of the repository is the same;
- its links, the rules, the options, the programs and the Go settings are the
  same;
- all its code is in this one repository: `go.mod` and `go.work` name no folder
  outside of it, and no submodule.

So in one repository with many services, each new commit scans all of them
again. In a repository for each service, only the changed service and the
services whose links change are scanned. `--force` scans in all cases.

A folder without git is scanned each time.

## Several machines

Each job scans one service. All jobs use the **same results folder**, for
example on a shared disk. A job reads the results of the other services there,
so a copy of `.links` alone is not sufficient.

After a round of jobs, run `panopticode links` in one place. It prints the
services that must be scanned again. This script does the rounds. Replace `job`
with the command of your job runner:

```sh
#!/bin/sh
# usage: scan-all.sh <results folder> <service folder>...
set -eu
results=$1; shift
job() { panopticode scan "$1" --results "$results"; }   # your job runner goes here
todo="$*"
for round in 1 2 3 4; do
  for folder in $todo; do job "$folder" & done
  wait
  again=$(panopticode links --results "$results" | sed -n 's/^Scan these .* again: //p')
  [ -z "$again" ] && break
  todo=""
  for name in $again; do
    for folder in "$@"; do [ "$(basename "$folder")" = "$name" ] && todo="$todo $folder"; done
  done
done
```

Two jobs must not scan the same service at the same time. The second one stops
with an error.

The script does not check if a job fails. A service without a result keeps its
older result, if it has one.

## Memory and time

Each service is scanned alone, so the largest service sets the machine size.
`<results>/<service>/scan.json` has the seconds and the memory of each tool.

| option | default | effect |
|---|---|---|
| `--jobs N` | 1 | services that are scanned at the same time |
| `--memory-mb MB` | 14000 | memory limit of each tool. The engine stops at it. For `pc-fe` it is a soft limit |
| `--minutes N` | 30 | time limit of the engine for each level |
| `--threads N` | 1 | threads of the engine. Same result, more memory |
| `--level 1-4` | 1 | the first level to try |

When the engine needs more than a limit, `scan` tries the next level. Each level
is cheaper and finds less:

1. all values;
2. only data of requests;
3. the same, without the calls to services that are not scanned;
4. the same, with small limits.

The output says it: `<service> is too large for a full scan. This is the result
of level N, without …`. When you know that a service needs level 2, start with
`--level 2`.

With `--jobs` greater than 1, the services share three quarters of the memory of
the machine, and each one first gets at most 10 minutes. A service that needs
more waits for its turn and then gets your full limits. At most four frontends
run at the same time. On a machine with 64 GB, 8 jobs are a good start.

## What is not joined

`scan` joins services at gRPC calls, also at streams, and at other calls that the
frontend names as a contract. The full name of the method on the wire decides
which service gets a call, for example
`shop.orders.v1.OrdersService/ListOrders`. It does **not** join:

- queues: the route ends at the message, and the reader starts again;
- HTTP calls from one service to another, also those of connect-go;
- GraphQL;
- data that waits in a database or a cache between two requests.

In `examples/shop`, `orders` writes to a queue that `mailer` reads. The routes
of `mailer` start at its message. The analysis `taint` joins Kafka, HTTP and
GraphQL. See [limitations.md](limitations.md#scan).

## Questions over borders

`ask` reads the results and runs no engine.

**Where does the data of an API method go?**

```text
$ panopticode ask from gateway listOrders
**gateway.listOrders: the data goes to 2 places.**

1. sure: `any field` → field Status of `orders.ListOrders` -> log line (text) of `orders` `server.go:136`
2. sure: `any field` → field Page.SortBy of `orders.ListOrders` -> text of an SQL statement of `orders` `store.go:49`
…
```

**Which API methods bring data to a line?**

```text
$ panopticode ask into billing server.go:49
**billing server.go:49: 3 API methods bring data here.**

1. sure: `AmountCents, Comment, CustomerEmail, OrderId` of `billing.Charge`
2. sure: `CustomerEmail, Note` of `orders.CreateOrder` → field Comment of `billing.Charge`
3. sure: `any field` of `gateway.createOrder` → field Note of `orders.CreateOrder` → field Comment of `billing.Charge`
…
```

**Each step of one way**, through all services:

```text
$ panopticode ask path gateway createOrder billing server.go:49
**sure: `gateway.createOrder` to `billing` `server.go:49`, through 3 services**

## gateway

   1. `handler.go:68` gateway.Handler.createOrder: reads http.Request.Body; goes through http.MaxBytesReader; goes through json.NewDecoder; goes through (json.Decoder).Decode
   …
   5. `handler.go:72` gateway.Handler.createOrder: ends in CreateOrder

The value goes into the field `Note` of the request `orders.CreateOrder`.

## orders
…
```

**All routes that cross a border** and end at one kind of place (`log` is the
default):

```text
$ panopticode ask borders
**13 routes cross a border between services and end at: log line.**

1. sure: `any field` of `gateway.createOrder` → field Note of `orders.CreateOrder` -> `server.go:56`
…
7. sure: `CustomerEmail, Note` of `orders.CreateOrder` → field Comment of `billing.Charge` -> `server.go:49`
…
```

All questions and options are in [cli.md](cli.md#ask).
