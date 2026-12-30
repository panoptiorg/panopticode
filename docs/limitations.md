# Limitations

This page says what the two analyses do not find, where they are wrong, and
why. [`scan`](#scan) is the analysis for Go and TypeScript services. [`taint`](#taint) is the
analysis over CGF for all languages.

## scan

An empty result is no proof that there is no route. In the examples, `in` is
data of a request. Each example is tested with the program.

### Routes that are not found

**An object that the program makes by reflection.** Containers for dependency
injection call the constructors at run time, with `reflect`. The scan then does
not know which type is behind an interface, and the route ends without a word:

```go
type Execer interface {
	Exec(query string, args ...any) (sql.Result, error)
}
type Repo struct{ db Execer }

func (r *Repo) Delete(name string) {
	r.db.Exec("DELETE FROM users WHERE name = '" + name + "'")
}
func newDB() Execer    { ... } // gives a *sql.DB
func serve(db Execer) { ... } // makes the Repo

c.provide(newDB) // the container calls newDB later
c.invoke(serve)  // not found: the container gives the result of newDB to serve
serve(newDB())   // found
```

If your services use such a container, write a rule for the interface:

```toml
[[sink]]
callee = "(example.com/shop/store.Execer).Exec"
arg = 1
class = "sql"
```

**Data that waits.** One request writes a value into a database, a cache or a
queue, and later code reads it. The route ends at the write:

```go
db.Exec("INSERT INTO notes (text) VALUES ($1)", in)
// another request
db.QueryRow("SELECT text FROM notes").Scan(&text)
log.Print(text) // not found
```

The same is true for a value that waits in a field of a server object, or in a
channel between a handler and a worker that `main` starts:

```go
func (s *Server) set(w http.ResponseWriter, r *http.Request)  { s.last = r.FormValue("v") }
func (s *Server) show(w http.ResponseWriter, r *http.Request) { log.Print(s.last) } // not found
```

A package variable works: `scan` joins the function that writes it and the
function that reads it.

**Calls without a known contract.** `links` joins services at gRPC, HTTP, GraphQL
and Kafka ([where services are joined](many-services.md#where-services-are-joined)).
The code of the calling function must show the method and a part of the path, or
the topic:

```go
func send(address string) { http.Get(address) } // not joined: the address is not in this function
```

A Kafka writer or reader can come from another function when all writers, or all
readers, of the program have the same constant topic. With two topics, the
function with the call must show its own.

Without a contract, the route ends at the request or at the message, and the
other service starts again at its own handler. The same is true for connect-go
and for queues other than Kafka.

**Names of fields in a Go handler.** `json.NewDecoder(r.Body).Decode(&in)` gives
the whole body to `in`. So each field that the client sends also reaches
`log.Print(in.Text)`. A gRPC method, a GraphQL resolver and a TypeScript handler
keep the names.

**The answer of gin and echo.** `c.JSON(200, answer)` writes the answer into the
context of the library. The scan does not see which data comes back. At a handler
with an `http.ResponseWriter` it does.

**Metadata of a gRPC call.** `links` joins the messages, and the error of a
method that is no stream. It does not join metadata: `metadata.FromIncomingContext`
is a start of its own in the other service. The headers and trailers of an answer
and the error at the end of a stream are lost.

**One helper for the streams of two methods.** The engine follows a stream back
to the call that opened it, through variables, closures, fields and helpers. When
one helper gets the streams of two methods, and both take the same message
types, its call has no method:

```go
func send(s grpc.ClientStreamingClient[pb.Chunk, pb.Done], text string) error {
	return s.Send(&pb.Chunk{Text: text}) // not found: is it Upload or Import?
}
```

**gRPC calls without the generated client.** `conn.Invoke(ctx, "/shop.Orders/Get",
in, out)` and a method expression such as `pb.OrdersClient.Get` are not joined
with the other service.

**Data that a library gives to your function.** When a library has no rule, the
engine does not know what it puts into the parameters of your function:

```go
lib.Do(in, func(s string) {
	log.Print(s) // not found, if there is no rule for lib.Do
})
```

A variable that the function captures is found, with the guess `calls`. An
iterator of a library is such a function too: `for r := range
fetches.RecordsAll()` of franz-go is not found, `fetches.EachRecord` is.

**A decoder that writes behind a pointer.** `json.Unmarshal` also fills an object
that the program put into its target. The data is found through the target, but
not through another name of the object:

```go
user := &User{}
form := Envelope{User: user}
json.Unmarshal(body, &form)
log.Print(form.User.Name) // found
log.Print(user.Name)      // not found
```

**Reflection.** A write or a call by reflection is lost:

```go
reflect.ValueOf(form).Elem().FieldByName("Phone").SetString(in)
log.Print(form.Phone) // not found
```

A read by reflection is a guess. It names the whole object, not the field.

**Calculated numbers.** The engine follows a number, but not through a
calculation. `len(in)` and `in == "x"` also end the route:

```go
price, _ := strconv.Atoi(in)
log.Print(price)     // found
log.Print(price * 2) // not found
```

**Other builds.** The scan sees one build: the operating system, the processor
and the build tags of the machine where it runs. Code in `store_windows.go` is
not seen on Linux. Set `GOOS`, `GOARCH` or `GOFLAGS=-tags=…` for another build.

**Starts and ends without a rule.** The built-in rules do not have:

- command line arguments, environment variables, standard input and files as
  starts;
- a value that a middleware puts into the context of a request, when the handler
  behind it reads the value there;
- a statement that is the first element of a list, as in `Query(sqlOrArgs ...any)`
  of xorm, or a condition in `First(&user, "id = "+in)`, `Find` or `Delete` of
  gorm. The other elements are values that cannot change the statement, and all
  elements of a list are one place;
- a type or a field that marks a text as SQL: `bun.Safe(in)`, `pg.Safe(in)`,
  `clause.Column{Name: in, Raw: true}`;
- a request that goes out by `RoundTrip` of a transport, without an
  `http.Client`;
- the HTTP answer of a Go handler as an end. So `scan` does not find cross-site
  scripting or an open redirect in Go. In TypeScript it does;
- values that an SQL statement binds (`WHERE id = $1`). They cannot change the
  statement. The file `rules/go/optional/database-values.toml` adds them.

**Handlers that only a library knows.** A function that takes only the request
is no HTTP handler for the scan, because many helpers have the same type. It is
found when an adapter of your own makes a handler of it:

```go
func invite(r *http.Request) error { log.Print(r.FormValue("email")); return nil } // found

func adapt(f func(*http.Request) error) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) { f(r) }
}

http.HandleFunc("/invite", adapt(invite))
```

When `adapt` is a function of a library, the scan does not know that `invite`
gets a request, and the route is lost. Then name the call that reads the
request as a start:

```toml
[[source]]
callee = "(net/http.Request).FormValue"
out = "Return(0)"
request = true
```

The simple handlers of connect-go are lost too: `connect.NewUnaryHandlerSimple`
takes a function that gets the message itself, without a `connect.Request`.

**Stores that copy into each other.** In a large TypeScript application, one
store can get its data from many others, and these from many more. After a limit,
the engine leaves out the ways with the most guesses, and the output says so.

**Functions that are too large, and groups of functions.** See
[limits of a run](how-it-works.md#limits-of-a-run).

### TypeScript and JavaScript

The parts above are also true for TypeScript, except those about reflection,
builds and gRPC. These limits are its own. In the examples, `in` is
`String(req.query.v)` in a handler of Express.

**Packages that are not installed.** Without `node_modules`, the scan does not
know the types of the libraries, and many routes are missing. The scan prints a
warning.

**One package of a repository with many.** The scan reads the source of the other
packages that this one imports, when `node_modules` has a link to them. Without
the link, they are a black box. Then install the packages, or scan the root folder
of the repository.

**A file with a syntax error.** The scan reads what it can of this file, and all
other files. It names the file and the line at the end of its text. Repair the
file and scan again.

**Routers and middleware.** The scan puts the path of `app.use`, of `prefix` in
Fastify and of similar functions in front of each address of a router. A handler
also gets what a middleware or a hook of its router left in the request
(`res.locals.user = …`, `ctx.state.user = …`, `c.set("user", …)`). For both, the
scan must find the router in the code. It does not find:

- a router that a package loads from a folder, for example `@fastify/autoload`: the
  address of its handlers does not have the first part;
- a function that `app.decorate` of Fastify puts into the application;
- a guard or a middleware class of NestJS that changes the request.

A path that is no constant is `{}` in the address.

**Methods of a value with the type `any`.** The scan does not know which function
it is. The data itself goes on:

```ts
const data: any = JSON.parse(in);
console.log(data.user.name);      // found
data.logger.info(data.user.name); // not found
```

**Classes without `class`.** A function that `new` calls, with its methods in
`prototype`, is no class for the scan. The data in its object is lost:

```ts
function Cart(name) { this.name = name; }
Cart.prototype.show = function () { console.log(this.name); };
new Cart(in).show(); // not found
```

**The type of an answer.** `res.end(text)` and `res.send(text)` are ends of the
kind `html`, when no line of the same function gives the answer another type. For
Fastify, Hono and `new Response(…)`, the same function must give the type
`text/html`. A type that another function sets is not seen.

**Arguments of a program.** `spawn("ls", [in])` is no end: no shell reads `in`.
This is also true with the option `shell: true` and for `spawn("sh", ["-c", in])`,
where it is a risk.

**Fields that lead back.** A path goes through one field that leads back to the
type of its object, such as `next` or `parent`. Behind a second one, the engine
does not know the names of the fields any more, so all of them count.

**Groups of functions.** One call can reach many functions here, so many functions
can call each other. When one function or such a group needs too much work, the
engine solves it again with smaller limits. Then it knows fewer names of fields,
and some routes get a guess or are not found.

**A library without a rule.** The scan does not know that a function of it is an
end. [Rows of your own](rules.md) say it.

### Routes that are wrong

These routes are strong, but no real run takes them.

**Places in a list.** All elements of a list are one place:

```go
list := []string{"id", in}
log.Print(list[0]) // wrong route
```

This is also true for the parts of `strings.SplitN`, for a sorted list and for
a filter that leaves elements out.

**Conditions.** The engine knows a condition only when it compares with a
constant that the caller gives. It does not see that two conditions exclude
each other:

```go
text := "none"
if debug {
	text = in
}
if !debug {
	log.Print(text) // wrong route
}
```

Between two services this happens more often. `orders` always sends
`order_id: "live"`, and `billing` writes the comment to the log only for the id
`"test"`. The route through both services is `sure`, and it never happens.

**Values that are replaced in a list or a map.** A new value for a field ends
the old one. A new value in a map, `delete`, and a loop over a list do not:

```go
m["phone"] = in
m["phone"] = "***"
log.Print(m["phone"]) // wrong route

for _, u := range users {
	u.Phone = "***"
}
for _, u := range users {
	log.Print(u.Phone) // wrong route
}
```

A new value for a field behind a pointer inside an object can keep the old one
too:

```go
copied := *user           // copied.Home and user.Home are one pointer
copied.Home.Street = ""
log.Print(user.Home.Street) // wrong route
```

**Messages that the program made or changed.** The data of a message from a queue
is a start, and so is the message of a connect-go request. It is no start when
the program made the message itself, or wrote a new value into the field before
it reads it. A helper that gets the message does not know this:

```go
func show(m *nats.Msg) { log.Print(string(m.Data)) } // wrong route

m := &nats.Msg{Subject: "notes", Data: []byte("ready")}
log.Print(string(m.Data)) // no route
show(m)
```

**Encoded objects.** In a JSON text all fields are one value:

```go
text, _ := json.Marshal(User{Name: "guest", Phone: in})
json.Unmarshal(text, &user)
log.Print(user.Name) // wrong route
```

A template has the same problem: the engine does not read which fields it uses.

**Errors.** `log.Print(err)` shows what the method `Error` reads. After
`fmt.Errorf("…: %w", err)` the engine thinks that the text holds each field of
the inner error. `errors.As` does not look at the type: each field of the error
can come out of it. This step has the guess `leaf_out`.

A library function without a rule that makes an error from a text gives no
route, also not a guess:

```go
err := acme.NewError("no user " + in) // acme is a library that the rules do not know
log.Print(err)                        // not found
```

The rules know [the common error libraries](../rules/README.md#libraries-that-the-rules-know).
For another one, write a row:

```toml
[[summary]]
callee = "example.com/acme.NewError"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"
```

**Rules that are data.** Some services load their rules from a file or a
database, and a small interpreter runs them:

```go
for _, step := range loadSteps() { // from rules.json
	vars[step.To] = actions[step.Action](vars[step.From])
}
```

The engine sees the interpreter and not the rules. So each variable can go into
each action and into each other variable.

**Requests that the program makes itself.** A function with the type of an HTTP
handler is a start, also when only your own code calls it, with a request that
it makes. Then no data comes from outside.

**Your own checks.** This is no wrong route, but a missing mark. These checks
give no mark `[checked]`:

- a regular expression, or a function such as `isPhone(in)`;
- `strings.HasPrefix(path, "/data/")`;
- `slices.Index(names, in) >= 0`: write `slices.Contains(names, in)`;
- a rule in a struct tag, such as `binding:"oneof=id name"`;
- a list of values in a schema library, such as `z.enum(['id', 'name'])` of zod.
  `z.number()` and `z.string().uuid()` give the mark.
- a type in TypeScript, such as `req.body as Page` or `@Query('n') n: number`,
  because it does not exist when the program runs. This also holds for a class
  with the decorators of `class-validator`. `Number(n)`, `ParseIntPipe` and
  `typeof n === 'number'` give the mark.

[rules.md](rules.md) shows how to write a rule for a helper of yours.

A mark can also be wrong. `fmt.Println(form)` runs `form.String()`, and
`json.Marshal(form)` runs `form.MarshalJSON()`. When such a method changes the
form, the engine does not see it, and an earlier check still counts.

**Addresses with a fixed host.** `http.Get("https://example.com/users/" + in)`
is a route of the kind `http`, although the value can change only the path. With
`url.PathEscape(in)` or `url.QueryEscape(in)` the route has the mark
`[checked]`.

## taint

### Supported stack

The engine sees only what the frontends extract. Which code produces contracts
(handlers, resolvers, remote calls) is decided by each frontend; see
[panoptife-go](https://github.com/panoptiorg/panoptife-go) and
[panoptife-ts](https://github.com/panoptiorg/panoptife-ts).

A repository outside a frontend's stack yields no contracts. The analysis then
has no handler sources and no cross-repo joins, and usually prints few or no
chains, which looks like a clean result. Check the
[`graph-dump`](cli.md#graph-dump) counts before trusting an empty result.

### What a finding means

A sink class means tainted data reached that kind of operation. It does not
mean the code is exploitable: a `sqli` chain into a parameterized query is
expected. Nothing is executed. A chain count is not a vulnerability count.

### The catalog bounds recall

Anything the catalog does not name is not looked for. A rule that matches
nothing, and a misspelled table or key (silently ignored), produce no error and
no findings. Invalid regexes and port specs do fail the load. Read the
`catalog-fit` / `catalog-warn` lines on every new corpus
([catalog.md](catalog.md#diagnostics)).

### Scope is a soundness input

Only code inside the extraction scope has a body. Everything else is a default
leaf. Consequences:

- a sink behind an out-of-scope wrapper is invisible;
- a remote call made through an out-of-scope hand-written client wrapper loses
  its cross-service edge;
- sources read only in out-of-scope code are never seeded;
- a sanitizer called only from out-of-scope code is ignored, which produces
  false positives;
- sinks inside third-party dependencies are always out of reach.

### False negatives

- Goroutine, channel and struct-field hand-offs between call paths that never
  meet in one call site (for example a key queued to a background worker).
  `pc-fe --heap-slots` recovers some of these, at a precision cost.
- Terminal operations inside third-party dependencies.
- Function values passed as parameters and called inside the callee (Go
  "run this in a transaction" helpers; TypeScript `onChange?.(v)` callbacks).
- Library calls that write into an argument (`sb.WriteString(q)`,
  `json.Unmarshal(b, &v)`, `arr.push(q)`) when no `[[propagators]]` rule covers
  the call. Pointers inside a variadic slice (`rows.Scan(&a, &b)`) and Go's
  `copy` are not covered even with a rule; `pc-fe --heap-slots` alone links
  `copy`'s source to its destination.
- A source read inside a helper does not start a chain in the caller: chains
  start only in functions that have source parameters or call a source
  themselves. This mostly affects TypeScript, where URL reads often sit in
  helpers.
- Client-side state stores and dynamically mounted route fragments in
  frontend frameworks.
- Flows through connect, twirp, message queues other than Kafka topic cells,
  caches, cron, or a database round trip.
- HTTP is request-direction only: client data reaches the route's handler,
  but the response does not flow back into the client's variables (the
  synthetic client site has no result port).
- An HTTP client site links only to routes in the same run, by method and
  canonical path. A client whose base URL or a server whose mount prefix the
  frontend could not resolve is matched by suffix, which needs two agreeing
  literal segments: `${API}/users` alone links to nothing. More than four
  equally good routes leave a site unlinked (`ambiguous`). A client path that
  really starts with a dynamic segment (`/${tenant}/users`) reads as an unknown
  base. An exact match needs one agreeing literal segment, so a call to `/`
  never links. The `http-link:` census line lists what stayed unlinked.
- Heap cells are joined before contracts are composed, so a chain that goes
  producer → Kafka topic → consumer → a gRPC or HTTP call → a sink in that
  call's handler is not reported from the producer's side. The same flow
  rooted at the consumer's own catalog source (a consumed message is a source)
  is still reported. This predates HTTP: it holds for gRPC too.
- A `message` event's payload (`window.postMessage`) is not a source: the
  TypeScript frontend has no name for that read.
- Kafka topic cells (`pc-fe --topic-cells`) join a producer and a consumer only
  when both are loaded in one run and the topic name resolves to the same
  string (a constant, or the same `os.Getenv` variable name). They are joined
  by the in-memory heap pass, which `impact` does not run.

### False positives

- The default leaf: a call without a body taints every result from any tainted
  argument. It is necessary for taint to pass through libraries and is the main
  source of false positives.
- Error values: a tainted `error` that is then logged. `pc-fe --error-results`
  with `taint --no-error-leaf` suppresses most of these.
- Field widening: past two field levels, or when a shorter summary row matches,
  taint moves onto sibling fields. Usually this mislabels the field; sometimes
  it creates a false chain.
- Value-destroying transforms (hashing, bucketing) are not modelled.
- Heap cells are shared by every object of a type, so unrelated requests can be
  joined. A Kafka topic cell joins every producer of the topic to every
  consumer.
- An HTTP route shared by two loaded services (`GET /health`) or a suffix
  match against several routes links the client to all of them, each hop with
  `dispatch_confidence` 1/n.
- Canonicalisation drops the scheme and host, so a call to a third-party API
  (`https://api.github.com/users/x`) links to a loaded route with the same
  path shape (`GET /users/{id}`) as if it were a call to that service.
- A linked handler's request parameter is tainted whole. For gin and echo that
  parameter is the framework context, so values middleware stored in it (read
  back with `c.Get`) carry the client's taint too.
- When an HTTP route has more than one request parameter, the route rebuilt
  for a chain can take a heap-cell crossing although a direct path through
  another request parameter also exists. The chain is real; its route is not
  the shortest one.
- Virtual dispatch over-approximation.

### Precision limits

- Field paths are capped at depth 2, and a nested GraphQL input object is one
  opaque value. TypeScript flow has no field sensitivity.
- The analysis is flow-insensitive within a function and taint is boolean
  (no labels such as PII categories).
- The field reported at a sink is named in the sink's frame, not the request's;
  mapping layers rename fields.
- Use `route_confidence`, not `confidence`, which covers only the source
  function's own call resolution.
- `sanitized` is always `false`: sanitized flows are dropped, not reported.
- `FlowEdge.via_alias` edges carry no confidence penalty.

### Backward confirmation

`--backward` leaves chains `undecided` across recursion, stream ports, heap
cells (including Kafka topic cells) and contract views loaded from Postgres.
Streaming gRPC, GraphQL and HTTP route contracts also stay `undecided` unless
`--backward-unview` is given.
`--backward-prune` drops only refuted chains and, by default, keeps any
refutation that crossed such a contract; `--backward-prune-unviewed` removes
that guard. A wrong refutation deletes a real finding, so prune with care.

### Operational notes

- Full `--trace` output grows very large on big programs; restrict it with
  `--trace-events` and `--trace-fn`.
- Editing the catalog or rebuilding `pc-fe` invalidates the respective caches.
- `impact` re-extracts the whole working tree, not only changed files.
- Postgres holds the call graph and contract views, not dataflow; the `query`
  commands answer call-reachability questions only.
- HTTP routes persist as `endpoints` rows only (name, kind, bound handler):
  no contract row, node, edge, `invokes` row or view goes to Postgres for
  them, so `--pg` leaves never carry an HTTP view and the persisted graph has
  no edge from an HTTP client to its handler. Topic cells are phase-2 and in
  memory only, like every heap cell.
- The core's cost is dominated by the frontends: whole-program call-graph
  construction in `pc-fe` is the slowest step. On the fixtures in this repo the
  full e2e suite runs in about 3 seconds.
