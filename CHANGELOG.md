# Changelog

## [1.1.0](https://github.com/panoptiorg/panopticode/compare/v1.0.0...v1.1.0) (2027-01-01)


### Features

* scan --join-later, and a fast join of many services ([#20](https://github.com/panoptiorg/panopticode/issues/20)) ([2ea64da](https://github.com/panoptiorg/panopticode/commit/2ea64da1e0d92fde36cd290e9e932aabb275a3e5))


### Performance Improvements

* a faster answer about the borders between services ([#23](https://github.com/panoptiorg/panopticode/issues/23)) ([ea53abc](https://github.com/panoptiorg/panopticode/commit/ea53abc6e6c24c8d5faa5ad79120da105488c202))
* a limit for the real work of functions that call each other ([#22](https://github.com/panoptiorg/panopticode/issues/22)) ([c0497e0](https://github.com/panoptiorg/panopticode/commit/c0497e03113e0ab54498da2edc80b9c5cf8ba0e5))

## [1.0.0](https://github.com/panoptiorg/panopticode/compare/v0.5.0...v1.0.0) (2026-12-27)


### ⚠ BREAKING CHANGES

* the Linux programs are static now. Their files end in `-unknown-linux-musl.tar.gz` and not in `-unknown-linux-gnu.tar.gz`. See [docs/upgrade.md](https://github.com/panoptiorg/panopticode/blob/main/docs/upgrade.md).

### Features

* **ask:** answer questions about the routes of one or more services ([b7bbb75](https://github.com/panoptiorg/panopticode/commit/b7bbb7572c1d9fecafa70eabf826182bf5049cb7))
* **diff:** show the data flows that a change adds, removes or moves, and the flows that lost a check ([b7bbb75](https://github.com/panoptiorg/panopticode/commit/b7bbb7572c1d9fecafa70eabf826182bf5049cb7))
* **docker:** an image for CI with the engine, the Go frontend, Go and git ([b7bbb75](https://github.com/panoptiorg/panopticode/commit/b7bbb7572c1d9fecafa70eabf826182bf5049cb7))
* **links:** join services at gRPC, HTTP, GraphQL and Kafka, also when separate jobs scanned them ([b7bbb75](https://github.com/panoptiorg/panopticode/commit/b7bbb7572c1d9fecafa70eabf826182bf5049cb7))
* **rules:** built-in rules for popular open-source libraries, and TOML files for your own libraries ([b7bbb75](https://github.com/panoptiorg/panopticode/commit/b7bbb7572c1d9fecafa70eabf826182bf5049cb7))
* scan Go, TypeScript and JavaScript services, join them, and compare two versions ([b7bbb75](https://github.com/panoptiorg/panopticode/commit/b7bbb7572c1d9fecafa70eabf826182bf5049cb7))
* **scan:** show where the data of each API method, HTTP handler and message goes, with a file and a line for every step ([b7bbb75](https://github.com/panoptiorg/panopticode/commit/b7bbb7572c1d9fecafa70eabf826182bf5049cb7))

## [0.5.0](https://github.com/panoptiorg/panopticode/compare/v0.4.3...v0.5.0) (2026-11-06)


### Features

* run summaries and chains in parallel with deterministic output ([#16](https://github.com/panoptiorg/panopticode/issues/16)) ([6db24a3](https://github.com/panoptiorg/panopticode/commit/6db24a3b01267da5c5cd34d6e8e4d4e85f3323c8))

## [0.4.3](https://github.com/panoptiorg/panopticode/compare/v0.4.2...v0.4.3) (2026-11-05)


### Bug Fixes

* keep same-class sinks below one call site distinct ([#14](https://github.com/panoptiorg/panopticode/issues/14)) ([a226397](https://github.com/panoptiorg/panopticode/commit/a226397f11867a892da81ebd823cecf6bf8af6b3))

## [0.4.2](https://github.com/panoptiorg/panopticode/compare/v0.4.1...v0.4.2) (2026-10-24)


### Bug Fixes

* run the compose fixpoint in the summary debug command ([#12](https://github.com/panoptiorg/panopticode/issues/12)) ([246d35b](https://github.com/panoptiorg/panopticode/commit/246d35b6dd35695111bd217777f209090a0d6cd8))

## [0.4.1](https://github.com/panoptiorg/panopticode/compare/v0.4.0...v0.4.1) (2026-10-24)


### Bug Fixes

* match MR impact by function identity, not by fqn ([#10](https://github.com/panoptiorg/panopticode/issues/10)) ([4a4652c](https://github.com/panoptiorg/panopticode/commit/4a4652c07567428ad2a33cbbffe902f17ad5315c))

## [0.4.0](https://github.com/panoptiorg/panopticode/compare/v0.3.0...v0.4.0) (2026-10-24)


### Features

* persist entry endpoints; fix invokes per repo; impact --fe-arg ([#8](https://github.com/panoptiorg/panopticode/issues/8)) ([8d7e764](https://github.com/panoptiorg/panopticode/commit/8d7e76403127da1ef3488f5ab9f2b545172f4a3f))

## [0.3.0](https://github.com/panoptiorg/panopticode/compare/v0.2.0...v0.3.0) (2026-10-18)


### Features

* --fail-on &lt;class,...|any&gt; exits 3 when a finding matches ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))
* hops carry col; the source hop carries the source function's location ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))
* inert-rule warnings collapse into one line; --verbose lists them ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))
* optional [severity] catalog table sets the SARIF level per sink class ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))
* route.fingerprint, a route id without line numbers, for baselines across commits ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))
* taint --format text|sarif; SARIF 2.1.0 with each route as a code flow ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))
* the example catalog is built into the binary; --catalog is optional ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))


### Bug Fixes

* a --cgf directory with no .pb files is an error instead of zero findings ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))
* default leaf for each call target without a summary; CallSite.target_fqns ([#7](https://github.com/panoptiorg/panopticode/issues/7)) ([edde625](https://github.com/panoptiorg/panopticode/commit/edde625e6efb20d497922a57d70c2d51f80d487c))
* extract and impact name a missing pc-fe ([5fed8da](https://github.com/panoptiorg/panopticode/commit/5fed8dadade8c113dc2424cec1c7b9f803222551))

## [0.2.0](https://github.com/panoptiorg/panopticode/compare/v0.1.0...v0.2.0) (2026-10-08)


### Features

* link HTTP client calls to routes; source write-back ports and sink argument filters ([#3](https://github.com/panoptiorg/panopticode/issues/3)) ([d506f3f](https://github.com/panoptiorg/panopticode/commit/d506f3f6e44e8b4a506199e080649c9645c3d1ee))

## 0.1.0 (2026-10-04)


### Features

* initial release ([d0fd50d](https://github.com/panoptiorg/panopticode/commit/d0fd50dc1476a25b99b0a7b27a1bf0a87182b61d))
