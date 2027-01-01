# How `scan` works

This page says what happens between `panopticode scan ./orders` and the list of
routes, and when you can trust a route. It is about `scan` and the commands on
top of it (`links`, `ask`, `diff`). The other analysis, `taint`, has its own
page: [architecture.md](architecture.md).

The examples are in Go. For TypeScript, JavaScript, Svelte and JSX, the frontend
is `pc-fe-ts`, and the engine and all steps after it are the same.
[TypeScript and JavaScript](#typescript-and-javascript) says what is different.

## The picture

```mermaid
flowchart LR
    code[Go code] --> fe[pc-fe]
    fe --> facts[facts: Flow IR]
    facts --> engine
    rules[rules] --> engine
    engine --> routes[routes of one service]
    routes --> links[links between services]
    links --> engine
    routes --> ask[ask, diff]
```

1. The frontend `pc-fe` reads the code of one service. It writes down what each
   function does, step by step. These facts are the [Flow IR](flow-ir.md). They
   say nothing about security.
2. The rules say where data from outside comes in, where it is a risk, and what
   library functions do. They are [plain files](../rules/README.md).
3. The engine follows the data through the facts. The result is a list of
   routes.
4. With more than one service, `links` joins them at the calls between them.
5. `ask` answers questions about the routes. `diff` compares two versions of a
   service. `ask` runs no engine.

No code of your service runs. A Go service must build: `pc-fe` needs its types.

`scan` reads the code of the service, and these libraries:

- those of the same organisation. The organisation is the first two parts of the
  module path, for example `github.com/acme`;
- those in a folder beside the service that `go.work` or a `replace` line of
  `go.mod` names;
- five small packages of the standard library (`bytes`, `iter`, `maps`,
  `slices`, `strings`).

All other libraries are a black box, and the rules say what they do. Test files,
mocks and packages below a folder `pb` or `testdata` are not a part of the scan.

## Starts and ends

A **route** goes from a start to an end.

An **entry** is a function that a caller outside of the program can call. The
frontend finds the entries:

- methods of a gRPC server. A type is a server when it has all methods of the
  generated interface, also from a base struct, and one of these is true: it
  embeds a generated type such as `UnimplementedOrdersServer`; the program
  converts it to the generated interface, which `RegisterOrdersServer(s, srv)`
  does; or the program registers a server of the service and no code says which
  type it is. For a stream, each message that comes in counts;
- GraphQL resolvers;
- HTTP handlers. A function is a handler when the code uses it as a value and it
  takes `http.ResponseWriter` and `*http.Request`, a `*gin.Context` or an
  `echo.Context`. So each router that takes such functions works, also one of
  your own. The method `ServeHTTP` of a type that the code uses as an
  `http.Handler` counts too. When an adapter of yours makes the handler, each
  function that the program gives to the adapter is behind it. When this
  function is a handler too, a route is in the result twice: from the function,
  and from the handler that the adapter returns. `diff` also counts it twice.

Other web frameworks have no such parameter. For fiber, fasthttp, hertz,
kratos, beego, go-restful, macaron, the path parameters of httprouter and the
public websocket libraries, the start is the call that reads the request, for
example `c.Query("name")`. For connect-go, it is the message and the header of a
`connect.Request`.

A **start** is data that comes in. For a gRPC method, each field of the request
is a start of its own. For an HTTP handler, the start is the request as a
whole: its URL, headers, body and form. A message that a consumer reads from
a queue, an event of AWS Lambda and the metadata of a gRPC call are starts too.
[rules/README.md](../rules/README.md#libraries-that-the-rules-know) lists the
libraries.

An **end** is an argument of a call that leaves the program or is a risk: a log
line, SQL text, a message to a queue, a cache, a search, the path or the content
of a file, a program that the service starts, the address or the content of an
HTTP request, or a field of a request to another service.

The files `starts.toml` and `sinks-*.toml` in [`rules/`](../rules/README.md)
list the starts and the ends. Add your own with `--rules`.

## TypeScript and JavaScript

**What the scan reads.** All files of the folder with the endings `.ts`, `.tsx`,
`.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs` and `.svelte`. It does not read:

- test files and stories (`*.test.*`, `*.spec.*`, `*.stories.*`), and folders
  such as `test`, `tests` and `__tests__`;
- folders with results of a build, such as `dist`, `build` and `out`;
- folders with a dot at the start of the name;
- `node_modules`, as a part of your service. The scan reads the types of a
  package there, and the rules say what its functions do. When no rule describes a
  package that the project imports, the scan [reads its
  code](https://github.com/panoptiorg/panoptife-ts/blob/main/docs/facts.md#which-packages-are-read),
  if it is not too large.

For a repository with several packages, scan its root folder. Then a call from
one package to another is an ordinary call. When you scan only one package, the
others are a black box.

**Entries.** A function is an entry when a rule says that a library calls it:

- handlers of web servers, such as `app.get("/users", handler)` of Express or a
  method with `@Get()` of NestJS;
- the route files of Next.js and SvelteKit;
- resolvers of GraphQL, procedures of tRPC, and functions that get messages.

The [list of the libraries](../rules/README.md#typescript-and-javascript) has the
names. A value that a page reads is a start too, for example `location.search`.

**Names.** A function has the name of its file and its own name:
`src/users.ts:UsersController.create`. Many handlers have no name of their own.
Then the scan shows a number and the address: `server.ts:$1 of POST /users`. The
number changes when a new function comes before it. So use the address in a
[question](cli.md#names-in-a-question).

**Types.** The scan needs the types of the libraries, but the project does not
have to compile without an error.

## One function, then the next one

The engine solves each function by itself and writes a **summary**: what goes
where, from the view of a caller. An example:

```go
func normalize(u *User, phone string) string {
	u.Phone = strings.TrimSpace(phone)
	if u.Phone == "" {
		return "no phone"
	}
	return u.Name
}

func handle(w http.ResponseWriter, r *http.Request) {
	u := &User{Name: "guest"}
	text := normalize(u, r.FormValue("phone"))
	log.Print(text)
	log.Print(u.Phone)
}
```

The summary of `normalize` in words:

- the text `phone` goes into the field `Phone` of the object `u`;
- the field `Name` of `u` goes into the result.

`handle` uses the summary at its call. Data of the request is now in `u.Phone`
and not in `text`. So the scan shows one route, to the second log line:

```text
HTTP handler tiny.handle of POST /users  (main.go:19)
  log    main.go:23  <- body, query
```

The order of the work follows from this:

- Callees come first. A caller finds their summaries ready.
- A function is not solved again for each caller.
- Functions that call each other are one group. The engine solves the group
  again until no summary changes.

The frontend makes copies of some functions, one for each kind of caller. In
`save(user, false)` the copy of `save` does not have the code behind
`if debug`. So a summary does not mix callers that switch parts of a function on
and off.

## What the engine knows exactly

`in` is data of a request.

| what | example | result |
|---|---|---|
| fields, up to eight steps deep | `u.Address.City = in; log.Print(u.Address.Street)` | no route |
| objects with two names | `c := a; c.Phone = in; log.Print(a.Phone)` | a route |
| two objects of one type | `a.Phone = in; log.Print(b.Phone)` | no route |
| order: an overwritten value is gone | `u.Phone = in; u.Phone = "***"; log.Print(*u)` | no route |
| maps with constant keys | `m["phone"] = in; log.Print(m["id"])` | no route |
| constant arguments | `save(in, false)`, the log line is behind `if debug` | no route |
| closures and function values | `retry(func() error { out = in; return nil }); log.Print(out)` | a route |
| interface calls: only the types that the program puts there | `var s Store = LogStore{}; s.Put(in)` | a route into `LogStore.Put`, and into no other `Put` |
| channels | `go func() { ch <- in }(); log.Print(<-ch)` | a route, but not from another channel |
| `panic` and `recover` | `defer func() { log.Print(recover()) }(); panic(in)` | a route |
| texts | `log.Print(fmt.Errorf("bad %s", in))` | a route |
| a format that prints only the type | `log.Printf("%T", in)` | no route |

The engine does not know which goroutine is faster. A goroutine can see each
value that a shared variable gets.

## Guesses

Sometimes a step cannot be proved. Then the engine goes on and writes down what
it assumed. This is a **guess**. The route names it:

| the route says | meaning |
|---|---|
| `assumed` | A function without code and without a rule: its argument comes back in its result. |
| `leaf_out` | The same, but the argument goes into another argument or into the receiver. |
| `dispatch` | An interface call can go to this method. It is one of several. |
| `calls` | A library function gets a function value. It is not known if it calls the value. |
| `callback` | The result of a library function holds what its function argument gives back. |
| `one-of` | A variable or a field holds one of several functions. |
| `same-callback` | A function calls one function value at several places. A result can belong to another call. |
| `object` | A place holds several objects, one after the other. It is not clear which one gets the write. |
| `remote` | The result of a call can hold its argument. Another service makes the result, or a rule says that a library can do it, for example in the text of an error. |
| `untyped` | The facts have no types for this function. |
| `widened` | A limit made a path shorter, so the exact field is lost. |
| `solve-bound` | A function was too large. The engine treats it as a function without code. |
| `many` | More than eight guesses. |

A route has one of four **levels**:

| level | meaning |
|---|---|
| `sure` | Each step is proved. |
| `likely` | No guess. But a check marks the value, or the place in the value is not exact, or the object at an interface call has one of several types that the engine saw there. |
| `guess` | One kind of guess. |
| `weak` | Two kinds of guesses. |

`sure` and `likely` together are the **strong** routes. The commands show only
these. `--guesses` shows the others too. A route with more than two guesses is
not in the result.

### Read a guess, and remove it

In this example, `lib` is a library of another organisation:

```go
log.Print(lib.Clean(in))
```

```text
HTTP handler uses.unknown of GET /clean  (main.go:11)
  log    main.go:12  <- body, query  [guess]  guess: assumed: lib.Clean argument 0 reaches result 0
```

Look at `lib.Clean`. There are two cases:

- It gives a fixed text. The route is wrong. Write a rule, and the route is
  gone:

  ```toml
  [[neutral]]
  callee = "acme.example/lib.Clean"
  ```

- It gives the text back. The route is right. Write a `[[summary]]` row, and the
  route is `sure`. [rules/README.md](../rules/README.md) has an example.

For the guesses `dispatch` and `one-of` a rule does not help. Read the code: which
type or function is there on this way?

## Checks

After some tests a value cannot be free text:

```go
if !slices.Contains([]string{"json", "csv"}, format) {
	return
}
exec.Command("export", format).Run() // a route, with the mark [checked]
```

A **check** marks the route. It never deletes it: a check can be wrong, and you
decide if it is enough.

The engine knows these results of a check: a UUID, a number, a yes/no value, a
date, and one of a fixed set. It knows `switch` and `==` with constants,
`slices.Contains`, a map as a list of allowed values (`if !allowed[format]`),
the parsers of `strconv`, `time` and common UUID libraries, and the rules of
ozzo-validation. The list and the map can be package variables, when the program
never changes them. The engine also knows that `filepath.Base` gives a file name
without a folder, that `filepath.Clean("/" + name)` behind another path stays
below that path, and that `url.QueryEscape` gives a text that cannot change an
address. It sees a check also in a function of yours:
after `if err := checkID(id); err != nil { return err }` the value is a UUID when
`checkID` returns an error each time that `uuid.Parse` fails.
[`checks.toml`](../rules/go/checks.toml) has the list.

A check of a field ends where the field can get another value: at an assignment,
and at a call that can write the object, such as `json.Unmarshal(body, &form)`. A
call that gets neither the object nor a value that leads to it ends nothing.

A check counts only for the ends where it makes the value harmless:

| end | what counts |
|---|---|
| program, request to another service | UUID, number, yes/no, date, hash, fixed set |
| SQL text | the same, and a name or a text that a library puts between quotes: `pq.QuoteIdentifier`, `pq.QuoteLiteral`, `pgx.Identifier.Sanitize` |
| path of a file | the same, and a path that cannot leave its folder: `filepath.Base`, `filepath.IsLocal`, `filepath.Clean("/" + name)` behind another path, the name of an uploaded file |
| address of an HTTP request | the same as for SQL text, and `url.QueryEscape`, `url.PathEscape` |
| content of a file or of an HTTP request, queue, cache, search | nothing: an id that leaves the program is still data |

A log line belongs to both groups. A checked value cannot add free text to the
log, so the route has the mark. But the value is still data of the request, so
read these routes too when you look for personal data in logs.

The engine does not understand a check with a regular expression, or a check
that you wrote yourself. These routes have no mark.

## Several services

    panopticode scan gateway orders billing

1. Each service is scanned alone.
2. Then the **links** are made. They say for each service which request fields
   go to which other service, and which request fields of the other service come
   back in its answer or in its error text. These are small rule files.
3. A service whose links changed is scanned again. This goes on until nothing
   changes, at most four rounds.

When you scan one service later, it is joined with the results that exist.

Then a route can go through `gateway`, `orders` and `billing`, and an answer can
bring the data back.

Two services share no memory. All data between them is in the request or in the
answer, and the links have both, field by field. So the joined result has the
same routes as one program would have at these borders. Two tests compare this
on random programs:
[`join_is_one_run.rs`](../flow/tests/join_is_one_run.rs) and
[`answers_are_one_run.rs`](../flow/tests/answers_are_one_run.rs).

The borders are gRPC, HTTP, GraphQL and Kafka calls. Some things are lost there:
a database and other queues are not joined, and a constant that the caller sends
does not switch off code in the other service. See [many-services.md](many-services.md) and
[limitations.md](limitations.md#scan).

## Limits of a run

Each tool gets a memory limit (`--memory-mb`), and the engine also gets a time
limit (`--minutes`). When the engine needs more, `scan` tries the next level:

1. all values. When this does not fit, a Go service gets a second try: all
   values, but less work for each group of functions that call each other;
2. only data of requests;
3. the same, without the calls to services that are not scanned;
4. the same, with small limits.

Do not mix them up: this is the level of a *scan*. The four levels above are
those of a *route*. The first line for each service names the level of the scan:

```text
tiny: 1 route, 1 strong, level 1 (all values), 9 s
```

When no level finishes, the service has no new result, and the exit code is 4.

One function can also be too large. The engine solves it again with smaller
limits. If this fails too, the function counts as a function without code, and
routes through it have the guess `solve-bound`. The field `too_large` in
`<results>/<service>/scan.json` lists these functions.

A group of functions that call each other can need too much work too. In Go, the
engine then stops, and solves the functions a few more times with short paths for
the calls inside the group. A route that needs these calls can get the guess
`widened`, and the other routes of the group stay strong. In TypeScript, the
engine first solves the group again with smaller limits. When this is not enough,
all routes through the group get the guess. In both languages, a very large group
can miss routes.

The same input gives the same routes, byte for byte. The number of `--threads`
changes only the time and the memory.

## When can I trust a route?

**A strong route says: this way exists in the code.** It does not say that the
way is dangerous. It also does not say that a real request can take it, because
the engine does not calculate the conditions of the program.

A strong route can still be wrong. The repository has test programs with known
answers: [testdata/exam](../testdata/exam/README.md). A real run of each program
says which value arrives in which log line. These programs are hard on purpose:
most of them have a log line where a value *almost* arrives. Read some routes of
your own service before you let a pipeline fail on them.

The largest groups of wrong strong routes in these programs:

- **Places in a list.** `list[0]` and `list[1]` are one place for the engine.
- **Conditions.** The code on the way never runs with this value.
- **Maps.** The old value under a key stays, also after a new value or `delete`.
- **Encoded texts.** A JSON text or a template holds one field, and the engine
  thinks that it can hold each field of the object.

[limitations.md](limitations.md#scan) shows an example of each.

So:

- Use strong routes for a review and for a check in a pipeline.
- Use routes with a guess for research. Read the guess first.
- No route is no proof. [limitations.md](limitations.md#scan) says what the scan
  does not find.

`panopticode ask why <service> <method> <file:line>` prints each step of a
route with its file and line. You can check a route by reading these lines.
