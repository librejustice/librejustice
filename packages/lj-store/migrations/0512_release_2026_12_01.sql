-- 0477_alberta_place.sql
SET LOCAL lock_timeout = '5s';

INSERT INTO facet_value (uid, facet, label, abbr, parent_uid, sort) VALUES
    ('geo:CA-AB', 'geo', 'Alberta', 'AB', 'geo:CA', 243);

-- 0478_idx_decisions_notable_articles.sql
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_decisions_notable_articles ON decisions
USING gin (legal_article_composite) WITH (fastupdate = off)
WHERE publication_codes && '{r,A,b,l,c,B,C+,R}'::text[];

-- 0479_chunks_vec_notable.sql
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_notable ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $$
[build.internal]
lists = [400]
build_threads = 4
spherical_centroids = true
$$)
WHERE publication_codes && '{r,A,b,l,c,B,C+,R}'::text[];

-- 0480_legal_article_text_bm25.sql
ALTER TABLE legal_article_text ADD COLUMN id BIGINT GENERATED ALWAYS AS IDENTITY;
CREATE UNIQUE INDEX legal_article_text_id ON legal_article_text (id);
CREATE INDEX legal_article_text_bm25 ON legal_article_text USING bm25 (id, texte) WITH (key_field=id, text_fields='{
    "texte": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}, "record": "freq", "b": 0.1}
  }');

-- 0481_legal_text_alias_bm25.sql
ALTER TABLE legal_text_alias ADD COLUMN id BIGINT GENERATED ALWAYS AS IDENTITY;
CREATE UNIQUE INDEX legal_text_alias_id ON legal_text_alias (id);
CREATE INDEX legal_text_alias_bm25 ON legal_text_alias USING bm25 (id, value, ((kind)::pdb.literal)) WITH (key_field=id, text_fields='{
    "value": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}, "record": "position"}
  }');

-- 0482_legal_article_derived.sql
CREATE TABLE legal_article_derived (
    jurisdiction text NOT NULL,
    text_uid text NOT NULL,
    num_key text NOT NULL,
    seq smallint NOT NULL,
    starts_on date,
    ends_on date,
    start_origin text NOT NULL CHECK (start_origin IN ('received', 'computed', 'unknown')),
    state text NOT NULL CHECK (state IN ('wording', 'repealed', 'stopped')),
    wording text,
    stop_reason text,
    act_uid text NOT NULL,
    act_article text NOT NULL,
    deriver text NOT NULL,
    derived_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (text_uid, num_key, seq),
    CHECK ((state = 'wording') = (wording IS NOT NULL)),
    CHECK ((state = 'stopped') = (stop_reason IS NOT NULL))
);

CREATE INDEX legal_article_derived_jurisdiction ON legal_article_derived (jurisdiction);

-- 0483_manitoba_place.sql
SET LOCAL lock_timeout = '5s';

INSERT INTO facet_value (uid, facet, label, abbr, parent_uid, sort) VALUES
    ('geo:CA-MB', 'geo', 'Manitoba', 'MB', 'geo:CA', 244);

-- 0484_cassation_tn_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

-- 0485_decisia_sources_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

-- 0486_raadvst_consetat_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'raadvst-consetat' THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

-- 0487_raa_document_backlog.sql
SET LOCAL lock_timeout = '5s';

ALTER TABLE raa_document
    DROP CONSTRAINT raa_document_status_check,
    ADD CONSTRAINT raa_document_status_check
        CHECK (status IN ('listed', 'ocr', 'backlog', 'read', 'gone', 'unreadable'));

-- 0488_legal_article_passage_vec.sql
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS legal_article_passage_vec ON legal_article_passage
USING vchordrq (embedding rabitq4_cosine_ops)
WITH (options = $$
[build.internal]
lists = [2000]
build_threads = 4
spherical_centroids = true
$$);

-- 0489_inpi_deed.sql
CREATE TABLE inpi_deed (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    inpi_id text NOT NULL UNIQUE,
    siren text NOT NULL,
    filed date,
    title text NOT NULL,
    kinds text NOT NULL,
    company text,
    pages int,
    body text
);

CREATE INDEX inpi_deed_siren ON inpi_deed (siren, filed DESC);

CREATE INDEX inpi_deed_bm25 ON inpi_deed USING bm25 (
    id,
    title,
    kinds,
    company,
    body,
    ((siren)::pdb.literal),
    filed
) WITH (key_field=id, text_fields='{"title": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}, "record": "position"}, "kinds": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}}, "company": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}, "record": "position"}, "body": {"tokenizer": {"type": "regex", "pattern": "\\p{N}+(?:[./-]\\p{N}+)+|[\\p{L}\\p{N}-]+", "ascii_folding": true, "stopwords_language": "French", "stopwords": ["a", "à"]}, "record": "position"}}');

-- 0490_auth_email_tokens_purpose_handoff.sql
ALTER TABLE auth_email_tokens DROP CONSTRAINT auth_email_tokens_purpose_check;
ALTER TABLE auth_email_tokens ADD CONSTRAINT auth_email_tokens_purpose_check
    CHECK (purpose IN ('confirmation', 'recovery', 'connexion',
                       'email_change_ancienne', 'email_change_nouvelle', 'handoff'));

-- 0492_parliament_text_visit_and_passage_id.sql
ALTER TABLE parliament_document ADD COLUMN text_checksum BIGINT, ADD COLUMN text_visited_at TIMESTAMPTZ;
ALTER TABLE parliament_passage ADD COLUMN id BIGINT GENERATED ALWAYS AS IDENTITY UNIQUE;

-- 0493_cada_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'raadvst-consetat' THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'cada'         THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

INSERT INTO facet_value (uid, facet, label, abbr, sort) VALUES
    ('jurisdiction_type:CADA', 'jurisdiction_type', 'Commission d''accès aux documents administratifs', 'CADA', 16);

-- 0494_legilux_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'raadvst-consetat' THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'cada'         THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'legilux'      THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

-- 0495_parliament_passage_dossier.sql
ALTER TABLE parliament_passage ADD COLUMN dossier_uid TEXT REFERENCES parliament_dossier (uid) ON DELETE SET NULL;
CREATE INDEX parliament_passage_dossier ON parliament_passage (dossier_uid) WHERE dossier_uid IS NOT NULL;

-- 0496_parliament_passage_document_fields.sql
ALTER TABLE parliament_passage ADD COLUMN chamber TEXT, ADD COLUMN kind TEXT, ADD COLUMN dated DATE;
UPDATE parliament_passage p
SET chamber = d.chamber, kind = d.kind, dated = d.dated, dossier_uid = coalesce(p.dossier_uid, d.dossier_uid)
FROM parliament_document d
WHERE d.uid = p.document_uid;

-- 0501_decision_text_summary_missing.sql
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY decision_text_summary_missing ON public.decision_text (decision_id) WHERE summary IS NULL;

-- 0504_ccomptes_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'raadvst-consetat' THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'cada'         THEN 50
            WHEN 'ccomptes'     THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'legilux'      THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

INSERT INTO facet_value (uid, facet, label, abbr, sort) VALUES
    ('jurisdiction_type:CCOMPTES', 'jurisdiction_type', 'Cour des comptes', 'C. comptes', 16),
    ('jurisdiction_type:CAF', 'jurisdiction_type', 'Cour d''appel financière', 'CAF', 16),
    ('jurisdiction_type:CRTC', 'jurisdiction_type', 'Chambre régionale ou territoriale des comptes', 'CRTC', 16),
    ('jurisdiction_type:CDBF', 'jurisdiction_type', 'Cour de discipline budgétaire et financière', 'CDBF', 16);

-- 0505_intl_bodies_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'raadvst-consetat' THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'cada'         THEN 50
            WHEN 'ccomptes'     THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'legilux'      THEN 50
            WHEN 'hudoc-esc'    THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

INSERT INTO facet_value (uid, facet, label, abbr, sort) VALUES
    ('jurisdiction_type:CEDS', 'jurisdiction_type', 'Comité européen des droits sociaux', 'CEDS', 9);

-- 0506_undl_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'raadvst-consetat' THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'cada'         THEN 50
            WHEN 'ccomptes'     THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'legilux'      THEN 50
            WHEN 'hudoc-esc'    THEN 50
            WHEN 'undl'         THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

INSERT INTO facet_value (uid, facet, label, abbr, sort) VALUES
    ('jurisdiction_type:ONU', 'jurisdiction_type', 'Organes des droits de l''homme des Nations unies', 'ONU', 9);

-- 0507_parliament_document_slug.sql
ALTER TABLE parliament_document ADD COLUMN slug TEXT;
CREATE UNIQUE INDEX parliament_document_slug ON parliament_document (slug);

-- 0510_local_act.sql
CREATE TABLE local_act_feed (
    key text PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('scdl_csv', 'ods', 'webdelibplus', 'webdelib', 'arcade')),
    url text NOT NULL,
    publisher text NOT NULL,
    title text NOT NULL,
    columns text[] NOT NULL,
    discovered_at timestamptz NOT NULL DEFAULT now(),
    seen_at timestamptz NOT NULL DEFAULT now(),
    listed_at timestamptz,
    listed_rows int
);

CREATE TABLE local_act (
    id bigint PRIMARY KEY,
    url text UNIQUE,
    feed text NOT NULL REFERENCES local_act_feed (key),
    siren text,
    insee text,
    authority text NOT NULL,
    kind text,
    number text,
    act_date date,
    subject text,
    state text NOT NULL DEFAULT 'listed'
        CHECK (state IN ('listed', 'no_url', 'read', 'ocr', 'gone', 'not_pdf', 'oversized', 'unreadable', 'failed')),
    listed_at timestamptz NOT NULL DEFAULT now(),
    fetched_at timestamptz,
    http_status smallint,
    refusal text,
    failures smallint NOT NULL DEFAULT 0,
    pdf_checksum bigint,
    page_count int,
    ocr_pages int[],
    body text
);

CREATE INDEX local_act_queue ON local_act (split_part(url, '/', 3), act_date DESC NULLS LAST)
    WHERE state = 'listed';

-- 0511_icj_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'raadvst-consetat' THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'cada'         THEN 50
            WHEN 'ccomptes'     THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'legilux'      THEN 50
            WHEN 'hudoc-esc'    THEN 50
            WHEN 'undl'         THEN 50
            WHEN 'icj'          THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'juricaf'      THEN 20
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

INSERT INTO facet_value (uid, facet, label, abbr, sort) VALUES
    ('jurisdiction_type:CIJ', 'jurisdiction_type', 'Cour internationale de justice', 'CIJ', 9);

-- 0512_gallica_rgd_source_rank.sql
SET LOCAL lock_timeout = '5s';

DROP TRIGGER decision_sources_mirror_text ON decision_sources;

ALTER TABLE decision_sources
    DROP COLUMN source_rank,
    ADD COLUMN source_rank SMALLINT GENERATED ALWAYS AS (
        CASE source
            WHEN 'judilibre'    THEN CASE WHEN source_fields->'sections' @> '[{"kind":"dispositif"}]' THEN 60 ELSE 59 END
            WHEN 'opendata'     THEN 55
            WHEN 'raadvst-consetat' THEN 55
            WHEN 'dila-jade'    THEN 50
            WHEN 'dila-constit' THEN 50
            WHEN 'dila-cnil'    THEN 50
            WHEN 'cedh'         THEN 50
            WHEN 'cjue'         THEN 50
            WHEN 'cnda'         THEN 50
            WHEN 'ddd'          THEN 50
            WHEN 'adlc'         THEN 50
            WHEN 'comeu'        THEN 50
            WHEN 'amf'          THEN 50
            WHEN 'cada'         THEN 50
            WHEN 'ccomptes'     THEN 50
            WHEN 'legimonaco'   THEN 50
            WHEN 'justice-lu'   THEN 50
            WHEN 'legilux'      THEN 50
            WHEN 'hudoc-esc'    THEN 50
            WHEN 'undl'         THEN 50
            WHEN 'icj'          THEN 50
            WHEN 'scc-csc'      THEN 50
            WHEN 'fca-caf'      THEN 50
            WHEN 'fc-cf'        THEN 50
            WHEN 'tcc-cci'      THEN 50
            WHEN 'cmac-cacm'    THEN 50
            WHEN 'onca'         THEN 50
            WHEN 'juportal'     THEN 50
            WHEN 'rechtspraak'  THEN 50
            WHEN 'cce'          THEN 50
            WHEN 'cc-bj'        THEN 50
            WHEN 'african-court' THEN 50
            WHEN 'ccja'         THEN 50
            WHEN 'cassation-ci' THEN 50
            WHEN 'cndj-ci'      THEN 50
            WHEN 'cc-ma'        THEN 50
            WHEN 'cassation-tn' THEN 50
            WHEN 'cc-ci'        THEN 50
            WHEN 'hcc-mg'       THEN 50
            WHEN 'jurisprudence-mg' THEN 50
            WHEN 'journalofficiel-dj' THEN 50
            WHEN 'ariane-dce'   THEN 45
            WHEN 'juradm-site'  THEN 40
            WHEN 'cc-site'      THEN 40
            WHEN 'cc-dj'        THEN 40
            WHEN 'consiliaweb'  THEN 40
            WHEN 'dila-cass'    THEN 30
            WHEN 'dila-inca'    THEN 30
            WHEN 'dila-capp'    THEN 30
            WHEN 'entscheidsuche' THEN 30
            WHEN 'opencaselaw'  THEN 30
            WHEN 'a2aj'         THEN 30
            WHEN 'gallica'      THEN 25
            WHEN 'juricaf'      THEN 20
            WHEN 'rgd'          THEN 15
            WHEN 'contribution' THEN 10
            WHEN 'ddd-jurisprudence' THEN 8
            WHEN 'legalis'      THEN 5
            ELSE 0
        END
    ) VIRTUAL;

CREATE CONSTRAINT TRIGGER decision_sources_mirror_text
    AFTER INSERT OR UPDATE OF source_uid, lang, source, decision_id OR DELETE
    ON decision_sources DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION decision_text_mirror_trigger();

CREATE OR REPLACE FUNCTION lj_case_name_rank(src text) RETURNS int
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE src
        WHEN 'source' THEN 40
        WHEN 'wikimedia' THEN 30
        WHEN 'ce-list' THEN 20
        WHEN 'rgd' THEN 15
        WHEN 'doctrine' THEN 10
        WHEN 'renvoi' THEN 0
        ELSE -1
    END
$$;

