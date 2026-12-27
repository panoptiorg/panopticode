# How do I tell panopticode about my own libraries?

You write a **rule file**: a TOML file with one row for each fact about a
function. You give it to the scan with `--rules`. This page is about `scan` and
the commands on top of it. The other analysis, `taint`, has its own
[catalog](catalog.md), and a catalog is not a rule file.

## When you need a rule

The engine reads the code of your service and of your own libraries: those of
the same organisation (the first two parts of the module path, for example
`github.com/acme`), and those in a folder that `go.mod` or `go.work` names. All
other libraries are a **black box**. The built-in rules describe the standard
library and [many public libraries](../rules/README.md#libraries-that-the-rules-know).
You write rules for the rest. Each language has its own built-in rules.

For TypeScript, the code of the folder is your service. A package in
`node_modules` is a black box when a rule describes it. The scan [reads the
code](https://github.com/panoptiorg/panoptife-ts/blob/main/docs/facts.md#which-packages-are-read)
of an imported package without a rule, if it is not too large.

A `source`, `sink` or `summary` row works for each function. A `summary` row
counts instead of the code of the function. A `neutral` row has an effect only
on a function that the scan does not read. To use one for a library of your own,
keep that library out of the scan:

```sh
panopticode scan ./orders --rules my-rules.toml --leave-out '^github\.com/acme/platform/'
```

## Run it

Put your rows into one file or into a folder of `*.toml` files. Give it with
`--rules`. You can give `--rules` more than once.

```sh
panopticode scan ./notes --rules my-rules.toml
```

The examples below come from a small service `notes`. It uses libraries of a
module `example.com/acme`, which belongs to another organisation. Without
rules, for example, these three routes have a guess:

```text
$ panopticode scan notes --guesses
…
HTTP handler notes.server.invite of POST /invite  (main.go:27)
  log    main.go:28  <- body, query  [guess]  guess: assumed: mask.Email argument 0 reaches result 0

HTTP handler notes.server.remove of POST /remove  (main.go:36)
  log    main.go:39  <- body, query  [guess]  guess: calls: retry.Do may call the function value at argument 0

HTTP handler notes.server.rename of POST /rename  (main.go:31)
  log    main.go:33  <- body, query  [guess]  guess: assumed: strs.Normal argument 0 reaches result 0
```

## My logger writes to the log

`acmelog.Info(ctx, message, keyValues...)` has no rule, so the scan does not
show what it writes. Say which arguments are the end of a route:

```toml
# The logger: Info(ctx, message, keyValues...). The context is no data.
[[sink]]
callee = "example.com/acme/acmelog.Info"
arg = 1
class = "log"

[[sink]]
callee = "example.com/acme/acmelog.Info"
arg = 2
path = "[]"          # each element of the variadic list
class = "log"
```

The result: a new route.

```text
HTTP handler notes.server.create of POST /notes  (main.go:19)
  log    main.go:20  <- body, query
```

## My queue client sends a message

```toml
# func (c *Client) Send(topic string, body []byte). The receiver is argument 0.
[[sink]]
callee = "(example.com/acme/acmeq.Client).Send"
arg = 2
class = "queue"
```

```text
HTTP handler notes.server.publish of POST /publish  (main.go:23)
  queue  main.go:24  <- body, query
```

## My helper cleans a value

`mask.Email` gives a fixed text. Nothing of its argument is in the result:

```toml
[[neutral]]
callee = "example.com/acme/mask.Email"
```

The route of `server.invite` goes away.

If the helper keeps a part of the value, or you are not sure, do not write this
row. A wrong `neutral` row hides a real route.

## My helper makes a value harmless for one kind of place

`names.File` gives the last part of a path. In a log line this is still data of
the request, but a file path with it cannot leave its folder. Say this with a
**label**:

```toml
# func File(path string) string
[[summary]]
callee = "example.com/acme/names.File"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"
label = "file_name"
```

The route to the file has the mark `[checked]` now. The route to the log stays
as it is:

```text
HTTP handler notes.server.attach of POST /attach  (attach.go:11)
  file   attach.go:13  <- body, query  [checked]
  log    attach.go:14  <- body, query
```

[Labels](#labels) has the list, and two other ways to give one.

## My function gives its argument back

```toml
[[summary]]
callee = "example.com/acme/strs.Normal"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"       # the result is a new text made from the argument
```

The route stays, and the guess goes away. `ask why` shows the steps:

```text
$ panopticode ask why notes server.rename main.go:33
…
**1 strong route, 0 with a guess.**
…
1. **sure** `body, query` of the HTTP request `POST /rename` of `notes.server.rename` -> log line `main.go:33` (as text)
   1. `main.go:32` notes.server.rename: goes through (http.Request).FormValue; goes through strs.Normal
   2. `main.go:33` notes.server.rename: writes an element of a list; ends in slog.Info
```

A function that writes into an argument, such as a decoder, has `ArgOut` as its
target:

```toml
# codec.Decode(text, into) writes what it reads into its second argument.
[[summary]]
callee = "example.com/acme/codec.Decode"
from = "Arg(0)"
to = "ArgOut(1)"
flow = "taint"
```

## My own consumer reads messages

This is a **start**: data from outside comes in. For a method that returns the
message, name the result:

```toml
# func (r *Reader) Next() (string, error)
[[source]]
callee = "(example.com/acme/feed.Reader).Next"
out = "Return(0)"
request = true       # keep this start also at scan levels 2 to 4
```

```text
value of feed.Reader.Next, read in notes.consume  (main.go:46)
  log    main.go:50
```

When the data is in a field of an object that the library gives you, name the
field:

```toml
# type Upload struct { Text string }
[[source]]
field = "example.com/acme/names.Upload#Text"
request = true
```

```text
value of names.Upload#Text, read in notes.uploads  (attach.go:19)
  log    attach.go:19
```

Such a row is for objects that come from outside. There is no start when the
program made the object itself, or wrote the field before it reads it, and no
other code can have changed the field in between. A library function counts as
the maker of an object when a `summary` row fills a field of its result.

A handler of AWS Lambda can take an event type of your own. The engine knows the
types of `aws-lambda-go/events` only, so name the fields of your type in the same
way.

For a method that only gives a part of its object, say `getter = true`:

```toml
# func (t *Task) Payload() []byte
[[source]]
callee = "(example.com/acme/feed.Task).Payload"
out = "Return(0)"
request = true
getter = true        # no start for a task that the program made itself
```

A library can also call your function with each message. A `source` row cannot
name a parameter of your function. Use two rows: the source puts the data into
the object, and a summary gives it to the function.

```toml
# func NewSubscriber() *Subscriber, a struct with a text field `message`
[[source]]
callee = "example.com/acme/feed.NewSubscriber"
out = "Return(0).<example.com/acme/feed.Subscriber#message>"
request = true

# func (s *Subscriber) Subscribe(handle func(body string))
[[summary]]
callee = "(example.com/acme/feed.Subscriber).Subscribe"
from = "Arg(0).<example.com/acme/feed.Subscriber#message>"
to = "Arg(1).Parameter(0)"
flow = "value"
```

```text
value of feed.NewSubscriber, read in notes.subscribe  (more.go:13)
  log    more.go:14
```

`panopticode ask starts <service>` lists the starts that the scan found.

## My wrapper calls its function argument

```toml
# func Do(f func() error) error
[[summary]]
callee = "example.com/acme/retry.Do"
from = "Arg(0).ReturnValue"
to = "Return(0)"
flow = "value"
```

The route of `server.remove` is now strong, without the guess `calls`.

## My own interface does what a known function does

Code often calls an interface of its own, and the engine knows no code behind
it. A `like` row says: a call with these types counts as a call of this known
function.

```toml
[[like]]
takes = "*net/http.Request"             # the type of one parameter
gives = "*net/http.Response"            # the type of the first result
callee = "(*net/http.Client).Do"        # use the rows of this function
arg = 1                                 # the position of the `takes` argument there
except = ["*).RoundTrip"]               # optional: not for these functions
```

The built-in files have this row. It covers each
`Do(*http.Request) (*http.Response, error)` of your code.

The row applies only when no target of the call has code or a rule of its own.
`callee` must have a `sink` or `summary` row, or the program refuses the file.
When the scan does not see which type is behind an interface with other types,
write a `sink` row with the name of the interface. See
[limitations.md](limitations.md#scan).

## An end of my own kind

A **class** is a kind of end. Make your own when you want to see these routes
apart, or to fail a pipeline on them:

```toml
[[class]]
name = "audit"
barrier_types = ["github.com/google/uuid.UUID"]   # a UUID is harmless here

[[sink]]
callee = "(example.com/acme/acmeq.Client).Publish"
arg = 1
path = "<example.com/acme/acmeq.Message#Body>"    # only this field
class = "audit"
```

```text
$ panopticode scan notes --rules my-rules.toml --fail-on audit
…
HTTP handler notes.server.audit of POST /audit  (more.go:18)
  audit  more.go:19  <- body, query
…
--fail-on: 1 route matches
```

The exit code is 3.

## A library calls my function

This part is for TypeScript and JavaScript. An own web framework, a queue or a
timer of a library calls functions of your code. The scan must know this, or it
finds no start there. In this example, a package `@acme/jobs` gives each job to a
handler:

```ts
import { AuditLog, Worker } from "@acme/jobs";

const audit = new AuditLog();
const worker = new Worker();

worker.on("mail", (job) => {
  audit.write("mail " + job.text);
});
```

Three rows are necessary:

```toml
# worker.on(name, handler): the library calls the handler with a Job.
[[entry]]
callee = "@acme/jobs.Worker.on"
handler = "Arg(2)"
gives = ["@acme/jobs.Job"]
kind = "message"
address = "Arg(1)"

# This part of a Job is data from outside.
[[message]]
type = "@acme/jobs.Job"
parts = ["<object#text>"]

# audit.write(message). The object of a method is argument 0.
[[sink]]
callee = "@acme/jobs.AuditLog.write"
arg = 1
class = "log"
```

```text
$ panopticode scan . --rules rules.toml
…
handler worker.ts:$1 of message mail  (src/worker.ts:6)
  log    src/worker.ts:7
```

A library with routers has a function that puts a path in front of the addresses
of a router. A `[[mount]]` row says which argument is the path and which one is
the router:

```toml
# app.mount("/orders", orders)
[[mount]]
callee = "@acme/web.App.mount"
router = "Arg(2)"
address = "Arg(1)"
```

A function that runs before the handlers, such as a middleware, has
`before = true` in its `[[entry]]` row. What it writes into the request reaches
the handlers of the same router. Its `address` is the path below which it runs:

```toml
# app.guard("/admin", (request, response, next) => …)
[[entry]]
callee = "@acme/web.App.guard"
handler = "Arg(2)"
gives = ["@acme/web.Request", "@acme/web.Response"]
kind = "http"
address = "Arg(1)"
before = true
```

The files of SvelteKit, Next.js, Remix and Astro are entries without a row.

These are the keys of an `[[entry]]` row. It needs `kind`, or `gives`, or both:

| key | says |
|---|---|
| `callee`, `decorator` or `type` | the function that gets your function, the decorator on your method, or the type that your code gives to its function |
| `handler` | the place of your function. `Arg(2)` is this argument and those behind it (only with `callee`) |
| `event` | only for calls with this text as the first argument: `server.on("request", …)` (only with `callee`) |
| `under` | the decorator of the class that has the first part of the address (only with `decorator`) |
| `parameters` | only for functions with this number of parameters |
| `gives` | the type of each parameter, or `""` |
| `request` | the numbers of the parameters that are data from outside as a whole |
| `kind` | `http`, `graphql`, `message`, …: the kind of the entry |
| `method`, `address` | the method of HTTP and the path: a text, or the place that has it |
| `before` | the function runs before the handlers (only with `callee` and `kind`, and without `method`) |

## My HTTP client calls another service

This part is for TypeScript and JavaScript. `links` joins a request with the
service that gets it. For this, the scan must know which argument of the client
has the address and which one has the data. The rules know `fetch`, axios, ky,
got, undici, superagent, needle, ofetch and the `http` module, and for GraphQL
Apollo Client, urql and graphql-request. A function of your own code that calls one
of them needs no row: the scan reads it with the arguments of each call. A
`[[client]]` row is for a client that is a package:

```ts
import { createClient, send } from "@acme/http";

const orders = createClient({ base: "http://orders:8080/api" });
const answer = await orders.post("/orders", { note }, { headers: { "x-user": user } });
console.log(answer.data.id);

await send({ to: "http://orders:8080/api/orders", verb: "PUT", json: { note } });
```

```toml
# The call gives an object. All its requests have this address in front.
[[client]]
callee = "@acme/http.createClient"
base = "Arg(0).<object#base>"

# The type of this object, for a scan without the installed package.
[[is]]
name = "@acme/http.createClient()"
type = "@acme/http.Client"

# orders.post(path, data, options). The object of a method is argument 0.
[[client]]
callee = "@acme/http.Client.post"
address = "Arg(1)"
method = "POST"
body = "Arg(2)"
headers = "Arg(3).<object#headers>"
answer = "Return(0).<object#data>"

# One object has all parts, also the method.
[[client]]
callee = "@acme/http.send"
address = "Arg(0).<object#to>"
method = "Arg(0).<object#verb>"
body = "Arg(0).<object#json>"

# A GraphQL operation has a document in place of an address.
[[client]]
callee = "@acme/graph.query"
document = "Arg(0)"
variables = "Arg(1)"
answer = "Return(0).<object#data>"

# const [save] = useMutation(DOCUMENT); save({ variables: { note } });
[[client]]
callee = "@acme/graph.useMutation"
document = "Arg(0)"
sends = 'Return(0)["0"]'
variables = "Arg(0).<object#variables>"
```

| key | says |
|---|---|
| `address` | the place of the address. When this place is empty at a call, the next row of the function counts |
| `base` | the place of the address in front of it. A row with only `base` is for a function that makes a client |
| `host` | the place of the host, when it is not in the address |
| `method` | `POST`, or the place that says it. Without it the request is a GET |
| `body`, `query`, `headers` | the places of the data, one text or a list |
| `request`, `name` | the call adds data to the request that another call made. `request` is the place of this object, `name` the place of the name: `request.set("x-user", user)` |
| `document` | the place of a GraphQL document, in place of `address`. The scan reads the text, `gql` with its fragments, an imported `.graphql` file, and the objects that a code generator writes |
| `variables` | the place of the variables of the document |
| `sends` | the call only makes the function that sends, and this is its place in the result. `variables` and `answer` are then places at the call of this function |
| `answer` | the place of the body in the answer, or of the `data` of a GraphQL answer. For a client that gives a promise, it is the value of the promise |

For a message queue, `topic` is in place of `address`, and the parts are `value`,
`key` and `headers`. On the other side, an `[[entry]]` row has the `topic`. When
the consumer gets its topics in another call, `subscribe` is the name of this
function, and `topic` is a place at that call:

```toml
# producer.publish("orders", { data, id, meta })
[[client]]
callee = "@acme/queue.Producer.publish"
topic = "Arg(1)"
value = "Arg(2).<object#data>"
key = "Arg(2).<object#id>"
headers = "Arg(2).<object#meta>"

# consumer.subscribe({ topics: ["orders"] }); consumer.run((message) => { ... })
[[entry]]
callee = "@acme/queue.Consumer.run"
handler = "Arg(1)"
kind = "message"
gives = ["@acme/queue.Message"]
topic = ["Arg(1).<object#topics>.{}"]
subscribe = "@acme/queue.Consumer.subscribe"
```

Two more kinds of rows are for the other side, the server. `[[answer]]` says how
a handler answers: with an object of a type that it has as a parameter, or with
the result of a function. `places` in a `[[message]]` row and `place` in a
`[[parameter]]` row say where a part of the request is on the wire:

```toml
[[answer]]
type = "@acme/web.Reply"
part = "<object#body>"

[[message]]
type = "@acme/web.Request"
parts = ["<object#json>", "<object#search>"]
places = { body = "<object#json>", query = "<object#search>" }
```

The places are `body`, `query`, `path`, `headers`, `args`, `value` and `key`.

With `result = true` in an `[[answer]]` row, what a handler with such a parameter
gives back is an answer too. With `kind` in a `[[message]]` row, a function that
has a parameter of this type is an entry of this kind, also without an `[[entry]]`
row.

## Reference

The files in [`rules/`](../rules/README.md) are examples of each kind of row.

### Kinds of rows

| row | required keys | says |
|---|---|---|
| `[[source]]` | `callee` and `out` | a call gives data from outside |
| `[[source]]` | `field` (`path` optional) | a read of this field gives data from outside |
| `[[source]]` | `endpoint` (`path` optional) | an entry point of this transport gives data from outside |
| `[[sink]]` | `callee`, `arg`, `class` | this argument is an end of routes |
| `[[sink]]` | `field`, `class` | a write into this field is an end of routes |
| `[[summary]]` | `callee`, `from`, `to`, `flow` | the function moves data |
| `[[neutral]]` | `callee` | the function moves no data |
| `[[like]]` | `takes`, `gives`, `callee`, `arg` | an unknown call counts as a call of `callee` |
| `[[class]]` | `name` | a class of ends |
| `[[entry]]` | `callee` and `handler`, or `decorator`, or `type` | a library calls this function of your code (only TypeScript) |
| `[[mount]]` | `callee`, `router` (`address` optional) | this call puts a path in front of all addresses of a router (only TypeScript) |
| `[[client]]` | `callee`, and `address`, `base`, `request` or `document` | this call sends a request to another service (only TypeScript) |
| `[[answer]]` | `type` or `callee`, and `part` | where a handler puts its answer (only TypeScript) |
| `[[message]]` | `type`, `parts` (`places` optional) | these parts of an object of a library are data from outside (only TypeScript) |
| `[[parameter]]` | `decorator`, and `request` or `type` (`place` optional) | a parameter with this decorator is data from outside, or has this type (only TypeScript) |
| `[[is]]` | `name`, `type` | an object that the code gets in the way `name` has this type (only TypeScript) |
| `[[guard]]`, `[[shape_rule]]`, `[[never]]` | see [`checks.toml`](../rules/go/checks.toml) | what a check proves |
| `[[field_label]]` | `field`, `label` | each value of this field has the label |
| `[[prints]]` | see [`prints.toml`](../rules/go/prints.toml) | a function shows an object through its print method |

`flow` is one of these words:

- `value`: the value itself moves.
- `taint`: the result is something new made from it.
- `same`: two names for one object.
- `copy`: a new object with the same values. A write into one of the two objects
  does not change the other.

### Places

| place | means |
|---|---|
| `Arg(n)` | argument `n` before the call. The receiver of a method is argument 0 |
| `ArgOut(n)` | the object in argument `n` after the call |
| `Return(n)` | result `n` |
| `Arg(n).Parameter(k)` | parameter `k` of the function in argument `n` (only in `summary`) |
| `Arg(n).ReturnValue` | the result of that function (only in `summary`) |

A path can follow a place, with dots between its parts. In a `sink` row, the
path is in the key `path`.

| part | means |
|---|---|
| `<import/path.Type#Field>` | a field |
| `[]` | an element of a list. A variadic parameter is one list |
| `{}` | a value of a map |
| `["key"]` | the value under this constant key |
| `[1]` | the element at this place of a list, counted from 0 (only TypeScript) |
| `{Arg(n)}` | the value under the key that argument `n` of the call holds (only in `summary`). It can also stand before `.Parameter(k)`: `Arg(0).{Arg(1)}.Parameter(0)` is for a library that calls the function with this name |
| `{"key"}` | a part with a name of its own, for what the object holds behind its keys. No key of the program reaches it |
| `{key}` | a key of a map |
| `^` | what a pointer points to |

Example: `Arg(1).<example.com/acme/acmeq.Message#Body>`.

In the rows that are only for TypeScript, a path has only fields, `{}` and
`["key"]`. There, the first element of a list is `["0"]`.

A field that you name must be able to hold the value. A type without a text
field marks the value as `[checked]`.

Write a generic type without its type arguments:
`<connectrpc.com/connect.Request#Msg>` is this field for each message type.

### Names

A name is exact, or it is the start of a name and ends in `*`.

**TypeScript.** Write a function of a package as `package.function`, and a method
as `package.Type.method`:

| code | name |
|---|---|
| `import pg from "pg"`, then `pool.query(text)` | `pg.Pool.query` |
| `this.logger.warn(text)` in NestJS | `@nestjs/common.Logger.warn` |
| `readFile(path)` of `node:fs/promises` | `fs/promises.readFile` |
| `res.send(text)` in Express | `express-serve-static-core.Response.send` |
| `fetch(address)` | `fetch` |
| `element.innerHTML = text` | field `Element#innerHTML` |
| `x.save(order)`, and nothing says what `x` is | `?.save` |

A method that a type takes from another type has the name of the type that declares
it: `request.write(text)` of `http.request` is `stream.Writable.write`. A row with
the type of the object, `http.ClientRequest.write`, counts too, but only for these
objects. A row with `?` counts only when no row has the full name of the function.

Some calls have a second name, and the rows of both names count:

| code | second name |
|---|---|
| `<input value={text}>` in JSX and Svelte, which is `jsx.input` | `jsx.element` |
| a component of a library | `jsx.component` |
| an answer of a server with the type `text/html` | `answer.html` |
| `res.end(text)`, when nothing says the type of the answer | the name with `.untyped` at its end |
| `file.createWriteStream().end(text)`, which is `stream.Writable.end` | the name of the function that made the stream: `@google-cloud/storage.File.createWriteStream().end` |

The name comes from the package that declares the type. This can be another
package than the one in the `import`: see the line of Express. To find a name,
look into the file with the types (`*.d.ts`). A field of an ordinary object is
`<object#name>`.

**Go.** Write a function
as `import/path.Func`. Write a method as `(import/path.Type).Method`; the star
of a pointer receiver is not necessary. For a call through an interface, write
the name of the interface. When this interface takes the method from another
one (`io.ReadCloser` has the `Read` of `io.Reader`), the name of either
interface counts; a row on the interface that declares the method comes first.
A library can also hold a function in a package variable, for example
`github.com/go-chi/render.Decode`. Then write the name of the variable.

A Go name has the major version of the module, as in the code:
`github.com/acme/db/v2.Open`. With `every_version = true` at the top of a file,
the names in this file have no version (`github.com/acme/db.Open`), and each row
counts for each version that has no row of its own. The key is only for its own
file, and only for rows that name a function. Put a row with `field`, `[[like]]`,
`[[shape_rule]]`, `[[never]]` or `[[field_label]]` into another file.

A `summary` row for a method of an interface counts for each implementation,
also for one whose code the scan reads. With `own_code_first = true` such an
implementation counts with its own code, and the row is only for the others.

### Optional keys of an end

| key | says |
|---|---|
| `path` | only this part of the argument is an end (see [places](#places)) |
| `barrier_types` | types and [labels](#labels) that make a value harmless here, as well as those of the class |
| `text_only = true` | the argument is an end only when it is a text itself. Use it for a parameter of the type `any` that takes a statement, or an object with values to look for |

### Classes and kinds

A `class` row has these keys: `name`, `barrier_types` (types and
[labels](#labels) that make a value harmless for the class), `accepts` (see
below), `sinks_of` (this class takes the sink rows of another class). See
[`classes.toml`](../rules/go/classes.toml).

[cli.md](cli.md#scan) has the list of the built-in classes. A sink
row can use one of them. `--fail-on` takes these names and the names of your own
classes.

**Kinds** say where data comes from. They are optional, and the built-in files
do not use them. A file can declare them (`kinds = ["remote", "stored"]`), a
source can have `kind`, and a sink or class can have `accepts`. Without them,
each source gives all data and each sink takes all data.

### Labels

A **label** says what is true for a value. When a value with a label from
`barrier_types` arrives at an end of this class, the route stays and gets the
mark `[checked]`. The type of a value is a label too, for example
`github.com/google/uuid.UUID`.

| label | the value is |
|---|---|
| `number`, `bool` | a number, or yes/no |
| `digest` | a hash |
| `text_free` | of a type that can hold no text |
| `closed_set` | one of a fixed list of constants |
| `file_name`, `local_path` | a path that cannot leave its folder |
| `url_escaped` | a text that cannot change the host or the path of an address |
| `sql_quoted` | a name or a text between quotes, safe in an SQL statement |

You can use a name of your own in `label` and in `barrier_types`.

A value gets a label in one of these ways:

- the key `label` of a `[[summary]]` row: the result of the function has it;
- a `[[guard]]` row: the argument has it after a check. See
  [`checks.toml`](../rules/go/checks.toml);
- a `[[field_label]]` row: the value has it when the program reads this field of
  an object. It does not count for a field that a `[[source]]` row names.

### Replace a built-in row

Your rows come on top of the built-in rows. To replace the `summary` and
`neutral` rows of one function, put `layer = 1` at the top of your file:

```toml
layer = 1

[[neutral]]
callee = "example.com/acme/strs.Normal"
```

Sources, sinks and checks are not replaced: all of them count. The order of the
files does not change the result; only `layer` does.

### Errors

The scan reads all rule files before it does the long work. A key that the
format does not have is an error:

```text
$ panopticode scan notes --rules bad.toml
Error: bad.toml has a wrong rule: TOML parse error at line 3, column 1
  |
3 | argument = 1
  | ^^^^^^^^
unknown field `argument`, expected one of `callee`, `arg`, `path`, …
```

A rule that matches no call is not an error. If a rule has no effect, check the
name, the argument position, and the section
[When you need a rule](#when-you-need-a-rule).
