# Architecture

Self-hosted notes & personal diary with **end-to-end encryption**. Rust (axum) backend, Vue 3 +
TypeScript PWA frontend (Tauri v2 later), PostgreSQL 17, Valkey (Redis protocol).

## Layers (single crate, `backend/src/`)

| Layer | Contains | May depend on |
|---|---|---|
| `domain/` | entities, value objects, `DomainError`, ports (repositories, `ClientKdf`, `BlobStore`, `Mailer`, `EventBus`, `SearchCache`, `LinkFetcher`, …) | nothing framework-specific |
| `application/` | use cases, DTOs, size/ownership/version rules on opaque ciphertext | `domain` |
| `infrastructure/` | sqlx repositories, Redis adapters, Argon2id, JWT, ALTCHA, mailer, SSRF-safe fetcher, filesystem blob store | `domain` |
| `presentation/` | axum routes/handlers, WebSocket hub, middleware (auth, RBAC, rate limit, security headers), problem+json errors | `application` |

Wiring happens once in `lib.rs::wire` with `Arc<dyn Trait>`.

## End-to-end encryption

The server never receives a password, a key that can read content, or plaintext. Everything
below is computed in the browser (`frontend/src/infrastructure/crypto.ts`).

```
master   = Argon2id(password, kdf_salt, m=64 MiB, t=3, p=1)            (Web Worker, hash-wasm)
auth     = HKDF-SHA256(master, info "satria-notes/v1/auth")          → sent instead of the password
kek      = HKDF-SHA256(master, info "satria-notes/v1/wrap")          → never leaves the device
user_key = random 64 bytes = enc (AES-256-GCM) ‖ idx (HMAC-SHA256)
wrapped_key          = AES-GCM(kek, user_key)                         ┐
recovery_wrapped_key = AES-GCM(HKDF(recovery_key, "…/recovery"), user_key) ├ stored on the server
key_check            = HMAC(idx, "satria-notes/v1/key-check")          ┘
```

- **Server side:** `password_hash = Argon2id(auth)`. A database dump still requires brute-forcing
  Argon2id twice, and even then yields only the auth key, not the content key.
- **Fields:** AES-256-GCM, random 96-bit IV, envelope `version(1) ‖ iv(12) ‖ ct+tag`,
  AAD `table:column:row_id` (the client chooses row ids, so ciphertext cannot be moved between
  rows or columns). Entry body = encrypted JSON `{format, text, items[], mood}`.
- **On the device:** after login the user key is imported as **non-extractable** CryptoKeys and
  kept in IndexedDB until logout ("stay unlocked"). A session without a cached key shows an unlock
  screen (password → re-derive → unwrap).
- **Recovery key:** 32 random bytes shown once (Crockford base32, `XXXX-XXXX-…`) after sign-up or
  first login. A password reset with it re-wraps the same user key; the server checks
  `key_check` before using the reset token, so a typo cannot orphan the notes. Without it the
  reset explicitly wipes all entries, labels and files and issues new keys.
- **Admin seed:** `ADMIN_*` accounts are created server-side with the same KDF
  (`infrastructure/client_kdf.rs`, shared test vector with the web client) and no keys; the
  browser generates the keys and shows the recovery key on first login.
- **What the server still sees (metadata):** account email/name, entry kind, diary dates,
  pin/archive/trash flags, colour, timestamps, sizes, label assignment, media dimensions/type,
  search-token equality (which entries share a word, not which word), and, transiently, URLs
  sent to the link-preview endpoint (fetched, returned, never stored or logged).
- **Rule:** no plaintext user content anywhere server-side: database, Redis, logs, disk.

### Blind index search

Client: NFKD → strip diacritics → lowercase → words; terms = word + 3..12-char prefixes (≤2048
per entry); token = `HMAC-SHA256(idx, "w:" + term)[..16]`. Queries send the tokens of their
words (prefix-truncated to 12); the server answers with an AND over its `(user_id, token)`
primary-key index and caches result ids in Redis under a per-user generation counter. Label
names use an exact token (`"x:"`) for case-insensitive uniqueness.

## Database (PostgreSQL 17)

```
users(id, email UNIQUE, name, password_hash, role, status, kdf_salt(16), kdf_m, kdf_t, kdf_p,
      wrapped_key, recovery_wrapped_key, key_check, created_at, updated_at, last_login_at)
entries(id (client), user_id → users CASCADE, kind note|diary, title_enc, body_enc, color, pinned,
        archived, trashed_at, entry_date (diary), version, created_at, updated_at)
labels(id (client), user_id, name_enc, name_bidx(16), UNIQUE(user_id, name_bidx))
entry_labels(entry_id, label_id)
media(id (client), user_id, entry_id, mime, size_bytes, width, height, storage_key, thumb_key, caption_enc)
search_tokens(user_id, token(16), entry_id, PRIMARY KEY(user_id, token, entry_id))
```

## Auth

- Argon2id over the client's auth key (m=64 MiB, t=3, p=1), ≤4 concurrent, dummy hash for
  unknown emails. `prelogin` returns KDF parameters; for unknown emails a stable salt derived
  from a server secret, so existence is not revealed.
- Access JWT (HS256, 10 min). Refresh token: opaque, HttpOnly/Secure/SameSite=Strict cookie, hashed
  in Redis, rotated on every use; reuse of a rotated token revokes the family. Native clients
  (`X-Client: native`) get it in the body.
- Suspend / role change / password reset revoke all sessions and reject older JWTs at once.
- CAPTCHA: ALTCHA v2 (PBKDF2/SHA-256), HMAC-signed, single use. Login, register, forgot.
- Forgot password: always 202; single-use token in Redis (30 min).
- Password change: the client proves the current password by unwrapping its key, re-wraps the
  same key for the new one, and gets a fresh session; every other session is revoked.
- Invitations: the admin creates an account with no usable password and no keys; the activation
  link (7 days, single use, also emailed) is a reset link, and the invitee's browser creates the
  keys ("setup" mode: `reset/info` returns no recovery data). Email changes need the password.
- Rate limits: auth 10/min/IP + 5/15 min/email, API 300/min/user, uploads 200/h, previews 60/h.

## API (`/api/v1`, errors as `application/problem+json`, binary fields base64)

```
GET  captcha
POST auth/prelogin {email} → kdf      auth/register {name,email,auth_key,kdf,keys,captcha}
POST auth/login {email,auth_key,captcha} → {access_token, user, wrapped_key}
POST auth/refresh|logout|forgot       auth/reset/info {token}   auth/reset {token,auth_key,kdf,
     wrapped_key+key_check | new_keys}
GET|PATCH me {name,email,current_auth_key?}   GET|POST me/keys   POST me/password → tokens
GET|PUT|DELETE me/avatar (encrypted bytes, ≤512 KB, AAD `users:avatar:{user_id}`)
GET  entries?kind=&view=active|archived|trash&label=&cursor=&limit=     GET entries/diary?from=&to=
POST entries {id,kind,title_enc,body_enc,tokens,…}   GET|PATCH|DELETE entries/{id}
     (content PATCH = title_enc+body_enc+tokens+version, 409 on conflict; metadata needs no version)
POST entries/{id}/restore   DELETE entries/{id}/purge   POST entries/trash/empty
GET|POST labels {id,name_enc,name_bidx}   PATCH|DELETE labels/{id}   PUT entries/{id}/labels
POST search {tokens,kind}       (entries: view=reminders; reminder_at on create/PATCH, null clears)
GET  push/key   POST|DELETE push/subscriptions (PushSubscription JSON / {endpoint})
POST media (multipart id, entry_id, mime, width, height, original, thumb, caption_enc)
GET  media/{id}/original|thumb (ciphertext, owner only)   PATCH|DELETE media/{id}
GET  entries/{id}/media      POST link-preview {url} → {title, description, site_name, image, icon}
POST ws/ticket   GET /ws?ticket=
GET  admin/users   POST admin/users/invite {name,email,role} → {user, activation_link}
PATCH|DELETE admin/users/{id}   POST admin/users/{id}/reset-password   GET admin/metrics
GET  /healthz   /readyz
```

- **Media:** the client makes the thumbnail and encrypts original, thumbnail and caption
  (AAD `media:original|thumb|caption:{id}`); the server stores opaque blobs (filesystem;
  S3-ready trait), caps sizes, refuses to overwrite an existing id, and serves ciphertext only to
  the owner. GC (startup + every 6 h) removes files left by entry/account deletion.
- **Reminders:** `reminder_at` is plaintext metadata (the server must know when). Every 30 s
  each instance claims due rows (`FOR UPDATE SKIP LOCKED`, so a reminder fires once), publishes
  `reminder.fired` and sends Web Push (RFC 8291 aes128gcm + RFC 8292 VAPID; key derived from the
  server secret) to the owner's devices. The payload holds the *encrypted* title; the service
  worker (`public/push-sw.js`) opens it with the device key from IndexedDB, so push services see
  no content. Subscriptions are accepted only for the browsers' push service hosts (no SSRF);
  404/410 answers delete them. Changing the time re-arms; other edits do not.
- **Link previews:** stateless. Only http(s) on 80/443; IP literals and every DNS answer must be
  public (loopback, RFC 1918, link-local/metadata, CGNAT, ULA, 6to4, mapped IPv4 refused); the
  connection goes only to vetted addresses; ≤3 redirects, each re-checked; no proxy; 8 s, 1 MB
  page / 2 MB image. Errors never contain the URL. The client encrypts what it keeps.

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
  | `trash.emptied` | `{ids}` |
  | `labels.changed` | — (refetch labels) |

  Patches never contain titles, bodies, label names or ciphertext: when `content_changed` is true
  the client refetches (and decrypts) the entry. A tab ignores events whose `origin` equals the `X-Client-Id` it sends.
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
