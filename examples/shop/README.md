# shop: a small system to try panopticode

Four Go services with a few data flows that are worth a look. One of them is a real SQL injection. Do not copy it.

| service | what it does |
|---|---|
| `gateway` | HTTP API. Calls `orders`. |
| `orders` | gRPC API. Saves orders in a database, calls `billing`, writes new orders to a queue. |
| `billing` | gRPC API. Takes the payment. |
| `mailer` | Reads the queue and asks a mail provider to send a confirmation. |

`api` has the proto files and the generated code. Each folder is a Go module of its own.

```mermaid
flowchart LR
    client([client]) -->|HTTP| gateway
    gateway -->|gRPC| orders
    orders -->|gRPC| billing
    orders --> db[(database)]
    orders -->|queue| mailer
    mailer -->|HTTP| mail([mail provider])
```

## Scan it

You need Go, `pc-fe` and `panopticode`. Run the commands in this folder. No code of the services runs, and no database or queue is necessary.

```sh
panopticode scan gateway orders billing mailer
panopticode ask starts orders
panopticode ask api orders CreateOrder
panopticode ask into billing server.go:49
```

With more than one folder, `scan` also joins the services: at their gRPC calls, and at the Kafka topic between `orders` and `mailer`.

## What to look for

- **SQL injection.** The query parameter `sort` of `GET /orders` goes through `gateway` and `orders` into the text of an SQL statement (`orders/store.go`). The `status` next to it goes through a placeholder, so there is no route.
- **Two borders.** The email and the note of a new order go from `gateway` through `orders` into a log line of `billing`.
- **And back.** `billing` puts the note into its answer and into an error text. `orders` writes both to its log.
- **Checks.** `GetOrder` parses the id as a UUID, and `ListOrders` accepts only three values of `status`. These routes stay, with a mark: no free text can pass.
- **No route.** `orders` overwrites the contact before it writes the summary of an order to the log.

`expected.md` lists each route and each route that must not be there.

## Output

The scan joins the four services. The part about `orders`:

```text
…
orders: 18 routes, 17 strong, 3 API methods

gRPC orders.Server.ListOrders  (server.go:128)
  sql    store.go:49  <- Page.SortBy
  log    server.go:136  <- Status  [checked]

gRPC orders.Server.CreateOrder  (server.go:42)
  queue  notify.go:49  <- Address.City, CustomerEmail  [likely]
  log    server.go:56  <- Note
  log    server.go:81  <- Address.City
  log    server.go:94  <- Note
  log    server.go:99  <- Courier.Instructions
  log    server.go:103  <- Pickup.PointId
  log    notify.go:24  <- Address.Zip  [likely]
  call   server.go:85  to shop.billing.v1.BillingService/Charge: CustomerEmail <- CustomerEmail, Comment <- Note
  call   notify.go:49  to kafka:order-events: value.email <- CustomerEmail, value <- (Address.City, CustomerEmail) and 1 more  [likely]

gRPC orders.Server.GetOrder  (server.go:107)
  log    server.go:111  <- Id  [checked]
  log    server.go:120  <- Id  [checked]
  call   server.go:118  to shop.billing.v1.BillingService/Receipt: OrderId <- Id  [checked]

[checked]: a check or a conversion on the way makes the data harmless for this place.
Not shown: 1 route with a guess (--guesses shows them).
…
```

The first line is the SQL injection. `panopticode ask why orders ListOrders store.go:49`
shows each step of it.

`panopticode ask into billing server.go:49` shows the routes through the other
services:

```text
**billing server.go:49: 3 API methods bring data here.**

1. sure: `AmountCents, Comment, CustomerEmail, OrderId` of `billing.Charge`
2. sure: `CustomerEmail, Note` of `orders.CreateOrder` → field Comment of `billing.Charge`
3. sure: `body` of `gateway.createOrder` → field Note of `orders.CreateOrder` → field Comment of `billing.Charge`
…
```

## Check a change

`change.patch` adds the email of a customer to a log line of `orders`, and removes the pickup point from another one. `diff` needs git, so put the example into a repository of its own:

```sh
cp -R . /tmp/shop && cd /tmp/shop
git init -q -b main && git add . && git commit -qm "the shop"
git apply change.patch
panopticode diff orders main
```

The report (cut). If you scanned the example in this folder before, the copy has those results too: then the report names the other services and counts more flows.

```text
# orders: what the change does to the data flows
…
**New flows: 1. Gone: 1. Moved: 0. Other places for the same flow: 0 more, 0 fewer. Not changed: 11.**

## New

1. `CustomerEmail` of `orders.Server.CreateOrder` -> log line `server.go:85` (a step is on a changed line)
…
## Gone

1. `Pickup.PointId` of `orders.Server.CreateOrder` -> log line `server.go:103` (a step is in a changed function)
…
```

[docs/changes.md](../../docs/changes.md) says how to read it and how to run it in CI.

## Change the API

```sh
cd api && go run github.com/bufbuild/buf/cmd/buf@v1.47.2 generate
```
