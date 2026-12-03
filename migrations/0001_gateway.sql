CREATE TABLE users (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    email      TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE projects (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Only a SHA-256 of the key is stored. `prefix` is what people see in lists.
CREATE TABLE api_keys (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    prefix     TEXT NOT NULL UNIQUE,
    hash       BYTEA NOT NULL UNIQUE,
    user_id    BIGINT NOT NULL REFERENCES users(id),
    project_id BIGINT REFERENCES projects(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ
);

-- One row per request. Token columns are NULL when the provider never reported them,
-- and cost is NULL when no price is known: neither may be counted as zero.
CREATE TABLE requests (
    id                 BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    started_at         TIMESTAMPTZ NOT NULL,
    key_id             BIGINT NOT NULL REFERENCES api_keys(id),
    user_id            BIGINT NOT NULL REFERENCES users(id),
    project_id         BIGINT REFERENCES projects(id),
    tags               TEXT[] NOT NULL DEFAULT '{}',
    api                TEXT NOT NULL,
    requested_model    TEXT NOT NULL,
    provider           TEXT NOT NULL,
    model              TEXT NOT NULL,
    billing            TEXT NOT NULL CHECK (billing IN ('metered', 'seat')),
    streamed           BOOLEAN NOT NULL,
    status             SMALLINT NOT NULL,
    outcome            TEXT NOT NULL CHECK (outcome IN ('ok', 'error', 'cancelled')),
    error              TEXT,
    attempts           SMALLINT NOT NULL,
    input_tokens       BIGINT,
    cache_read_tokens  BIGINT,
    cache_write_tokens BIGINT,
    output_tokens      BIGINT,
    -- Billionths of a US dollar. For seats this is the value at API prices, not money owed.
    cost_nanousd       BIGINT,
    first_byte_ms      INTEGER,
    duration_ms        INTEGER NOT NULL
);

CREATE INDEX requests_started_at ON requests (started_at);
CREATE INDEX requests_user       ON requests (user_id, started_at);
CREATE INDEX requests_project    ON requests (project_id, started_at);
