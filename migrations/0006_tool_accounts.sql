-- Sealed. How to renew a sign-in to an MCP server.
ALTER TABLE sign_ins ADD COLUMN client BYTEA;

-- Sign-ins to MCP servers that people have started in their browser.
CREATE TABLE started_sign_ins (
    state    BYTEA PRIMARY KEY,
    user_id  BIGINT NOT NULL REFERENCES users(id),
    provider TEXT NOT NULL,
    details  BYTEA NOT NULL,
    at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
