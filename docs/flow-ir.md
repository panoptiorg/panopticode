# Flow IR: the facts for the Go analysis

This page explains the file format that `panopticode scan` reads. It is for you
if you write a frontend or want to read the facts. The other analysis, `taint`,
reads [CGF](cgf.md).

A Flow IR file says what the code does. It says nothing about security: starts,
ends and library functions are [rules](../rules/README.md). The schema is
[`proto/flowir.proto`](../proto/flowir.proto). Its comments are the exact
definition.

What the Go frontend writes, and why, is in
[its own page](https://github.com/panoptiorg/panoptife-go/blob/main/docs/flow-ir.md).

## Get the facts

    pc-fe build . --out cgf --flow-ir facts
    pc-fe flowir-dump facts

The folder `facts` has one `.pb` file for each package. Each file holds one
message `FlowPackage`. `flowir-dump` prints it as text. `--json` prints
everything, also the blocks, which the text leaves out. `--facts` counts the
facts of each kind.

`panopticode scan <folder> --keep` keeps the facts of a scan in
`<results>/<service>/facts`.

## An example

```go
func normalize(u *User, phone string) string {
	u.Phone = strings.TrimSpace(phone)
	if u.Phone == "" {
		return "no phone"
	}
	return u.Name
}
```

`flowir-dump` prints this (the long ids are cut):

```text
function 46a0… ANALYSED example.com/tiny.normalize main.go:11
  node 0 PARAM[0] STRUCT_POINTER "*example.com/tiny.User" 11:16
  node 1 PARAM[1] STRING "string" 11:25
  node 2 RESULT[site 0, 0] STRING "string" 12:29
  node 3 LOCAL STRING "string" 13:7
  node 4 LOCAL BOOL "bool" 13:13
  node 5 CONST "" STRING "string"
  node 6 CONST "no phone" STRING "string"
  node 7 RETURN[0] STRING "string"
  node 8 LOCAL STRING "string" 16:11
  step 2 -> 0 STORE field(example.com/tiny.User.Phone) decl=[example.com/tiny.User] @12:4
  step 0 -> 3 LOAD field(example.com/tiny.User.Phone) decl=[example.com/tiny.User] @13:7
  step 3 -> 4 DERIVE COMPARE
  step 5 -> 4 DERIVE COMPARE
  step 6 -> 7 COPY
  step 0 -> 8 LOAD field(example.com/tiny.User.Name) decl=[example.com/tiny.User] @16:11
  step 8 -> 7 COPY
  test 1 EQUALS result=4 value=3 consts=[5]
  site 0 cgf=0 CALL STATIC receiver=false args=[1] results=[2] 12:29 callee=strings.TrimSpace
    target "5875…" strings.TrimSpace
```

How to read it:

- A **node** is a value: a parameter, a constant, the result of a call.
- A **step** moves data between two nodes. `2 -> 0 STORE Phone` is
  `u.Phone = …`.
- A **site** is a call. No step goes *through* a call. Argument node 1 goes in,
  result node 2 comes out. The engine connects them with the summary of the
  called function, or with a rule.
- The **test** says: node 4 is true when node 3 is the constant `""`.

The blocks are in the JSON output:

```json
[{"steps": 4, "sites": 1, "succs": [1, 2], "checks": [{"value": 3}]},
 {"steps": 1},
 {"steps": 2}]
```

The first block has the first four steps and the call. Then block 1 or block 2
runs. On way 0 (to block 1) node 3 is a constant.

## The messages

| group | messages | what for |
|---|---|---|
| package | `FlowPackage`, `Manifest`, `FieldDef` | Tables of types, fields, constants and names. The rest of the file uses indexes into them. The manifest lists which kinds of facts the file has. |
| function | `FlowFunction`, `Endpoint`, `MessagePart`, `ClosedPath` | Name, place and body state. An endpoint says that callers from outside enter here, and through which parameters. A `MessagePart` is the part of a parameter that holds the messages, for example those of a gRPC stream. |
| data | `Node`, `Step`, `Content`, `Same` | The values, and how data moves. `Content` is the part of an object: a field, an element, a map value, a captured variable. `Same`: two nodes are one object. |
| calls | `Site`, `Callee`, `ListArg` | Arguments, results, and the functions that the call can reach. |
| order | `Block` | Which steps run before others. |
| branches | `ConstTest`, `Guard`, `Check`, `Ending`, `Joined` | What a branch tells about a value or a call. |
| types | `Implements`, `IfaceMethods`, `UnusedArgs`, `text_free_types` | Which types satisfy an interface of a library, which types hold no text, which arguments a library function never reads. |

Kinds of steps:

| step | meaning |
|---|---|
| `COPY` | the same value |
| `LOAD` | `to = from.content` |
| `STORE` | `to.content = from` |
| `DERIVE` | a new value that is made from the old one: a joined text, a comparison, a slice |

## Rules for a frontend

**A missing kind of fact means "not analysed". It never means "no flow".** So the
manifest must tell the truth. List a kind only when the file states each fact of
this kind.

The engine refuses a file:

- without a manifest;
- with another `Manifest.schema_version` than 1;
- with a kind of fact that the engine does not know;
- without one of the kinds below.

The error names the file and the kind.

### What each frontend must give

All names start with `FACT_`.

| kinds | content |
|---|---|
| `TYPES`, `STRUCT_POINTERS` | a type class for each node; a pointer to a struct has its own class |
| `FUNCTIONS`, `CALL_TARGETS` | name, file and line of each function; name and possible targets of each call |
| `RESULT_COMPONENTS` | one node for each result of a call |
| `STORE_LOAD`, `MAP_KEYS` | reads and writes of parts of an object; constant map keys |
| `SAME`, `CLEARS`, `GLOBALS` | two names of one object; overwritten parts; package variables |
| `CONSTS`, `FUNC_REFS` | constants with their text; functions as values, and what they capture |
| `GUARDS` | copies that exist only after one outcome of a call |
| `ENDPOINTS` | the entries |
| `IMPLEMENTS` | which types satisfy an interface of a library |

List a kind also when the code has no such fact. "Analysed, and there is none"
is a true statement.

### What each optional kind adds

| kind | with it |
|---|---|
| `ORDER` | An overwritten value is gone. |
| `CHECKS` | A value that passed a check gets a mark. Needs `ORDER`. |
| `CONST_TESTS` | A branch such as `if kind == "a"` is known. |
| `ORIGIN_TESTS` | A test of the origin of a URL is known. |
| `CLOSED_DISPATCH` | The targets of an interface call are complete: there is no unknown one. |
| `REMOTE_SITES` | A call of another service is known as such. |
| `CLOSED_SOURCES` | A part of a request that can hold only fixed values, for example an enum. |
| `TEXT_FREE_TYPES` | A number or a yes/no value holds no text. |
| `FORMAT_VERBS` | `%T` prints the type and not the value. |
| `CONCAT_POSITIONS` | The place of a value in a joined text is known, for example the start of a URL. |
| `DECL_TYPES` | A rule can name a field of a type. |
| `ACCESS_POSITIONS` | Line and column of each read and write. |
| `IFACE_METHODS` | The methods of an interface of a library are known. The engine needs them for objects that print themselves. |
| `UNUSED_ARGS` | The engine accepts it and does not use it. |

## Names that must fit

- `FlowFunction.iid` is the id of the function. `Callee.iid` must be the same
  text, also when the function is in another file. An empty `Callee.iid` means
  that no file has this function. Then a rule must say what it does.
- `Callee.symbol` is the full name that the rules use, for example
  `(*net/http.Request).FormValue`.
- `FieldDef.wire` is the name of a field on the wire: a protobuf number or a JSON
  key. State the fields, with their types in `FieldDef.type`, of each message that
  a gRPC method or a call of another service takes or gives, also when no code
  reads them. A gateway hands a message on without a word about its fields.
- `Endpoint.contract` joins a method with its calls in other services, so the
  frontends of both services must write the same text. For a gRPC method it is
  the full name, `/shop.orders.v1.OrdersService/ListOrders`. A call of this
  method has the same name in `Site.rpc`.

## Streams

A gRPC stream is one object with two parts. The messages that come in are in one
part, and the messages that go out are in another one. The names of the parts are
free, but one program must use the same names everywhere:

- For a **server method**, `Endpoint.requests` names the part with the messages
  that come in, and `Endpoint.answer` the part with those that go out. Without
  them, all parameters are the request and the first result is the answer.
- For a **call into a stream**, `Site.rpc` names the method, `Site.sends` is set
  and `Site.answer` is the type of the messages that come back.
- The steps of the function say what `Send` and `Recv` do: a store into one
  part, a load from the other one. Then `Site.stated` is set, and the engine
  needs no rule for the call.
