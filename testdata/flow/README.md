# Facts of small Go services

Input for the tests of the command `scan`, so that they need no Go. `pc-fe build --flow-ir` of panoptife-go wrote them.
The packages of the standard library are left out, and the full path of a file outside of the service starts with
`/home/dev`.

| folder | code |
|---|---|
| `httpapi/` | `fixtures/httpapi` of panoptife-go |
| `orders/`, `billing/` | `examples/shop` of this repository |
| `requests/web`, `notes`, `orders`, `mailer` | the packages of `internal/emit/testdata/requests` of panoptife-go, each one as a module of its own with a function `main` |
| `requests/users` | `fixtures/gqlenum` of panoptife-go |
