CREATE TABLE teams (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE users
    ADD COLUMN team_id BIGINT REFERENCES teams(id) ON DELETE SET NULL,
    DROP CONSTRAINT users_role_check,
    -- Managers see and limit their own team. Viewers see everything and change nothing.
    ADD CONSTRAINT users_role_check CHECK (role IN ('admin', 'viewer', 'manager', 'user'));

-- The team this person was in at the time.
ALTER TABLE requests ADD COLUMN team_id BIGINT REFERENCES teams(id) ON DELETE SET NULL;
CREATE INDEX requests_team ON requests (team_id, started_at);

-- Budgets, rate limits, allowed models, guardrails and what to keep. See src/rules.rs.
CREATE TABLE rules (
    id    BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    value JSONB NOT NULL
);

-- What was already announced, so that nobody hears the same thing twice.
CREATE TABLE notices (
    name  TEXT PRIMARY KEY,
    until TIMESTAMPTZ NOT NULL
);

-- Email, single sign-on, alerts and so on. See src/options.rs. Sealed, because some of it is secret.
CREATE TABLE saved_settings (
    name  TEXT PRIMARY KEY,
    value BYTEA NOT NULL
);

ALTER TABLE api_keys
    ADD COLUMN title      TEXT,
    ADD COLUMN expires_at TIMESTAMPTZ,
    -- Also works for the console's API, as the person it belongs to.
    ADD COLUMN manages    BOOLEAN NOT NULL DEFAULT false;

-- A model name can do more than list its targets. See src/routing.rs.
ALTER TABLE saved_routes ADD COLUMN value JSONB;
UPDATE saved_routes SET value = jsonb_build_object('targets', targets);
ALTER TABLE saved_routes DROP COLUMN targets, ALTER COLUMN value SET NOT NULL;

ALTER TABLE requests ADD COLUMN cached BOOLEAN NOT NULL DEFAULT false;

-- What was sent to a provider and what came back, for rules that keep it. Sealed like other secrets.
CREATE TABLE texts (
    request_id BIGINT PRIMARY KEY REFERENCES requests(id) ON DELETE CASCADE,
    request    BYTEA NOT NULL,
    answer     BYTEA NOT NULL,
    delete_at  TIMESTAMPTZ NOT NULL
);
CREATE INDEX texts_delete_at ON texts (delete_at);

CREATE TABLE audit (
    id      BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- An email address, or "command line".
    who     TEXT NOT NULL,
    action  TEXT NOT NULL,
    target  TEXT NOT NULL,
    details JSONB NOT NULL,
    address TEXT
);
CREATE INDEX audit_at ON audit (at);

-- Instructions that apps use by name. Every change adds a version.
CREATE TABLE prompts (
    name    TEXT NOT NULL,
    version INT NOT NULL,
    text    TEXT NOT NULL,
    who     TEXT NOT NULL,
    at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (name, version)
);
