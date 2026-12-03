ALTER TABLE users
    ADD COLUMN role TEXT NOT NULL DEFAULT 'user' CHECK (role IN ('admin', 'user')),
    ADD COLUMN password_hash TEXT,
    ADD COLUMN disabled_at TIMESTAMPTZ,
    -- How this person arranged the console: columns, saved views and so on.
    ADD COLUMN preferences JSONB NOT NULL DEFAULT '{}';

CREATE TABLE sessions (
    hash       BYTEA PRIMARY KEY,
    user_id    BIGINT NOT NULL REFERENCES users(id),
    expires_at TIMESTAMPTZ NOT NULL
);

-- One-time links for choosing a password. Without a user, the link creates the first administrator.
CREATE TABLE invites (
    hash       BYTEA PRIMARY KEY,
    user_id    BIGINT REFERENCES users(id),
    expires_at TIMESTAMPTZ NOT NULL
);

-- What the console and the command line change. meterhouse.toml wins over both.
CREATE TABLE saved_providers (
    name     TEXT PRIMARY KEY,
    settings JSONB NOT NULL DEFAULT '{}',
    key      BYTEA
);
CREATE TABLE saved_routes (
    name    TEXT PRIMARY KEY,
    targets TEXT[] NOT NULL
);

-- Secrets are now sealed. The first byte says how; 0 is plain text.
ALTER TABLE sign_ins
    ALTER COLUMN access_token TYPE BYTEA USING '\x00'::bytea || convert_to(access_token, 'UTF8'),
    ALTER COLUMN refresh_token TYPE BYTEA USING '\x00'::bytea || convert_to(refresh_token, 'UTF8');
