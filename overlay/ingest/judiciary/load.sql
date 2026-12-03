-- Run psql from the directory holding the two staged CSVs.
\set ON_ERROR_STOP on
BEGIN;
CREATE TEMP TABLE cnj_stage(uid text PRIMARY KEY, label text, source_url text) ON COMMIT DROP;
\copy cnj_stage FROM 'cnj.csv' WITH (FORMAT csv)
INSERT INTO entity(uid, nature, denomination, active, category, denominations)
SELECT uid, 'morale_publique', label, true, 'personnes_publiques',
       jsonb_build_array(jsonb_build_object('d', label, 'src', source_url))
FROM cnj_stage
ON CONFLICT (uid) DO UPDATE SET denomination = excluded.denomination,
    denominations = excluded.denominations
WHERE (entity.denomination, entity.denominations)
    IS DISTINCT FROM (excluded.denomination, excluded.denominations);

INSERT INTO journal(code, label, publisher, languages)
VALUES ('DJE-STJ', 'Diário da Justiça', 'Superior Tribunal de Justiça', ARRAY['pt'])
ON CONFLICT (code) DO NOTHING;
CREATE TEMP TABLE stj_stage(uid text PRIMARY KEY, nature text, docket text, published date, url text) ON COMMIT DROP;
\copy stj_stage FROM 'stj.csv' WITH (FORMAT csv)
INSERT INTO text_publication(text_uid, language, status, journal_code, nature, title, date_publi, url)
SELECT uid, 'pt', 'official', 'DJE-STJ', nature, nature || ' — ' || docket, published, url
FROM stj_stage
ON CONFLICT (text_uid, language) DO UPDATE SET nature = excluded.nature, title = excluded.title,
    date_publi = excluded.date_publi, url = excluded.url
WHERE (text_publication.nature, text_publication.title, text_publication.date_publi, text_publication.url)
    IS DISTINCT FROM (excluded.nature, excluded.title, excluded.date_publi, excluded.url);
COMMIT;
