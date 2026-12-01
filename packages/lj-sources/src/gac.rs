//! Canada's treaties from Global Affairs Canada's treaty site, each by its id, and their French text.

use std::sync::LazyLock;

use regex::Regex;

use crate::error::{Result, SourceError};
use crate::publisher::{PacedClient, Refusal};

const BASE: &str = "https://www.treaty-accord.gc.ca";

pub const FIRST_ID: u32 = 100_001;

static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)id="MainContent_lblTitle"[^>]*>(.*?)</h1>"#).expect("title pattern")
});
static PARTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)id="MainContent_lblPartyDesc"[^>]*>(.*?)</div>"#).expect("party pattern")
});
static IN_FORCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)id="MainContent_lblInForceDateLit"[^>]*>(.*?)</div>"#)
        .expect("in force pattern")
});
static SIGNED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?s)id="MainContent_divSignatoryList"[^>]*>(.*?)(?:<div id="MainContent_div|<!--)"#,
    )
    .expect("signatures pattern")
});
static CTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)id="MainContent_lblCTSLit"[^>]*>\s*(\d{4})\s*/\s*(\d+)\s*</div>"#)
        .expect("series pattern")
});
static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b\d{1,2}(?:er)?\s+(?:janvier|f[ée]vrier|mars|avril|mai|juin|juillet|ao[uû]t|septembre|octobre|novembre|d[ée]cembre)\s+\d{4}\b")
        .expect("day pattern")
});
/// A multilateral treaty's title ends with the place and day it was concluded, `…, Genève, 10 octobre 1980`.
static CONCLUDED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r",\s*[^,]+,\s*([^,]+)$").expect("conclusion pattern"));
static TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<div class="clsShowText">\s*<div>(.*)</div>\s*<br\s*/?>\s*</div>"#)
        .expect("text pattern")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GacTreaty {
    pub id: u32,
    pub title: String,
    /// `None` for a multilateral treaty.
    pub party: Option<String>,
    /// `19 janvier 1979`: each party's signature, or the day a multilateral treaty's title ends with.
    pub days: Vec<String>,
    pub in_force: Option<String>,
    /// `1979 n° 7`, its number in the Canada Treaty Series.
    pub cts: Option<String>,
}

fn text(fragment: &str) -> String {
    let stripped = fragment
        .split('<')
        .enumerate()
        .map(|(i, part)| match i {
            0 => part,
            _ => part.split_once('>').map_or(" ", |(_, rest)| rest),
        })
        .collect::<Vec<_>>()
        .join(" ");
    html_escape::decode_html_entities(&stripped)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `None` for an id no treaty bears.
fn treaty(id: u32, page: &str) -> Option<GacTreaty> {
    let field = |re: &Regex| {
        re.captures(page)
            .map(|c| text(&c[1]))
            .filter(|v| !v.is_empty())
    };
    let mut title = field(&TITLE)?;
    let party = field(&PARTY);
    let days = match &party {
        Some(_) => SIGNED
            .captures(page)
            .map(|c| {
                DAY.find_iter(&text(&c[1]))
                    .map(|d| d.as_str().to_string())
                    .collect()
            })
            .unwrap_or_default(),
        None => {
            let concluded = CONCLUDED.captures(&title).and_then(|c| {
                let day = DAY.find(&c[1])?.as_str().to_string();
                Some((c.get(0)?.start(), day))
            });
            match concluded {
                Some((at, day)) => {
                    title.truncate(at);
                    vec![day]
                }
                None => Vec::new(),
            }
        }
    };
    Some(GacTreaty {
        id,
        title,
        party,
        days,
        in_force: field(&IN_FORCE),
        cts: CTS
            .captures(page)
            .map(|c| format!("{} n° {}", &c[1], &c[2])),
    })
}

pub struct GacClient {
    paced: PacedClient,
}

impl GacClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "gac")?,
        })
    }

    pub fn page_url(id: u32) -> String {
        format!("{BASE}/details.aspx?lang=fra&id={id}")
    }

    pub fn text_url(id: u32) -> String {
        format!("{BASE}/text-texte.aspx?id={id}&lang=fra")
    }

    pub async fn treaty(&self, id: u32) -> Result<Option<GacTreaty>> {
        let page = self.paced.text(&Self::page_url(id)).await?;
        Ok(treaty(id, &page))
    }

    /// The French text's HTML, `None` for a treaty the site gives no text, which it answers with a 500.
    pub async fn text(&self, id: u32) -> Result<Option<String>> {
        let url = Self::text_url(id);
        let (status, body) = self.paced.answer(|| self.paced.http.get(&url)).await?;
        match status {
            200 => Ok(TEXT
                .captures(&String::from_utf8_lossy(&body))
                .map(|c| c[1].to_string())),
            500 => Ok(None),
            403 | 429 | 503 => Err(SourceError::Refused {
                publisher: "gac",
                refusal: Refusal::Status(status),
                url,
            }),
            _ => Err(SourceError::Invalid(format!(
                "gac answers {status} for {url}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_details_page_gives_the_treaty_its_days_and_its_series_number() {
        let bilateral = r#"<h1 id="MainContent_lblTitle" class="clsTitle detailTitle">Échange de notes instaurant un Modus Vivendi commercial entre le Canada et la Chine</h1> </div> <div id="MainContent_divPartySubject" class="detailSection"> <div id="MainContent_divParty" class="detailInnerSection"> <div id="MainContent_lblParty" class="LeftBold37">Partie:</div> <div id="MainContent_lblPartyDesc" class="Left" style="display: inline-block; width: 50%"> Chine</div> </div> <div id="MainContent_divEntry"> <div class="detailInnerSection"> <h2 id="MainContent_lblInForce" class="clsSubTitle">Entrée en vigueur</h2> </div> <div id="MainContent_lblInForceDateLit" class="detailSection">26 septembre 1946</div> </div> <div id="MainContent_divSig"> <div> <h2 id="MainContent_lblSignature" class="clsSubTitle">Signature</h2> </div> <div id="MainContent_divSignatoryList" class="detailSection"><div>Victor W. Odlum - Nankin - 26 septembre 1946</div><br/><div>Wang Shih-chieh - Nankin - 17 février 1948</div></div> </div> <!-- Reservation, Declaration, Objection --> <div id="MainContent_divrefno"> <div class="detailSection"> <div id="MainContent_lblCTS" class="Left36">Recueil des traités du Canada</div> <div id="MainContent_lblCTSLit" class="Left63">1946/37</div> </div>"#;
        assert_eq!(
            treaty(103000, bilateral),
            Some(GacTreaty {
                id: 103000,
                title: "Échange de notes instaurant un Modus Vivendi commercial entre le Canada et la Chine".to_string(),
                party: Some("Chine".to_string()),
                days: vec!["26 septembre 1946".to_string(), "17 février 1948".to_string()],
                in_force: Some("26 septembre 1946".to_string()),
                cts: Some("1946 n° 37".to_string()),
            })
        );
        let multilateral = r#"<h1 id="MainContent_lblTitle" class="clsTitle detailTitle">Convention sur l'interdiction ou la limitation de l'emploi de certaines armes classiques; Protocole sur l'interdiction ou la limitation de l'emploi des armes incendiaires (Protocole III), Genève, 10 octobre 1980</h1> </div> <div id="MainContent_divEntry"> <div class="detailInnerSection"> <h2 id="MainContent_lblInForce" class="clsSubTitle">Entrée en vigueur</h2> </div> <div id="MainContent_lblInForceDateLit" class="detailSection">02 décembre 1983</div> </div> <div id="MainContent_divSig"> <div> <h2 id="MainContent_lblSignature" class="clsSubTitle">Signé par le Canada</h2> </div> <div id="MainContent_divSignatoryList" class="detailSection">10 avril 1981</div> </div>"#;
        let found = treaty(104500, multilateral).unwrap();
        assert_eq!(found.title, "Convention sur l'interdiction ou la limitation de l'emploi de certaines armes classiques; Protocole sur l'interdiction ou la limitation de l'emploi des armes incendiaires (Protocole III)");
        assert_eq!(found.party, None);
        assert_eq!(found.days, ["10 octobre 1980"]);
        assert_eq!(found.cts, None);
        assert_eq!(
            treaty(
                99999,
                r#"<!-- the main content --> <div id="MainContent_divError" class="module-alert divError">Aucun trait&#233; trouv&#233;</div>"#
            ),
            None
        );
    }
}
