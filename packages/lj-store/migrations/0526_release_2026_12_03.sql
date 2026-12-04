-- 0513_entity_created.sql
ALTER TABLE public.entity ADD COLUMN created date;

-- 0514_parliament_passage_bm25.sql
SET max_parallel_maintenance_workers = 2;
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY parliament_passage_bm25 ON public.parliament_passage USING bm25 (
    id,
    text,
    ((heading)::pdb.regex_pattern('\p{N}+(?:[./-]\p{N}+)+|[\p{L}\p{N}-]+', 'ascii_folding=true', 'stopwords_language=French', 'alias=heading')),
    ((zone)::pdb.literal), ((chamber)::pdb.literal), ((kind)::pdb.literal),
    ((dossier_uid)::pdb.literal), ((bill_article)::pdb.literal),
    dated
) WITH (key_field=id, text_fields='{"text": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}, "record": "position"}}');
RESET max_parallel_maintenance_workers;

-- 0516_vector_indexes_rerank_in_table.sql
DO $$
BEGIN
    PERFORM set_config('lock_timeout', '200ms', true);
    FOR attempt IN 1..300 LOOP
        BEGIN
            ALTER INDEX chunks_vec SET (options = $o$
rerank_in_table = true
[build.internal]
lists = [2000]
build_threads = 8
spherical_centroids = true
$o$);
            ALTER INDEX chunks_vec_notable SET (options = $o$
rerank_in_table = true
[build.internal]
lists = [400]
build_threads = 4
spherical_centroids = true
$o$);
            RETURN;
        EXCEPTION WHEN lock_not_available THEN
            PERFORM pg_sleep(1);
        END;
    END LOOP;
    RAISE EXCEPTION 'chunks_vec, chunks_vec_notable: no lock in 300 attempts';
END
$$;

-- 0517_drop_decision_themes_chunk_title.sql
DO $$
BEGIN
    PERFORM set_config('lock_timeout', '200ms', true);
    FOR attempt IN 1..300 LOOP
        BEGIN
            LOCK TABLE decisions, decision_chunks IN ACCESS EXCLUSIVE MODE;
            RETURN;
        EXCEPTION WHEN lock_not_available THEN
            PERFORM pg_sleep(1);
        END;
    END LOOP;
    RAISE EXCEPTION 'decisions, decision_chunks: no lock in 300 attempts';
END
$$;

CREATE OR REPLACE FUNCTION sync_chunks_decision_meta()
RETURNS trigger LANGUAGE plpgsql AS $fn$
BEGIN
    UPDATE decision_chunks SET
        publication_codes = NEW.publication_codes,
        date_lecture      = NEW.date_lecture
    WHERE decision_id = NEW.id;
    RETURN NULL;
END;
$fn$;

DROP TRIGGER decisions_sync_chunks_meta ON decisions;
CREATE TRIGGER decisions_sync_chunks_meta
AFTER UPDATE ON decisions
FOR EACH ROW
WHEN (
    OLD.publication_codes IS DISTINCT FROM NEW.publication_codes
    OR OLD.date_lecture IS DISTINCT FROM NEW.date_lecture
)
EXECUTE FUNCTION sync_chunks_decision_meta();

ALTER TABLE decision_chunks DROP COLUMN search_title;
ALTER TABLE decisions DROP COLUMN themes;

-- 0518_parliament_passage_vector.sql
CREATE TABLE parliament_passage_vector (
    passage_id BIGINT NOT NULL REFERENCES parliament_passage (id) ON DELETE CASCADE,
    piece SMALLINT NOT NULL,
    embedding rabitq4(512) NOT NULL,
    PRIMARY KEY (passage_id, piece)
);

-- 0519_parliament_register.sql
CREATE TABLE parliament_register (
    uid TEXT PRIMARY KEY,
    name TEXT NOT NULL
);

-- 0520_parliament_dossier_page.sql
ALTER TABLE parliament_dossier ADD COLUMN slug TEXT, ADD COLUMN procedure JSONB NOT NULL DEFAULT '[]';
CREATE UNIQUE INDEX parliament_dossier_slug ON parliament_dossier (slug);
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY parliament_passage_dossier_kind
    ON parliament_passage (dossier_uid, kind, document_uid, rank) WHERE dossier_uid IS NOT NULL;
-- lj:sans-transaction
DROP INDEX CONCURRENTLY parliament_passage_dossier;

-- 0521_local_act_search.sql
CREATE TABLE local_authority (
    siren text PRIMARY KEY,
    legal_form text,
    depts text[] NOT NULL,
    read_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE local_act_count (
    depts text[] NOT NULL,
    nature text,
    n bigint NOT NULL
);
ALTER TABLE local_act
    ADD COLUMN depts text[] NOT NULL DEFAULT '{}',
    ADD COLUMN nature text GENERATED ALWAYS AS (
        CASE
            WHEN kind IS NULL THEN NULL
            WHEN lower(kind) IN ('délibération', 'deliberation') THEN 'deliberation'
            WHEN lower(kind) IN ('arrêté', 'arrete', 'arr') THEN 'arrete'
            WHEN lower(kind) IN ('décision', 'decision', 'dec') THEN 'decision'
            WHEN lower(kind) LIKE 'proc%s-verbal%' OR lower(kind) LIKE 'compte%rendu%'
                OR lower(kind) LIKE 'cr de %' THEN 'proces-verbal'
            WHEN lower(kind) LIKE 'ordre du jour%' OR lower(kind) LIKE 'odj%'
                OR lower(kind) LIKE 'convocation%' THEN 'ordre-du-jour'
            ELSE 'autre'
        END
    ) STORED;
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY local_act_bm25 ON public.local_act USING bm25 (
    id,
    subject,
    body,
    ((depts)::pdb.literal), ((nature)::pdb.literal), ((state)::pdb.literal),
    act_date
) WITH (key_field=id, text_fields='{"subject": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}, "record": "position"}, "body": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}, "record": "position"}}');

-- 0522_manual_case_name_source.sql
SET LOCAL lock_timeout = '5s';

ALTER TABLE decisions DROP CONSTRAINT decisions_case_name_source_check;
ALTER TABLE decisions ADD CONSTRAINT decisions_case_name_source_check
    CHECK (case_name_source IN ('source', 'manual', 'wikimedia', 'ce-list', 'rgd', 'doctrine', 'renvoi')) NOT VALID;

CREATE OR REPLACE FUNCTION lj_case_name_rank(src text) RETURNS int
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE src
        WHEN 'source' THEN 40
        WHEN 'manual' THEN 35
        WHEN 'wikimedia' THEN 30
        WHEN 'ce-list' THEN 20
        WHEN 'rgd' THEN 15
        WHEN 'doctrine' THEN 10
        WHEN 'renvoi' THEN 0
        ELSE -1
    END
$$;

-- 0523_company_agreement.sql
CREATE TABLE company_agreement (
    text_uid TEXT PRIMARY KEY REFERENCES legal_text (text_uid) ON DELETE CASCADE,
    deposit_number TEXT NOT NULL,
    siret TEXT NOT NULL,
    company TEXT NOT NULL,
    ape TEXT,
    sector TEXT,
    idcc TEXT,
    whole BOOLEAN NOT NULL,
    themes TEXT[] NOT NULL,
    unions TEXT[] NOT NULL,
    deposited DATE NOT NULL,
    signed DATE NOT NULL,
    effective DATE,
    ends DATE,
    updated DATE NOT NULL
);
CREATE INDEX company_agreement_siret_idx ON company_agreement (siret);
CREATE INDEX company_agreement_idcc_idx ON company_agreement (idcc) WHERE idcc IS NOT NULL;
CREATE INDEX company_agreement_ends_idx ON company_agreement (ends) WHERE ends IS NOT NULL;

-- 0525_legal_question_passage.sql
CREATE TABLE legal_question_passage (
    article_id BIGINT NOT NULL REFERENCES legal_article (id) ON DELETE CASCADE,
    passage_index SMALLINT NOT NULL,
    content_checksum BIGINT NOT NULL,
    embedding rabitq4(512) NOT NULL,
    PRIMARY KEY (article_id, passage_index)
);

-- 0526_decision_chunks_scope_seat.sql
DO $$
BEGIN
    PERFORM set_config('lock_timeout', '200ms', true);
    FOR attempt IN 1..300 LOOP
        BEGIN
            LOCK TABLE decisions, decision_chunks IN ACCESS EXCLUSIVE MODE;
            RETURN;
        EXCEPTION WHEN lock_not_available THEN
            PERFORM pg_sleep(1);
        END;
    END LOOP;
    RAISE EXCEPTION 'decisions, decision_chunks: no lock in 300 attempts';
END
$$;

CREATE FUNCTION scope_seat(paths text[]) RETURNS text
LANGUAGE sql IMMUTABLE PARALLEL SAFE
AS $$
    SELECT p FROM unnest(paths) p
    WHERE CASE WHEN p LIKE 'INTL.%' THEN strpos(substr(p, 6), '.') = 0 ELSE strpos(p, '.') = 0 AND p <> 'INTL' END
    LIMIT 1
$$;

ALTER TABLE decision_chunks ADD COLUMN scope_seat text DEFAULT 'FR';
ALTER TABLE decision_chunks ALTER COLUMN scope_seat DROP DEFAULT;

CREATE OR REPLACE FUNCTION sync_chunks_decision_meta()
RETURNS trigger LANGUAGE plpgsql AS $fn$
BEGIN
    UPDATE decision_chunks SET
        publication_codes = NEW.publication_codes,
        date_lecture      = NEW.date_lecture,
        scope_seat        = scope_seat(NEW.seat_paths)
    WHERE decision_id = NEW.id;
    RETURN NULL;
END;
$fn$;

DROP TRIGGER decisions_sync_chunks_meta ON decisions;
CREATE TRIGGER decisions_sync_chunks_meta
AFTER UPDATE ON decisions
FOR EACH ROW
WHEN (
    OLD.publication_codes IS DISTINCT FROM NEW.publication_codes
    OR OLD.date_lecture IS DISTINCT FROM NEW.date_lecture
    OR OLD.seat_paths IS DISTINCT FROM NEW.seat_paths
)
EXECUTE FUNCTION sync_chunks_decision_meta();

