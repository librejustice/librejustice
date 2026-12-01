//! The former host's addresses pinged to IndexNow, a day's share at a time, so the engines
//! reading it fetch the redirect instead of waiting to crawl each page again. The pages Bing
//! reports traffic for go first, then the decision indexes, the norm indexes and the norm
//! pages of the current sitemaps, each address under the former host.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::Settings;
use crate::indexnow;
use crate::sitemap::SITEMAP_INDEX_NAME;

const PAGE_STATS: &str = "https://ssl.bing.com/webmaster/api.svc/json/GetPageStats";

/// The sitemap sections read after Bing's pages: decision indexes, norm indexes, norm pages.
const SECTIONS: [&str; 3] = ["juridictions", "normes", "textes"];

/// Where the pinging stands. Bing's pages are read once, on the first run, so only that run
/// needs the Bing key; a section is followed file by file, the sitemaps being rewritten
/// every day in the same order.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Progress {
    /// The origin the addresses are pinged under.
    origin: String,
    /// Bing's pages, most clicked first, then most seen.
    bing: Vec<String>,
    bing_done: usize,
    /// The section being read, an index into [`SECTIONS`].
    section: usize,
    /// Within it, the sitemap file, by rank, and the addresses of it already pinged.
    file: usize,
    offset: usize,
    pinged: u64,
}

/// The sitemaps as `take` reads them.
trait Sitemaps {
    /// The section's files, in their order.
    fn files(&self, section: &str) -> Vec<String>;
    /// The paths a file lists, in its order.
    async fn paths(&self, file: &str) -> Result<Vec<String>>;
}

/// The next `limit` paths to ping, the progress moved past them.
async fn take<S: Sitemaps>(
    progress: &mut Progress,
    limit: usize,
    sitemaps: &S,
) -> Result<Vec<String>> {
    let mut batch = Vec::new();
    while batch.len() < limit && progress.bing_done < progress.bing.len() {
        batch.push(progress.bing[progress.bing_done].clone());
        progress.bing_done += 1;
    }
    while batch.len() < limit && progress.section < SECTIONS.len() {
        let files = sitemaps.files(SECTIONS[progress.section]);
        let Some(file) = files.get(progress.file) else {
            progress.section += 1;
            progress.file = 0;
            progress.offset = 0;
            continue;
        };
        let paths = sitemaps.paths(file).await?;
        let rest = &paths[progress.offset.min(paths.len())..];
        let n = rest.len().min(limit - batch.len());
        batch.extend_from_slice(&rest[..n]);
        progress.offset += n;
        if progress.offset >= paths.len() {
            progress.file += 1;
            progress.offset = 0;
        }
    }
    Ok(batch)
}

/// The sitemaps of the `sitemaps` table, listed by their index.
struct Stored<'a> {
    repo: lj_store::repository::DecisionRepository<'a>,
    files: Vec<String>,
}

impl<'a> Stored<'a> {
    async fn open(repo: lj_store::repository::DecisionRepository<'a>) -> Result<Self> {
        let (index, _) = repo
            .fetch_sitemap(SITEMAP_INDEX_NAME)
            .await
            .map_err(|e| anyhow!("fetch_sitemap: {e}"))?
            .context("no sitemap index: run `lj-ingest sitemap` first")?;
        let index = String::from_utf8(index).context("the sitemap index is not UTF-8")?;
        let files = locs(&index)
            .iter()
            .map(|loc| loc.rsplit('/').next().unwrap_or_default().to_string())
            .collect();
        Ok(Self { repo, files })
    }
}

impl Sitemaps for Stored<'_> {
    fn files(&self, section: &str) -> Vec<String> {
        let mut files: Vec<(u32, String)> = self
            .files
            .iter()
            .filter_map(|f| {
                let rank = f
                    .strip_prefix(&format!("sitemap-{section}-"))?
                    .strip_suffix(".xml.gz")?
                    .parse()
                    .ok()?;
                Some((rank, f.clone()))
            })
            .collect();
        files.sort();
        files.into_iter().map(|(_, f)| f).collect()
    }

    async fn paths(&self, file: &str) -> Result<Vec<String>> {
        let (body, _) = self
            .repo
            .fetch_sitemap(file)
            .await
            .map_err(|e| anyhow!("fetch_sitemap {file}: {e}"))?
            .with_context(|| format!("{file} is listed by the index but absent"))?;
        let mut xml = String::new();
        flate2::read::GzDecoder::new(body.as_slice())
            .read_to_string(&mut xml)
            .with_context(|| format!("gunzip {file}"))?;
        locs(&xml).iter().map(|loc| path_of(loc)).collect()
    }
}

/// Every `<loc>` of a sitemap, unescaped.
fn locs(xml: &str) -> Vec<String> {
    xml.split("<loc>")
        .skip(1)
        .filter_map(|rest| rest.split_once("</loc>").map(|(loc, _)| loc))
        .map(|loc| {
            loc.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&amp;", "&")
        })
        .collect()
}

/// The path and query of an absolute address.
fn path_of(url: &str) -> Result<String> {
    let rest = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .with_context(|| format!("not an absolute address: {url}"))?;
    Ok(rest.find('/').map_or("/", |i| &rest[i..]).to_string())
}

#[derive(Deserialize)]
struct PageStats {
    d: Vec<PageStat>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PageStat {
    query: String,
    clicks: u64,
    impressions: u64,
}

/// The paths of the pages Bing reports for the site at `origin`, most clicked first, then
/// most seen. Bing answers one row per page and week.
async fn bing_pages(settings: &Settings, origin: &str) -> Result<Vec<String>> {
    let key = settings.bing_webmaster_key.as_deref().context(
        "LIBREJUSTICE_BING_WEBMASTER_KEY absent: the first run reads Bing's pages, from the host",
    )?;
    if settings.egress_proxy.is_empty() {
        bail!("Bing Webmaster is read through LIBREJUSTICE_EGRESS_PROXY, which is empty");
    }
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(&settings.egress_proxy).context("egress proxy")?)
        .timeout(std::time::Duration::from_secs(60))
        .build()?;
    let stats: PageStats = client
        .get(PAGE_STATS)
        .query(&[("siteUrl", format!("{origin}/").as_str()), ("apikey", key)])
        .send()
        .await
        .context("Bing GetPageStats")?
        .error_for_status()
        .context("Bing GetPageStats")?
        .json()
        .await
        .context("Bing GetPageStats answer")?;
    let mut pages: std::collections::HashMap<String, (u64, u64)> = Default::default();
    for stat in stats.d {
        let page = pages.entry(path_of(&stat.query)?).or_default();
        page.0 += stat.clicks;
        page.1 += stat.impressions;
    }
    let mut pages: Vec<(String, (u64, u64))> = pages.into_iter().collect();
    pages.sort_by(|(a, (ca, ia)), (b, (cb, ib))| cb.cmp(ca).then(ib.cmp(ia)).then(a.cmp(b)));
    Ok(pages.into_iter().map(|(path, _)| path).collect())
}

fn progress_path(settings: &Settings) -> PathBuf {
    settings.paths().root().join("ingest/indexnow-former.json")
}

fn save(path: &Path, progress: &Progress) -> Result<()> {
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, serde_json::to_vec_pretty(progress)?)
        .with_context(|| format!("writing {}", partial.display()))?;
    std::fs::rename(&partial, path).with_context(|| format!("writing {}", path.display()))
}

/// Pings the next `limit` addresses of the former host and records how far it got; under
/// `dry_run`, prints them and records nothing.
pub async fn run(settings: &Settings, limit: usize, dry_run: bool) -> Result<()> {
    let origin = settings
        .web_former_base_url
        .as_deref()
        .context("LIBREJUSTICE_API_WEB_FORMER_BASE_URL is unset: the pages have left no host")?;
    let key = settings
        .indexnow_key
        .as_deref()
        .context("LIBREJUSTICE_INDEXNOW_KEY absent")?;
    let path = progress_path(settings);
    let mut progress = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Progress>(&bytes)
            .with_context(|| format!("reading {}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Progress {
            origin: origin.to_string(),
            bing: bing_pages(settings, origin).await?,
            ..Progress::default()
        },
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if progress.origin != origin {
        bail!(
            "{} pings {}, while the former host is now {origin}: move it aside to start over",
            path.display(),
            progress.origin
        );
    }

    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let sitemaps = Stored::open(lj_store::repository::DecisionRepository::new(&conn)).await?;
    let paths = take(&mut progress, limit, &sitemaps).await?;
    if paths.is_empty() {
        tracing::info!(
            pinged = progress.pinged,
            origin,
            "indexnow_former: every address is pinged"
        );
        return Ok(());
    }
    let urls: Vec<String> = paths.iter().map(|p| format!("{origin}{p}")).collect();
    if dry_run {
        println!(
            "{} addresses, {} to {}, then section {} file {} offset {}",
            urls.len(),
            urls[0],
            urls[urls.len() - 1],
            SECTIONS.get(progress.section).unwrap_or(&"none"),
            progress.file,
            progress.offset
        );
        return Ok(());
    }
    indexnow::submit(origin, &urls, key).await?;
    progress.pinged += urls.len() as u64;
    save(&path, &progress)?;
    tracing::info!(
        pinged = urls.len(),
        total = progress.pinged,
        section = SECTIONS.get(progress.section).unwrap_or(&"none"),
        origin,
        "indexnow_former: pinged"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;

    impl Sitemaps for Fake {
        fn files(&self, section: &str) -> Vec<String> {
            match section {
                "juridictions" => vec!["j1".into(), "j2".into()],
                "textes" => vec!["t1".into()],
                _ => vec![],
            }
        }

        async fn paths(&self, file: &str) -> Result<Vec<String>> {
            Ok((0..3).map(|i| format!("/{file}/{i}")).collect())
        }
    }

    /// Bing's pages first, then each section file after file, a run resuming where the last
    /// one stopped, an empty section skipped, and nothing once the last is read.
    #[tokio::test]
    async fn a_run_resumes_where_the_last_stopped() {
        let mut progress = Progress {
            bing: vec!["/b0".into(), "/b1".into()],
            ..Progress::default()
        };
        let day = take(&mut progress, 4, &Fake).await.unwrap();
        assert_eq!(day, ["/b0", "/b1", "/j1/0", "/j1/1"]);
        let day = take(&mut progress, 3, &Fake).await.unwrap();
        assert_eq!(day, ["/j1/2", "/j2/0", "/j2/1"]);
        let day = take(&mut progress, 10, &Fake).await.unwrap();
        assert_eq!(day, ["/j2/2", "/t1/0", "/t1/1", "/t1/2"]);
        assert!(take(&mut progress, 10, &Fake).await.unwrap().is_empty());
    }

    #[test]
    fn a_loc_becomes_its_path_and_query() {
        let xml = "<url><loc>https://librejustice.org/decision-index/fr/ca/2020?page=2&amp;x=1</loc></url>\
                   <url><loc>https://librejustice.org</loc></url>";
        let paths: Vec<String> = locs(xml).iter().map(|l| path_of(l).unwrap()).collect();
        assert_eq!(paths, ["/decision-index/fr/ca/2020?page=2&x=1", "/"]);
    }
}
