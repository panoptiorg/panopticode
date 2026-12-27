# What does this change do to the data flows?

`panopticode diff` scans a service before and after a change, and shows the
flows that are new, gone or moved. It needs what [`scan`](cli.md#scan) needs
(for Go: Go and `pc-fe`; for TypeScript: Node.js and `pc-fe-ts`), and git.

A **flow** is one field of the request of one method that arrives at one place.

## Run it

In the folder of a service, compare the files that you have now with `main`:

```sh
panopticode diff . main
```

In [`examples/shop`](../examples/shop/README.md), with `change.patch` applied to
`orders`:

```text
# orders: what the change does to the data flows

Before: `10d5f63636`. After: the files as they are now. Changed: 2 functions in 1 Go file.

**New flows: 1. Gone: 1. Moved: 0. Other places for the same flow: 0 more, 0 fewer. Not changed: 11.**

## New

1. `CustomerEmail` of `orders.Server.CreateOrder` -> log line `server.go:85` (a step is on a changed line)
   - path: `Server.CreateOrder` server.go:43 → `newOrder` order.go:36 → `Server.CreateOrder` server.go:54 → `Server.charge` server.go:85
   - changed line `server.go:85`: `s.logger.InfoContext(ctx, "charging customer", "order_id", order.ID, "email", order.Email)`

## Gone

1. `Pickup.PointId` of `orders.Server.CreateOrder` -> log line `server.go:103` (a step is in a changed function)
   - path: `Server.CreateOrder` server.go:43 → `newOrder` order.go:36 → `Server.CreateOrder` server.go:59 → `Server.planPickup` server.go:103

## Not in this answer
…
```

The output is Markdown, so you can paste it into a merge request. When nothing
changed, it is one line:

```text
billing: no data flow changed (5 flows are the same).
```

## Read the report

| part | means |
|---|---|
| **New** | the field did not go there before the change, or a check made it harmless and is gone now |
| **Gone** | the field does not go there after the change |
| **Moved** | the same flow at another place: the code moved, or another function logs or sends the value |
| **Other places** | the field went there before and still does, but from more or fewer places |

A flow is also new when it had the mark `[checked]` before the change and does
not have it now. The report then says so:

```text
1. `body, query` of the HTTP request `GET /download` of `files.download` -> path of a file `main.go:18` (a step is on a changed line)
   - path of `body`: `download` main.go:18
   - no check any more: before the change, a check or a conversion on the way made the data harmless for this place (`file_name`)
   - changed line `main.go:17`: `name := r.FormValue("file")`
```

"There" is different for each end. For a log, it is any log line. For a request
to another service, it is this field of this request. For all other ends (SQL
text, a queue, a file and so on) it is one function and one call. Line numbers
do not count, so a change that only moves lines makes no flow new.

Each new and gone flow says how near it is to your change:

- **a step is on a changed line**: the data goes through a line that you
  changed. The report shows the line.
- **a step is in a changed function**: the way goes through a changed function,
  but not through a changed line.
- **no step is in changed code**: look for a new library version or a changed
  type. When the flow lost its check, look for the change in the check, for
  example in a helper that tests the value.

`--steps` shows the code of each step.

### Other services

Scan all services first, and give `diff` the same results folder:

```sh
panopticode scan gateway orders billing mailer --results /tmp/shop-results
panopticode diff orders main --results /tmp/shop-results
```

Then a new flow can say where the data comes from and where it goes. This is
the report of a change that sends the email of the customer as the comment of a
payment:

```text
…
3. `CustomerEmail` of `orders.Server.CreateOrder` -> field `Comment` of the request `shop.billing.v1.BillingService/Charge` at `server.go:85` (a step is on a changed line)
   - path: `Server.CreateOrder` server.go:43 → `newOrder` order.go:36 → `Server.CreateOrder` server.go:54 → `Server.charge` server.go:85
   - there it goes on to: log line (text) of `billing` `server.go:49`
   - other services fill the field with request data: field `body` of `gateway.createOrder`
   - changed line `server.go:89`: `Comment:       order.Email, })`
…
```

## What it compares

**A change**: `<base>..<head>`, or only `<base>`.

- `main..feature` compares two commits.
- `main` compares with the files as they are now. Files that you did not commit
  count.

The version "before" is the **last common commit** of both sides. So the work of
others on `main` is not a part of your change. `diff` does not change your
repository. It needs the history back to that commit.

When `main` already has all commits of `feature`, the change is empty: `diff`
says so and scans nothing. For the other direction, exchange the two sides.

**Two results** of one service, for example of two builds:

```sh
panopticode diff old-results/orders new-results/orders
```

**Two results folders**, for example of two nights. `diff` compares each service
that both folders have, and names the others at the end:

```sh
panopticode diff night1 night2
```

Two results have no change in git. So the report has no changed lines.

Use two results also when `go.mod` or `package.json` names a folder outside of the repository, or
when the repository has submodules: a single commit does not have this code.

A commit has no installed packages. For a TypeScript project, both versions use
the packages that are in `node_modules` now. When the change is about the
versions of packages, compare two results. `diff` tells you when the change has
another lock file, such as `package-lock.json`.

## In CI, for merge requests

The job needs the full history. It writes the report as a comment, and fails on
a new flow into SQL text, a command or a file.

**Exit code 3**: `--fail-on` matched a new flow. **Exit code 4**: one side has
no result, so nothing is known. Never read 4 as "no new flow". A new service
also gives 4: the base has nothing to compare with.

Take these jobs as a start and change them to your project.

### GitLab CI

`PANOPTI_TOKEN` is a variable of the project: a token that can write notes.

```yaml
data-flows:
  image: golang:1.27-bookworm
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"
  variables:
    GIT_DEPTH: 0
    PANOPTI_VERSION: "1.0.0"        # x-release-please-version
    PC_FE_VERSION: "1.0.0"          # the frontend has its own releases
  cache:
    key: panopti-results            # a scheduled full scan can fill it
    paths: [panopti-results/]
  script:
    - |
      name=panopticode-$PANOPTI_VERSION-x86_64-unknown-linux-musl
      curl -fsSL https://github.com/panoptiorg/panopticode/releases/download/v$PANOPTI_VERSION/$name.tar.gz | tar -xz -C /tmp
      go install github.com/panoptiorg/panoptife-go/cmd/pc-fe@v$PC_FE_VERSION
      export PATH="/tmp/$name:$(go env GOPATH)/bin:$PATH"

      git fetch origin "$CI_MERGE_REQUEST_TARGET_BRANCH_NAME"
      change="origin/$CI_MERGE_REQUEST_TARGET_BRANCH_NAME..HEAD"
      code=0
      : > flows.md
      for service in orders; do       # the folders of your services
        panopticode diff "$service" "$change" --fail-on sql,exec,file >> flows.md || code=$?
        echo >> flows.md
        panopticode diff "$service" "$change" --format sarif > "$(basename "$service").sarif" || true
      done
      if grep -q . flows.md; then
        curl -fsS --header "PRIVATE-TOKEN: $PANOPTI_TOKEN" --data-urlencode "body@flows.md" \
          "$CI_API_V4_URL/projects/$CI_PROJECT_ID/merge_requests/$CI_MERGE_REQUEST_IID/notes" > /dev/null
      fi
      exit $code
  artifacts:
    when: always
    paths: [flows.md, "*.sarif"]
```

### GitHub Actions

```yaml
on: pull_request
jobs:
  data-flows:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      pull-requests: write
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - uses: actions/setup-go@v5
        with:
          go-version: stable
      - env:
          PANOPTI_VERSION: "1.0.0" # x-release-please-version
          PC_FE_VERSION: "1.0.0" # the frontend has its own releases
          BASE: ${{ github.base_ref }}
          PR: ${{ github.event.pull_request.number }}
          GH_TOKEN: ${{ github.token }}
        run: |
          name=panopticode-$PANOPTI_VERSION-x86_64-unknown-linux-musl
          curl -fsSL https://github.com/panoptiorg/panopticode/releases/download/v$PANOPTI_VERSION/$name.tar.gz | tar -xz -C /tmp
          go install github.com/panoptiorg/panoptife-go/cmd/pc-fe@v$PC_FE_VERSION
          export PATH="/tmp/$name:$(go env GOPATH)/bin:$PATH"

          # If you keep the results folder of a full scan, restore it here to ./panopti-results.
          code=0
          : > flows.md
          for service in orders; do # the folders of your services
            panopticode diff "$service" "origin/$BASE..HEAD" --fail-on sql,exec,file >> flows.md || code=$?
            echo >> flows.md
            panopticode diff "$service" "origin/$BASE..HEAD" --format sarif > "$(basename "$service").sarif" || true
          done
          if grep -q . flows.md; then gh pr comment "$PR" --body-file flows.md; fi
          exit $code
```

A pull request from a fork gets a token that cannot write comments.

### TypeScript projects

The two jobs above are for Go services. For a TypeScript project, change three
things:

- Use Node.js in place of Go: the image `node:22-bookworm`, or
  `actions/setup-node`.
- Install `pc-fe-ts` in place of `pc-fe`: see [Install](../README.md#install).
- Install the packages of the project before `diff`, without their scripts:
  `npm ci --ignore-scripts`.

Each `.sarif` file has only the new flows of one service, without requests to
other services. Give it to the code scanning of your platform, or keep it as a
file.

Start without `--fail-on`, and read the comments for some time. Then add only
the classes that you keep clean.

## What it does not see

- A new check. The flow is not gone: `scan` still shows it, with the mark
  `[checked]`.
- A new name of an HTTP handler of a Go service. The handler is the start of its
  flows, so all of them are gone and new. For TypeScript, the address of the
  handler counts: a new name or a new file changes nothing, a new address does.
- Which value of an HTTP request a check is for. The request is one start. When
  a change moves a check from one value to another one, and both go to the same
  end in the same function, the report shows no change.
- Another condition on the way, when the engine does not know it as a
  [check](how-it-works.md#checks).
- Flows with a guess. The report gives only the number of the new ones. Use
  `--guesses` to see them.
- All that [`scan` does not find](limitations.md#scan). A report without new
  flows is no proof that the change has none.
- When a scan reaches a limit, the report says so. The two sides can also end on
  different [levels](many-services.md#memory-and-time): then a difference can
  come from the limits and not from the change.

## Good to know

- The results of compared versions stay in `<results>/.at`, so the next run is
  faster. A version that nobody compares for 30 days is deleted. You can delete
  the folder at any time.
- `scan.json` and `routes.json.gz` have full paths of the machine of the scan.
  Think about this before you share a results folder.
- A new results folder has its own `.gitignore`, so git does not show it.
- Both versions are scanned at the same time only when the machine has enough
  memory.
