-- The database tiers' rows (CONTRACT.md, "The database"): ten authors and two
-- hundred chirps, every value a function of its number, so the golden bodies
-- follow from these formulae and from no provider's answer. Each provider's
-- migration makes the tables; this file alone fills them.
--
-- UTC, so a column a framework types without a zone holds the same instant. The
-- fraction is milliseconds, its last digit not zero, which every language here
-- writes in the same three digits.
SET timezone TO 'UTC';

INSERT INTO authors (id, username, created_at, updated_at)
SELECT ('01980000-0000-7000-8000-' || lpad(to_hex(n), 12, '0'))::uuid, 'author' || n, stamp, stamp
FROM generate_series(1, 10) AS n,
     LATERAL (SELECT timestamptz '2026-01-01 00:00:00.123+00' + n * interval '1 minute' AS stamp) AS at_n
ORDER BY n;

INSERT INTO chirps (id, text, author_id, created_at, updated_at)
SELECT ('01980000-0001-7000-8000-' || lpad(to_hex(n), 12, '0'))::uuid, 'Chirp ' || n,
       ('01980000-0000-7000-8000-' || lpad(to_hex((n - 1) % 10 + 1), 12, '0'))::uuid, stamp, stamp
FROM generate_series(1, 200) AS n,
     LATERAL (SELECT timestamptz '2026-01-01 00:00:00.123+00' + n * interval '1 minute' AS stamp) AS at_n
ORDER BY n;

VACUUM (ANALYZE) authors, chirps;
