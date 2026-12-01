//! Digitech's public portals of acts: the table of those read, and one reader per product.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use chrono::{Datelike, Days, NaiveDate, Utc};
use futures::stream::{self, Stream, StreamExt};
use lj_sources::actes::{ActesClient, Page};
use lj_sources::digitech::{self as dt, ArcadePage, Entity, PageAct, Product};
use lj_store::repository::{DecisionRepository, LocalActFeed, LocalActFeedRow, LocalActListed};

use super::{url_id, Host, LIST_BATCH, WIDTH};

const PORTALS: &str = include_str!("../../../data/digitech_portals.tsv");
/// Where a portal is read from when it names no first day.
const FIRST_DAY: NaiveDate = NaiveDate::from_ymd_opt(2000, 1, 1).expect("a day");
/// A WebDelib search also holds acts older than the first séance its form offers.
const EARLIEST: NaiveDate = NaiveDate::from_ymd_opt(1900, 1, 1).expect("a day");
const ARCADE_PAGE: usize = 500;
/// Séances per Arcade page: each carries its whole tree, about 1 MB.
const ARCADE_SEANCES: usize = 5;
/// Months without an act after which a summary is not read further back.
const EMPTY_MONTHS: usize = 24;
/// How far before its last listing a portal is read again, for the acts published late.
const RELIST_DAYS: u64 = 92;

/// A portal of the table, its acts filed under its authority unless a label names another.
pub(super) struct Portal {
    pub key: String,
    base: String,
    product: Product,
    siren: Option<String>,
    authority: String,
    /// The acts before it belong to authorities the portal does not tell apart.
    from: Option<NaiveDate>,
    others: Vec<Other>,
}

struct Other {
    label: String,
    siren: Option<String>,
    authority: String,
}

fn cell(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

pub(super) fn portals() -> Result<Vec<Portal>> {
    let mut portals: Vec<Portal> = Vec::new();
    for (n, line) in (1..).zip(PORTALS.lines()) {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some(other) = line.strip_prefix('\t') {
            let [label, siren, authority] = other.split('\t').collect::<Vec<_>>()[..] else {
                bail!("digitech_portals.tsv:{n}: a label line holds a label, a SIREN and an authority");
            };
            let portal = portals.last_mut().with_context(|| {
                format!("digitech_portals.tsv:{n}: a label line before any portal")
            })?;
            portal.others.push(Other {
                label: label.to_string(),
                siren: cell(siren),
                authority: authority.to_string(),
            });
            continue;
        }
        let cells: Vec<&str> = line.split('\t').collect();
        let [base, product, siren, authority, rest @ ..] = &cells[..] else {
            bail!("digitech_portals.tsv:{n}: a portal line holds a base, a product, a SIREN and an authority");
        };
        let product = Product::of(product)
            .with_context(|| format!("digitech_portals.tsv:{n}: no product {product:?}"))?;
        let from = rest
            .first()
            .and_then(|f| cell(f))
            .map(|f| NaiveDate::parse_from_str(&f, "%Y-%m-%d"))
            .transpose()
            .with_context(|| format!("digitech_portals.tsv:{n}: its first day"))?;
        let Some((_, rest)) = base.split_once("://") else {
            bail!("digitech_portals.tsv:{n}: {base} is no absolute URL");
        };
        portals.push(Portal {
            key: format!("digitech:{rest}"),
            base: base.to_string(),
            product,
            siren: cell(siren),
            authority: authority.to_string(),
            from,
            others: Vec::new(),
        });
    }
    Ok(portals)
}

impl Portal {
    pub(super) fn feed(&self) -> LocalActFeedRow {
        LocalActFeedRow {
            key: self.key.clone(),
            kind: self.product.kind(),
            url: self.base.clone(),
            publisher: self.authority.clone(),
            title: self.product.title().to_string(),
            columns: Vec::new(),
        }
    }

    /// The SIREN and the authority of an act filed under `label`.
    fn authority(&self, label: Option<&str>) -> (Option<&str>, &str) {
        match label.and_then(|l| self.others.iter().find(|o| o.label == l)) {
            Some(o) => (o.siren.as_deref(), &o.authority),
            None => (self.siren.as_deref(), &self.authority),
        }
    }
}

/// What listing a portal found.
#[derive(Default)]
struct Listed {
    acts: Vec<LocalActListed>,
    requests: usize,
    /// Acts listed twice: the same file, under the same number or subject.
    duplicates: usize,
    /// Acts whose file an earlier act gave, kept under their own fields.
    shared: usize,
    /// Arcade acts that carry no file.
    no_file: usize,
    /// Pages answering another status than 200, left unread.
    unread: usize,
    /// The acts under each assembly or type the portal names.
    labels: BTreeMap<String, usize>,
    /// WebDelib days whose search still answers its cap.
    capped: usize,
    failure: Option<String>,
}

impl Listed {
    fn kinds(&self) -> BTreeMap<&str, usize> {
        let mut kinds = BTreeMap::new();
        for a in &self.acts {
            *kinds
                .entry(a.kind.as_deref().unwrap_or_default())
                .or_default() += 1;
        }
        kinds
    }

    fn oldest(&self) -> Option<i32> {
        self.acts
            .iter()
            .filter_map(|a| a.act_date)
            .min()
            .map(|d| d.year())
    }
}

/// One portal's requests, paced and paused as the fetch paces a host; `once`, a refusal closes it.
struct Pacer<'a> {
    client: &'a ActesClient,
    host: &'a mut Host,
    once: bool,
}

enum Got {
    Body(String),
    Status(u16),
}

impl Pacer<'_> {
    async fn ask(&mut self, url: &str, form: Option<&[(&str, String)]>) -> Result<Got> {
        loop {
            if self.host.closed {
                bail!("{url}: the portal is closed for the run");
            }
            let ready = [self.host.ready_at(), self.host.paused_until]
                .into_iter()
                .flatten()
                .max();
            if let Some(at) = ready {
                tokio::time::sleep_until(at.into()).await;
            }
            self.host.ask(Instant::now());
            match self.client.page(url, form).await {
                Ok(Page::Body(body)) => {
                    self.host.answered();
                    return Ok(Got::Body(body));
                }
                Ok(Page::Status(status)) => {
                    self.host.answered();
                    return Ok(Got::Status(status));
                }
                Ok(Page::Refused(refusal)) => {
                    self.host.refuse(Instant::now());
                    self.host.closed |= self.once;
                    tracing::warn!(%url, %refusal, refusals = self.host.refusals, "actes: a portal refused");
                }
                Err(e) => {
                    self.host.fail();
                    let error = format!("{:#}", anyhow::Error::from(e));
                    tracing::warn!(%url, %error, errors = self.host.errors, "actes: a portal request failed");
                }
            }
        }
    }

    async fn body(&mut self, url: &str, form: Option<&[(&str, String)]>) -> Result<String> {
        match self.ask(url, form).await? {
            Got::Body(body) => Ok(body),
            Got::Status(status) => bail!("{url}: status {status}"),
        }
    }
}

/// The acts of a portal as they are read, each URL kept by the first act that gives it.
struct Collect<'a> {
    portal: &'a Portal,
    communes: &'a HashMap<String, String>,
    /// The number and the subject of the act that gave each URL.
    urls: HashMap<i64, (Option<String>, Option<String>)>,
    ids: HashSet<i64>,
    out: Listed,
}

impl Collect<'_> {
    fn push(&mut self, url: String, act: PageAct) {
        let (siren, authority) = self.portal.authority(act.label.as_deref());
        if let Some(label) = &act.label {
            *self.out.labels.entry(label.clone()).or_default() += 1;
        }
        let fields = format!(
            "\n{authority}\n{}\n{}\n{}\n{}",
            siren.unwrap_or_default(),
            act.number.as_deref().unwrap_or_default(),
            act.date.map(|d| d.to_string()).unwrap_or_default(),
            act.subject.as_deref().unwrap_or_default()
        );
        let mut url = Some(url);
        if let Some(u) = &url {
            let id = url_id(u);
            match self.urls.get(&id) {
                Some((number, subject))
                    if (number.is_some() && *number == act.number) || *subject == act.subject =>
                {
                    self.out.duplicates += 1;
                    return;
                }
                Some(_) => {
                    self.out.shared += 1;
                    url = None;
                }
                None => {
                    self.urls
                        .insert(id, (act.number.clone(), act.subject.clone()));
                }
            }
        }
        let id = url_id(url.as_deref().unwrap_or(&fields));
        if !self.ids.insert(id) {
            self.out.duplicates += 1;
            return;
        }
        let siren = siren.map(str::to_string);
        self.out.acts.push(LocalActListed {
            id,
            url,
            insee: siren.as_ref().and_then(|s| self.communes.get(s)).cloned(),
            siren,
            authority: authority.to_string(),
            kind: act.kind,
            number: act.number,
            act_date: act.date,
            subject: act.subject,
        });
    }
}

/// The acts the portal lists, those since `since` when given; a failure is kept with what was read.
async fn list(
    client: &ActesClient,
    host: &mut Host,
    once: bool,
    portal: &Portal,
    since: Option<NaiveDate>,
    communes: &HashMap<String, String>,
) -> Listed {
    let start = [portal.from, since].into_iter().flatten().max();
    let before = host.requests;
    let mut pacer = Pacer { client, host, once };
    let mut c = Collect {
        portal,
        communes,
        urls: HashMap::new(),
        ids: HashSet::new(),
        out: Listed::default(),
    };
    let read = match portal.product {
        Product::WebdelibPlus => webdelibplus(&mut pacer, &mut c, start).await,
        Product::WebDelib => webdelib(&mut pacer, &mut c, start).await,
        Product::Arcade => arcade(&mut pacer, &mut c, start).await,
    };
    let mut out = c.out;
    out.requests = pacer.host.requests - before;
    if let Err(e) = read {
        out.failure = Some(format!("{e:#}"));
    }
    out
}

fn previous_month((y, m): (i32, u32)) -> (i32, u32) {
    match m {
        1 => (y - 1, 12),
        _ => (y, m - 1),
    }
}

async fn webdelibplus(
    p: &mut Pacer<'_>,
    c: &mut Collect<'_>,
    start: Option<NaiveDate>,
) -> Result<()> {
    let base = c.portal.base.clone();
    let first = dt::seances(
        &p.body(&format!("{base}/jsp/seances.jsp?role=usager"), None)
            .await?,
    );
    let summaries = first.summaries.clone();
    let mut pages = vec![first];
    if pages[0].archives {
        let url = format!("{base}/jsp/seances_archives.jsp?role=usager");
        pages.push(dt::seances(&p.body(&url, None).await?));
    }
    let mut seen = HashSet::new();
    for page in pages {
        for m in page.minutes {
            if start.is_none_or(|s| m.date.is_none_or(|d| d >= s)) {
                c.push(dt::download_file(&base, &m.file), m);
            }
        }
        for a in page.agendas {
            if start.is_some_and(|s| a.date < s) || !seen.insert(a.href.clone()) {
                continue;
            }
            let html = match p.ask(&format!("{base}/jsp/{}", a.href), None).await? {
                Got::Body(html) => html,
                Got::Status(status) => {
                    c.out.unread += 1;
                    tracing::warn!(portal = %c.portal.key, href = %a.href, status, "actes: a séance left unread");
                    continue;
                }
            };
            for act in dt::agenda(&html) {
                let act = PageAct {
                    date: Some(a.date),
                    label: Some(a.assembly.clone()),
                    ..act
                };
                c.push(dt::download_file(&base, &act.file), act);
            }
        }
    }
    let today = Utc::now().date_naive();
    for summary in summaries
        .iter()
        .filter(|s| matches!(s.as_str(), "summary_orders.jsp" | "summary_decisions.jsp"))
    {
        let url = format!("{base}/jsp/{summary}?role=usager");
        let shown = dt::summary(&p.body(&url, None).await?);
        let first = shown
            .first_year
            .and_then(|y| NaiveDate::from_ymd_opt(y, 1, 1))
            .unwrap_or(today);
        let first = [first, FIRST_DAY, start.unwrap_or(FIRST_DAY)]
            .into_iter()
            .max()
            .unwrap_or(FIRST_DAY);
        let (mut month, mut empty) = ((today.year(), today.month()), 0);
        let mut shown = Some(shown);
        while month >= (first.year(), first.month()) && empty < EMPTY_MONTHS {
            let acts = match shown.take_if(|s| s.shown == Some(month)) {
                Some(s) => s.acts,
                None => {
                    let (y, m) = month;
                    match p.ask(&format!("{url}&date={m:02}-{y}"), None).await? {
                        Got::Body(html) => dt::summary(&html).acts,
                        Got::Status(status) => {
                            c.out.unread += 1;
                            tracing::warn!(portal = %c.portal.key, %summary, y, m, status, "actes: a month left unread");
                            Vec::new()
                        }
                    }
                }
            };
            empty = if acts.is_empty() { empty + 1 } else { 0 };
            for act in acts {
                c.push(dt::download_file(&base, &act.file), act);
            }
            month = previous_month(month);
        }
        for act in shown.into_iter().flat_map(|s| s.acts) {
            c.push(dt::download_file(&base, &act.file), act);
        }
    }
    Ok(())
}

/// The windows a WebDelib search reads, one per calendar year from `first` to `last`.
fn years(first: NaiveDate, last: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    (first.year()..=last.year())
        .filter_map(|y| {
            let from = NaiveDate::from_ymd_opt(y, 1, 1)?.max(first);
            let to = NaiveDate::from_ymd_opt(y, 12, 31)?.min(last);
            Some((from, to))
        })
        .collect()
}

/// A window whose search answers the cap, cut in two halves.
fn halves((from, to): (NaiveDate, NaiveDate)) -> [(NaiveDate, NaiveDate); 2] {
    let mid = from + (to - from) / 2;
    [(from, mid), (mid + Days::new(1), to)]
}

async fn webdelib(p: &mut Pacer<'_>, c: &mut Collect<'_>, start: Option<NaiveDate>) -> Result<()> {
    let base = c.portal.base.clone();
    let today = Utc::now().date_naive();
    let mut windows = match start {
        Some(start) => years(start, today),
        None => {
            let url = format!("{base}/servlet/WebDelibFieldSearchServlet");
            let first = dt::webdelib_first_day(&p.body(&url, None).await?).unwrap_or(FIRST_DAY);
            let mut windows = vec![(EARLIEST, first - Days::new(1))];
            windows.extend(years(first, today));
            windows
        }
    };
    let search = format!("{base}/servlet/WebDelibSearchServlet");
    while let Some((from, to)) = windows.pop() {
        let form = [
            ("hideRecDetail", "true".to_string()),
            ("recGlobale", String::new()),
            ("dtdebut", from.format("%d/%m/%Y").to_string()),
            ("dtfin", to.format("%d/%m/%Y").to_string()),
            ("nbresults", "100".to_string()),
        ];
        let results = dt::webdelib_results(&p.body(&search, Some(&form)).await?);
        if results.total >= dt::WEBDELIB_CAP {
            if from < to {
                windows.extend(halves((from, to)));
                continue;
            }
            c.out.capped += 1;
            tracing::warn!(portal = %c.portal.key, day = %from, total = results.total, "actes: a day answers the search's cap");
        }
        for act in results.acts {
            c.push(dt::webdelib_file(&base, &act.file), act);
        }
    }
    Ok(())
}

/// Every entity `filter` finds, a page at a time, each handed to `each`.
async fn arcade_all(
    p: &mut Pacer<'_>,
    base: &str,
    view: &str,
    filter: &str,
    size: usize,
    mut each: impl FnMut(Entity),
) -> Result<()> {
    let mut page = 0;
    loop {
        let url = dt::arcade_search(base, view, filter, page, size);
        let found: ArcadePage = serde_json::from_str(&p.body(&url, None).await?)
            .with_context(|| format!("{url}: no page of entities"))?;
        found.content.into_iter().for_each(&mut each);
        page += 1;
        if page >= found.page.total_pages {
            return Ok(());
        }
    }
}

/// The view a search names: `none`, else the first of the portal's configuration that answers.
async fn arcade_view(p: &mut Pacer<'_>, base: &str) -> Result<String> {
    let probe = |view: &str| dt::arcade_search(base, view, "entityType.code = DELIB", 0, 1);
    if let Got::Body(_) = p.ask(&probe("none"), None).await? {
        return Ok("none".to_string());
    }
    let conf: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&p.body(&dt::arcade_conf(base), None).await?)
            .with_context(|| format!("{base}: its configuration"))?;
    for (view, v) in &conf {
        if v.get("entityFilter").is_some() {
            if let Got::Body(_) = p.ask(&probe(view), None).await? {
                return Ok(view.clone());
            }
        }
    }
    bail!("{base}: no view answers a search")
}

fn arcade_after(day: NaiveDate) -> String {
    format!(",publicationDate >= {}", dt::arcade_since(day))
}

async fn arcade(p: &mut Pacer<'_>, c: &mut Collect<'_>, start: Option<NaiveDate>) -> Result<()> {
    let base = c.portal.base.clone();
    let view = arcade_view(p, &base).await?;
    let labels: Vec<&str> = c.portal.others.iter().map(|o| o.label.as_str()).collect();
    let mut seance_of: HashMap<i64, String> = HashMap::new();
    if !labels.is_empty() {
        let filter = format!(
            "entityType.code = SEANCE,parameters.SEANCE_ASSEMBLY_LABEL in {}{}",
            labels.join(";"),
            start
                .map(|s| arcade_after(s - Days::new(365)))
                .unwrap_or_default()
        );
        arcade_all(p, &base, &view, &filter, ARCADE_SEANCES, |seance| {
            let Some(label) = seance.param("SEANCE_ASSEMBLY_LABEL") else {
                return;
            };
            for e in seance.walk() {
                if e.entity_type_code == "DELIB" {
                    seance_of.insert(e.id, label.clone());
                }
            }
        })
        .await?;
    }
    let after = start.map(arcade_after).unwrap_or_default();
    let filter = format!("entityType.code = DELIB{after}");
    arcade_all(p, &base, &view, &filter, ARCADE_PAGE, |e| {
        let Some(content) = &e.content_id else {
            c.out.no_file += 1;
            return;
        };
        let act = PageAct {
            number: e.param("DELIB_NUMBER"),
            subject: e.param("DELIB_TITLE").or_else(|| e.name.clone()),
            date: e.param_day("DELIB_DATE_VOTE").or_else(|| e.published()),
            kind: Some("délibération".to_string()),
            label: seance_of.get(&e.id).cloned(),
            file: content.clone(),
        };
        c.push(dt::arcade_content(&base, content), act);
    })
    .await?;
    let filter = format!("entityType.code = ACTE{after}");
    arcade_all(p, &base, &view, &filter, ARCADE_PAGE, |acte| {
        let file = acte.children.iter().find(|f| {
            f.entity_type_code == "ACTE_FILE"
                && f.content_id.is_some()
                && f.param("ACTE_FILE_TYPE").is_none_or(|t| t == "ACTE")
        });
        let Some(content) = file.and_then(|f| f.content_id.clone()) else {
            c.out.no_file += 1;
            return;
        };
        let kind = acte.param("ACTE_TYPE");
        let act = PageAct {
            number: acte.param("ACTE_NUMBER"),
            subject: acte.param("ACTE_TITLE").or_else(|| acte.name.clone()),
            date: ["ACTE_DATE_ACT", "ACTE_CLI_DATE_ACTE", "ACTE_CRAP_DATE_SIGN"]
                .into_iter()
                .find_map(|code| acte.param_day(code))
                .or_else(|| acte.published()),
            kind: kind.as_deref().and_then(dt::kind_of),
            label: kind,
            file: content.clone(),
        };
        c.push(dt::arcade_content(&base, &content), act);
    })
    .await?;
    Ok(())
}

/// The domain a portal's host sits under: one tenant's servers often carry many portals.
fn site(base: &str) -> &str {
    let host = base.split('/').nth(2).unwrap_or(base);
    match host.rmatch_indices('.').nth(1) {
        Some((i, _)) => &host[i + 1..],
        None => host,
    }
}

/// Each portal's listing, those of a site one after another at its pace, [`WIDTH`] sites at once.
fn listings<'a, T: 'a>(
    client: &'a ActesClient,
    communes: &'a HashMap<String, String>,
    once: bool,
    chosen: Vec<(T, &'a Portal, Option<NaiveDate>)>,
) -> impl Stream<Item = (T, &'a Portal, Option<NaiveDate>, Listed)> + 'a {
    let mut sites: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for (t, p, since) in chosen {
        let portal: &'a Portal = p;
        sites
            .entry(site(&portal.base))
            .or_default()
            .push((t, portal, since));
    }
    stream::iter(sites.into_values())
        .map(move |portals| {
            Box::pin(stream::unfold(
                (portals.into_iter(), Host::default()),
                move |(mut rest, mut host)| async move {
                    let (t, p, since) = rest.next()?;
                    let l = list(client, &mut host, once, p, since, communes).await;
                    Some(((t, p, since, l), (rest, host)))
                },
            ))
        })
        .flatten_unordered(WIDTH)
}

/// Lists the portals of `feeds` found in the table and stores each one's acts.
pub(super) async fn list_feeds(
    repo: &DecisionRepository<'_>,
    client: &ActesClient,
    feeds: &[LocalActFeed],
    full: bool,
    communes: &HashMap<String, String>,
) -> Result<()> {
    let table = portals()?;
    let mut chosen = Vec::new();
    for f in feeds {
        let since = match full {
            true => None,
            false => f.listed_at.map(|t| t.date_naive() - Days::new(RELIST_DAYS)),
        };
        match table.iter().find(|p| p.key == f.key) {
            Some(p) => chosen.push((f, p, since)),
            None => {
                tracing::warn!(feed = %f.key, "actes: a Digitech feed no longer in the table, left unread")
            }
        }
    }
    let mut running = std::pin::pin!(listings(client, communes, false, chosen));
    let (mut acts, mut unread) = (0, 0);
    while let Some((f, _, since, l)) = running.next().await {
        let (mut new, mut changed) = (0, 0);
        for batch in l.acts.chunks(LIST_BATCH) {
            let (n, c) = repo.local_act_list(&f.key, batch).await?;
            (new, changed) = (new + n, changed + c);
        }
        tracing::info!(
            feed = %f.key,
            ?since,
            acts = l.acts.len(),
            new,
            changed,
            kinds = ?l.kinds(),
            oldest = ?l.oldest(),
            requests = l.requests,
            duplicates = l.duplicates,
            shared = l.shared,
            no_file = l.no_file,
            unread = l.unread,
            capped = l.capped,
            "actes: portal listed"
        );
        acts += l.acts.len();
        match &l.failure {
            None => {
                repo.local_act_feed_listed(&f.key, i32::try_from(l.acts.len())?)
                    .await?
            }
            Some(failure) => {
                unread += 1;
                tracing::warn!(feed = %f.key, %failure, "actes: portal not read to its end");
            }
        }
    }
    tracing::info!(acts, unread, "actes: portals listed");
    Ok(())
}

/// Lists the portals of the table, or the one keyed `key`, and logs what each holds; stores
/// nothing, and a portal's first refusal closes its site.
pub(super) async fn dry_run(client: &ActesClient, key: Option<&str>) -> Result<()> {
    let table = portals()?;
    let chosen: Vec<((), &Portal, Option<NaiveDate>)> = table
        .iter()
        .filter(|p| key.is_none_or(|k| p.key == k))
        .map(|p| ((), p, None))
        .collect();
    if let (Some(key), true) = (key, chosen.is_empty()) {
        bail!("actes: no portal keyed {key}");
    }
    let communes = HashMap::new();
    let mut running = std::pin::pin!(listings(client, &communes, true, chosen));
    let mut total = 0;
    while let Some(((), p, _, l)) = running.next().await {
        let mut authorities: BTreeMap<&str, usize> = BTreeMap::new();
        for a in &l.acts {
            *authorities.entry(&a.authority).or_default() += 1;
        }
        total += l.acts.len();
        tracing::info!(
            portal = %p.key,
            product = p.product.kind(),
            acts = l.acts.len(),
            files = l.acts.iter().filter(|a| a.url.is_some()).count(),
            kinds = ?l.kinds(),
            authorities = ?authorities,
            oldest = ?l.oldest(),
            requests = l.requests,
            duplicates = l.duplicates,
            shared = l.shared,
            no_file = l.no_file,
            unread = l.unread,
            capped = l.capped,
            labels = ?l.labels,
            failure = ?l.failure,
            "actes: portal listed, dry run"
        );
    }
    tracing::info!(acts = total, "actes: portals listed, dry run");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_portal_has_a_key_of_its_own_and_sirens_passing_the_luhn_check() {
        let table = portals().unwrap();
        let keys: HashSet<&str> = table.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys.len(), table.len());
        let sirens = table
            .iter()
            .flat_map(|p| p.others.iter().map(|o| &o.siren).chain([&p.siren]))
            .flatten();
        for siren in sirens {
            assert_eq!(super::super::siren(siren).as_deref(), Some(siren.as_str()));
        }
        let tpm = table
            .iter()
            .find(|p| p.key == "digitech:actes.metropoletpm.fr")
            .unwrap();
        assert_eq!(
            tpm.authority(Some("Arretes Ville")),
            (Some("218301372"), "Toulon")
        );
        assert_eq!(
            tpm.authority(Some("Decisions")),
            (Some("248300543"), "Métropole Toulon-Provence-Méditerranée")
        );
    }

    #[test]
    fn a_webdelib_search_reads_a_year_at_a_time_and_halves_a_window_at_its_cap() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(
            years(day(2015, 10, 19), day(2017, 3, 2)),
            [
                (day(2015, 10, 19), day(2015, 12, 31)),
                (day(2016, 1, 1), day(2016, 12, 31)),
                (day(2017, 1, 1), day(2017, 3, 2))
            ]
        );
        assert_eq!(
            halves((day(2026, 1, 1), day(2026, 12, 31))),
            [
                (day(2026, 1, 1), day(2026, 7, 2)),
                (day(2026, 7, 3), day(2026, 12, 31))
            ]
        );
        assert_eq!(
            halves((day(2026, 3, 4), day(2026, 3, 5))),
            [
                (day(2026, 3, 4), day(2026, 3, 4)),
                (day(2026, 3, 5), day(2026, 3, 5))
            ]
        );
    }
}
