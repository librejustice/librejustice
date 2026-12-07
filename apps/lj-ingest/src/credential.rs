//! LLM credential pool: pouring keys in, naming where a key lives, reading back what
//! the base holds. The secret never leaves through this module.

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use lj_llm::mistral::{egress, key_fingerprint};
use lj_store::repository::{Credential, DecisionRepository, NewCredential};
use serde_json::json;

/// Pools an empty base is filled with at first start, and the variable each reads.
const SEEDS: [(&str, &str); 2] = [
    ("mistral", "LIBREJUSTICE_SEED_MISTRAL_KEYS"),
    ("gemini", "LIBREJUSTICE_SEED_GEMINI_KEYS"),
];

macro_rules! with_repo {
    ($conn:ident, $repo:ident) => {
        let settings = crate::config::Settings::from_env()?;
        let pool =
            lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
        let $conn = pool.get().await.map_err(|e| anyhow!("pool: {e}"))?;
        let $repo = DecisionRepository::new(&$conn);
    };
}

/// Pours the keys a variable carries into a pool.
pub async fn import(
    provider: &str,
    from: &str,
    tenants_var: Option<&str>,
    account: Option<&str>,
    url: Option<&str>,
    in_flight: Option<usize>,
) -> Result<()> {
    let raw = std::env::var(from).with_context(|| format!("{from} is unset"))?;
    let keys = split_keys(&raw);
    if keys.is_empty() {
        bail!("{from} carries no key");
    }
    let tenants = match tenants_var {
        Some(var) => {
            let raw = std::env::var(var).with_context(|| format!("{var} is unset"))?;
            let names: Vec<String> = raw.split(',').map(|n| n.trim().to_string()).collect();
            if names.len() != keys.len() {
                bail!(
                    "{var} carries {} names for {} keys",
                    names.len(),
                    keys.len()
                );
            }
            names
        }
        None => Vec::new(),
    };

    with_repo!(conn, repo);
    let (fresh, seen) = pour(&repo, provider, &keys, &tenants, account, url, in_flight).await?;
    println!("{provider}: {fresh} new, {seen} seen again");
    Ok(())
}

/// Fills the pools an empty base has and leaves alone those that already stand.
/// Replayed by every deploy, so what it reads seeds a base and never rules one.
pub async fn seed() -> Result<()> {
    with_repo!(conn, repo);
    for (provider, var) in SEEDS {
        if !repo.pool_fingerprints(provider).await?.is_empty() {
            println!("{provider}: pool in place, {var} not read");
            continue;
        }
        let Ok(raw) = std::env::var(var) else {
            println!("{provider}: pool empty and {var} missing");
            continue;
        };
        let keys = split_keys(&raw);
        if keys.is_empty() {
            println!("{provider}: pool empty and {var} empty");
            continue;
        }
        let (fresh, _) = pour(&repo, provider, &keys, &[], None, None, None).await?;
        println!("{provider}: {fresh} key(s) loaded from {var}");
    }
    Ok(())
}

/// Renders the pool as the base holds it, never the secret.
pub async fn list() -> Result<()> {
    with_repo!(conn, repo);
    for provider in [
        "mistral",
        "mistral-ocr",
        "mistral-rerank",
        "gemini",
        "responses",
    ] {
        for c in repo.all_credentials(provider).await? {
            let expiry = c
                .expires_at
                .map(|e| e.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "-".to_string());
            println!(
                "{:<8} {:<28} {:<22} {:<8} {:<17} {}{}{}",
                c.provider,
                c.tenant,
                c.account.as_deref().unwrap_or("-"),
                c.kind,
                expiry,
                c.fingerprint,
                c.url().map(|u| format!("  {u}")).unwrap_or_default(),
                parked(&c).map(|p| format!("  {p}")).unwrap_or_default()
            );
        }
    }
    Ok(())
}

fn parked(c: &Credential) -> Option<String> {
    if parked_until_enabled(c) {
        return Some("parked until `credential enable`".to_string());
    }
    c.disabled_until
        .filter(|d| *d > Utc::now())
        .map(|d| format!("parked until {}", d.format("%Y-%m-%d %H:%M")))
}

/// Names where a key lives. Each side holds when its flag is absent.
pub async fn name(fingerprint: &str, tenant: Option<&str>, account: Option<&str>) -> Result<()> {
    with_repo!(conn, repo);
    if !repo.name_credential(fingerprint, tenant, account).await? {
        bail!("no key under the fingerprint {fingerprint}");
    }
    println!("{fingerprint} named");
    Ok(())
}

pub async fn forget(fingerprint: &str) -> Result<()> {
    with_repo!(conn, repo);
    if !repo.forget_credential(fingerprint).await? {
        bail!("no key under the fingerprint {fingerprint}");
    }
    println!("{fingerprint} removed from the pool");
    Ok(())
}

pub async fn rename_pool(from: &str, to: &str) -> Result<()> {
    with_repo!(conn, repo);
    let moved = repo.rename_pool(from, to).await?;
    println!("{moved} key(s) moved from {from} to {to}");
    Ok(())
}

/// Parks a key until the monthly allowance resets, or until [`enable`].
pub async fn disable(fingerprint: &str, status: i16, until_enabled: bool) -> Result<()> {
    with_repo!(conn, repo);
    let until = until_enabled.then(until_enabled_instant);
    repo.disable_credential(fingerprint, until, status, "admin")
        .await?;
    if until_enabled {
        println!("{fingerprint} parked until `credential enable`");
    } else {
        println!("{fingerprint} parked until the next monthly reset");
    }
    Ok(())
}

pub async fn enable(fingerprint: &str) -> Result<()> {
    with_repo!(conn, repo);
    repo.enable_credential(fingerprint).await?;
    println!("{fingerprint} back in its pool");
    Ok(())
}

/// Prints what Mistral answers the key of `tenant` on the door its pool spends; a 402 parks it.
pub async fn probe(provider: &str, tenant: &str) -> Result<()> {
    let settings = crate::config::Settings::from_env()?;
    let (url, body) = match provider {
        "mistral" => (
            "https://api.mistral.ai/v1/conversations",
            json!({"model": "ministral-3b-2512", "inputs": "ping", "store": false,
                   "completion_args": {"max_tokens": 1, "temperature": 0}}),
        ),
        "mistral-ocr" | "mistral-rerank" => (
            "https://api.mistral.ai/v1/chat/completions",
            json!({"model": settings.mistral_probe_model.as_deref()
                       .context("LIBREJUSTICE_MISTRAL_PROBE_MODEL is unset")?,
                   "max_tokens": 1, "temperature": 0,
                   "messages": [{"role": "user", "content": "ping"}]}),
        ),
        _ => bail!("{provider}: no Mistral door to probe"),
    };
    with_repo!(conn, repo);
    let credential = repo
        .all_credentials(provider)
        .await?
        .into_iter()
        .find(|c| c.tenant == tenant)
        .ok_or_else(|| anyhow!("{provider} holds no key for {tenant}"))?;
    let key = credential
        .api_key()
        .ok_or_else(|| anyhow!("{} carries no API key", credential.fingerprint))?;
    let mut http = reqwest::Client::builder();
    if provider != "mistral" {
        http = http.proxy(egress(&settings.egress_proxy)?);
    }
    let mut request = http.build()?.post(url).bearer_auth(key);
    if provider != "mistral" {
        let tag = settings
            .mistral_call_tag
            .context("LIBREJUSTICE_MISTRAL_CALL_TAG is unset")?;
        request = request.header(tag.name(), tag.value());
    }
    let status = request
        .json(&body)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await?
        .status()
        .as_u16();
    if status == 402 {
        repo.disable_credential(&credential.fingerprint, None, 402, "probe")
            .await?;
    }
    println!("{status}");
    Ok(())
}

/// Stands for "until enabled by hand": a date every reader already compares.
fn until_enabled_instant() -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(
        NaiveDate::from_ymd_opt(9999, 12, 31)
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .expect("date valide"),
        Utc,
    )
}

fn parked_until_enabled(c: &Credential) -> bool {
    c.disabled_until == Some(until_enabled_instant())
}

fn split_keys(raw: &str) -> Vec<&str> {
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .collect()
}

async fn pour(
    repo: &DecisionRepository<'_>,
    provider: &str,
    keys: &[&str],
    tenants: &[String],
    account: Option<&str>,
    url: Option<&str>,
    in_flight: Option<usize>,
) -> Result<(usize, usize)> {
    let (mut fresh, mut seen) = (0usize, 0usize);
    for (rank, key) in keys.iter().enumerate() {
        let tenant = tenants
            .get(rank)
            .filter(|n| !n.is_empty())
            .map(String::as_str);
        let mut secret = json!({ "key": key });
        if let Some(url) = url {
            secret["url"] = json!(url);
        }
        if let Some(in_flight) = in_flight {
            secret["in_flight"] = json!(in_flight);
        }
        let inserted = repo
            .upsert_credential(&NewCredential {
                fingerprint: &key_fingerprint(key),
                provider,
                tenant,
                kind: "api_key",
                secret: &secret,
                expires_at: None,
                account,
            })
            .await?;
        if inserted {
            fresh += 1;
        } else {
            seen += 1;
        }
    }
    Ok((fresh, seen))
}
