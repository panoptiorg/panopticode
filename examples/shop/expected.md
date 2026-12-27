# Expected routes

This table comes from reading the code. A correct tool finds each route below and none of the routes in the last table.

The column "mark" also says where the result of `panopticode scan` differs from this table ("not found").

A route goes from a start (a field of a request, a part of an HTTP request, a message) to an end (a log line, SQL text, a queue, an HTTP request, a field of a request to another service). "Mark" says when the value cannot carry free text, or when a tool can only guess.

## billing

| # | start | end | where | mark |
|---|---|---|---|---|
| B1 | `Charge.order_id` | log | `billing/server.go:49` | |
| B2 | `Charge.amount_cents` | log | `billing/server.go:49` | number |
| B3 | `Charge.customer_email` | log | `billing/server.go:49` | |
| B4 | `Charge.comment` | log | `billing/server.go:49` | |
| B5 | `Receipt.order_id` | log | `billing/server.go:63` | |

Data that goes back to the caller: `comment` and `amount_cents` in `Charge.message`, `comment` in the error text of `Charge`, `order_id` in the error text of `Receipt`.

## orders

| # | start | end | where | mark |
|---|---|---|---|---|
| O1 | `CreateOrder.address.city` | log | `orders/server.go:81` | two functions and a struct |
| O2 | `CreateOrder.address.zip` | log | `orders/notify.go:24` | through an interface |
| O3 | `CreateOrder.address.country` | log | `orders/server.go:47` | guess: through `reflect`; the scan names the whole `address`, so `street` appears in this guess |
| O4 | `CreateOrder.courier.instructions` | log | `orders/server.go:99` | through a table of functions |
| O5 | `CreateOrder.pickup.point_id` | log | `orders/server.go:103` | through a table of functions |
| O6 | `CreateOrder.customer_email` | queue | `orders/notify.go:49` | through an interface |
| O7 | `CreateOrder.address.city` | queue | `orders/notify.go:49` | through an interface |
| O8 | `CreateOrder.customer_email` | `billing` `Charge.customer_email` | `orders/server.go:85` | |
| O9 | `CreateOrder.note` | `billing` `Charge.comment` | `orders/server.go:85` | |
| O10 | `CreateOrder.items.price_cents`, `items.quantity` | `billing` `Charge.amount_cents` | `orders/server.go:85` | number; not found: the scan loses this number |
| O11 | `CreateOrder.note` | log | `orders/server.go:94` | comes back in the answer of `billing` |
| O12 | `CreateOrder.items.price_cents`, `items.quantity` | log | `orders/server.go:94` | number; in the answer of `billing`; not found: the scan loses this number |
| O13 | `CreateOrder.note` | log | `orders/server.go:56` | comes back in the error text of `billing` |
| O14 | `GetOrder.id` | log | `orders/server.go:111` | check: UUID |
| O15 | `GetOrder.id` | `billing` `Receipt.order_id` | `orders/server.go:118` | check: UUID |
| O16 | `GetOrder.id` | log | `orders/server.go:120` | check: UUID; in the error text of `billing` |
| O17 | `ListOrders.status` | log | `orders/server.go:136` | check: one of a fixed set |
| O18 | `ListOrders.page.sort_by` | SQL text | `orders/store.go:49` | **SQL injection** |

## gateway

The scan names "the HTTP request of the handler" as the start, not the header, the path value, the query parameter or the body field.

| # | start | end | where | mark |
|---|---|---|---|---|
| G1 | body of `POST /orders`: email | `orders` `CreateOrder.customer_email` | `gateway/handler.go:72` | |
| G2 | the same body: note, street, city, zip, country, instructions, pickup point, SKU | the field of `orders` `CreateOrder` with the same meaning | `gateway/handler.go:72` | |
| G3 | the same body: quantity, price | `orders` `CreateOrder.items` | `gateway/handler.go:72` | number |
| G4 | header `X-Client-Version` of `GET /orders/{id}` | log | `gateway/handler.go:81` | |
| G5 | path value `id` | log | `gateway/handler.go:88` | check: UUID |
| G6 | path value `id` | `orders` `GetOrder.id` | `gateway/handler.go:90` | check: UUID |
| G7 | query `status` | `orders` `ListOrders.status` | `gateway/handler.go:104` | |
| G8 | query `sort` | `orders` `ListOrders.page.sort_by` | `gateway/handler.go:104` | |
| G9 | query `page` | `orders` `ListOrders.page.number` | `gateway/handler.go:104` | number |

## mailer

The scan names the value of the message as the start, not the field in it.

| # | start | end | where | mark |
|---|---|---|---|---|
| M1 | message: `order_id` | log | `mailer/consume.go:44` | |
| M2 | message: `email` | log | `mailer/consume.go:44` | |
| M3 | message: `email` | HTTP request | `mailer/sender.go:33` | |
| M4 | message: `city` | HTTP request | `mailer/sender.go:33` | |

## Routes through more than one service

| # | start | end | through |
|---|---|---|---|
| X1 | `gateway` body: email | log `billing/server.go:49` | gateway, orders, billing |
| X2 | `gateway` body: note | log `billing/server.go:49` | gateway, orders, billing |
| X3 | `gateway` body: note | log `orders/server.go:94` and `:56` | gateway, orders, billing, orders |
| X4 | `gateway` query `sort` | SQL text `orders/store.go:49` | gateway, orders |
| X5 | `gateway` query `status` | log `orders/server.go:136` (check) | gateway, orders |
| X6 | `gateway` path `id` | log `orders/server.go:111`, `billing/server.go:63` (check) | gateway, orders, billing |
| X7 | `gateway` body: city, zip, country, instructions, pickup point | log lines O1 to O5 | gateway, orders |
| X8 | `gateway` body: email, city | queue `orders/notify.go:49` | gateway, orders |
| X9 | `gateway` body: email, city | log `mailer/consume.go:44`, HTTP request `mailer/sender.go:33` | gateway, orders, mailer |

`scan` joins the services at gRPC calls and at the Kafka topic `order-events`.

## No route

| start | end that it does not reach | why |
|---|---|---|
| `CreateOrder.customer_email` | log `orders/server.go:81` | `Contact` is overwritten before the log line |
| `CreateOrder.customer_email` | log `orders/notify.go:24` | `LogNotifier` writes only the id and the zip |
| `CreateOrder.address.street` | each log line, queue, SQL text | only a bound value of the `INSERT` |
| `CreateOrder.note` | queue | the event has no note |
| `ListOrders.status` | SQL text `orders/store.go:49` | a placeholder, and a fixed set |
| `ListOrders.page.number`, `size` | SQL text `orders/store.go:49` | placeholders |
| `GetOrder.id` | SQL text `orders/store.go:35` | a placeholder |
| each input of `gateway` | log `gateway/handler.go:116` | `orders` answers with fixed error texts |

With guesses, the scan shows the `reflect` route (O3) for the whole address. That part of it is a false route for `street`.

A database can put a value into its error text. So an analysis can show `ListOrders.page.sort_by` in the log at `orders/server.go:146`, marked as a guess. This is not wrong: a database names the column that it does not know. The same is true for the decode error at `mailer/consume.go:34`.
