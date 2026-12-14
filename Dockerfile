# syntax=docker/dockerfile:1
# Multi-stage build: cargo-chef caches dependency compilation separately from app code.
FROM docker.io/lukemathwalker/cargo-chef:0.1.78-rust-slim-trixie AS chef
WORKDIR /app

FROM chef AS planner
COPY backend/ .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --locked --recipe-path recipe.json
COPY backend/ .
RUN cargo build --release --locked --bin notes-server

FROM docker.io/library/debian:trixie-slim AS runtime
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tini \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home-dir /app --shell /usr/sbin/nologin notes \
 && install -d -o notes -g notes /app /data
COPY --from=builder /app/target/release/notes-server /usr/local/bin/notes-server
USER notes
WORKDIR /app
ENV PORT=8080
EXPOSE 8080
VOLUME ["/data"]
HEALTHCHECK --interval=15s --timeout=3s --start-period=20s --retries=3 CMD ["notes-server", "healthcheck"]
ENTRYPOINT ["tini", "--", "notes-server"]
