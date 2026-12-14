# Satria Notes

Self-hosted notes & personal diary with at-rest encryption, real-time sync across devices, and
an admin dashboard. Rust (axum) + PostgreSQL 17 + Valkey backend, React PWA frontend
(Tauri v2 for desktop/mobile).

> **Status: early development.** Only the service skeleton exists so far. See
> [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design being implemented.

## Development

```sh
cd backend
cargo test
cargo clippy --all-targets -- -D warnings
cargo run            # http://localhost:8080/healthz
```

## Contributing

`main` is protected: changes land through pull requests that pass CI and are approved by the
code owner.

## Releases & deployment

Versions follow `vX.Y.Z`. Publishing a GitHub Release builds
`ghcr.io/koropati/satria-notes:<tag>` and moves the `release` tag, which the production server
picks up automatically.
