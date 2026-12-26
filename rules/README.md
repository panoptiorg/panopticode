# Rules

These files tell the engine what library functions do. They are plain TOML files, and they are built into the program.

| file | content | rows |
|---|---|---|
| `starts.toml` | Where data from outside comes in | 585 |
| `classes.toml` | The classes of the ends, and what makes a value harmless for each class | 12 |
| `checks.toml` | What a check tells about a value | 172 |
| `sinks-log.toml` | Log lines and tracing spans (class `log`; `log_data` has the same ends) | 1,860 |
| `sinks-sql.toml` | SQL text (class `sql`) | 618 |
| `sinks-queue.toml` | Messages to a queue (class `queue`) | 88 |
| `sinks-store.toml` | Caches and search (classes `cache` and `search`) | 630 |
| `sinks-file.toml` | Files and object stores (class `file` for a path, `file_data` for the content) | 266 |
| `sinks-http.toml` | Requests to other systems over HTTP (class `http` for the address, `http_data` for the headers and the body) | 170 |
| `sinks-exec.toml` | Programs that the service starts (class `exec`) | 24 |
| `go-std.toml` | The standard library: texts, numbers, dates, encodings, buffers, contexts, locks | 159 |
| `libraries.toml` | Public libraries: helpers for lists, maps and sets, protobuf, UUID, tokens, optional values, pointers, type conversion | 1,354 |
| `formats.toml` | Decoders and encoders of public libraries: JSON, YAML, TOML, MessagePack, CBOR, CSV, forms, templates | 539 |
| `errors-and-texts.toml` | Errors, texts and numbers: what the text of an error or a number holds | 1,170 |
| `stores.toml` | What a read of a store gives back | 1,671 |
| `sql-builders.toml` | Query builders and database clients: which part of a statement a value goes into | 862 |
| `http-gateway.toml` | The HTTP gateway of gRPC | 175 |
| `wrappers.toml` | Functions that give a second name to one object, and stores with a value for each key | 83 |
| `callbacks.toml` | Library functions that call their function argument | 619 |
| `rule-engines.toml` | Libraries that read a text (a rule, a query) and call functions that the program gives them in a map | 108 |
| `prints.toml` | What a printing function shows of an object | 146 |
| `codeql.toml` | Functions of the standard library and of public libraries, from the models of CodeQL | 1,100 |
| `sinks-codeql.toml` | Ends of public libraries, from the models of CodeQL: gorm, xorm, bun, beego, glog, klog, fasthttp, afero and others | 682 |
| `starts-codeql.toml` | Data that comes in through public web frameworks, from the models of CodeQL: fasthttp, beego, go-restful, macaron, websockets | 154 |
| `optional/database-values.toml` | Values that a statement binds (class `database`): what the program stores, or looks for. Off by default | 69 |

`modules.txt` lists the public modules that the rows name. `LICENSE-codeql` belongs to the three files with `codeql` in the name.

## Libraries that the rules know

Starts of routes:

| what comes in | libraries |
|---|---|
| calls of the API | gRPC, connect-go, gqlgen, graphql-go |
| HTTP requests | `net/http` and all routers that take its handlers (chi, gorilla/mux and others), gin, echo, fiber, fasthttp, bunrouter, go-zero, kratos, hertz, huma, beego, go-restful, macaron, revel, and the path parameters of httprouter |
| messages of a queue | Kafka (sarama, kafka-go, franz-go, confluent-kafka-go), NATS and JetStream, RabbitMQ, SQS, Google Pub/Sub, Pulsar, NSQ, MQTT (paho), Redis (go-redis v8 and v9), watermill, asynq |
| websockets | gorilla/websocket, coder/websocket, gobwas/ws, `golang.org/x/net/websocket` |
| events of AWS Lambda | requests of API Gateway, of function URLs and of load balancers; messages of SQS, SNS, Kinesis, Kafka, RabbitMQ and ActiveMQ; EventBridge, AppSync, names of S3 files |

Ends of routes:

| kind | libraries |
|---|---|
| `sql` | `database/sql`, pgx v4 and v5, sqlx, squirrel, gorm, bun, xorm, go-pg, goqu, jet, scany, the ORMs of beego and gf, ClickHouse, Cassandra (gocql), rqlite, BigQuery, and the parts of ent, sqlboiler, dbr, upper/db, go-sqlbuilder and go-zero that take SQL text |
| `log` | `log`, `log/slog`, `fmt.Print`, zap, logrus, zerolog, klog, glog, logr, hclog, go-kit/log, charmbracelet/log, apex/log, log15, go-logging, the loggers of go-zero, kratos, hertz and kitex, the loggers of echo and beego, go-spew, spans of OpenTelemetry and opentracing |
| `file`: the path of a file, the bucket and the key of an object | `os`, `io/ioutil`, `net/http.ServeFile`, afero, S3 (AWS SDK v1 and v2), MinIO, and the functions of gin, echo, fiber, fasthttp, beego and iris that send or save a file |
| `file_data`: the content that the program writes | `os`, `io/ioutil`, afero, S3 (AWS SDK v1 and v2), MinIO |
| `exec` | `os/exec`, `os`, `syscall`, `golang.org/x/crypto/ssh`, go-sh |
| `http`: the address of a request | `net/http`, `net/http/httputil`, resty v2 and v3, retryablehttp, req, sling, grequests, gorequest, fasthttp, gorilla/websocket |
| `http_data`: the headers, the body and the form of a request | `net/http`, resty v2 and v3, retryablehttp, req, sling, gorequest, fasthttp |
| `queue` | Kafka (sarama, kafka-go, franz-go, confluent-kafka-go), NATS, RabbitMQ |
| `cache` | go-redis v8 and v9, redigo, gomemcache, go-cache |
| `search` | go-elasticsearch v7 and v8, olivere/elastic, bleve |

Decoders and encoders: the packages below `encoding`, goccy/go-json, sonic,
json-iterator, segmentio/encoding, gjson, sjson, fastjson, jsonparser, codec,
YAML (yaml.v2, yaml.v3, `go.yaml.in`, sigs.k8s.io, ghodss, goccy), TOML
(BurntSushi, pelletier), MessagePack, CBOR, CSV (gocsv, csvutil), mapstructure,
copier, forms (gorilla/schema, go-playground/form, ajg/form, go-querystring),
go-chi/render, fasttemplate.

Helpers: samber/lo, samber/mo, go-funk, cast, golang-set, the pointer helpers of
AWS and Kubernetes, AlekSi/pointer, optional values (guregu/null,
volatiletech/null), UUID, decimal, deep copies, bluemonday, slug, strcase.

Errors and texts: `errors`, `fmt`, `strings`, `strconv`, pkg/errors,
`golang.org/x/xerrors`, cockroachdb/errors, juju/errors, go-errors, go-faster/errors,
friendsofgo/errors, emperror, eris, tracerr, errorx, oops, multierr,
go-multierror, errwrap, the errors of gRPC.

A library that is not here needs [a few lines](../docs/rules.md) of yours.

## Kinds of rows

| row | says |
|---|---|
| `[[source]]` | data from outside starts here: a result of a call, or a parameter of an entry point |
| `[[sink]]` | an end: this argument of the call leaves the program or is a risk. `class` names the kind of end |
| `[[summary]]` | the function moves data from one place to another |
| `[[neutral]]` | the function moves no data |
| `[[guard]]`, `[[shape_rule]]`, `[[never]]` | what a check proves |
| `[[field_label]]` | what is always true for the value of a field |
| `[[prints]]` | the function shows an object with the object's own print method |
| `[[like]]` | a call without known code counts as a call of a known function, when it takes and gives the same types |
| `[[class]]` | a class of ends, and the types that make a value harmless for it |

A place is `Arg(n)` (an argument before the call), `ArgOut(n)` (the object in the argument after the call) or `Return(n)`. The receiver
of a method is argument 0. A path can follow: `<import/path.Type#Field>` for a field, `[]` for an element of a list, `{}` for a value of a
map, `{key}` for a key of a map, `^` for what a pointer points to. The values of a variadic parameter are one list: `Arg(2).[]`.

`flow = "value"` moves the value itself, `"taint"` makes something new of it (a text, a hash), `"same"` gives a second name to the same
object.

A name is exact, or it is the start of a name and ends in `*`. Write a function as `import/path.Func` and a method as
`(import/path.Type).Method`. A star before the type is not necessary. For a call through an interface, write the name of the interface.

A name has the major version of the module, as in the code: `github.com/acme/db/v2.Open`. With `every_version = true` at the top of a file,
the names of that file have no version, and they count for each version that has no row of its own.

A `[[summary]]` row for a method of an interface counts for each implementation, also for one whose code is a part of the scan. With
`own_code_first = true` such an implementation counts with its own code, and the row is only for the others.

## Add own rules

Put your rows into a file or a folder and give it to the scan:

    panopticode scan ./orders --rules my-rules.toml

Your rows come on top of the rows here. When your file starts with `layer = 1`, your `summary` and `neutral` rows for a function replace
the rows here for the same function. The program tells you about a key that it does not know.

An example with an own logger and an own wrapper:

```toml
# acmelog.Info(ctx, message, keyValues...) writes a log line. The context is no data.
[[sink]]
callee = "example.com/acme/acmelog.Info"
arg = 1
class = "log"

[[sink]]
callee = "example.com/acme/acmelog.Info"
arg = 2
path = "[]"
class = "log"

# acmelog.Mask(text) gives a fixed text: nothing of the argument is in it.
[[neutral]]
callee = "example.com/acme/acmelog.Mask"

# func (b *Box) Put(value string) keeps the value, and Take gives it back.
[[summary]]
callee = "(example.com/acme/box.Box).Put"
from = "Arg(1)"
to = "ArgOut(0).<example.com/acme/box.Box#value>"
flow = "value"

[[summary]]
callee = "(example.com/acme/box.Box).Take"
from = "Arg(0).<example.com/acme/box.Box#value>"
to = "Return(0)"
flow = "value"
```

A row is only necessary for code that is not a part of the scan. The engine reads the code of the service itself.
