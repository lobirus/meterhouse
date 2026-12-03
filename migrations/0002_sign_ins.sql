-- A person's browser sign-in to a provider. Only that person's keys can use it.
CREATE TABLE sign_ins (
    user_id       BIGINT NOT NULL REFERENCES users(id),
    provider      TEXT NOT NULL,
    access_token  TEXT NOT NULL,
    refresh_token TEXT NOT NULL,
    renew_at      TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (user_id, provider)
);
