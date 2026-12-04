ALTER TABLE requests
    -- The program that asked, such as Claude Code.
    ADD COLUMN app TEXT,
    -- The conversation it belongs to, in the program's own words.
    ADD COLUMN session TEXT,
    -- About how many tokens of the input were instructions, definitions of tools, their results, and messages.
    ADD COLUMN parts BIGINT[];
CREATE INDEX requests_session ON requests (session, started_at) WHERE session IS NOT NULL;
