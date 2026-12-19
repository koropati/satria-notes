# Satria Notes

Self-hosted notes & personal diary with **end-to-end encryption** (the server cannot read your
notes), real-time sync across devices, and an admin dashboard. Rust (axum) + PostgreSQL 17 + Valkey backend, Vue 3 PWA frontend
(Tauri v2 for desktop/mobile).

> **Status: early development.** Done so far: schema/migrations, field encryption, blind-index
> search, authentication (register/login, refresh rotation, CAPTCHA, password reset, admin
> seeding, rate limits, RBAC), and the notes/diary API (encrypted CRUD, checklists, labels,
> archive/trash, keyset pagination, encrypted search), real-time sync over WebSocket + Redis
> Pub/Sub, encrypted photo uploads + SSRF-safe link previews, the admin API, and the Vue PWA for notes
> (auth, grid/list, checklists, Markdown, labels, archive/trash, Ctrl/⌘+K search, live sync).
> Next: diary timeline/calendar, media & link cards in the editor, admin UI, Tauri.
> See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the full design.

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

### Frontend (Vue 3 + Vite + TypeScript + Tailwind, PWA)

```sh
cd frontend
npm ci
npm run dev        # http://localhost:5173, proxies /api and /ws to the backend on :8080
npm test           # vitest: domain rules, HTTP client, stores
npm run typecheck
npm run build      # dist/ — served by the backend when STATIC_DIR points at it
```

Layers mirror the backend: `domain/` (pure types and rules), `application/` (ports + Pinia
stores = use cases), `infrastructure/` (HTTP, WebSocket, storage adapters), `presentation/`
(router, views, components). `main.ts` is the only place adapters are chosen.

Notes are encrypted in the browser before upload. At sign-up (and an admin's first login) the app
shows a **recovery key** once: it is the only way to keep your notes after a forgotten password.

On iPhone/iPad, open the site in Safari → Share → **Add to Home Screen** to install it as an app
(no App Store needed). Android/desktop Chrome offers **Install** directly.

## Contributing

`main` is protected: changes land through pull requests that pass CI and are approved by the
code owner.

## Releases & deployment

Versions follow `vX.Y.Z`. Publishing a GitHub Release builds
`ghcr.io/koropati/satria-notes:<tag>` and moves the `release` tag, which the production server
picks up automatically.
