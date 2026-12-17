# syntax=docker/dockerfile:1
# Multi-stage build: the Vue SPA is built with Node, the API with cargo-chef (dependency layer
# cached separately from app code); the runtime image holds only the binary + static files.
FROM docker.io/library/node:24-alpine AS web
WORKDIR /web
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY frontend/ .
RUN npm run build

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
COPY --from=web /web/dist /app/static
USER notes
WORKDIR /app
ENV PORT=8080 STATIC_DIR=/app/static MEDIA_DIR=/data
EXPOSE 8080
VOLUME ["/data"]
HEALTHCHECK --interval=15s --timeout=3s --start-period=20s --retries=3 CMD ["notes-server", "healthcheck"]
ENTRYPOINT ["tini", "--", "notes-server"]
