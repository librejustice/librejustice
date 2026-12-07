//! Where each fonds keeps its files in the bucket.

pub fn ddd(explnum: u64) -> String {
    format!("ddd/{explnum}.pdf")
}

/// A CNDA decision's file, now and then a DOCX despite the extension.
pub fn cnda(numero: &str) -> String {
    format!("cnda/{numero}.pdf")
}

/// A recueil as the prefecture served it, one object per version of the file at its URL.
pub fn raa(id: i64, checksum: i64) -> String {
    format!("raa/{:016x}/{:016x}.pdf", id as u64, checksum as u64)
}

/// A local authority's act as its publisher served it, one object per version of the file at its URL.
pub fn acte(id: i64, checksum: i64) -> String {
    format!("actes/{:016x}/{:016x}.pdf", id as u64, checksum as u64)
}

/// The text of each page of that file, a JSON array of strings, `null` for a page awaiting the OCR.
pub fn acte_pages(id: i64, checksum: i64) -> String {
    format!(
        "actes/{:016x}/{:016x}.pages.json.zst",
        id as u64, checksum as u64
    )
}

/// A Conseil du contentieux des étrangers arrêt's PDF, by its number.
pub fn cce(number: u32) -> String {
    format!("cce/{number}.pdf")
}

/// An International Court of Justice PDF, by the site's file name, `143-20120203-JUD-01-00-FR.pdf`.
pub fn icj(file: &str) -> String {
    format!("icj/{file}")
}

/// A Belgian Conseil d'État arrêt's PDF in a language, by its number and the site's code, `fr`.
pub fn raadvst(number: u32, language: &str) -> String {
    format!("raadvst-consetat/{number}/{language}.pdf")
}

/// A ministry bulletin's text, its own document as the site served it.
pub fn bulletin(site: &str, native_id: &str) -> String {
    format!("bo/{site}/{native_id}.pdf")
}

/// A bulletin issue its texts were cut from, by the xxh3-64 of its URL.
pub fn bulletin_issue(site: &str, url_hash: u64) -> String {
    format!("bo/{site}/issues/{url_hash:016x}.pdf")
}

/// A DILA archive, stock or increment, by its fund's infix and the name the DILA gives it.
pub fn dila(infix: &str, name: &str) -> String {
    format!("dila/{infix}/{name}")
}

/// An archived copy of what a JuriCAF page links: `url.zst`, `html.zst`, `pdf`, or the markdown
/// `ocr.md.zst` of a scan read before its OCR answer was kept.
pub fn juricaf(slug: &str, ext: &str) -> String {
    format!("juricaf/{slug}.{ext}")
}

/// A file an administrative court's site links, by the id the site gives it and its format; a
/// Word 97 file is put under `.zst` beside it.
pub fn juradm_site(court: &str, id: &str, format: &str) -> String {
    format!("juradm/{court}/{id}.{format}")
}

/// A file a court's site links, by the site's source and the id it gives the decision.
pub fn court_site(source: &str, id: &str, ext: &str) -> String {
    format!("court-sites/{source}/{id}.{ext}")
}

/// A deed (`acte`) or annual accounts (`bilan`) a company filed at the INPI.
pub fn inpi(siren: &str, kind: &str, id: &str) -> String {
    format!("inpi/{siren}/{kind}/{id}.pdf")
}

/// A Journal officiel issue's file from a Secrétariat général du gouvernement's site, by the
/// journal's source and the file's path under the site's `JO/`.
pub fn jo_sgg(source: &str, path: &str) -> String {
    format!("{source}/{path}")
}

/// A Tunisian Journal officiel issue's PDF in a language, `fr` or `ar`, by its year and its number
/// on three digits, `010`.
pub fn jort_pdf(language: &str, year: i32, number: &str) -> String {
    format!("{}.pdf", jort(language, year, number))
}

/// The markdown jort.tn's OCR reads from that issue.
pub fn jort_markdown(language: &str, year: i32, number: &str) -> String {
    format!("{}.md.zst", jort(language, year, number))
}

/// Mistral's OCR answer for that issue.
pub fn jort_ocr(language: &str, year: i32, number: &str) -> String {
    ocr(&jort(language, year, number))
}

fn jort(language: &str, year: i32, number: &str) -> String {
    format!("jort/{language}/{year}/{number}")
}

/// A Togo Journal officiel issue's file, by the id jo.gouv.tg gives the issue.
pub fn jo_tg(id: u64) -> String {
    format!("jo-tg/{id}.pdf")
}

/// A document of Benin's SGG documentheque, by the id its listing gives it.
pub fn sgg_bj(id: u64) -> String {
    format!("sgg-bj/{id}.pdf")
}

/// Mistral's OCR answer for the file at `file`, kept beside it.
pub fn ocr(file: &str) -> String {
    format!("{file}.ocr.json.zst")
}

/// Mistral's OCR answer for page `page` of the file at `file`, counted from 1.
pub fn ocr_page(file: &str, page: u32) -> String {
    format!("{file}.ocr/{page}.json.zst")
}

/// Mistral's OCR answer for a circulaire's scan, whose PDF stays in DILA's stock.
pub fn circulaire_ocr(id: &str) -> String {
    format!("circulaires/{id}.ocr.json.zst")
}

/// Mistral's OCR answer for a company agreement's file of images, whose file stays in the DILA's
/// archive.
pub fn acco_ocr(id: &str) -> String {
    format!("acco/{id}.ocr.json.zst")
}

/// Mistral's OCR answer for a ConsiliaWeb opinion's scan, whose PDF stays on the site.
pub fn consiliaweb_ocr(number: &str) -> String {
    format!("consiliaweb/{number}.ocr.json.zst")
}

/// Mistral's OCR answer for an entscheidsuche document's scan, or for a printed report's file whose
/// text layer a run refused, whose PDF stays at the index.
pub fn entscheidsuche_ocr(id: &str) -> String {
    format!("entscheidsuche/{id}.ocr.json.zst")
}

/// An AMF Commission des sanctions decision's file, the version its page serves last.
pub fn amf(number: &str) -> String {
    format!("amf/{number}.pdf")
}

/// The text of conclusions in one language, zstd-compressed: `uid` is the CELEX at
/// EUR-Lex, `<case number>@<reading date>` at ArianeWeb.
pub fn conclusions_text(source: &str, uid: &str, lang: &str) -> String {
    format!("conclusions/{source}/{uid}/{lang}.txt.zst")
}

/// Conclusions as their source served them, a PDF at ArianeWeb.
pub fn conclusions_pdf(source: &str, uid: &str) -> String {
    format!("conclusions/{source}/{uid}.pdf")
}

/// A Sénat report's single page as the site served it, by its folder, `l25-762`.
pub fn senat_report(folder: &str) -> String {
    format!("parlement/senat/rap/{folder}_mono.html.zst")
}

/// An Assemblée document's page from its open data, by its uid, `RAPPANR5L17B0941`.
pub fn an_document(uid: &str) -> String {
    format!("parlement/an/opendata/{uid}.html.zst")
}

/// A file a Lexpol text's page links, by the text's and the document's ids, `lexpol/181167/217885.doc`.
pub fn lexpol(id: u64, document: u64, extension: &str) -> String {
    format!("lexpol/{id}/{document}.{extension}")
}
