//! The Journal officiel of the sites one CMS serves for the Secrétariat général du gouvernement
//! of Mali and of Mauritania: the issues their listings give, and a text layer read by column.

use std::sync::LazyLock;

use regex::Regex;

/// One site and the journal it publishes.
#[derive(Debug)]
pub struct JoSite {
    pub base: &'static str,
    /// The listing's first page, under `base`.
    pub listing: &'static str,
    /// The country's ISO code, the prefix of its texts' uids.
    pub country: &'static str,
    pub journal: &'static str,
    /// The source its texts' articles carry.
    pub source: &'static str,
    /// The state the journal's title names.
    pub state: &'static str,
}

pub const JO_ML: JoSite = JoSite {
    base: "https://sgg-mali.ml",
    listing: "fr/journal-officiel/le-journal-officiel.html",
    country: "ML",
    journal: "JO-ML",
    source: "jo-ml",
    state: "République du Mali",
};

pub const JO_MR: JoSite = JoSite {
    base: "https://msgg.gov.mr",
    listing: "fr/journal-officiel/le-journal-officiel.html",
    country: "MR",
    journal: "JO-MR",
    source: "jo-mr",
    state: "République islamique de Mauritanie",
};

/// One issue as a site lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoSggIssue {
    /// The file's path on the site, `JO/2016/mali-jo-2016-42.pdf`.
    pub path: String,
    /// The year and the number, as the listing prints them: `2016-42`, `2025-31b`, `2026-1597bis`.
    pub number: String,
    pub special: bool,
    /// `YYYY-MM-DD`.
    pub day: String,
}

impl JoSggIssue {
    pub fn url(&self, site: &JoSite) -> String {
        format!("{}/{}", site.base, self.path)
    }

    /// The issue's number as a key: `2016-42`, `2016-10-SP` for a special issue.
    pub fn key(&self) -> String {
        let number = self.number.to_uppercase();
        match self.special {
            true => format!("{number}-SP"),
            false => number,
        }
    }

    pub fn year(&self) -> i32 {
        self.day[..4]
            .parse()
            .expect("a listed day starts with its year")
    }

    /// The file's name without its extension, `mali-jo-2016-42`.
    pub fn stem(&self) -> &str {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path);
        name.strip_suffix(".pdf").unwrap_or(name)
    }
}

static ANCHOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<a\b[^>]*?href=['"](?:https?://[^/'"]+)?/?(JO/\d{4}/[^'"]+?\.pdf)['"][^>]*>(.*?)</a>"#)
        .expect("regex")
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("regex"));
/// `JO n°2026-10 spécial du 20/10/2026`, `Journal officiel n°2026-1597 bis du 15/01/2026`, and on
/// Mali's special issues' page `Journal Officiel 2026-10-spécial du 20/10/2026`.
static LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:JO|Journal\s+Officiel)\s*(?:n\s*°)?\s*(\d{4})\s*-\s*(\d+)\s*(bis|[a-z])?\s*-?\s*(sp[ée]cial)?\s+du\s+(\d{2})/(\d{2})/(\d{4})")
        .expect("regex")
});

/// The issues a listing page links, each file once, in the page's order.
pub fn jo_sgg_listing(html: &str) -> Vec<JoSggIssue> {
    let mut out: Vec<JoSggIssue> = Vec::new();
    for a in ANCHOR.captures_iter(html) {
        let path = a[1].to_string();
        let text = TAG.replace_all(&a[2], " ");
        let text = html_escape::decode_html_entities(&text).replace('\u{a0}', " ");
        let Some(l) = LABEL.captures(&text) else {
            continue;
        };
        if out.iter().any(|i| i.path == path) {
            continue;
        }
        let suffix = l
            .get(3)
            .map_or(String::new(), |m| m.as_str().to_lowercase());
        out.push(JoSggIssue {
            path,
            number: format!("{}-{}{suffix}", &l[1], &l[2]),
            special: l.get(4).is_some(),
            day: format!("{}-{}-{}", &l[7], &l[6], &l[5]),
        });
    }
    out
}

/// The other pages of the site's listing that `html` links: Mali's `/1/67/fr/…`, Mauritania's
/// `fr/…?page=1&row=1649`.
pub fn jo_sgg_pages(site: &JoSite, html: &str) -> Vec<String> {
    static PAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"href=['"](?:https?://[^/'"]+)?/((?:\d+/\d+/)?fr/[a-z-]+/[a-z-]+\.html)(\?page=\d+(?:&amp;|&)row=\d+)?['"]"#)
            .expect("regex")
    });
    let mut out: Vec<String> = Vec::new();
    for c in PAGE.captures_iter(html) {
        let (path, query) = (&c[1], c.get(2).map_or("", |m| m.as_str()));
        let paged = path != site.listing || !query.is_empty();
        if !path.ends_with(site.listing) || !paged {
            continue;
        }
        let url = format!("{}/{path}{}", site.base, query.replace("&amp;", "&"));
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// A block of a page's text layer: its box and its lines.
struct Block {
    x0: f64,
    y0: f64,
    x1: f64,
    lines: Vec<String>,
}

#[derive(PartialEq)]
enum Side {
    Left,
    Right,
    Across,
}

static PAGE_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<page width="([0-9.]+)""#).expect("regex"));
static BLOCK_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<block xMin="([0-9.]+)" yMin="([0-9.]+)" xMax="([0-9.]+)""#).expect("regex")
});
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<word [^>]*>([^<]*)</word>").expect("regex"));

fn words(line: &str) -> String {
    WORD.captures_iter(line)
        .map(|w| html_escape::decode_html_entities(&w[1]).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A page's blocks in reading order: a block across the middle ends the band of columns above
/// it, each band is read left column first, and a block that starts at the gutter is the right's.
fn read_page(width: f64, mut blocks: Vec<Block>) -> String {
    let (middle, slack) = (width / 2.0, width * 0.02);
    let side = |b: &Block| {
        if b.x0 >= middle - slack {
            Side::Right
        } else if b.x1 <= middle + slack {
            Side::Left
        } else {
            Side::Across
        }
    };
    blocks.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut out: Vec<&Block> = Vec::new();
    let mut band: Vec<&Block> = Vec::new();
    for b in &blocks {
        if side(b) == Side::Across {
            out.extend(band.iter().copied().filter(|b| side(b) == Side::Left));
            out.extend(band.iter().copied().filter(|b| side(b) == Side::Right));
            band.clear();
            out.push(b);
        } else {
            band.push(b);
        }
    }
    out.extend(band.iter().copied().filter(|b| side(b) == Side::Left));
    out.extend(band.iter().copied().filter(|b| side(b) == Side::Right));
    out.iter()
        .map(|b| b.lines.join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The text of each page of `pdftotext -bbox-layout`'s answer, column by column: poppler's own
/// order interleaves the paragraphs of the site's two columns.
pub fn jo_sgg_layer(xhtml: &str) -> Vec<String> {
    let mut pages = Vec::new();
    for page in xhtml.split("<page ").skip(1) {
        let page = format!("<page {page}");
        let Some(width) = PAGE_OPEN
            .captures(&page)
            .and_then(|c| c[1].parse::<f64>().ok())
        else {
            continue;
        };
        let mut blocks = Vec::new();
        for block in page.split("<block ").skip(1) {
            let block = format!("<block {block}");
            let Some(c) = BLOCK_OPEN.captures(&block) else {
                continue;
            };
            let coordinate = |i: usize| c[i].parse::<f64>().unwrap_or(0.0);
            let lines: Vec<String> = block
                .split("<line ")
                .skip(1)
                .map(words)
                .filter(|l| !l.is_empty())
                .collect();
            if !lines.is_empty() {
                blocks.push(Block {
                    x0: coordinate(1),
                    y0: coordinate(2),
                    x1: coordinate(3),
                    lines,
                });
            }
        }
        pages.push(read_page(width, blocks));
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_gives_each_file_its_number_day_and_kind() {
        let html = r#"<a href='https://sgg-mali.ml/JO/2026/mali-jo-2026-26-2.pdf' class='jolink' target='_blank'><span class="JO-spe"><i class="material-icons dp24">subject</i>JO n°2026-26 <small> du 06/11/2026</small>&nbsp;</span></a><a href='https://sgg-mali.ml/JO/2026/mali-jo-2026-10-sp.pdf' class='jolink'><span class="JO-normal"><i>subject</i>JO n°2026-10&nbsp;<small>sp&eacute;cial du 20/10/2026</small></span></a><a href='https://sgg-mali.ml/JO/2025/mali-jo-2025-31-bis.pdf'><span>JO n°2025-31b <small> du 21/11/2025</small></span></a>
<h4><a style='x' href='https://sgg-mali.ml/JO/2023/mali-jo-2023-15-sp.pdf' target='_blank'>&nbsp;<i class='material-icons dp24'>subject</i> &nbsp;Journal Officiel 2023-15-spécial du 27/12/2023</a></h4><a href='https://sgg-mali.ml/JO/2026/mali-jo-2026-26-2.pdf'>JO n°2026-26 du 06/11/2026</a>"#;
        let issues = jo_sgg_listing(html);
        let got: Vec<(&str, String, &str)> = issues
            .iter()
            .map(|i| (i.path.as_str(), i.key(), i.day.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "JO/2026/mali-jo-2026-26-2.pdf",
                    "2026-26".to_string(),
                    "2026-11-06"
                ),
                (
                    "JO/2026/mali-jo-2026-10-sp.pdf",
                    "2026-10-SP".to_string(),
                    "2026-10-20"
                ),
                (
                    "JO/2025/mali-jo-2025-31-bis.pdf",
                    "2025-31B".to_string(),
                    "2025-11-21"
                ),
                (
                    "JO/2023/mali-jo-2023-15-sp.pdf",
                    "2023-15-SP".to_string(),
                    "2023-12-27"
                ),
            ]
        );
        assert_eq!(issues[0].stem(), "mali-jo-2026-26-2");
    }

    #[test]
    fn mauritania_s_listing_gives_its_bis_issues_and_both_sites_their_other_pages() {
        let mr = r#"<li><a href="https://msgg.gov.mr/JO/2026/mauritanie-jo-2026-1597-bis.pdf" target="_blank" class="link-jo"><span class="tag">JO</span><span class="name">
            Journal officiel n°2026-1597 bis du 15/01/2026          </span></a></li>
            <a href="/fr/journal-officiel/le-journal-officiel.html?page=0&amp;row=1649">1</a>
            <a href="/fr/journal-officiel/le-journal-officiel.html?page=2&amp;row=1649">3</a>
            <a href="/fr/journal-officiel/les-codes-consolides.html">Codes</a>"#;
        let issues = jo_sgg_listing(mr);
        assert_eq!(issues[0].key(), "2026-1597BIS");
        assert_eq!(issues[0].day, "2026-01-15");
        assert_eq!(
            jo_sgg_pages(&JO_MR, mr),
            vec![
                "https://msgg.gov.mr/fr/journal-officiel/le-journal-officiel.html?page=0&row=1649",
                "https://msgg.gov.mr/fr/journal-officiel/le-journal-officiel.html?page=2&row=1649",
            ]
        );
        let ml = r#"<div id="paging"><span>1</span> <a href="http://sgg-mali.ml/1/67/fr/journal-officiel/le-journal-officiel.html">2</a> <a href="https://sgg-mali.ml/fr/journal-officiel/le-journal-officiel.html">JO</a> <a href="http://sgg-mali.ml/1/355/fr/journaux-speciaux/journaux-speciaux.html">2</a></div>"#;
        assert_eq!(
            jo_sgg_pages(&JO_ML, ml),
            vec!["https://sgg-mali.ml/1/67/fr/journal-officiel/le-journal-officiel.html"]
        );
    }

    #[test]
    fn a_two_column_page_is_read_left_column_first_within_each_band() {
        let block = |x0: f64, y0: f64, x1: f64, text: &str| {
            let words: String = text
                .split(' ')
                .map(|w| format!(r#"<word xMin="0" yMin="0" xMax="0" yMax="0">{w}</word>"#))
                .collect();
            format!(
                r#"<block xMin="{x0}" yMin="{y0}" xMax="{x1}" yMax="0"><line xMin="0" yMin="0" xMax="0" yMax="0">{words}</line></block>"#
            )
        };
        let xhtml = format!(
            r#"<doc><page width="595.000000" height="842.000000"><flow>{}{}{}{}{}{}{}</flow></page></doc>"#,
            block(167.0, 27.0, 443.0, "JOURNAL OFFICIEL"),
            block(305.0, 67.0, 540.0, "Article 8 : La cessation"),
            block(293.0, 80.0, 307.0, "Loi"),
            block(56.0, 67.0, 287.0, "LOI N°2016-046/ DU 23 SEPTEMBRE 2016"),
            block(56.0, 91.0, 287.0, "Article 1er : La pr&#233;sente loi"),
            block(305.0, 91.0, 540.0, "Article 9 : Le Bureau"),
            block(56.0, 700.0, 540.0, "ANNONCES ET COMMUNICATIONS"),
        );
        assert_eq!(
            jo_sgg_layer(&xhtml),
            vec!["JOURNAL OFFICIEL\n\nLOI N°2016-046/ DU 23 SEPTEMBRE 2016\n\nArticle 1er : La présente loi\n\nArticle 8 : La cessation\n\nLoi\n\nArticle 9 : Le Bureau\n\nANNONCES ET COMMUNICATIONS"]
        );
    }
}
