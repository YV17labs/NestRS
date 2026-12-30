INSERT INTO author (id, org_id, name, banned, deleted_at) VALUES
    (1, 1, 'ada', false, NULL),
    (2, 1, 'bob', false, '2026-01-01T00:00:00Z'),
    (3, 2, 'eve', false, NULL),
    (4, 2, 'dan', false, '2026-01-01T00:00:00Z'),
    (5, 1, 'mal', true, NULL);
-- 230 is a post of org 2 by author 3, 200 one by nobody, and 231 the first, deleted.
INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at, deleted_at)
SELECT id, org_id, nullif(by, 0), format('p%s', id), format('Post %s', id),
       '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z',
       CASE WHEN deleted = 1 THEN timestamptz '2026-01-01T00:00:00Z' END
FROM generate_series(1, 2) AS org_id, generate_series(0, 5) AS by, generate_series(0, 1) AS deleted,
     LATERAL (SELECT 100 * org_id + 10 * by + deleted AS id) AS told;
-- 2300 is a comment of org 1 on the post 230, 2302 one of org 2, and 2301 the first, deleted.
INSERT INTO comment (id, org_id, post_id, body, deleted_at)
SELECT 10 * post.id + 2 * (org - 1) + gone, org, post.id, 'said',
       CASE WHEN gone = 1 THEN timestamptz '2026-01-01T00:00:00Z' END
FROM post, generate_series(1, 2) AS org, generate_series(0, 1) AS gone;

-- down
DELETE FROM comment; DELETE FROM post; DELETE FROM author;
