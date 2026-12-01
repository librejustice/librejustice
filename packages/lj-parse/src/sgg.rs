//! The issue lists of Morocco's Bulletin officiel, on the Secrétariat général du gouvernement's site.

use serde_json::Value;

const SITE: &str = "https://www.sgg.gov.ma";

/// One issue of an edition of the Bulletin officiel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoIssue {
    /// `4696`, `7554-bis`: one issue per number in an edition.
    pub number: String,
    /// `YYYY-MM-DD`.
    pub day: String,
    pub url: String,
}

/// An edition's issues: `BoDate` is `/Date(<ms>)/` at midnight UTC, `BoUrl` absolute or rooted.
pub fn sgg_issues(json: &str) -> Result<Vec<BoIssue>, String> {
    let items: Vec<Value> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    items
        .iter()
        .map(|item| {
            let field = |name: &str| {
                item.get(name)
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("an issue without {name}: {item}"))
            };
            let date = field("BoDate")?;
            let day = date
                .strip_prefix("/Date(")
                .and_then(|d| d.strip_suffix(")/"))
                .and_then(|ms| ms.parse::<i64>().ok())
                .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
                .ok_or_else(|| format!("an issue dated {date:?}"))?
                .strftime("%Y-%m-%d")
                .to_string();
            let url = field("BoUrl")?;
            Ok(BoIssue {
                number: field("BoNum")?.trim().to_string(),
                day,
                url: match url.starts_with('/') {
                    true => format!("{SITE}{url}"),
                    false => url.to_string(),
                },
            })
        })
        .collect()
}

/// The anti-forgery token of a list page, which its issue list asks for.
pub fn sgg_request_token(html: &str) -> Option<String> {
    let at = html.find("name=\"__RequestVerificationToken\"")?;
    let tag = &html[at..at + html[at..].find('>')?];
    let value = &tag[tag.find("value=\"")? + 7..];
    Some(value[..value.find('"')?].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_issue_is_dated_by_its_utc_day_and_its_path_is_taken_from_the_site() {
        let json = r#"[
            {"BoId": 14784, "BoNum": "7554-bis", "BoDate": "/Date(1792627200000)/", "BoUrl": "/BO/FR/2873/2026/BO_7554-bis_Fr.pdf"},
            {"BoId": 7406, "BoNum": "6004", "BoDate": "/Date(1323907200000)/", "BoUrl": "https://www.sgg.gov.ma/BO/bo_fr/2011/bo_6004_fr.pdf"}
        ]"#;
        assert_eq!(
            sgg_issues(json).unwrap(),
            vec![
                BoIssue {
                    number: "7554-bis".to_string(),
                    day: "2026-10-22".to_string(),
                    url: "https://www.sgg.gov.ma/BO/FR/2873/2026/BO_7554-bis_Fr.pdf".to_string(),
                },
                BoIssue {
                    number: "6004".to_string(),
                    day: "2011-12-15".to_string(),
                    url: "https://www.sgg.gov.ma/BO/bo_fr/2011/bo_6004_fr.pdf".to_string(),
                },
            ]
        );
    }
}
