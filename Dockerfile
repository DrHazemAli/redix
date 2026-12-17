# syntax=docker/dockerfile:1.7

FROM rust:1.90-bookworm AS builder

WORKDIR /src

RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN cargo build --release --locked --bin rr-node

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libgcc-s1 redis-tools \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 redix \
    && useradd --system --uid 10001 --gid redix --home-dir /data --shell /usr/sbin/nologin redix \
    && mkdir -p /data \
    && chown redix:redix /data

COPY --from=builder /src/target/release/rr-node /usr/local/bin/rr-node

USER redix
WORKDIR /data

VOLUME ["/data"]
EXPOSE 6380 16379

ENTRYPOINT ["/usr/local/bin/rr-node"]
CMD ["--port", "6380", "--bind", "0.0.0.0", "--dir", "/data", "--shards", "4", "--journal", "/data/data.rrj"]
