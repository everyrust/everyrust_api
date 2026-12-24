CREATE TABLE users (
    id uuid PRIMARY KEY,
    name text NOT NULL UNIQUE,
    password_hash text
);
CREATE TABLE posts (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users (id),
    editor_id uuid REFERENCES users (id),
    title text NOT NULL,
    subtitle text,
    likes integer NOT NULL DEFAULT 0,
    "order" integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE idempotency_keys (
    user_id uuid REFERENCES users (id) ON DELETE CASCADE,
    key text NOT NULL,
    -- Such as `POST /posts`.
    endpoint text NOT NULL,
    -- The first answer, as JSON. Another request with the same key gets it again.
    answer text,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, key)
);
-- For requests without an account.
CREATE UNIQUE INDEX idempotency_keys_key ON idempotency_keys (key) WHERE user_id IS NULL;
CREATE INDEX idempotency_keys_created_at ON idempotency_keys (created_at);
