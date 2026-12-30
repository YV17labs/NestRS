
SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

CREATE TABLE public.nestrs_outbox (
    seq bigint NOT NULL,
    queue text NOT NULL,
    job_id uuid NOT NULL,
    sealed text NOT NULL,
    unique_key text,
    due_at timestamp with time zone NOT NULL,
    written_at timestamp with time zone DEFAULT now() NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    next_attempt_at timestamp with time zone DEFAULT now() NOT NULL
);

ALTER TABLE public.nestrs_outbox ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY (
    SEQUENCE NAME public.nestrs_outbox_seq_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

CREATE TABLE public.notification (
    id uuid NOT NULL,
    org_id uuid NOT NULL,
    message text NOT NULL,
    created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE public.org (
    id uuid NOT NULL,
    name character varying NOT NULL,
    created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    deleted_at timestamp with time zone
);

CREATE TABLE public.post (
    id uuid NOT NULL,
    title character varying NOT NULL,
    body text NOT NULL,
    created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    deleted_at timestamp with time zone,
    org_id uuid NOT NULL,
    author_id uuid NOT NULL,
    status character varying DEFAULT 'published'::character varying NOT NULL
);

CREATE TABLE public.post_publication (
    id uuid DEFAULT uuidv7() NOT NULL,
    post_id uuid NOT NULL,
    actor_id uuid NOT NULL,
    published_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE public.seaql_migrations (
    version character varying NOT NULL,
    applied_at bigint NOT NULL
);

CREATE TABLE public."user" (
    id uuid NOT NULL,
    org_id uuid NOT NULL,
    name character varying NOT NULL,
    email character varying NOT NULL,
    role character varying DEFAULT 'user'::character varying NOT NULL,
    password_hash character varying,
    created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    deleted_at timestamp with time zone,
    locale character varying
);

CREATE TABLE public.user_identity (
    id uuid DEFAULT uuidv7() NOT NULL,
    user_id uuid NOT NULL,
    provider character varying NOT NULL,
    subject character varying NOT NULL,
    email character varying,
    created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

INSERT INTO public.nestrs_outbox OVERRIDING SYSTEM VALUE VALUES (1, 'publication', '01a2c567-a9e2-7011-a1ca-ce683388eafb', 'sealed-by-the-old-release', 'k1', '2026-12-30 05:23:54.977885+00', '2026-12-30 05:23:54.977885+00', 0, '2026-12-30 05:23:54.977885+00');

INSERT INTO public.notification VALUES ('01a2c567-a9e0-7bcc-8368-9215a800d95e', '00000000-0000-7000-8000-00000000ac3e', 'hello Acme', '2026-12-30 05:23:54.976592+00');
INSERT INTO public.notification VALUES ('01a2c567-a9e0-7cf8-8a11-abcbf8464aa1', '00000000-0000-7000-8000-0000000061b3', 'hello Globex', '2026-12-30 05:23:54.976592+00');

INSERT INTO public.org VALUES ('00000000-0000-7000-8000-00000000ac3e', 'Acme', '2026-12-30 05:23:44.628851+00', '2026-12-30 05:23:44.628851+00', NULL);
INSERT INTO public.org VALUES ('00000000-0000-7000-8000-0000000061b3', 'Globex', '2026-12-30 05:23:44.644173+00', '2026-12-30 05:23:44.644173+00', NULL);

INSERT INTO public.post VALUES ('00000000-0000-7000-8000-00000000b001', 'Welcome to Publish', 'Getting started with nestrs and the Publish demo app.', '2026-12-30 05:23:44.657042+00', '2026-12-30 05:23:44.657042+00', NULL, '00000000-0000-7000-8000-00000000ac3e', '00000000-0000-7000-8000-00000000ac01', 'published');
INSERT INTO public.post VALUES ('00000000-0000-7000-8000-00000000b002', 'Why Rust for APIs', 'A short note on type safety, performance, and framework ergonomics.', '2026-12-30 05:23:44.657999+00', '2026-12-30 05:23:44.657999+00', NULL, '00000000-0000-7000-8000-00000000ac3e', '00000000-0000-7000-8000-00000000ac01', 'published');
INSERT INTO public.post VALUES ('00000000-0000-7000-8000-00000000b003', 'Globex launch recap', 'What we shipped this quarter and what is next on the roadmap.', '2026-12-30 05:23:44.658786+00', '2026-12-30 05:23:44.658786+00', NULL, '00000000-0000-7000-8000-0000000061b3', '00000000-0000-7000-8000-000000006101', 'published');

INSERT INTO public.post_publication VALUES ('01a2c567-a9df-7559-811f-50c5f68a9815', '00000000-0000-7000-8000-00000000b001', '00000000-0000-7000-8000-00000000ac01', '2026-12-30 05:23:54.97498+00');

INSERT INTO public.seaql_migrations VALUES ('m20260526_000000_create_org', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20260526_000001_create_user', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20260609_000000_create_post', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20260610_000000_add_post_org_author', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20260714_000000_create_user_identity', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20260718_000000_add_post_status', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20260718_000001_create_notification', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20260721_000000_create_post_publication', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20261009_000001_nestrs_outbox', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20261015_000000_unique_among_live_rows', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20261030_000000_internal_keys_default_to_uuidv7', 1798608224);
INSERT INTO public.seaql_migrations VALUES ('m20261229_000000_add_user_locale', 1798608224);

INSERT INTO public."user" VALUES ('00000000-0000-7000-8000-00000000ac00', '00000000-0000-7000-8000-00000000ac3e', 'Acme Admin', 'admin@acme.test', 'admin', '$argon2id$v=19$m=19456,t=2,p=1$zaP0uQPUwd5Zg2ixcO4gbQ$/VaP1hPPCXVNRMARGBGAy8DjXvzrNvxiKQhsfJzRLfU', '2026-12-30 05:23:44.646485+00', '2026-12-30 05:23:44.646485+00', NULL, NULL);
INSERT INTO public."user" VALUES ('00000000-0000-7000-8000-00000000ac01', '00000000-0000-7000-8000-00000000ac3e', 'Acme Author', 'acme-user-1@example.test', 'user', '$argon2id$v=19$m=19456,t=2,p=1$zaP0uQPUwd5Zg2ixcO4gbQ$/VaP1hPPCXVNRMARGBGAy8DjXvzrNvxiKQhsfJzRLfU', '2026-12-30 05:23:44.648506+00', '2026-12-30 05:23:44.648506+00', NULL, NULL);
INSERT INTO public."user" VALUES ('00000000-0000-7000-8000-00000000ac02', '00000000-0000-7000-8000-00000000ac3e', 'Acme Member', 'acme-user-2@example.test', 'user', NULL, '2026-12-30 05:23:44.650163+00', '2026-12-30 05:23:44.650163+00', NULL, NULL);
INSERT INTO public."user" VALUES ('00000000-0000-7000-8000-000000006101', '00000000-0000-7000-8000-0000000061b3', 'Globex Author', 'globex-user-1@example.test', 'user', '$argon2id$v=19$m=19456,t=2,p=1$zaP0uQPUwd5Zg2ixcO4gbQ$/VaP1hPPCXVNRMARGBGAy8DjXvzrNvxiKQhsfJzRLfU', '2026-12-30 05:23:44.653984+00', '2026-12-30 05:23:44.653984+00', NULL, NULL);
INSERT INTO public."user" VALUES ('00000000-0000-7000-8000-000000006102', '00000000-0000-7000-8000-0000000061b3', 'Globex Member', 'globex-user-2@example.test', 'user', NULL, '2026-12-30 05:23:44.655138+00', '2026-12-30 05:23:44.655138+00', NULL, NULL);
INSERT INTO public."user" VALUES ('00000000-0000-7000-8000-00000000ac03', '00000000-0000-7000-8000-00000000ac3e', 'Acme Reader', 'acme-user-3@example.test', 'user', NULL, '2026-12-30 05:23:44.651417+00', '2026-12-30 05:23:44.651417+00', '2026-12-30 05:23:54.978587+00', NULL);
INSERT INTO public."user" VALUES ('00000000-0000-7000-8000-000000006100', '00000000-0000-7000-8000-0000000061b3', 'Globex Admin', 'admin@globex.test', 'admin', '$argon2id$v=19$m=19456,t=2,p=1$zaP0uQPUwd5Zg2ixcO4gbQ$/VaP1hPPCXVNRMARGBGAy8DjXvzrNvxiKQhsfJzRLfU', '2026-12-30 05:23:44.652666+00', '2026-12-30 05:23:44.652666+00', NULL, 'fr');

INSERT INTO public.user_identity VALUES ('01a2c567-a9c9-70f2-af1f-e935226da707', '00000000-0000-7000-8000-000000006100', 'github', 'gh-1', 'admin@globex.test', '2026-12-30 05:23:54.952624+00', '2026-12-30 05:23:54.952624+00');
INSERT INTO public.user_identity VALUES ('01a2c567-a9c9-7266-bbd1-0985105f8c1e', '00000000-0000-7000-8000-000000006101', 'github', 'gh-2', 'globex-user-1@example.test', '2026-12-30 05:23:54.952624+00', '2026-12-30 05:23:54.952624+00');
INSERT INTO public.user_identity VALUES ('01a2c567-a9c9-7283-ae3e-d0d6bb36f2d7', '00000000-0000-7000-8000-000000006102', 'github', 'gh-3', 'globex-user-2@example.test', '2026-12-30 05:23:54.952624+00', '2026-12-30 05:23:54.952624+00');

SELECT pg_catalog.setval('public.nestrs_outbox_seq_seq', 1, true);

ALTER TABLE ONLY public.nestrs_outbox
    ADD CONSTRAINT nestrs_outbox_job_id_key UNIQUE (job_id);

ALTER TABLE ONLY public.nestrs_outbox
    ADD CONSTRAINT nestrs_outbox_pkey PRIMARY KEY (seq);

ALTER TABLE ONLY public.notification
    ADD CONSTRAINT notification_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.org
    ADD CONSTRAINT org_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.post
    ADD CONSTRAINT post_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.post_publication
    ADD CONSTRAINT post_publication_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.post_publication
    ADD CONSTRAINT post_publication_post_id_key UNIQUE (post_id);

ALTER TABLE ONLY public.seaql_migrations
    ADD CONSTRAINT seaql_migrations_pkey PRIMARY KEY (version);

ALTER TABLE ONLY public.user_identity
    ADD CONSTRAINT uq_user_identity_provider_subject UNIQUE (provider, subject);

ALTER TABLE ONLY public.user_identity
    ADD CONSTRAINT user_identity_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public."user"
    ADD CONSTRAINT user_pkey PRIMARY KEY (id);

CREATE INDEX nestrs_outbox_next ON public.nestrs_outbox USING btree (next_attempt_at, seq);

CREATE UNIQUE INDEX org_name_live ON public.org USING btree (name) WHERE (deleted_at IS NULL);

CREATE UNIQUE INDEX user_email_live ON public."user" USING btree (email) WHERE (deleted_at IS NULL);

ALTER TABLE ONLY public.post
    ADD CONSTRAINT fk_post_author_id FOREIGN KEY (author_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE RESTRICT;

ALTER TABLE ONLY public.post
    ADD CONSTRAINT fk_post_org_id FOREIGN KEY (org_id) REFERENCES public.org(id) ON UPDATE CASCADE ON DELETE RESTRICT;

ALTER TABLE ONLY public.post_publication
    ADD CONSTRAINT fk_post_publication_post_id FOREIGN KEY (post_id) REFERENCES public.post(id) ON UPDATE CASCADE ON DELETE CASCADE;

ALTER TABLE ONLY public.user_identity
    ADD CONSTRAINT fk_user_identity_user_id FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;

ALTER TABLE ONLY public."user"
    ADD CONSTRAINT fk_user_org_id FOREIGN KEY (org_id) REFERENCES public.org(id) ON UPDATE CASCADE ON DELETE RESTRICT;

