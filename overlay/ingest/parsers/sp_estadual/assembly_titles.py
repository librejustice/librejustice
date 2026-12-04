"""Verify abbreviated ALESP Assembly titles against the official instrument register."""
import re
from urllib.parse import urlsplit


def unique_registrations(db):
    return {row[0] for row in db.execute("""
        SELECT MIN(id) FROM acts
        WHERE json_extract(listing,'$.tipo') IN ('Ato do Presidente','Ato da Mesa','Decisão da Mesa')
        GROUP BY json_extract(listing,'$.tipo'), substr(json_extract(listing,'$.data'),-4),
                 json_extract(listing,'$.nuNorma')
        HAVING COUNT(*)=1
    """)}


def registered_caption(doc, heading, prose, url):
    from .normalize import fold
    kind = doc["doc_type"]
    names = {"ato.do.presidente": "ato", "ato.da.mesa": "ato", "decisao.da.mesa": "decisao"}
    parts = urlsplit(url)
    if kind not in names or parts.hostname != "www.al.sp.gov.br":
        return False
    if not parts.path.startswith(f"/repositorio/legislacao/{kind}/"):
        return False
    caption = fold(heading).replace(".", "").strip()
    number = re.escape(doc["number"])
    year, month, day = doc["date"].split("-")
    label = rf"{names[kind]}\s+n[o°]?\s*0*{number}\s*,?\s*"
    typed_date = rf"(?:de\s+)?0?{int(day)}/0?{int(month)}/{year}"
    if re.fullmatch(label + typed_date, caption):
        return True
    suffix = r"(?:,?\s+da mesa)?" if kind.endswith(".mesa") else ""
    if not re.fullmatch(label + rf"(?:/\s*|de\s+){year}" + suffix, caption):
        return False
    beginning = fold(prose).lstrip()
    issuer = "presidente da assembleia legislativa" if kind == "ato.do.presidente" else "mesa da assembleia legislativa"
    return bool(re.search(r"\b" + issuer + r"\b", beginning[:1000]))
