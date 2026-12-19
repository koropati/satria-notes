-- Profile photo: the image is encrypted by the client and stored as an opaque blob
-- (`{user_id}/avatar.bin`); the server only tracks a version so clients can cache it.
ALTER TABLE users ADD COLUMN avatar_version INTEGER CHECK (avatar_version > 0);
