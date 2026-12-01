//! The multilateral treaties deposited with the UN Secretary-General, and their French text in the Treaty Series.

use std::sync::LazyLock;

use regex::Regex;

use crate::error::Result;
use crate::publisher::PacedClient;

const BASE: &str = "https://treaties.un.org";

/// The chapters' French lists: 29 chapters, the eleventh in five parts.
const CHAPTERS: &[(u8, &str)] = &[
    (1, "A"),
    (2, "A"),
    (3, "A"),
    (4, "A"),
    (5, "A"),
    (6, "A"),
    (7, "A"),
    (8, "A"),
    (9, "A"),
    (10, "A"),
    (11, "A"),
    (11, "B"),
    (11, "C"),
    (11, "D"),
    (11, "E"),
    (12, "A"),
    (13, "A"),
    (14, "A"),
    (15, "A"),
    (16, "A"),
    (17, "A"),
    (18, "A"),
    (19, "A"),
    (20, "A"),
    (21, "A"),
    (22, "A"),
    (23, "A"),
    (24, "A"),
    (25, "A"),
    (26, "A"),
    (27, "A"),
    (28, "A"),
    (29, "A"),
];

/// The technical regulations annexed to the 1958 vehicles agreement, each listed as a treaty.
const VEHICLE_REGULATIONS: &str = "XI-B-16-";

static ROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)href="ViewDetails\.aspx\?src=TREATY&(?:amp;)?mtdsg_no=([^&"]+)&(?:amp;)?chapter=(\d+)&(?:amp;)?clang=_fr">(.*?)</a>"#)
        .expect("row pattern")
});
static CONCLUDED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^(.*?)\.\s+(?:([^.]+?),\s*)?(\d{1,2}(?:er)?\s+\S+\s+\d{4})\.?$")
        .expect("conclusion pattern")
});
static REGISTERED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"No\.?\s*(\d+)").expect("registration pattern"));
static VOLUME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Recueil des Trait\S*\s*,?\s*vol\.\s*(\d+)").expect("volume pattern")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnTreaty {
    /// `IV-9`, the Secretary-General's number.
    pub number: String,
    /// `4`, the chapter's rank.
    pub chapter: String,
    pub title: String,
    pub place: Option<String>,
    /// `10 décembre 1984`.
    pub day: Option<String>,
}

/// Where the Treaty Series prints a treaty: its volume and its registration number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub volume: String,
    pub number: String,
}

impl Registration {
    pub fn french_pdf(&self) -> String {
        format!(
            "{BASE}/doc/Publication/UNTS/Volume%20{v}/volume-{v}-I-{n}-French.pdf",
            v = self.volume,
            n = self.number
        )
    }
}

fn text(fragment: &str) -> String {
    let stripped = fragment
        .split('<')
        .enumerate()
        .map(|(i, part)| match i {
            0 => part,
            _ => part.split_once('>').map_or("", |(_, rest)| rest),
        })
        .collect::<String>();
    html_escape::decode_html_entities(&stripped)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn treaties_of(page: &str) -> Vec<UnTreaty> {
    ROW.captures_iter(page)
        .filter(|c| !c[1].starts_with(VEHICLE_REGULATIONS))
        .map(|c| {
            let label = text(&c[3]);
            let (title, place, day) = match CONCLUDED.captures(&label) {
                Some(parts) => (
                    parts[1].to_string(),
                    parts.get(2).map(|p| p.as_str().trim().to_string()),
                    Some(parts[3].to_string()),
                ),
                None => (label.trim_end_matches('.').to_string(), None, None),
            };
            UnTreaty {
                number: c[1].to_string(),
                chapter: c[2].to_string(),
                title,
                place,
                day,
            }
        })
        .collect()
}

/// The registration a treaty's record names, `None` before it is registered.
fn registration(record: &str) -> Option<Registration> {
    let field = |tag: &str| -> Option<String> {
        let open = format!("<{tag}>");
        let at = record.find(&open)?;
        let rest = &record[at + open.len()..];
        Some(rest[..rest.find(&format!("</{tag}>"))?].to_string())
    };
    let registered = field("Registration")?;
    let number = REGISTERED.captures(&registered)?[1].to_string();
    let printed = text(&html_escape::decode_html_entities(&field("TreatyText")?));
    let volume = VOLUME.captures(&printed)?[1].to_string();
    Some(Registration { volume, number })
}

pub struct UntcClient {
    paced: PacedClient,
}

impl UntcClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "untc")?,
        })
    }

    pub fn page_url(t: &UnTreaty) -> String {
        format!(
            "{BASE}/Pages/ViewDetails.aspx?src=TREATY&mtdsg_no={}&chapter={}&clang=_fr",
            t.number, t.chapter
        )
    }

    pub async fn treaties(&self) -> Result<Vec<UnTreaty>> {
        let mut treaties = Vec::new();
        for (id, part) in CHAPTERS {
            let page = self
                .paced
                .text(&format!(
                    "{BASE}/Pages/Treaties.aspx?id={id}&subid={part}&clang=_fr"
                ))
                .await?;
            treaties.extend(treaties_of(&page));
        }
        treaties.sort_by(|a, b| a.number.cmp(&b.number));
        treaties.dedup_by(|a, b| a.number == b.number);
        Ok(treaties)
    }

    /// The Treaty Series volume and number its record names, `None` before it is registered.
    pub async fn registration(&self, t: &UnTreaty) -> Result<Option<Registration>> {
        let roman = t.number.split('-').next().unwrap_or(&t.number);
        let volume = match t.chapter.parse::<u8>() {
            Ok(1..=11) => "I",
            _ => "II",
        };
        let url = format!(
            "{BASE}/doc/Publication/MTDSG/Volume%20{volume}/Chapter%20{roman}/{}.fr.xml",
            t.number
        );
        let Some(body) = self.paced.send_found(|| self.paced.http.get(&url)).await? else {
            return Ok(None);
        };
        let record: String = body.iter().map(|&b| char::from(b)).collect();
        Ok(registration(&record))
    }

    /// The PDF; `None` when the Treaty Series has none for the treaty alone.
    pub async fn pdf(&self, url: &str) -> Result<Option<Vec<u8>>> {
        let body = self.paced.send_found(|| self.paced.http.get(url)).await?;
        Ok(body.filter(|b| b.starts_with(b"%PDF")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chapter_lists_each_treaty_with_its_place_and_day_the_regulations_aside() {
        let page = r#"<td>9.</td><td align="left" valign="top"><a href="ViewDetails.aspx?src=TREATY&mtdsg_no=IV-9&chapter=4&clang=_fr">Convention contre la torture et autres peines ou traitements cruels, inhumains ou d&#233;gradants.   New York, 10 d&#233;cembre 1984</a></td>
            <a href="ViewDetails.aspx?src=TREATY&amp;mtdsg_no=I-1&amp;chapter=1&amp;clang=_fr">Charte des Nations Unies (d&#233;pos&#233;e dans les archives du Gouvernement des Etats-Unis d'Am&#233;rique). San Francisco, 26 juin 1945</a>
            <a href="ViewDetails.aspx?src=TREATY&mtdsg_no=XI-B-16-12&chapter=11&clang=_fr">R&#232;glement No 12. Gen&#232;ve, 20 mars 1958</a>
            <a href="ViewDetails.aspx?src=TREATY&mtdsg_no=I-4&chapter=1&clang=_fr">D&#233;clarations reconnaissant comme obligatoire la juridiction de la Cour. 15 octobre 1946</a>"#;
        assert_eq!(
            treaties_of(page),
            [
                UnTreaty {
                    number: "IV-9".to_string(),
                    chapter: "4".to_string(),
                    title: "Convention contre la torture et autres peines ou traitements cruels, inhumains ou dégradants".to_string(),
                    place: Some("New York".to_string()),
                    day: Some("10 décembre 1984".to_string()),
                },
                UnTreaty {
                    number: "I-1".to_string(),
                    chapter: "1".to_string(),
                    title: "Charte des Nations Unies (déposée dans les archives du Gouvernement des Etats-Unis d'Amérique)".to_string(),
                    place: Some("San Francisco".to_string()),
                    day: Some("26 juin 1945".to_string()),
                },
                UnTreaty {
                    number: "I-4".to_string(),
                    chapter: "1".to_string(),
                    title: "Déclarations reconnaissant comme obligatoire la juridiction de la Cour".to_string(),
                    place: None,
                    day: Some("15 octobre 1946".to_string()),
                },
            ]
        );
    }

    #[test]
    fn a_registered_treaty_is_found_in_its_volume() {
        let record = "<Registration><Label>Enregistrement</Label><Labeltext>26 juin 1987, No 24841</Labeltext></Registration><Status/><TreatyText><Label>Texte</Label><Text>Nations Unies,  &lt;i&gt;Recueil des Trait&#233;s &lt;/i&gt;, vol. 1465, p. 85.</Text></TreatyText>";
        let found = registration(record).unwrap();
        assert_eq!(
            found.french_pdf(),
            "https://treaties.un.org/doc/Publication/UNTS/Volume%201465/volume-1465-I-24841-French.pdf"
        );
        let record = "<Registration><Labeltext>16 novembre 1994, No 31363</Labeltext></Registration><TreatyText><Text>&lt;a href=\"/doc/publication/CTC/Ch_XXI_6_french_p.pdf\"&gt;ECC-en fran&#231;ais&lt;/a&gt;; Nations Unies,  &lt;i&gt;Recueil des Trait&#233;s &lt;/i&gt;, vol.&#160;1834, p. 3; et notifications, vol. 1, p. 13.</Text></TreatyText>";
        assert_eq!(
            registration(record),
            Some(Registration {
                volume: "1834".to_string(),
                number: "31363".to_string()
            })
        );
        assert_eq!(
            registration("<Registration><Label>Enregistrement</Label></Registration>"),
            None
        );
    }
}
