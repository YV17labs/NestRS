CREATE TABLE post (
    id uuid PRIMARY KEY,
    org_id bigint NOT NULL,
    email text,
    slug text NOT NULL,
    title text NOT NULL,
    votes integer NOT NULL DEFAULT 0,
    ratio double precision NOT NULL DEFAULT 0,
    labels text[],
    preferences jsonb,
    billing_street text,
    billing_city text,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    deleted_at timestamptz
);
CREATE UNIQUE INDEX post_email ON post (email) WHERE deleted_at IS NULL;
CREATE UNIQUE INDEX post_slug ON post (org_id, slug) WHERE deleted_at IS NULL;

-- down
DROP TABLE post;
