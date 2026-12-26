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
You write rules for the rest.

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
HTTP handler notes.server.invite  (main.go:27)
  log    main.go:28  [guess]  guess: assumed: mask.Email argument 0 reaches result 0

HTTP handler notes.server.remove  (main.go:36)
  log    main.go:39  [guess]  guess: calls: retry.Do may call the function value at argument 0

HTTP handler notes.server.rename  (main.go:31)
  log    main.go:33  [guess]  guess: assumed: strs.Normal argument 0 reaches result 0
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
HTTP handler notes.server.create  (main.go:19)
  log    main.go:20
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
HTTP handler notes.server.publish  (main.go:23)
  queue  main.go:24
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
HTTP handler notes.server.attach  (attach.go:11)
  file   attach.go:13  [checked]
  log    attach.go:14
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
1. **sure** the HTTP request of `notes.server.rename` -> log line `main.go:33` (as text)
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
HTTP handler notes.server.audit  (more.go:18)
  audit  more.go:19
…
--fail-on: 1 route matches
```

The exit code is 3.

## Reference

The files in [`rules/`](../rules/README.md) are examples of each kind of row.

### Kinds of rows

| row | required keys | says |
|---|---|---|
| `[[source]]` | `callee` and `out` | a call gives data from outside |
| `[[source]]` | `field` (`path` optional) | a read of this field gives data from outside |
| `[[source]]` | `endpoint` (`path` optional) | an entry point of this transport gives data from outside |
| `[[sink]]` | `callee`, `arg`, `class` | this argument is an end of routes |
| `[[summary]]` | `callee`, `from`, `to`, `flow` | the function moves data |
| `[[neutral]]` | `callee` | the function moves no data |
| `[[like]]` | `takes`, `gives`, `callee`, `arg` | an unknown call counts as a call of `callee` |
| `[[class]]` | `name` | a class of ends |
| `[[guard]]`, `[[shape_rule]]`, `[[never]]` | see [`checks.toml`](../rules/checks.toml) | what a check proves |
| `[[field_label]]` | `field`, `label` | each value of this field has the label |
| `[[prints]]` | see [`prints.toml`](../rules/prints.toml) | a function shows an object through its print method |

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
| `{"key"}` | the value under this constant key |
| `{key}` | a key of a map |
| `^` | what a pointer points to |

Example: `Arg(1).<example.com/acme/acmeq.Message#Body>`.

A field that you name must be able to hold the value. A type without a text
field marks the value as `[checked]`.

Write a generic type without its type arguments:
`<connectrpc.com/connect.Request#Msg>` is this field for each message type.

### Names

A name is exact, or it is the start of a name and ends in `*`. Write a function
as `import/path.Func`. Write a method as `(import/path.Type).Method`; the star
of a pointer receiver is not necessary. For a call through an interface, write
the name of the interface. When this interface takes the method from another
one (`io.ReadCloser` has the `Read` of `io.Reader`), the name of either
interface counts; a row on the interface that declares the method comes first.
A library can also hold a function in a package variable, for example
`github.com/go-chi/render.Decode`. Then write the name of the variable.

A name has the major version of the module, as in the code:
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
[`classes.toml`](../rules/classes.toml).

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
  [`checks.toml`](../rules/checks.toml);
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
