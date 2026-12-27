# Rules

These files tell the engine what library functions do. They are plain TOML files, and they are built into the program.
Each language has a folder with its own rules: `go/` for Go, and `typescript/` for TypeScript, JavaScript, Svelte and JSX. A scan uses
only the rules of the language of the service.

| file | content | rows |
|---|---|---|
| `go/starts.toml` | Where data from outside comes in | 585 |
| `go/classes.toml` | The classes of the ends, and what makes a value harmless for each class | 12 |
| `go/checks.toml` | What a check tells about a value | 172 |
| `go/sinks-log.toml` | Log lines and tracing spans (class `log`; `log_data` has the same ends) | 1,860 |
| `go/sinks-sql.toml` | SQL text (class `sql`) | 618 |
| `go/sinks-queue.toml` | Messages to a queue (class `queue`) | 88 |
| `go/sinks-store.toml` | Caches and search (classes `cache` and `search`) | 630 |
| `go/sinks-file.toml` | Files and object stores (class `file` for a path, `file_data` for the content) | 266 |
| `go/sinks-http.toml` | Requests to other systems over HTTP (class `http` for the address, `http_data` for the headers and the body) | 170 |
| `go/sinks-exec.toml` | Programs that the service starts (class `exec`) | 24 |
| `go/go-std.toml` | The standard library: texts, numbers, dates, encodings, buffers, contexts, locks | 159 |
| `go/libraries.toml` | Public libraries: helpers for lists, maps and sets, protobuf, UUID, tokens, optional values, pointers, type conversion | 1,354 |
| `go/formats.toml` | Decoders and encoders of public libraries: JSON, YAML, TOML, MessagePack, CBOR, CSV, forms, templates | 539 |
| `go/errors-and-texts.toml` | Errors, texts and numbers: what the text of an error or a number holds | 1,170 |
| `go/stores.toml` | What a read of a store gives back | 1,671 |
| `go/sql-builders.toml` | Query builders and database clients: which part of a statement a value goes into | 862 |
| `go/http-gateway.toml` | The HTTP gateway of gRPC | 175 |
| `go/wrappers.toml` | Functions that give a second name to one object, and stores with a value for each key | 84 |
| `go/callbacks.toml` | Library functions that call their function argument | 619 |
| `go/rule-engines.toml` | Libraries that read a text (a rule, a query) and call functions that the program gives them in a map | 108 |
| `go/prints.toml` | What a printing function shows of an object | 146 |
| `go/codeql.toml` | Functions of the standard library and of public libraries, from the models of CodeQL | 1,100 |
| `go/sinks-codeql.toml` | Ends of public libraries, from the models of CodeQL: gorm, xorm, bun, beego, glog, klog, fasthttp, afero and others | 682 |
| `go/starts-codeql.toml` | Data that comes in through public web frameworks, from the models of CodeQL: fasthttp, beego, go-restful, macaron, websockets | 154 |
| `go/optional/database-values.toml` | Values that a statement binds (class `database`): what the program stores, or looks for. Off by default | 69 |
| `typescript/browser.toml` | The browser and libraries for pages: HTML, addresses, storage, jQuery, React, Next.js, React Router | 828 |
| `typescript/checks.toml` | What a check tells about a value | 9 |
| `typescript/classes.toml` | The classes of the ends, and what makes a value harmless for each class | 13 |
| `typescript/commands.toml` | Programs, files, scripts, browsers that a program drives, object storage and queues (classes `exec`, `file`, `file_data`, `queue`) | 1,681 |
| `typescript/databases.toml` | Databases: SQL text, stored values, caches, what a read gives back | 482 |
| `typescript/frameworks.toml` | Files that a framework finds by their name (SvelteKit, Next.js, Remix, Astro): the parts of a request, and what the functions of the framework do | 211 |
| `typescript/globals.toml` | Functions without an import: `console` (class `log`) and `fetch` (class `http`) | 6 |
| `typescript/http-clients.toml` | HTTP and GraphQL clients (class `http` for the address, `http_data` for the headers and the body) | 1,460 |
| `typescript/javascript.toml` | The language: texts, lists, maps, promises, JSON, dates | 648 |
| `typescript/joins.toml` | Calls between services: what a client library sends and where, and how a handler gets the parts of a request | 586 |
| `typescript/loggers.toml` | Loggers and monitoring (class `log`) | 1,699 |
| `typescript/node.toml` | The library of Node.js: texts, buffers, streams, events, paths | 1,256 |
| `typescript/pages.toml` | The elements of a page in JSX and Svelte: which attribute takes HTML or an address | 21 |
| `typescript/platform.toml` | Objects of the browser and small libraries for pages: Svelte, Vue, schemas, dates, class names | 817 |
| `typescript/starts.toml` | Where data from outside comes in: the request of an entry point | 7 |
| `typescript/utilities.toml` | Helper libraries: lists, dates, formats, tokens, hashes | 1,752 |
| `typescript/validation.toml` | Libraries for validation, templates, HTML and mail | 2,189 |
| `typescript/web-servers.toml` | Web servers: which functions of a program they call, and where the data of a request is | 549 |

`go/modules.txt` lists the public modules that the rows for Go name. `LICENSE-codeql` belongs to the three files with `codeql` in the name.

## Libraries that the rules know

### TypeScript and JavaScript

Starts of routes:

| what comes in | libraries |
|---|---|
| HTTP requests | Express, Fastify, NestJS, Koa, Hapi, Hono, h3 and Nitro, the modules `http`, `https` and `http2` of Node.js, functions of AWS Lambda; the route files of Next.js and SvelteKit |
| calls of the API | GraphQL (Apollo Server, GraphQL Yoga, Mercurius, graphql-tools, NestJS), tRPC |
| messages | socket.io, ws, NestJS microservices and websockets |
| values that a page reads | the address of the page, cookies, input fields, files, `postMessage`, jQuery, the navigation functions of Next.js and React Router |

Ends of routes:

| kind | libraries |
|---|---|
| `sql` | pg, mysql2, sqlite3, better-sqlite3, TypeORM, Sequelize, Knex, Kysely, Drizzle, Prisma |
| `database`, `search` | MongoDB, Mongoose; `database` also for TypeORM, Sequelize, Knex, Kysely and Drizzle |
| `log` | `console`, pino, winston, bunyan, log4js, loglevel, debug, consola, signale, tslog, roarr, npmlog, the logger of NestJS, Sentry, spans of OpenTelemetry |
| `http`, `http_data` | `fetch`, axios, got, ky, undici, node-fetch, superagent, ofetch, `http` and `https` of Node.js, `XMLHttpRequest`, jQuery, Apollo Client, urql, graphql-request |
| `html` | `innerHTML` and other functions of the browser that take HTML, jQuery, Handlebars, nodemailer |
| `redirect` | the address of the page, `window.open`, the navigation functions of Next.js and React Router |
| `exec` | `eval`, `new Function`, texts for `setTimeout`, and the text of a template (lodash, EJS, Pug, Handlebars, Mustache, Nunjucks) |
| `file` | the path of a template (EJS, Pug, Nunjucks), of a mail attachment and of an SQLite file |
| `cache` | redis, ioredis, the storage and the cookies of a browser, localForage, idb-keyval, js-cookie |
| `queue` | channels of redis and ioredis, messages of socket.io and ws |

### Go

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
| `[[entry]]` | a library calls this function of the program: which one, at which address, and what each parameter is. Only for TypeScript |
| `[[mount]]` | a call puts a path in front of all addresses of a router. Only for TypeScript |
| `[[message]]` | an object that holds data from outside, with the parts that hold it. Only for TypeScript |
| `[[parameter]]` | a parameter with this decorator gets data from outside. Only for TypeScript |
| `[[is]]` | the type of a library object that the program reaches in this way, for a project without installed types. Only for TypeScript |
| `[[class]]` | a class of ends, and the types that make a value harmless for it |

A place is `Arg(n)` (an argument before the call), `ArgOut(n)` (the object in the argument after the call) or `Return(n)`. The receiver
of a method is argument 0. A path can follow: `<import/path.Type#Field>` for a field, `[]` for an element of a list, `{}` for a value of a
map, `{key}` for a key of a map, `^` for what a pointer points to. The values of a variadic parameter are one list: `Arg(2).[]`.

`flow = "value"` moves the value itself, `"taint"` makes something new of it (a text, a hash), `"same"` gives a second name to the same
object.

A name is exact, or it is the start of a name and ends in `*`.

Write a Go function as `import/path.Func` and a method as `(import/path.Type).Method`. A star before the type is not necessary. For a call through an interface, write the name of the interface.

Write a function of an npm package as `package.function` and a method as `package.Type.method`: `pg.Pool.query`,
`@nestjs/common.Logger.warn`. The name of the package is the one that has the types: for `@types/express` it is `express`. A
function of Node.js has the name of its module without `node:`: `fs/promises.readFile`. A function of the language or the browser has
no package: `JSON.parse`, `fetch`, `Element#innerHTML`. All objects have one owner for their fields: `<object#email>`.

A Go name has the major version of the module, as in the code: `github.com/acme/db/v2.Open`. With `every_version = true` at the top of a file,
the names of that file have no version, and they count for each version that has no row of its own.

A `[[summary]]` row for a method of an interface counts for each implementation, also for one whose code is a part of the scan. With
`own_code_first = true` such an implementation counts with its own code, and the row is only for the others.

## Add own rules

Put your rows into a file or a folder and give it to the scan:

    panopticode scan ./orders --rules my-rules.toml

Your rows come on top of the rows here. When your file starts with `layer = 1`, your `summary` and `neutral` rows for a function replace
the rows here for the same function. The program tells you about a key that it does not know.

An example for Go, with an own logger and an own wrapper:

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

An example for TypeScript, with an own logger from a package:

```toml
# auditLog.write(message)
[[sink]]
callee = "@acme/audit.AuditLog.write"
arg = 1
class = "log"
```

A row is only necessary for code that is not a part of the scan. The engine reads the code of the service itself.
