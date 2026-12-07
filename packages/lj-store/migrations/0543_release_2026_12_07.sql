-- 0527_decision_chunks_scope_seat_vectors.sql
SET max_parallel_maintenance_workers = 2;
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_fr ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (probes = '40', options = $o$
rerank_in_table = true
[build.internal]
lists = [1182]
build_threads = 4
spherical_centroids = true
$o$) WHERE scope_seat = 'FR';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ch ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (probes = '80', options = $o$
rerank_in_table = true
[build.internal]
lists = [361]
build_threads = 4
spherical_centroids = true
$o$) WHERE scope_seat = 'CH';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_be ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (probes = '40', options = $o$
rerank_in_table = true
[build.internal]
lists = [144]
build_threads = 4
spherical_centroids = true
$o$) WHERE scope_seat = 'BE';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ca ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (probes = '40', options = $o$
rerank_in_table = true
[build.internal]
lists = [117]
build_threads = 4
spherical_centroids = true
$o$) WHERE scope_seat = 'CA';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_nl ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (probes = '40', options = $o$
rerank_in_table = true
[build.internal]
lists = [90]
build_threads = 4
spherical_centroids = true
$o$) WHERE scope_seat = 'NL';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_eu ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (probes = '40', options = $o$
rerank_in_table = true
[build.internal]
lists = [43]
build_threads = 4
spherical_centroids = true
$o$) WHERE scope_seat = 'EU';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_lu ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (probes = '40', options = $o$
rerank_in_table = true
[build.internal]
lists = [31]
build_threads = 4
spherical_centroids = true
$o$) WHERE scope_seat = 'LU';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_intl_cedh ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (probes = '40', options = $o$
rerank_in_table = true
[build.internal]
lists = [30]
build_threads = 4
spherical_centroids = true
$o$) WHERE scope_seat = 'INTL.CEDH';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_bj ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'BJ';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_sn ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'SN';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_mc ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'MC';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_tn ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'TN';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_mg ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'MG';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ma ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'MA';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ci ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'CI';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ohada ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'OHADA';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ml ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'ML';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_intl_ceds ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'INTL.CEDS';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_unionafricaine ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'UNIONAFRICAINE';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ne ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'NE';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_cm ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'CM';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_td ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'TD';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_dz ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'DZ';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_tg ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'TG';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_bf ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'BF';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_cedeao ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'CEDEAO';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_bg ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'BG';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_uemoa ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'UEMOA';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_cemac ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'CEMAC';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_gn ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'GN';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ht ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'HT';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_cg ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'CG';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_ga ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'GA';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_cd ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'CD';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_mr ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'MR';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_cf ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'CF';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_dj ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'DJ';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_lb ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'LB';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_bi ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'BI';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_km ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'KM';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_eg ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'EG';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_rw ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'RW';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_st ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'ST';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_hu ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'HU';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_mu ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'MU';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_intl_cij ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'INTL.CIJ';
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS chunks_vec_intl_onu ON decision_chunks
USING vchordrq (embedding rabitq8_cosine_ops)
WITH (options = $o$
rerank_in_table = true
[build.internal]
lists = []
$o$) WHERE scope_seat = 'INTL.ONU';
RESET max_parallel_maintenance_workers;
ANALYZE decision_chunks;

-- 0528_decisions_sync_chunks_meta_always.sql
DO $$
BEGIN
    PERFORM set_config('lock_timeout', '200ms', true);
    FOR attempt IN 1..300 LOOP
        BEGIN
            LOCK TABLE decisions IN SHARE ROW EXCLUSIVE MODE;
            RETURN;
        EXCEPTION WHEN lock_not_available THEN
            PERFORM pg_sleep(1);
        END;
    END LOOP;
    RAISE EXCEPTION 'decisions: no lock in 300 attempts';
END
$$;

ALTER TABLE decisions ENABLE ALWAYS TRIGGER decisions_sync_chunks_meta;

-- 0530_parliament_passage_vector_vec.sql
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS parliament_passage_vector_vec ON parliament_passage_vector
USING vchordrq (embedding rabitq4_cosine_ops)
WITH (options = $$
[build.internal]
lists = [400]
build_threads = 4
spherical_centroids = true
$$);
ANALYZE parliament_passage_vector;

-- 0534_chunks_vec_probes.sql
DO $$
BEGIN
    PERFORM set_config('lock_timeout', '200ms', true);
    FOR attempt IN 1..300 LOOP
        BEGIN
            ALTER INDEX chunks_vec SET (probes = '200');
            RETURN;
        EXCEPTION WHEN lock_not_available THEN
            PERFORM pg_sleep(1);
        END;
    END LOOP;
    RAISE EXCEPTION 'chunks_vec: no lock in 300 attempts';
END
$$;

-- 0536_decision_chunks_seat_paths.sql
DO $$
BEGIN
    PERFORM set_config('lock_timeout', '200ms', true);
    FOR attempt IN 1..300 LOOP
        BEGIN
            LOCK TABLE decision_chunks IN ACCESS EXCLUSIVE MODE;
            RETURN;
        EXCEPTION WHEN lock_not_available THEN
            PERFORM pg_sleep(1);
        END;
    END LOOP;
    RAISE EXCEPTION 'decision_chunks: no lock in 300 attempts';
END
$$;

ALTER TABLE decision_chunks ADD COLUMN seat_paths text[];

CREATE OR REPLACE FUNCTION sync_chunks_decision_meta()
RETURNS trigger LANGUAGE plpgsql AS $fn$
BEGIN
    UPDATE decision_chunks SET
        publication_codes = NEW.publication_codes,
        date_lecture      = NEW.date_lecture,
        scope_seat        = scope_seat(NEW.seat_paths),
        seat_paths        = NEW.seat_paths
    WHERE decision_id = NEW.id;
    RETURN NULL;
END;
$fn$;

-- 0537_publication_passage.sql
SET LOCAL lock_timeout = '5s';
CREATE TABLE publication_passage (
    issue_uid TEXT NOT NULL,
    language TEXT NOT NULL,
    passage_index INT NOT NULL,
    acts TEXT[] NOT NULL,
    spans INT4RANGE[] NOT NULL,
    embedding rabitq8(1024) NOT NULL,
    PRIMARY KEY (issue_uid, language, passage_index),
    FOREIGN KEY (issue_uid, language) REFERENCES journal_issue (issue_uid, language) ON DELETE CASCADE
);
ALTER TABLE journal_issue
    ADD COLUMN content_version BIGINT NOT NULL DEFAULT 1,
    ADD COLUMN embedded_version BIGINT;

CREATE FUNCTION lj_issue_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.title, NEW.toc) IS DISTINCT FROM (OLD.title, OLD.toc) THEN
        NEW.content_version := OLD.content_version + 1;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER journal_issue_changed BEFORE UPDATE OF title, toc ON journal_issue
    FOR EACH ROW EXECUTE FUNCTION lj_issue_changed();

CREATE FUNCTION lj_publication_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        UPDATE journal_issue i SET content_version = i.content_version + 1
        FROM (SELECT DISTINCT issue_uid, language FROM new_rows) c
        WHERE i.issue_uid = c.issue_uid AND i.language = c.language;
    ELSIF TG_OP = 'DELETE' THEN
        UPDATE journal_issue i SET content_version = i.content_version + 1
        FROM (SELECT DISTINCT issue_uid, language FROM old_rows) c
        WHERE i.issue_uid = c.issue_uid AND i.language = c.language;
    ELSE
        UPDATE journal_issue i SET content_version = i.content_version + 1
        FROM (SELECT n.issue_uid AS a, o.issue_uid AS b, n.language
              FROM new_rows n JOIN old_rows o ON o.id = n.id
              WHERE (n.issue_uid, n.issue_rank, n.title, n.title_full, n.blocks, n.structure,
                     n.sections, n.articles, n.body)
                    IS DISTINCT FROM
                    (o.issue_uid, o.issue_rank, o.title, o.title_full, o.blocks, o.structure,
                     o.sections, o.articles, o.body)) c
        WHERE i.issue_uid IN (c.a, c.b) AND i.language = c.language;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER text_publication_inserted AFTER INSERT ON text_publication
    REFERENCING NEW TABLE AS new_rows FOR EACH STATEMENT EXECUTE FUNCTION lj_publication_changed();
CREATE TRIGGER text_publication_updated AFTER UPDATE ON text_publication
    REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows
    FOR EACH STATEMENT EXECUTE FUNCTION lj_publication_changed();
CREATE TRIGGER text_publication_deleted AFTER DELETE ON text_publication
    REFERENCING OLD TABLE AS old_rows FOR EACH STATEMENT EXECUTE FUNCTION lj_publication_changed();

-- 0538_journal_ruling_source_rank.sql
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
            WHEN 'jorf'         THEN 45
            WHEN 'bulletin'     THEN 45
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

INSERT INTO facet_value (uid, facet, label, abbr, sort) VALUES
    ('jurisdiction_type:ARCOM', 'jurisdiction_type', 'Autorité de régulation de la communication audiovisuelle et numérique', 'Arcom', 16),
    ('jurisdiction_type:CRE', 'jurisdiction_type', 'Commission de régulation de l''énergie', 'CRE', 16),
    ('jurisdiction_type:ARCEP', 'jurisdiction_type', 'Autorité de régulation des communications électroniques, des postes et de la distribution de la presse', 'ARCEP', 16),
    ('jurisdiction_type:ART', 'jurisdiction_type', 'Autorité de régulation des transports', 'ART', 16),
    ('jurisdiction_type:ACPR', 'jurisdiction_type', 'Autorité de contrôle prudentiel et de résolution', 'ACPR', 16),
    ('jurisdiction_type:ANJ', 'jurisdiction_type', 'Autorité nationale des jeux', 'ANJ', 16),
    ('jurisdiction_type:CNESER', 'jurisdiction_type', 'Conseil national de l''enseignement supérieur et de la recherche', 'CNESER', 16),
    ('jurisdiction_type:CSE', 'jurisdiction_type', 'Conseil supérieur de l''éducation', 'CSE', 16);

-- 0543_decision_text_summary_unread.sql
-- lj:sans-transaction
CREATE INDEX CONCURRENTLY decision_text_summary_unread ON public.decision_text (decision_id) WHERE summary IS NULL AND summary_engine IS NULL;
-- lj:sans-transaction
DROP INDEX CONCURRENTLY public.decision_text_summary_missing;

