# Two images.
#
# The default one is small and has only panopticode. It runs `taint` on facts that a frontend wrote before:
#
#   docker build -t panopticode .
#   docker run --rm -v "$PWD/cgf:/cgf" panopticode \
#     taint --cgf /cgf/webapp --cgf /cgf/federation --cgf /cgf/backend --catalog /etc/panopticode/catalog.example.toml
#
# The image `scan` also has the Go frontend, Go and git, so that it can read Go code:
#
#   docker build --target scan -t panopticode-scan .
#   docker run --rm -v "$PWD:/work" panopticode-scan scan ./orders ./billing --results /tmp/results

# --- build ------------------------------------------------------------------
FROM rust:1.98-bookworm AS build
WORKDIR /src

# protoc is a build dependency: build.rs compiles proto/*.proto with prost.
RUN apt-get update \
 && apt-get install -y --no-install-recommends protobuf-compiler \
 && rm -rf /var/lib/apt/lists/*

# Cache the dependency build across source edits.
COPY core/Cargo.toml core/Cargo.lock ./core/
COPY flow/Cargo.toml ./flow/
RUN mkdir -p core/src flow/src && echo 'fn main() {}' | tee core/src/main.rs > flow/src/main.rs && touch flow/src/lib.rs \
 && cargo build --release --manifest-path core/Cargo.toml \
 && rm -rf core/src flow/src

COPY proto ./proto
# core/src/catalog.rs embeds it with include_str!
COPY catalog.example.toml ./catalog.example.toml
# core/build.rs puts the rules into the program
COPY rules ./rules
COPY flow ./flow
COPY core ./core
# touch, so that cargo does not take the empty files of the step before for the real ones
RUN touch core/src/main.rs flow/src/lib.rs flow/src/main.rs && cargo build --release --manifest-path core/Cargo.toml

# --- panopticode, the Go frontend and Go --------------------------------------
FROM golang:1.27-bookworm AS scan
ARG FRONTEND=v1.0.0
RUN go install github.com/panoptiorg/panoptife-go/cmd/pc-fe@${FRONTEND} \
 && mv "$(go env GOPATH)/bin/pc-fe" /usr/local/bin/ \
 && go clean -cache -modcache \
 && useradd --create-home --uid 10001 panopticode \
 # the mounted repository belongs to another user, and git would refuse to read its commit
 && git config --system --add safe.directory '*'
COPY --from=build /src/core/target/release/panopticode /usr/local/bin/panopticode
COPY LICENSE rules/LICENSE-codeql /usr/share/doc/panopticode/
USER panopticode
ENV GOPATH=/home/panopticode/go
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/panopticode"]
CMD ["--help"]

# --- panopticode alone: the last image is the default one ---------------------
FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --create-home --uid 10001 panopticode

COPY --from=build /src/core/target/release/panopticode /usr/local/bin/panopticode
COPY catalog.example.toml /etc/panopticode/catalog.example.toml
COPY proto /usr/share/panopticode/proto
COPY LICENSE rules/LICENSE-codeql /usr/share/doc/panopticode/

USER panopticode
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/panopticode"]
CMD ["--help"]
