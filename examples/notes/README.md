# notes: a small TypeScript server to try panopticode

A server with Express and PostgreSQL that keeps short notes. One of its data flows is a real SQL injection. Do not copy it.

| address | what it does |
|---|---|
| `GET /notes?sort=…` | gives all notes in the wanted order |
| `GET /notes/:id` | gives one note |
| `POST /notes` | saves a note, and can ask a mail provider to send it to a friend |

## Scan it

You need Node.js, `pc-fe-ts` and `panopticode`: see [Install](../../README.md#install). Run the commands in this folder. No code of the server runs, and no database is necessary.

Install the packages first. The scan needs their types.

```sh
npm ci --ignore-scripts
panopticode scan
```

```text
notes: 4 routes, 4 strong

HTTP handler notes.ts:NotesController.list of GET /notes  (src/notes.ts:8)
  sql    src/store.ts:7  <- query.sort

HTTP handler notes.ts:NotesController.show of GET /notes/{}  (src/notes.ts:12)
  sql    src/store.ts:12  <- path.id  [checked]
  log    src/notes.ts:16  <- path.id

HTTP handler server.ts:$1 of POST /notes  (src/server.ts:11)
  http   src/notes.ts:27  <- body.friend

[checked]: a check or a conversion on the way makes the data harmless for this place.
```

Read it like this:

- **`GET /notes`** is the SQL injection: the query parameter `sort` goes into the text of a statement in `src/store.ts:7`.
- **`GET /notes/{}`** has a statement too, but with the mark `[checked]`: `Number(…)` makes a number of the value.
- **`POST /notes`** puts the field `friend` of the body into the address of an HTTP request. The handler has no name in the code, so the scan calls it `server.ts:$1`. The text of the note goes through a placeholder (`$1` in the SQL statement), so there is no route for it.

## Ask

`why` shows each step of a route. Name the handler by its address:

```sh
panopticode ask why notes "GET /notes" store.ts:7
```

```text
…
1. **sure** `query.sort` of the HTTP request `GET /notes` of `notes.ts:NotesController.list` -> text of an SQL statement `src/store.ts:7`
   1. `src/notes.ts:9` notes.ts:NotesController.list: reads query; reads sort; joins texts; call store.ts:NotesStore.list
   2. `src/store.ts:7` store.ts:NotesStore.list: joins texts; ends in pg.Pool.query
…
```

You can also name a function that a handler calls:

```sh
panopticode ask api notes NotesController.create
```

```text
…
Method: server.ts:$1 (http POST /notes, `src/server.ts:11`)

No request comes in at `NotesController.create` itself. These are the routes that go through it.
…
1. sure: `body.friend` of the HTTP request `POST /notes` of `server.ts:$1` -> address of an HTTP request `src/notes.ts:27`, 3 steps
…
```

`panopticode ask starts notes` lists all handlers.

## Look at a change

`change.patch` has two mistakes. It writes the text of each note to the log, and it removes `Number(…)`:

```sh
git apply change.patch
panopticode diff . main      # the name of your base branch
git apply -R change.patch
```

```text
…
**New flows: 2. Gone: 0. Moved: 0. Other places for the same flow: 0 more, 0 fewer. Not changed: 3.**

## New

1. `body.text` of the HTTP request `POST /notes` of `server.ts:$1` -> log line `src/notes.ts:25` (a step is on a changed line)
   - path: server.ts:11 → `NotesController.create` notes.ts:25
   - changed line `src/notes.ts:25`: `log.info({ text }, "new note");`
2. `path.id` of the HTTP request `GET /notes/{}` of `notes.ts:NotesController.show` -> text of an SQL statement `src/store.ts:12` (a step is on a changed line)
   - path: `NotesController.show` notes.ts:14 → `NotesStore.find` store.ts:12
   - no check any more: before the change, a check or a conversion on the way made the data harmless for this place (`number`, `text_free`)
   - changed line `src/notes.ts:13`: `const id = req.params.id;`
…
```

To let a pipeline fail on a new flow into an SQL statement, add `--fail-on sql`. The exit code is then 3.
