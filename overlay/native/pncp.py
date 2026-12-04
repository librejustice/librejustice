"""PNCP publication pages into the native market, source and buyer-edge tables."""

import argparse
import datetime as dt
import hashlib
import json
import os
import re
import urllib.parse
import urllib.request
from pathlib import Path
from zoneinfo import ZoneInfo

import psycopg
from psycopg.types.json import Jsonb

ENDPOINT = "https://pncp.gov.br/api/consulta/v1/contratacoes/publicacao"
BRASILIA = ZoneInfo("America/Sao_Paulo")


def page_url(day, uf, mode, page):
    date = day.strftime("%Y%m%d")
    return (
        ENDPOINT
        + "?"
        + urllib.parse.urlencode(
            dict(
                dataInicial=date,
                dataFinal=date,
                codigoModalidadeContratacao=mode,
                uf=uf,
                pagina=page,
                tamanhoPagina=10,
            )
        )
    )


def instant(value):
    if value is None:
        return None
    stamp = dt.datetime.fromisoformat(value)
    return stamp if stamp.tzinfo else stamp.replace(tzinfo=BRASILIA)


def persist(db, row, digest, url, day, uf, mode):
    buyer = row["orgaoEntidade"]
    cnpj = buyer["cnpj"]
    control = row["numeroControlePNCP"]
    year, sequence = row["anoCompra"], row["sequencialCompra"]
    if (
        not re.fullmatch(r"[0-9]{14}", cnpj)
        or control != f"{cnpj}-1-{sequence:06d}/{year}"
        or row["unidadeOrgao"]["ufSigla"] != uf
        or row["modalidadeId"] != mode
        or instant(row["dataPublicacaoPncp"]).date() != day
    ):
        raise ValueError(f"PNCP identity or query scope mismatch: {control}")
    source = "pncp:" + control
    uid = "marche:" + source.replace("/", "-")
    notice = f"https://pncp.gov.br/app/editais/{cnpj}/{year}/{sequence}"
    opened = instant(row.get("dataAberturaProposta"))
    details = dict(
        jurisdiction="BR",
        reference=control,
        procedure=row["modalidadeNome"],
        pncp=row,
        capture_sha256=digest,
        capture_url=url,
        liens=[dict(moteur="pncp", avis=notice)],
    )
    if opened:
        details["proposal_opening"] = opened.isoformat()
    estimate = row.get("valorTotalEstimado")
    if estimate is not None:
        details["montant_estime"] = dict(valeur=estimate, devise="BRL")
    homologated = row.get("valorTotalHomologado")
    if homologated is not None:
        details["valor_homologado"] = dict(valeur=homologated, devise="BRL")
    result = db.execute(
        """
        INSERT INTO annonce(uid,fond,titre,acteur_libelle,zones,date_publication,
                            echeance,url_action,details,description)
        VALUES (%s,'marche',%s,%s,%s,%s,%s,%s,%s,%s)
        ON CONFLICT(uid) DO UPDATE SET titre=excluded.titre,acteur_libelle=excluded.acteur_libelle,
            zones=excluded.zones,date_publication=excluded.date_publication,echeance=excluded.echeance,
            url_action=excluded.url_action,details=excluded.details,description=excluded.description
        WHERE annonce.details->'pncp'->>'dataAtualizacaoGlobal' IS NULL OR
            annonce.details->'pncp'->>'dataAtualizacaoGlobal' <= excluded.details->'pncp'->>'dataAtualizacaoGlobal'
        """,
        (
            uid,
            row["objetoCompra"],
            buyer["razaoSocial"],
            ["BR-" + uf],
            day,
            instant(row.get("dataEncerramentoProposta")),
            notice,
            Jsonb(details),
            row.get("informacaoComplementar"),
        ),
    )
    if result.rowcount:
        db.execute(
            """INSERT INTO annonce_source(source_uid,annonce_uid,url_avis,first_seen_at)
                      VALUES (%s,%s,%s,now()) ON CONFLICT(source_uid) DO NOTHING""",
            (source, uid, notice),
        )
        db.execute(
            """INSERT INTO annonce_entity(annonce_uid,entity_uid,role) VALUES (%s,%s,'acheteur')
                      ON CONFLICT DO NOTHING""",
            (uid, "cnpj:" + cnpj),
        )


def refresh(db, args):
    db.execute("SELECT pg_advisory_lock(hashtextextended('overlay.native.pncp',0))")
    db.execute("""CREATE TABLE IF NOT EXISTS jl_pncp_capture (
        url text, digest text, body bytea NOT NULL, PRIMARY KEY(url,digest));
        CREATE TABLE IF NOT EXISTS jl_pncp_cursor (
        scope text PRIMARY KEY, day date NOT NULL, page integer NOT NULL)""")
    scope = f"{args.start}/{args.uf}/{args.mode}"
    checkpoint = db.execute(
        "SELECT day,page FROM jl_pncp_cursor WHERE scope=%s", (scope,)
    ).fetchone()
    day, page = checkpoint or (args.start, 1)
    if args.capture:
        day, page = args.start, args.page
    today = dt.datetime.now(BRASILIA).date()
    processed = 0
    while day <= min(args.end or today, today):
        url = page_url(day, args.uf, args.mode, page)
        if args.capture:
            body = args.capture.read_bytes()
        else:
            with urllib.request.urlopen(url, timeout=60) as response:
                body = response.read()
                if not body and response.status != 204:
                    raise ValueError("empty response without HTTP 204")
        data = (
            json.loads(body)
            if body
            else {"data": [], "numeroPagina": page, "paginasRestantes": 0}
        )
        if data["numeroPagina"] != page or not isinstance(data["data"], list):
            raise ValueError("unexpected publication page")
        remaining = data["paginasRestantes"]
        if not isinstance(remaining, int) or remaining < 0:
            raise ValueError("invalid remaining page count")
        finished_today = day == today and remaining == 0
        digest = hashlib.sha256(body).hexdigest()
        with db.transaction():
            db.execute(
                "INSERT INTO jl_pncp_capture VALUES (%s,%s,%s) ON CONFLICT DO NOTHING",
                (url, digest, body),
            )
            for row in data["data"]:
                persist(db, row, digest, url, day, args.uf, args.mode)
            print(
                url,
                digest,
                len(data["data"]),
                "rows;",
                remaining,
                "pages remaining",
                flush=True,
            )
            if args.capture:
                return
            if remaining:
                page += 1
            elif day == today:
                page = 1
            else:
                day += dt.timedelta(days=1)
                page = 1
            db.execute(
                """INSERT INTO jl_pncp_cursor VALUES (%s,%s,%s) ON CONFLICT(scope)
                          DO UPDATE SET day=excluded.day,page=excluded.page""",
                (scope, day, page),
            )
        processed += 1
        if finished_today or processed == args.max_pages:
            return


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--start", type=dt.date.fromisoformat, required=True)
    parser.add_argument("--end", type=dt.date.fromisoformat)
    parser.add_argument("--uf", required=True)
    parser.add_argument("--mode", type=int, required=True)
    parser.add_argument("--capture", type=Path)
    parser.add_argument("--page", type=int, default=1)
    parser.add_argument(
        "--max-pages", type=int, help="commit at most this many pages per run"
    )
    args = parser.parse_args()
    if args.max_pages is not None and args.max_pages < 1:
        parser.error("--max-pages must be positive")
    with psycopg.connect(os.environ["LIBREJUSTICE_DB_URL"], autocommit=True) as db:
        refresh(db, args)
