# Architecture

Self-hosted notes & personal diary. Rust (axum) backend, React + TypeScript PWA frontend
(packaged with Tauri v2 for desktop/mobile), PostgreSQL 17, Valkey (Redis protocol).

## Layers (single crate, `backend/src/`)

| Layer | Contains | May depend on |
|---|---|---|
| `domain/` | entities, value objects, `DomainError`, traits (repositories, `Cipher`, `BlindIndexer`, `BlobStore`, `Mailer`, `EventBus`, `Cache`, `LinkFetcher`) | nothing framework-specific |
| `application/` | use cases, DTOs, encrypt/decrypt boundary | `domain` |
| `infrastructure/` | sqlx repositories, Redis adapters, crypto, mailer (lettre), SSRF-safe link fetcher, media processing, filesystem blob store | `domain` |
| `presentation/` | axum routes/handlers, WebSocket hub, middleware (auth, RBAC, rate limit, security headers), problem+json errors | `application` |

Wiring happens once in `main.rs` with `Arc<dyn Trait>`.

## Database (PostgreSQL 17)

Every `*_enc` column is `BYTEA` = `ver(1) ‖ nonce(24) ‖ ciphertext ‖ tag(16)`.

```
users(id, email CITEXT UNIQUE, name, password_hash, role admin|user, status active|suspended,
      key_salt BYTEA(32), created_at, updated_at, last_login_at)
entries(id UUIDv7, user_id → users CASCADE, kind note|diary, title_enc, body_enc,
        color, pinned, archived, trashed_at, entry_date DATE (diary), version INT, created_at, updated_at)
  -- body = encrypted JSON {format: text|markdown|checklist, text?, items?[{id,text,checked}], mood?}
labels(id, user_id, name_enc, name_bidx BYTEA(16), UNIQUE(user_id, name_bidx))
entry_labels(entry_id, label_id)
media(id, user_id, entry_id, mime, size_bytes, width, height, storage_key, thumb_key, caption_enc)
link_previews(id, entry_id, url_enc, meta_enc, image_media_id, favicon_media_id, status)
search_tokens(user_id, token BYTEA(16), entry_id, PRIMARY KEY(user_id, token, entry_id))
```

Checklists live inside the encrypted body (an encrypted blob cannot be queried as JSONB).

## Encryption

- `ENCRYPTION_MASTER_KEY` (32 bytes, base64) + per-user random `key_salt`:
  - `enc_key = HKDF-SHA256(salt, master, "notes/v1/enc")`
  - `idx_key = HKDF-SHA256(salt, master, "notes/v1/bidx")`
- XChaCha20-Poly1305, random 192-bit nonce per field, AAD = `table:column:row_id`.
- Keys are not derived from the password, so password reset never loses data.
- Media files on disk are encrypted with the same per-user key.
- Scope: protects DB dumps, backups and disk. It is **not** end-to-end encryption: whoever
  controls the server and its `.env` can decrypt. No API exposes one user's content to another,
  admins included.
- Rule: no plaintext user content in Redis (cache, pub/sub, sessions).

### Blind index search

NFKC → lowercase → strip diacritics → words; tokens = word + edge prefixes (3..=12 chars);
stored as `HMAC-SHA256(idx_key, token)[..16]`. Query = AND across tokens via
`GROUP BY entry_id HAVING count(DISTINCT token) = n`. Result IDs cached in Redis under a
per-user generation counter bumped on every write. Leaks token frequency within one user's data.

## Auth

- Argon2id m=64 MiB, t=3, p=1, behind a semaphore (4 concurrent hashes).
- Access JWT (HS256, 10 min). Refresh token: opaque 256-bit, HttpOnly/Secure/SameSite=Strict
  cookie, stored hashed in Redis, rotated on every use; reuse of a rotated token revokes the family.
  Native (Tauri) clients send `X-Client: native` and receive it in the body instead.
- Suspend / role change / password reset set `authz:{uid}:min_iat` → older JWTs rejected at once.
- CAPTCHA: ALTCHA v2 protocol (widget `altcha` 3.x, PBKDF2/SHA-256), HMAC-signed challenge with
  expiry, replay blocked with `SET NX EX`. Login, register, forgot-password.
- Forgot password: always 202; token hashed in Redis (30 min, single active token per user).
- Rate limits (Redis fixed window): auth 10/min/IP + 5/15 min/email, API 300/min/user.
- Admin seeding from `ADMIN_NAME`/`ADMIN_EMAIL`/`ADMIN_PASSWORD`, idempotent, at startup and via
  `notes-server seed-admin`. An admin cannot demote/suspend/delete themselves or the last admin.

## API (`/api/v1`, errors as `application/problem+json`)

```
POST auth/register|login|refresh|logout|forgot|reset    GET captcha    GET|PATCH me
GET  entries?kind=&view=active|archived|trash&label=&cursor=&limit=
GET  entries/diary?from=&to=
POST entries   GET|PATCH|DELETE entries/{id}            (PATCH carries `version`, 409 on conflict)
POST entries/{id}/restore   DELETE entries/{id}/purge   POST entries/trash/empty
POST entries/{id}/checklist/{item_id}/toggle
GET|POST labels   PATCH|DELETE labels/{id}   PUT entries/{id}/labels
POST media   GET media/{id}[/thumb]?sig&exp   PATCH|DELETE media/{id}
POST entries/{id}/links {url} → 202
GET  search?q=&kind=
POST ws/ticket   GET /ws?ticket=
GET  admin/users?q=&role=&status=&cursor=   PATCH|DELETE admin/users/{id}
POST admin/users/{id}/reset-password        GET admin/metrics
     (admins cannot target themselves; role/status changes and deletion revoke the target's
      sessions at once; the last active admin is protected with row locks, race-safe)
GET  /healthz   /readyz
```

- Media: `POST /media` (multipart `entry_id`, `file`, `caption`, ≤15 MB). Content is identified by
  magic bytes (JPEG/PNG/WebP/GIF only), decoded under `image::Limits` (≤12 000 px per side,
  ≤256 MiB), and a 480 px **lossless** WebP thumbnail is rendered (re-encoding strips EXIF/GPS;
  lossy WebP would need the C libwebp). Original and thumbnail are encrypted with the owner's key
  (AAD `media:original|thumb:{id}`) before reaching the `BlobStore` (filesystem; S3-ready trait).
  `<img>` access uses HMAC-signed URLs bound to id + variant, expiring 1–2 h (hour-aligned so the
  browser cache works), served with `nosniff`, `sandbox` CSP and `no-referrer`.
- Cleanup: deleting media removes row then files; entry/user deletion cascades rows, and a GC
  (startup + every 6 h) deletes files with no row and preview images no card uses (1 h grace).
- Link previews: `POST /entries/{id}/links` → 202 `pending`, fetched in the background, then a
  `link.ready` event. Only http(s) on 80/443; IP literals and every DNS answer must be public
  (loopback, RFC 1918, link-local/metadata, CGNAT, ULA, 6to4, mapped IPv4… are refused) and the
  connection goes only to vetted addresses; ≤3 redirects, each re-checked; no proxy; 8 s, 1 MB
  page / 5 MB image. og:image and favicon are stored as encrypted media and served through signed
  URLs, so clients never contact third-party hosts.

## WebSocket

- `POST /api/v1/ws/ticket` (Bearer) → single-use ticket valid 30 s → `GET /ws?ticket=…`.
  The JWT never appears in a URL.
- Client → server: `{"type":"ping"}` only; all writes go through REST.
- Server → client: `hello`, `pong`, `resync` (events may have been missed: refetch), and events
  `{"type","id","version","origin","patch"}`:

  | type | patch |
  |---|---|
  | `entry.created` | `{kind}` |
  | `entry.updated` | `{pinned, archived, color, entry_date, content_changed}` or `{label_ids}` |
  | `entry.trashed` / `entry.restored` / `entry.purged` | — |
  | `checklist.toggled` | `{item_id, checked}` |
  | `trash.emptied` | `{ids}` |
  | `labels.changed` | — (refetch labels) |

  Patches never contain titles, bodies or label names: when `content_changed` is true the client
  refetches the entry. A tab ignores events whose `origin` equals the `X-Client-Id` it sends.
- Each instance: one `PSUBSCRIBE {prefix}events:*`, fan-out to local per-user `broadcast`
  channels (64-event buffer; a slower socket gets `resync`). Redis reconnects trigger `resync`.
- Every 30 s the server pings and closes sockets whose sessions were revoked after they opened.

## Frontend (`frontend/`)

Vue 3 + Vite + TypeScript + Tailwind, installable PWA (app shell cached; notes never cached by
the service worker). Same Clean Architecture split as the backend:

| Layer | Contains |
|---|---|
| `domain/` | API types, feed membership/order, checklist & format rules (pure, unit-tested) |
| `application/` | ports (`AuthGateway`, `EntryRepository`, `LabelRepository`, `RealtimeChannel`, …), DI container, Pinia stores as use cases |
| `infrastructure/` | `HttpClient` (access token in memory, refresh cookie, single-flight refresh serialized across tabs with Web Locks), REST adapters, WebSocket channel (ticket, backoff, resync) |
| `presentation/` | router + guards, shell (sidebar / mobile bottom nav), views, components |

- Entries live in one normalized map; every feed is a filter + sort of it, so optimistic edits
  and realtime events update all views at once. Failed writes roll back; a 409 on a content edit
  re-applies the edit on the latest version and tells the user.
- Served by the backend from `STATIC_DIR` with SPA fallback, strict CSP (`script-src 'self'`),
  immutable caching for hashed assets, br/gzip.

## Deployment

Release published → GitHub Actions builds `ghcr.io/koropati/satria-notes:<tag>` and moves the
`release` tag → home server's `podman-auto-update` (every 2 min) pulls it and restarts; the unit
uses `Notify=healthy`, so an unhealthy new image is rolled back automatically.
Installer: `home-server/notes/notes-install.sh`.
