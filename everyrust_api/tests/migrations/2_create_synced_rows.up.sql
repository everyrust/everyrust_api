-- The rows that devices change without a connection. See `everyrust_api::changes`.
CREATE TABLE synced_rows (
    owner uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Such as `product`.
    kind text NOT NULL,
    id text NOT NULL,
    -- Each field with its value.
    fields jsonb NOT NULL DEFAULT '{}',
    -- The time of the newest change of each field, in milliseconds since 1970.
    times jsonb NOT NULL DEFAULT '{}',
    deleted boolean NOT NULL DEFAULT false,
    -- The version of the last change. The changes of a user come in this order.
    version bigint NOT NULL,
    PRIMARY KEY (owner, kind, id)
);
CREATE INDEX synced_rows_changes ON synced_rows (owner, version);

-- The last version of each user. A change waits here for the one before it to end.
CREATE TABLE synced_versions (
    owner uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    version bigint NOT NULL
);
