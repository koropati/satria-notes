-- Every *_enc column holds application-level XChaCha20-Poly1305 ciphertext:
-- version(1) || nonce(24) || ciphertext || tag(16). Plaintext user content never reaches the DB.

CREATE TYPE user_role AS ENUM ('admin', 'user');
CREATE TYPE user_status AS ENUM ('active', 'suspended');
CREATE TYPE entry_kind AS ENUM ('note', 'diary');

CREATE TABLE users (
    id            UUID PRIMARY KEY,
    email         TEXT NOT NULL UNIQUE CHECK (email = lower(email) AND length(email) <= 254),
    name          TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    password_hash TEXT NOT NULL,
    role          user_role NOT NULL DEFAULT 'user',
    status        user_status NOT NULL DEFAULT 'active',
    key_salt      BYTEA NOT NULL CHECK (length(key_salt) = 32),
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_login_at TIMESTAMPTZ
);
CREATE INDEX users_created_idx ON users (created_at DESC, id DESC);

CREATE TABLE entries (
    id         UUID PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind       entry_kind NOT NULL,
    title_enc  BYTEA NOT NULL,
    -- encrypted JSON: {format: text|markdown|checklist, text?, items?[{id,text,checked}], mood?}
    body_enc   BYTEA NOT NULL,
    color      TEXT CHECK (color ~ '^[a-z]{1,16}$'),
    pinned     BOOLEAN NOT NULL DEFAULT false,
    archived   BOOLEAN NOT NULL DEFAULT false,
    trashed_at TIMESTAMPTZ,
    entry_date DATE,
    version    INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((kind = 'diary') = (entry_date IS NOT NULL))
);
-- Keyset pagination for the main grid/list views.
CREATE INDEX entries_feed_idx ON entries (user_id, kind, archived, pinned DESC, updated_at DESC, id DESC)
    WHERE trashed_at IS NULL;
CREATE INDEX entries_trash_idx ON entries (user_id, trashed_at DESC) WHERE trashed_at IS NOT NULL;
CREATE INDEX entries_diary_idx ON entries (user_id, entry_date DESC, id DESC) WHERE kind = 'diary';

CREATE TABLE labels (
    id         UUID PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name_enc   BYTEA NOT NULL,
    name_bidx  BYTEA NOT NULL CHECK (length(name_bidx) = 16),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, name_bidx)
);

CREATE TABLE entry_labels (
    entry_id UUID NOT NULL REFERENCES entries (id) ON DELETE CASCADE,
    label_id UUID NOT NULL REFERENCES labels (id) ON DELETE CASCADE,
    PRIMARY KEY (entry_id, label_id)
);
CREATE INDEX entry_labels_label_idx ON entry_labels (label_id);

CREATE TABLE media (
    id          UUID PRIMARY KEY,
    user_id     UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    entry_id    UUID REFERENCES entries (id) ON DELETE CASCADE,
    mime        TEXT NOT NULL,
    size_bytes  BIGINT NOT NULL CHECK (size_bytes >= 0),
    width       INTEGER,
    height      INTEGER,
    storage_key TEXT NOT NULL,
    thumb_key   TEXT,
    caption_enc BYTEA,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX media_entry_idx ON media (entry_id);
CREATE INDEX media_user_idx ON media (user_id);

CREATE TABLE link_previews (
    id               UUID PRIMARY KEY,
    entry_id         UUID NOT NULL REFERENCES entries (id) ON DELETE CASCADE,
    url_enc          BYTEA NOT NULL,
    meta_enc         BYTEA,
    image_media_id   UUID REFERENCES media (id) ON DELETE SET NULL,
    favicon_media_id UUID REFERENCES media (id) ON DELETE SET NULL,
    status           TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'ready', 'failed')),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX link_previews_entry_idx ON link_previews (entry_id);
CREATE INDEX link_previews_image_idx ON link_previews (image_media_id);
CREATE INDEX link_previews_favicon_idx ON link_previews (favicon_media_id);

-- Blind index: HMAC-SHA256(per-user key, normalized token)[..16]. Lookup = PK prefix scan.
CREATE TABLE search_tokens (
    user_id  UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    token    BYTEA NOT NULL,
    entry_id UUID NOT NULL REFERENCES entries (id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, token, entry_id)
);
CREATE INDEX search_tokens_entry_idx ON search_tokens (entry_id);
