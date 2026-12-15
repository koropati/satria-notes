# Satria Notes

Self-hosted notes & personal diary with at-rest encryption, real-time sync across devices, and
an admin dashboard. Rust (axum) + PostgreSQL 17 + Valkey backend, React PWA frontend
(Tauri v2 for desktop/mobile).

> **Status: early development.** Done so far: schema/migrations, field encryption, blind-index
> search, authentication (register/login, refresh rotation, CAPTCHA, password reset, admin
> seeding, rate limits, RBAC), and the notes/diary API (encrypted CRUD, checklists, labels,
> archive/trash, keyset pagination, encrypted search), real-time sync over WebSocket + Redis
> Pub/Sub, encrypted photo uploads + SSRF-safe link previews, and the admin API (user management +
> metrics). Next: the React/Tauri frontend. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the full design.

## Running with Podman or Docker

```sh
cp .env.example .env       # fill in the secrets (commands are in the comments)
podman compose up -d       # or: docker compose up -d
podman compose --profile dev up -d   # adds Mailpit at http://localhost:8025
```

The app listens on `http://127.0.0.1:8080` (`/healthz`, `/readyz`). Migrations run at startup, and
the `ADMIN_*` account from `.env` is created if it does not exist (`notes-server seed-admin` does only
that and exits).

## Development & tests

Postgres and Valkey from compose are published on `127.0.0.1:55432` / `:56379`; uncomment
`DATABASE_URL` / `REDIS_URL` in `.env` to run the backend on the host.

```sh
podman compose up -d postgres valkey
cd backend
export DATABASE_URL=postgres://notes:<POSTGRES_PASSWORD>@127.0.0.1:55432/notes
export REDIS_URL=redis://:<VALKEY_PASSWORD>@127.0.0.1:56379/0
cargo test                                  # unit + integration (one throwaway DB per test)
cargo test --lib                            # unit tests only, no database needed
cargo test -- --ignored --nocapture         # search latency check + real link preview (needs internet)
cargo clippy --all-targets -- -D warnings
cargo run
```

## Contributing

`main` is protected: changes land through pull requests that pass CI and are approved by the
code owner.

## Releases & deployment

Versions follow `vX.Y.Z`. Publishing a GitHub Release builds
`ghcr.io/koropati/satria-notes:<tag>` and moves the `release` tag, which the production server
picks up automatically.
