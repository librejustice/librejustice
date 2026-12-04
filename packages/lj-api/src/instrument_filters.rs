//! `legal_instrument` and `legal_article` in the alphabet of the columns, catalogue
//! `text_uid`s, whichever door the search came through.

use lj_dtos::SearchRequest;
use lj_store::repository::{DecisionRepository, InstrumentCandidate, InstrumentResolution};

use crate::error::{validation, ApiError};
use crate::state::AppState;

/// A value that names no target in the catalogue, worded by each door.
pub(crate) enum Refusal {
    /// No text answers the value; the candidates make the « did you mean ».
    UnknownText {
        field: &'static str,
        value: String,
        candidates: Vec<InstrumentCandidate>,
    },
    /// A `legal_article` value with no `<text>|` prefix.
    ArticleShape(String),
    /// The text holds no article under that number.
    UnknownArticle {
        value: String,
        num: String,
        slug: String,
    },
    Failed(ApiError),
}

impl From<lj_store::error::StoreError> for Refusal {
    fn from(e: lj_store::error::StoreError) -> Self {
        Refusal::Failed(e.into())
    }
}

impl Refusal {
    pub(crate) fn article_shape_msg(value: &str) -> String {
        format!(
            "legal_article '{value}' must be \"<instrument>|<article>\" \
             (e.g. \"code-civil|1240\", \"code-de-justice-administrative|L761-1\")"
        )
    }

    pub(crate) fn unknown_article_msg(num: &str, slug: &str) -> String {
        format!("no article {num} in {slug}")
    }

    /// The REST shape: a 422 `value_error` under the query parameter.
    pub(crate) fn into_api_error(self) -> ApiError {
        let (field, value, msg) = match self {
            Refusal::UnknownText {
                field,
                value,
                candidates,
            } => {
                let msg = unknown_instrument_msg(field, &value, &candidates);
                (field, value, msg)
            }
            Refusal::ArticleShape(value) => {
                let msg = Self::article_shape_msg(&value);
                ("legal_article", value, msg)
            }
            Refusal::UnknownArticle { value, num, slug } => (
                "legal_article",
                value,
                Self::unknown_article_msg(&num, &slug),
            ),
            Refusal::Failed(e) => return e,
        };
        ApiError::Unprocessable(validation::value_error(&["query", field], &value, &msg))
    }
}

pub(crate) fn unknown_instrument_msg(
    field: &str,
    value: &str,
    candidates: &[InstrumentCandidate],
) -> String {
    let shown: Vec<String> = candidates
        .iter()
        .take(5)
        .map(|c| format!("\"{}\" ({})", c.slug, c.title))
        .collect();
    let did_you_mean = if shown.is_empty() {
        String::new()
    } else {
        format!("; did you mean: {}", shown.join(", "))
    };
    format!("unknown {field} '{value}'{did_you_mean}")
}

/// A value whose text is already a `text_uid`, as the facets hand them out, is
/// kept whole; a slug or a name resolves in the seats' legal order, else the home's.
pub(crate) async fn resolve(state: &AppState, req: &mut SearchRequest) -> Result<(), Refusal> {
    if req.legal_instrument.is_none() && req.legal_article.is_none() {
        return Ok(());
    }
    let conn = state
        .pool
        .get()
        .await
        .map_err(|e| Refusal::Failed(e.into()))?;
    let repo = DecisionRepository::new(&conn);
    let order = seat_order(req.seat.as_deref())
        .map(str::to_string)
        .or_else(|| req.home.as_deref().map(str::to_ascii_uppercase));
    if let Some(values) = req.legal_instrument.as_mut() {
        for v in values.iter_mut() {
            if repo.text_ref_by_uid(v).await?.is_none() {
                *v = resolve_in_order(&repo, "legal_instrument", v, order.as_deref())
                    .await?
                    .1;
            }
        }
    }
    if let Some(values) = req.legal_article.as_mut() {
        for v in values.iter_mut() {
            let Some((text, num)) = v.split_once('|') else {
                return Err(Refusal::ArticleShape(v.clone()));
            };
            if repo.text_ref_by_uid(text).await?.is_some() {
                continue;
            }
            let (slug, uid) =
                resolve_in_order(&repo, "legal_article", text.trim(), order.as_deref()).await?;
            let Some(key) = served_article_key(&repo, &uid, num).await? else {
                return Err(Refusal::UnknownArticle {
                    value: v.clone(),
                    num: num.to_string(),
                    slug,
                });
            };
            *v = format!("{uid}|{key}");
        }
    }
    Ok(())
}

/// Resolves an instrument value (slug, free name or acronym) to its catalogue
/// `(slug, text_uid)`.
pub(crate) async fn resolve_instrument(
    repo: &DecisionRepository<'_>,
    field: &'static str,
    value: &str,
    juris: Option<&str>,
) -> Result<(String, String), Refusal> {
    match repo.resolve_instrument(value, juris).await? {
        InstrumentResolution::Direct { slug, text_uid, .. } => Ok((slug, text_uid)),
        InstrumentResolution::Rattrape {
            slug,
            text_uid,
            regle: rule,
            ..
        } => {
            tracing::warn!(
                librejustice.relaxed_field = field,
                librejustice.relaxed_value = value,
                librejustice.relaxed_slug = slug.as_str(),
                librejustice.relaxed_rule = ?rule,
                "text name recovered from its catalogue slug"
            );
            Ok((slug, text_uid))
        }
        InstrumentResolution::Inconnu { candidates } => Err(Refusal::UnknownText {
            field,
            value: value.to_string(),
            candidates,
        }),
    }
}

/// A slug several legal orders carry (`code-civil`) names the text of `order`.
pub(crate) async fn resolve_in_order(
    repo: &DecisionRepository<'_>,
    field: &'static str,
    value: &str,
    order: Option<&str>,
) -> Result<(String, String), Refusal> {
    if let Some(order) = order {
        if let Some((text_uid, slug, _, _)) = repo
            .referential_ref(&lj_fold::slug(value, '-'), Some(order))
            .await?
        {
            return Ok((slug, text_uid));
        }
    }
    resolve_instrument(repo, field, value, None).await
}

/// The legal order every seat path starts at, when they all start at the same.
fn seat_order(seats: Option<&[String]>) -> Option<&str> {
    let mut orders = seats?.iter().map(|s| s.split('.').next().unwrap_or(s));
    let first = orders.next()?;
    orders.all(|o| o == first).then_some(first)
}

/// The key the referential holds, `legi::served_version` recovering the same
/// spellings. `None` refuses the value rather than filter on a number naming none.
async fn served_article_key(
    repo: &DecisionRepository<'_>,
    uid: &str,
    num: &str,
) -> Result<Option<String>, Refusal> {
    let key = lj_norm::article_key::article_key(num);
    let mut tries = vec![key.clone()];
    tries.extend(lj_norm::article_key::letter_suffix_separated(&key));
    tries.extend(lj_norm::article_key::without_spoken_word(&key).map(str::to_string));
    tries.extend(lj_norm::article_key::sole_article_alias(&key).map(str::to_string));
    for attempt in tries {
        if !repo.law_article_versions(uid, &attempt).await?.is_empty() {
            return Ok(Some(attempt));
        }
    }
    Ok(None)
}
