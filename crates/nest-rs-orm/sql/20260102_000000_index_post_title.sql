-- outside a transaction
CREATE INDEX CONCURRENTLY post_title ON post (title);

-- down
DROP INDEX CONCURRENTLY post_title;
