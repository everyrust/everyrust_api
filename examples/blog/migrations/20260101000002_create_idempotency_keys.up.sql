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
