-- End-to-end encryption: the server never sees passwords, content keys or plaintext.
--
-- Client: master = Argon2id(password, kdf_salt, kdf_m KiB, kdf_t, kdf_p)
--         auth   = HKDF-SHA256(master, info "satria-notes/v1/auth")   → sent instead of password
--         kek    = HKDF-SHA256(master, info "satria-notes/v1/wrap")   → never leaves the device
-- Server: password_hash = Argon2id(auth)
--         wrapped_key          = AES-256-GCM(kek, user_key)            user_key = enc(32) ‖ idx(32)
--         recovery_wrapped_key = AES-256-GCM(HKDF(recovery_key), user_key)
--         key_check            = HMAC-SHA256(idx, "satria-notes/v1/key-check") — proves possession
--                                of the same user_key when a password is reset with the recovery key
-- Accounts created server-side (admin seed) have no keys yet; the client sets them on first login.
-- No release ever ran 0001 alone, so there is nothing to convert. Refuse rather than guess
-- if a database somehow has accounts: their content was encrypted with the old server key.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM users) THEN
        RAISE EXCEPTION 'E2EE migration needs an empty database (found existing users)';
    END IF;
END $$;

ALTER TABLE users
    DROP COLUMN key_salt,
    ADD COLUMN kdf_salt BYTEA NOT NULL CHECK (length(kdf_salt) = 16),
    ADD COLUMN kdf_m INTEGER NOT NULL DEFAULT 65536 CHECK (kdf_m BETWEEN 19456 AND 1048576),
    ADD COLUMN kdf_t INTEGER NOT NULL DEFAULT 3 CHECK (kdf_t BETWEEN 1 AND 10),
    ADD COLUMN kdf_p INTEGER NOT NULL DEFAULT 1 CHECK (kdf_p BETWEEN 1 AND 4),
    ADD COLUMN wrapped_key BYTEA,
    ADD COLUMN recovery_wrapped_key BYTEA,
    ADD COLUMN key_check BYTEA;
ALTER TABLE users ADD CONSTRAINT users_keys_complete
    CHECK ((wrapped_key IS NULL) = (recovery_wrapped_key IS NULL) AND (wrapped_key IS NULL) = (key_check IS NULL));

-- Link cards now live inside the encrypted entry body; the server keeps no URL at all.
DROP TABLE link_previews;

-- Thumbnails are produced and encrypted on the client; dimensions are client-reported metadata.
ALTER TABLE media ALTER COLUMN thumb_key SET NOT NULL;
