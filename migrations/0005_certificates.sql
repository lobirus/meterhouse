-- For HTTPS. Sealed like other secrets.
CREATE TABLE certificates (
    name  TEXT PRIMARY KEY,
    value BYTEA NOT NULL
);
