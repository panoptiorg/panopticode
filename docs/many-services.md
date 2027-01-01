# How do I scan a system of many services?

Give `panopticode scan` the folders of all services, and one results folder for
all of them. This page is about `scan`. The other analysis, `taint`, joins
services in one run: give it one `--cgf` folder for each repository (see
[cli.md](cli.md#taint)).

## A few services on one machine

Each folder is a Go module or a [TypeScript project](cli.md#scan). The scan joins
services at their gRPC, HTTP, GraphQL and Kafka calls: see
[where services are joined](#where-services-are-joined). In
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
orders: 18 routes, 17 strong, level 1 (all values), 4 s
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
- the files with code that git ignores did not change, for example generated code;
- the commit of the repository is the same;
- its links, the rules, the options, the programs and the Go settings are the
  same, and for TypeScript also the installed packages;
- all its code is in this one repository: `go.mod`, `go.work`, `package.json` and
  `tsconfig.json` name no folder outside of it, and it has no submodule.

So in one repository with many services, each new commit scans all of them
again. In a repository for each service, only the changed service and the
services whose links change are scanned. `--force` scans in all cases.

A folder without git is scanned each time.

## Several machines

Each job scans one service. All jobs use the **same results folder**, for
example on a shared disk. A job reads the results of the other services there,
so a copy of `.links` alone is not sufficient.

With `--join-later`, a job joins only its own service. Without it, each job also
joins all the other services again after its scan, and with hundreds of services
this can take longer than the scan.

After a round of jobs, run `panopticode links` in one place. It prints the
services that must be scanned again. This script does the rounds. Replace `job`
with the command of your job runner:

```sh
#!/bin/sh
# usage: scan-all.sh <results folder> <service folder>...
set -eu
results=$1; shift
job() { panopticode scan "$1" --results "$results" --join-later; }   # your job runner goes here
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

When two jobs scan the same service at the same time, the second one waits until
the first one ends.

The script does not check if a job fails. A service without a result keeps its
older result, if it has one.

## Memory and time

Each service is scanned alone, so the largest service sets the machine size.
`<results>/<service>/scan.json` has the seconds and the memory of each tool.

| option | default | effect |
|---|---|---|
| `--jobs N` | 1 | services that are scanned at the same time |
| `--memory-mb MB` | 14000 | memory limit of each tool. The engine stops at it. For the frontend it is a soft limit |
| `--minutes N` | 30 | time limit of the engine for each level |
| `--threads N` | 1 | threads of the engine. Same result, more memory |
| `--level 1-4` | 1 | the first level to try |

When the engine needs more than a limit, `scan` tries the next level. Each level
is cheaper and finds less:

1. all values. When this does not fit, a Go service gets a second try: all
   values, but less work for each group of functions that call each other;
2. only data of requests;
3. the same, without the calls to services that are not scanned;
4. the same, with small limits.

The output says it: `<service> is too large for a full scan. This is the result
of level N, without …`. When you know that a service needs level 2, start with
`--level 2`.

With `--threads` greater than 1, the engine solves several functions at the same
time, and each of them needs memory. All of them together stay below a limit that
follows the size of the program, but they can always use 1 GB, or 512 MB for each
thread when this is more.
When there is not sufficient room, a thread waits. `--memory-mb` is the limit for
the engine with all its threads.

With `--jobs` greater than 1, the services share three quarters of the memory of
the machine, and each one first gets at most 10 minutes. A service that needs
more waits for its turn and then gets your full limits. At most four frontends
run at the same time. On a machine with 64 GB, 8 jobs are a good start.

## Where services are joined

Both sides must have the same contract. Go and TypeScript services join with
each other.

| call | contract | the answer comes back |
|---|---|---|
| gRPC, also streams | the full name of the method: `shop.orders.v1.OrdersService/ListOrders` | yes |
| HTTP | method and path: `http:POST /users/{}` | yes |
| GraphQL | type and field: `graphql:Mutation.createUser` | yes |
| Kafka | the topic: `kafka:orders` | no |

The join is by field. A client sends `{ note, id }`, and the handler writes
`body.note` to the log: then only the data in `note` goes there. When one side
does not know the names, the whole body counts. An example is a Go handler that
decodes the body into a struct. A Go client that decodes the answer into a struct
knows the names, when the same function does nothing else with the text.

**HTTP addresses.** A parameter `{id}` of a route takes each value. The join is
sure when the method and the whole path are known. These joins are guesses, with
the kind `address`:

- the start of the address is not known, and the end fits:
  `os.Getenv("USERS") + "/users/" + id + "/notes"`. The end must have two
  constant parts or more;
- the method is not known;
- more than one route fits equally well, at most four;
- the code says a host, and no part of it is the name of a scanned service. So a
  call to another company with the method and the path of one of your routes is
  a guess;
- the code does not say the host, but the name of the setting or of the variable
  does: `ORDERS_URL`, `ordersApi` or `config.orders.url` is a name for the service
  `orders` or `orders-api`. In Go it can be the field of a struct, as in
  `billing.Settings.OrdersURL`. Exactly one scanned service must have this name. Then
  one constant part of the path is enough.

**The host.** When a part of the host is the name of a scanned service, the call
goes only to this service: `http://orders.shop.svc:8080/orders` goes to `orders`.
`localhost` says nothing. When the code does not say the host, the call goes to
each service with the route.

**Your own helpers.** A function of your code can send the request for its
callers: `client.do(ctx, "POST", "/orders", in, &out)`. The scan reads such a
function with the arguments of each call, through at most five functions. The join
is at the call, because only the caller knows the method and the path. In Go,
also `client.send(req, &out)` counts, where another function made `req`.

**Kafka.** In Go and in TypeScript the topic must be a constant. In TypeScript the
rules know kafkajs, `@confluentinc/kafka-javascript`, node-rdkafka and the Kafka
transport of NestJS. The value of a message can be a text of JSON: then its fields
have their names on both sides.

**Calls to the service itself.** The pages of a web application call its own API.
`fetch("/api/notes")` has no host, so it is joined with the service itself when
it has this route. When the code does not say the host, such a join is a guess,
and it is there only when no other service has the contract. With another
service, the first one is a gateway.

`scan` does **not** join:

- HTTP calls whose address comes as a whole from a variable, when the code does not
  show its value;
- calls of the client of connect-go;
- topics whose name is not a constant, and other queues than Kafka;
- data that waits in a database or a cache between two requests.

In `examples/shop`, `orders` writes to a Kafka topic that `mailer` reads. The
writer is made in `main`, and the call goes through an interface. This works
because all writers of the program have one topic. See
[limitations.md](limitations.md#scan).

## Questions over borders

`ask` reads the results and runs no engine.

**Where does the data of an API method go?**

```text
$ panopticode ask from gateway listOrders
**gateway.listOrders: the data goes to 2 places.**

1. sure: `path, query` → field Status of `orders.ListOrders` -> log line (text) of `orders` `server.go:136`
2. sure: `path, query` → field Page.SortBy of `orders.ListOrders` -> text of an SQL statement of `orders` `store.go:49`
…
```

**Which API methods bring data to a line?**

```text
$ panopticode ask into billing server.go:49
**billing server.go:49: 3 API methods bring data here.**

1. sure: `AmountCents, Comment, CustomerEmail, OrderId` of `billing.Charge`
2. sure: `CustomerEmail, Note` of `orders.CreateOrder` → field Comment of `billing.Charge`
3. sure: `body` of `gateway.createOrder` → field Note of `orders.CreateOrder` → field Comment of `billing.Charge`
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
**15 routes cross a border between services and end at: log line.**

1. sure: `body` of `gateway.createOrder` → field Note of `orders.CreateOrder` -> `server.go:56`
…
7. sure: `CustomerEmail, Note` of `orders.CreateOrder` → field Comment of `billing.Charge` -> `server.go:49`
…
```

All questions and options are in [cli.md](cli.md#ask).
