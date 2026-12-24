CREATE TABLE posts (
    id uuid PRIMARY KEY,
    title text NOT NULL,
    body text NOT NULL,
    published boolean NOT NULL,
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX posts_user_id ON posts (user_id);
