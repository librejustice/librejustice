# PNCP publication acquisition

Run the overlay module with Python 3, psycopg 3 and LIBREJUSTICE_DB_URL pointing to a migrated native database. The scope is one UF and one PNCP modality. Each invocation resumes the same start date, UF and modality. Schedule the same command to continue from the last committed page.

    python3 -m overlay.native.pncp --start 2026-10-01 --uf SP --mode 6 --max-pages 30

Use --end YYYY-MM-DD for bounded history. The current São Paulo calendar day is rescanned on the next run. To revisit an earlier day's updated notices, run a bounded window with a different start date or replay a fresh capture. Publication discovery alone cannot detect every amendment to an old publication.

To replay a captured page without moving the acquisition cursor, supply its exact query scope and page number.

    python3 -m overlay.native.pncp --start 2026-10-01 --uf SP --mode 6 --page 1 --capture overlay/fixtures/raw/pncp/20261001-SP-6-1.json

The October and December fixtures each contain ten rows. Their publisher totals were 303 and 69 respectively. The PNCP source channel keeps the complete control number, including the slash. The source evidence table retains the query URL, SHA-256 and response bytes. The native market details retain the publisher row including submission times, status, estimated and homologated totals. The buyer edge uses the publisher CNPJ. The separate nationwide Compras.gov.br sample has a different publisher and schema and is outside this feed.

Run the integration test once per fresh, isolated database after lj-ingest migrate.

    python3 -m unittest overlay.native.test_pncp
