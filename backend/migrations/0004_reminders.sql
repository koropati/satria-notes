-- Reminders. The time is plaintext metadata (the server must know when to notify); the note
-- itself stays end-to-end encrypted. `reminder_fired_at` marks a sent notification.
ALTER TABLE entries
    ADD COLUMN reminder_at       TIMESTAMPTZ,
    ADD COLUMN reminder_fired_at TIMESTAMPTZ;
CREATE INDEX entries_reminder_due_idx ON entries (reminder_at)
    WHERE reminder_at IS NOT NULL AND reminder_fired_at IS NULL AND trashed_at IS NULL;
CREATE INDEX entries_reminders_idx ON entries (user_id, reminder_at)
    WHERE reminder_at IS NOT NULL AND trashed_at IS NULL;

-- Web Push subscriptions (one per browser/device). Keys are the browser's public ECDH key and
-- auth secret, used to encrypt each push for that browser only.
CREATE TABLE push_subscriptions (
    endpoint   TEXT PRIMARY KEY CHECK (length(endpoint) <= 1024),
    user_id    UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    p256dh     BYTEA NOT NULL CHECK (length(p256dh) = 65),
    auth       BYTEA NOT NULL CHECK (length(auth) = 16),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX push_subscriptions_user_idx ON push_subscriptions (user_id, created_at);
