//! The circulars of Luxembourg's CSSF as its site publishes them, with their French and English files.

use std::sync::LazyLock;

use regex::Regex;

/// A file of a circular, in the language its flag gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssfFile {
    pub language: &'static str,
    pub url: String,
}

/// A circular the page's title says amended (`modifie`) or repealed (`abroge`) the one it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssfEffect {
    pub verb: &'static str,
    pub series: String,
    pub number: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssfCircular {
    /// `CSSF`, `IML`, `CSSF-CPDI` or `CSSF-CODERES`.
    pub series: String,
    /// `12/552`.
    pub number: String,
    pub subject: Option<String>,
    pub published: Option<String>,
    pub updated: Option<String>,
    /// The day the CSSF archived it.
    pub archived: Option<String>,
    /// Marked obsolete or repealed in its title.
    pub repealed: bool,
    pub files: Vec<CssfFile>,
    pub effects: Vec<CssfEffect>,
}

impl CssfCircular {
    /// `Circulaire CSSF 12/552`, as a text cites it.
    pub fn name(&self) -> String {
        format!("Circulaire {} {}", self.series, self.number)
    }

    pub fn title(&self) -> String {
        match &self.subject {
            Some(subject) => format!("{} : {subject}", self.name()),
            None => self.name(),
        }
    }

    pub fn text_uid(&self) -> String {
        cssf_text_uid(&self.series, &self.number)
    }

    pub fn in_force(&self) -> bool {
        self.archived.is_none() && !self.repealed
    }
}

/// `LU/CSSF-12-552`.
pub fn cssf_text_uid(series: &str, number: &str) -> String {
    format!("LU/{series}-{}", number.replace('/', "-"))
}

static CATEGORY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<div class="main-category">\s*([^<]+?)\s*</div>"#).expect("regex")
});
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<h1 class="single-news__title">(.*?)</h1>"#).expect("regex")
});
static SUBTITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<div class="single-news__subtitle">(.*?)</div>"#).expect("regex")
});
static PUBLISHED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"single-news__date">\s*(?:<i[^>]*></i>)?\s*Publi\S+ le ([^<]+)</div>"#)
        .expect("regex")
});
static UPDATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"single-news__date-{2}updated">\s*Mis à jour le ([^<]+)</div>"#).expect("regex")
});
static ARCHIVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"single-news__date-{2}archived">\s*Archiv\S+ depuis ([^<]+)</"#).expect("regex")
});
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"class="doc-link-title"\s+href="([^"]+)""#).expect("regex"));
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("regex"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\s*circulaire\s+(CSSF-CPDI|CSSF-CODERES|CSSF|IML)\s+(\d{2,4})\s*/\s*(\d+)(.*)$",
    )
    .expect("regex")
});
/// `telle que modifiée par les circulaires CSSF 13/563, 14/597 et 16/642`.
static CLAUSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(modifiée par|complétée par|abrogée par)\s+(?:la |les )?circu\w*\s+([^()]*)")
        .expect("regex")
});
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:\b(CSSF-CPDI|CSSF-CODERES|CSSF|IML)\s+)?\b(\d{2,4})\s*/\s*(\d+)")
        .expect("regex")
});
static REPEALED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)obsol[èe]te|abrog[ée]e").expect("regex"));

fn text(html: &str) -> String {
    let bare = TAG.replace_all(html, " ");
    html_escape::decode_html_entities(&bare)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn date(raw: &str) -> Option<String> {
    lj_core::dates::parse_date_fr(raw.trim()).map(|d| d.to_string())
}

/// The language a file's flag gives: France's blue, the Union Jack.
fn language(flag: &str) -> Option<&'static str> {
    if flag.contains("#00267f") {
        Some("fr")
    } else if flag.contains("flag-uk") || flag.contains("#012169") {
        Some("en")
    } else {
        None
    }
}

/// The files the page lists before its related documents.
fn files(html: &str) -> Result<Vec<CssfFile>, String> {
    let Some(start) = html.find(r#"class="single-document-links"#) else {
        return Ok(Vec::new());
    };
    let block = &html[start..];
    let block = &block[..block.find("Documents connexes").unwrap_or(block.len())];
    let mut out = Vec::new();
    for part in block.split(r#"<div class="related-element-lang">"#).skip(1) {
        let flag = &part[..part.find("</div>").unwrap_or(part.len())];
        let language = language(flag).ok_or_else(|| "a file under an unknown flag".to_string())?;
        out.extend(LINK.captures_iter(part).map(|c| CssfFile {
            language,
            url: html_escape::decode_html_entities(&c[1]).into_owned(),
        }));
    }
    Ok(out)
}

fn effects(rest: &str, series: &str) -> Vec<CssfEffect> {
    let mut out = Vec::new();
    for clause in CLAUSE.captures_iter(rest) {
        let verb = match clause[1].to_lowercase().starts_with("abrog") {
            true => "abroge",
            false => "modifie",
        };
        let mut current = series.to_string();
        for r in REFERENCE.captures_iter(&clause[2]) {
            if let Some(s) = r.get(1) {
                current = s.as_str().to_uppercase();
            }
            out.push(CssfEffect {
                verb,
                series: current.clone(),
                number: format!("{}/{}", &r[2], &r[3]),
            });
        }
    }
    out
}

/// A circular's page, `None` for an annex's.
pub fn cssf_circular(html: &str) -> Result<Option<CssfCircular>, String> {
    let category = CATEGORY
        .captures(html)
        .map(|c| c[1].to_string())
        .ok_or("no category")?;
    if category != "Circulaire CSSF" {
        return Ok(None);
    }
    let title = TITLE
        .captures(html)
        .map(|c| text(&c[1]))
        .ok_or("no title")?;
    let named = NAMED
        .captures(&title)
        .ok_or_else(|| format!("no circular named in {title:?}"))?;
    let series = named[1].to_uppercase();
    let rest = &named[4];
    Ok(Some(CssfCircular {
        number: format!("{}/{}", &named[2], &named[3]),
        subject: SUBTITLE
            .captures(html)
            .map(|c| text(&c[1]))
            .filter(|s| !s.is_empty()),
        published: PUBLISHED.captures(html).and_then(|c| date(&c[1])),
        updated: UPDATED.captures(html).and_then(|c| date(&c[1])),
        archived: ARCHIVED.captures(html).and_then(|c| date(&c[1])),
        repealed: REPEALED.is_match(rest),
        files: files(html)?,
        effects: effects(rest, &series),
        series,
    }))
}

static SITEMAP_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<url><loc>([^<]+)</loc>(?:<lastmod>([^<]+)</lastmod>)?</url>").expect("regex")
});

/// The circulars' pages a sitemap of documents lists, with the day each was last modified.
pub fn cssf_sitemap(xml: &str) -> Vec<(String, String)> {
    SITEMAP_URL
        .captures_iter(xml)
        .filter(|c| c[1].contains("/fr/Document/circulaire-"))
        .map(|c| {
            (
                c[1].to_string(),
                c.get(2).map_or("", |m| m.as_str()).to_string(),
            )
        })
        .collect()
}

/// `circulaire-cssf-12-552`, the last segment of a page's address.
pub fn cssf_slug(url: &str) -> &str {
    url.trim_end_matches('/').rsplit('/').next().unwrap_or(url)
}

/// The circulars' own pages, an annex or a summary whose slug extends its circular's left out.
pub fn cssf_own_pages(pages: Vec<(String, String)>) -> Vec<(String, String)> {
    let slugs: std::collections::HashSet<String> = pages
        .iter()
        .map(|(url, _)| cssf_slug(url).to_string())
        .collect();
    pages
        .into_iter()
        .filter(|(url, _)| {
            let own = cssf_slug(url);
            !own.match_indices('-')
                .any(|(i, _)| slugs.contains(&own[..i]))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FR_FLAG: &str = r##"<svg viewBox="0 0 640 480"><g fill-rule="evenodd"><path fill="#fff" d="M0 0h640v480H0z"></path><path fill="#00267f" d="M0 0h213.337v480H0z"></path><path fill="#f31830" d="M426.662 0H640v480H426.662z"></path></g></svg>"##;
    /// The site's BEM modifier separator, two hyphens.
    const MODIFIER: &str = "-\u{2d}";
    const UK_FLAG: &str = r##"<svg viewBox="0 0 640 480"><defs><clipPath id="flag-uk-a-6b0d5b9ac34ba"><path fill-opacity=".67" d="M-85.333 0h682.67v512h-682.67z"></path></clipPath></defs><g clip-path="url(#flag-uk-a-6b0d5b9ac34ba)"><path fill="#006" d="M-256 0H768.02v512.01H-256z"></path></g></svg>"##;

    fn page(
        meta: &str,
        category: &str,
        title: &str,
        subtitle: &str,
        files: &[(&str, &str)],
    ) -> String {
        let files: String = files
            .iter()
            .map(|(flag, href)| {
                format!(r#"<div class="related-element file"> <div class="related-element-lang"> {flag} </div> <div class="related-element-items"> <span class="related-element-item"> <a class="doc-link-title" href="{href}" target="_blank" rel="noopener noreferrer"> <span>PDF</span> </a> </span> </div> </div>"#)
            })
            .collect();
        format!(
            r#"<div class="single-news__top-meta"> {meta} </div> <div class="content-section"> <div class="main-category"> {category} </div> <h1 class="single-news__title">{title}</h1> <div class="single-news__subtitle"> {subtitle} </div> <div class="single-document-links related-elements-container"> <ul class="related-documents"> <li class="related-document no-heading"> <div class="related-elements"> {files} </div> </li> </ul> </div> </div> <h2 class="single-document-links__title"> <i class="fas fa-book"></i> Documents connexes </h2> <div class="related-element-lang"> {FR_FLAG} </div> <a class="doc-link-title" href="/wp-content/uploads/Procedure_prudentielle_EC_fr.pdf">"#
        )
    }

    fn effects(c: &CssfCircular) -> Vec<String> {
        c.effects
            .iter()
            .map(|e| format!("{} {} {}", e.verb, e.series, e.number))
            .collect()
    }

    #[test]
    fn a_circular_in_force_lists_its_files_by_language_and_the_circulars_amending_it() {
        let html = page(
            &format!(r#"<div class="single-news__date"> <i class="far fa-calendar"></i> Publié le 11 décembre 2012</div> <div class="single-news__date single-news__date{MODIFIER}updated">Mis à jour le 29 août 2024</div>"#),
            "Circulaire CSSF",
            "Circulaire CSSF 12/552 (telle que modifiée par les circulaires CSSF 13/563, 14/597, 16/642, 16/647, 17/655, 20/750, 20/759, 21/785, 22/807 et 24/860)",
            "<p>Administration centrale, gouvernance interne et gestion des risques</p>",
            &[
                (FR_FLAG, "/wp-content/uploads/cssf12_552.pdf"),
                (UK_FLAG, "/wp-content/uploads/cssf12_552eng.pdf"),
            ],
        );
        let c = cssf_circular(&html).unwrap().unwrap();
        assert_eq!(c.text_uid(), "LU/CSSF-12-552");
        assert_eq!(
            c.title(),
            "Circulaire CSSF 12/552 : Administration centrale, gouvernance interne et gestion des risques"
        );
        assert_eq!(c.published.as_deref(), Some("2012-12-11"));
        assert_eq!(c.updated.as_deref(), Some("2024-08-29"));
        assert!(c.in_force());
        assert_eq!(
            c.files,
            [
                CssfFile {
                    language: "fr",
                    url: "/wp-content/uploads/cssf12_552.pdf".to_string()
                },
                CssfFile {
                    language: "en",
                    url: "/wp-content/uploads/cssf12_552eng.pdf".to_string()
                },
            ]
        );
        let amending = effects(&c);
        assert_eq!(amending.len(), 10);
        assert_eq!(amending[0], "modifie CSSF 13/563");
        assert_eq!(amending[9], "modifie CSSF 24/860");
    }

    #[test]
    fn an_archived_or_repealed_circular_is_out_of_force_and_names_what_repealed_it() {
        let html = page(
            &format!(r#"<strong class="single-news__date single-news__date{MODIFIER}archived"> Archivé depuis 20 mai 2026</strong> <div class="single-news__date"> Publié le 9 avril 2020</div>"#),
            "Circulaire CSSF",
            "Circulaire CSSF 20/741 (telle que modifiée par la circulaire CSSF 20/749) (obsolète) (uniquement en anglais)",
            "<p>Adoption des Orientations de l&rsquo;Autorité bancaire européenne sur les moratoires législatifs</p>",
            &[(UK_FLAG, "/wp-content/uploads/cssf20_741eng.pdf")],
        );
        let c = cssf_circular(&html).unwrap().unwrap();
        assert_eq!(c.archived.as_deref(), Some("2026-05-20"));
        assert!(!c.in_force());
        assert_eq!(
            c.subject.as_deref(),
            Some("Adoption des Orientations de l\u{2019}Autorité bancaire européenne sur les moratoires législatifs")
        );
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0].language, "en");
        assert_eq!(effects(&c), ["modifie CSSF 20/749"]);

        let html = page(
            r#"<div class="single-news__date"> Publié le 18 juillet 2017</div>"#,
            "Circulaire CSSF",
            "Circulaire CSSF 17/654 (telle que modifiée par les circulaires CSSF 19/714, CSSF 21/777 et CSSF 21/785) abrogée par la circulaire CSSF 22/805",
            "",
            &[(FR_FLAG, "/wp-content/uploads/cssf17_654.pdf")],
        );
        let c = cssf_circular(&html).unwrap().unwrap();
        assert!(c.repealed);
        assert_eq!(c.subject, None);
        assert_eq!(
            effects(&c),
            [
                "modifie CSSF 19/714",
                "modifie CSSF 21/777",
                "modifie CSSF 21/785",
                "abroge CSSF 22/805"
            ]
        );

        let html = page(
            "",
            "Circulaire CSSF",
            "Circulaire CSSF-CPDI 16/02 (telle que modifiée par la circulaire CSSF-CPDI 23/35)",
            "",
            &[],
        );
        let c = cssf_circular(&html).unwrap().unwrap();
        assert_eq!(c.text_uid(), "LU/CSSF-CPDI-16-02");
        assert_eq!(effects(&c), ["modifie CSSF-CPDI 23/35"]);
    }

    #[test]
    fn a_page_whose_slug_extends_a_circular_s_is_no_circular_of_its_own() {
        let page = |slug: &str| {
            (
                format!("https://www.cssf.lu/fr/Document/{slug}/"),
                "2026-10-16T08:40:15+02:00".to_string(),
            )
        };
        let own: Vec<String> = cssf_own_pages(vec![
            page("circulaire-cssf-coderes-26-22"),
            page("circulaire-cssf-coderes-26-22-annexe-4-lignes-directrices-2027"),
            page("circulaire-cssf-cpdi-25-48"),
            page("circulaire-cssf-cpdi-25-48-suivi-des-modifications"),
            page("circulaire-cssf-12-55"),
            page("circulaire-cssf-12-552"),
            page("circulaire-cssf-05-185-abrogee-par-la-circulaire-cssf-12-546"),
        ])
        .into_iter()
        .map(|(url, _)| cssf_slug(&url).to_string())
        .collect();
        assert_eq!(
            own,
            [
                "circulaire-cssf-coderes-26-22",
                "circulaire-cssf-cpdi-25-48",
                "circulaire-cssf-12-55",
                "circulaire-cssf-12-552",
                "circulaire-cssf-05-185-abrogee-par-la-circulaire-cssf-12-546",
            ]
        );
    }

    #[test]
    fn an_annex_s_page_is_no_circular() {
        let html = page(
            "",
            "Annexe à une Circulaire CSSF",
            "Annexe à la circulaire CSSF 19/708",
            "",
            &[],
        );
        assert_eq!(cssf_circular(&html), Ok(None));
    }
}
