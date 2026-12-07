# LibreJustice Brazil: initial sources and deterministic release gates

Start with **one official legislation publisher at each level**: Câmara dos Deputados for federal law, ALESP for São Paulo state law, and the Prefeitura catalogue for São Paulo municipal law. Use IBGE for territorial identity and LexML for discovery and reconciliation. The first milestone is a reader getting the correct article, issuer, official source, and version from all three publishers. Then expand to broad current-law search over their catalogues.

The highest-change modules are `lj-norm`, `lj-sources`, `lj-parse`, `lj-store`, and `lj-ingest`. Work on them together against the three dated examples below. They test errors that successful downloads and plausible search results can conceal.

## 1. Initial source register

| Source | First acquisition | What it establishes |
| --- | --- | --- |
| **IBGE Localidades** | Capture the UF register and municipality register. Start with the individual record for São Paulo city. Save the source IDs and parent UF. | São Paulo state has UF code `35`; São Paulo municipality has code `3550308`. Keep geographic records and legislative issuers distinct, particularly for the Federal District. [UF endpoint](https://servicodados.ibge.gov.br/api/v1/localidades/estados) · [Municipalities endpoint](https://servicodados.ibge.gov.br/api/v1/localidades/municipios) · [São Paulo city record](https://servicodados.ibge.gov.br/api/v1/localidades/municipios/3550308) |
| **Federal — Câmara dos Deputados, Legislação Informatizada** | Capture the catalogue results, act record, original publication, updated text, and linked amendments. Start with **Lei 13.709/2018**, the LGPD, including its partial republication and commencement clause. | Distinguishes original publication, correction, consolidated wording, and the date a provision takes effect. Retain the Diário Oficial da União reference. [Catalogue](https://www.camara.leg.br/legislacao) · [LGPD updated text](https://www2.camara.leg.br/legin/fed/lei/2018/lei-13709-14-agosto-2018-787077-normaatualizada-pl.html) · [Partial republication](https://www2.camara.leg.br/legin/fed/lei/2018/lei-13709-14-agosto-2018-787077-republicacao-156213-pl.html) |
| **State — Assembleia Legislativa do Estado de São Paulo** | Fetch the `normas.xml` inventory, join amendment annotations by publisher ID, and follow each act to its text. Start with **LC estadual 863/1999** and amending **LC 944/2003**. | The XML provides an enumerable inventory. The act and amending law provide the wording and commencement evidence. I confirmed that the bulk URL returned XML from the workspace. [Bulk XML](https://www3.al.sp.gov.br/repositorio/dados-abertos/output/xml/normas.xml) · [Annotations](https://www3.al.sp.gov.br/repositorio/dados-abertos/documentacao/datasets.html?id=anotacoes_normas_xml) · [LC 863](https://www.al.sp.gov.br/repositorio/legislacao/lei.complementar/1999/alteracao-lei.complementar-863-29.12.1999.html) · [LC 944 and publication date](https://legislacao.fazenda.sp.gov.br/Paginas/lcom944.aspx) |
| **Municipal — Catálogo de Legislação Municipal de São Paulo** | Enumerate catalogue results by act type and year. Capture each act’s detail page, text, and amendment links. Start with **Lei municipal 13.392/2002**, art. 2º, I, and the 2022 amending acts. | The catalogue exposes earlier and replacement wording together. A parser can extract the correct words and still attach the wrong amount to the wrong date. I confirmed that the consolidated text returned HTML from the workspace. [Catalogue](https://legislacao.prefeitura.sp.gov.br/) · [Act metadata and amendment chain](https://legislacao.prefeitura.sp.gov.br/lei-13392-de-17-de-julho-de-2002/detalhe) · [Consolidated text](https://legislacao.prefeitura.sp.gov.br/lei-13392-de-17-de-julho-de-2002/consolidado) |
| **Senado Federal — LexML Brasil** | Query the SRU metadata service for the seed acts. Preserve the LexML URN and publisher links when present. | Supplies alternate identifiers and discovery evidence. A LexML-only record can enter the catalogue as metadata. Promoting it to searchable legal text requires an attributable text source. [Official service and documentation](https://www12.senado.leg.br/dados-abertos/legislativo/legislacao/acervo-do-portal-lexml) |
| **Next country — Cabo Verde, Boletim Oficial Eletrónico** | After the Brazilian pilot, capture **I Série issues 116 and 117 of 2026**, their contents pages, and linked acts. | Tests the shared architecture against an African Portuguese-speaking publisher with issue-level and act-level identities. [Official bulletin index](https://boe.incv.cv/Bulletins?Part=19) · [Issue 116](https://boe.incv.cv/Bulletins/Download/34235) |

## 2. Three legal answers that must pass exactly

Run each lookup through the article API, MCP, and the browser. Compare the issuer, provision, effective status, wording, and source against a separately reviewed expected record.

| Fixture | First lookup | Second lookup | Failure caught |
| --- | --- | --- | --- |
| **Federal LGPD, art. 52** | On `2021-07-31`, the article is published and **not yet in force**. | On `2021-08-01`, the article is **in force**, under art. 65, I-A. | Treating publication or republication as commencement, or applying one commencement date to the whole act. [Câmara text, arts. 52 and 65](https://www2.camara.leg.br/legin/fed/lei/2018/lei-13709-14-agosto-2018-787077-normaatualizada-pl.html) |
| **São Paulo state LC 863/1999, art. 6º** | On `2003-07-26`, return the pre-amendment wording. | On `2003-07-27`, return the wording introduced by LC 944/2003, including the `parágrafo único`. | LC 944 was signed June 26, published June 27, and specifies a 30-day delay. This catches use of the signature date, publication date, or an off-by-one interval. [Versioned text](https://www.al.sp.gov.br/repositorio/legislacao/lei.complementar/1999/alteracao-lei.complementar-863-29.12.1999.html) · [Amendment and commencement clause](https://legislacao.fazenda.sp.gov.br/Paginas/lcom944.aspx) |
| **São Paulo city Lei 13.392/2002, art. 2º, I** | On `2022-12-31`, the four-hour higher-education stipend in the provision is **R$ 897,50**. | On `2023-01-01`, it is **R$ 1.000,00**. Both responses identify municipality `3550308`. | Flattening struck-through HTML into current text, losing the inciso, or presenting a municipal amount as state law. [Municipal consolidated text and effective-date note](https://legislacao.prefeitura.sp.gov.br/lei-13392-de-17-de-julho-de-2002/consolidado) |

Add a fourth, deliberately incomplete fixture by removing the commencement evidence from a copy. The expected historical result is **“history unavailable.”** This must be distinguishable from the verified federal result **“not yet in force.”**

## 3. Deterministic release gates

Use two kinds of checks. **Offline tests** run against immutable captures with a fixed clock and no network. **Publisher refresh checks** compare a particular acquisition run with its saved inventory. A changing government website can delay a refresh without changing whether yesterday’s build passed.

| Gate | Pass condition |
| --- | --- |
| **G1 — Reproducible inputs** | For every fixture, record publisher, issuer, native ID or stable publisher URL, retrieval time, media type, raw SHA-256, and document role. All hashes verify. Expected article text and dates are reviewed against the source independently of the parser. |
| **G2 — Identity and boundaries** | Federal, state `35`, and city `3550308` filters return their exact expected ID sets. A synthetic state act and city act with identical type, number, and year produce two IDs and two permanent URLs. An alternate publisher copy of the federal act preserves both provenance records under one act. DF produces zero municipal legislative issuers. |
| **G3 — Legal text and time** | All six dated lookups above and the incomplete-evidence lookup match their expected records. Compare provision order and complete wording after Unicode NFC and whitespace normalization only. Preserve accents, punctuation, numbers, and the distinction between editorial notes and operative text. |
| **G4 — Replay and recovery** | Compare a clean import, a duplicate import, and an import interrupted after its first committed batch and resumed. All three produce the same sorted acts, provisions, version intervals, citations, canonical URLs, and source hashes. Exclude run timestamps and operational logs from the comparison. |
| **G5 — Honest coverage** | For each publisher and declared inventory scope, every distinct source record appears exactly once as **searchable full text**, **metadata only**, or **acquisition/parse failure**. Their sum equals the saved inventory count. A missing results page or incomplete bulk download fails enumeration and prevents promotion of that refresh. Each of the three named seed acts must have searchable full text. |
| **G6 — Public contract** | Browser, REST, hosted MCP, and local MCP return the same normalized act ID, issuer, provision, effective status, version, and official URL for every legal fixture. Exact issuer filters return zero out-of-scope records. The existing French-edition contract suite passes on the same build. |
| **G7 — Publication decision** | Publish a candidate snapshot only when G1–G6 pass. Display each publisher’s full-text, metadata-only, and failure counts, inventory scope, and last successful refresh. A failed refresh keeps the previous successful snapshot available. A pilot fixture pass establishes correctness on those fixtures; the inventory report establishes breadth. |

## 4. Acceptance by module

Each of the **39 workspace members** has a pass condition. Shared utilities can satisfy theirs with existing code. Later-feature gates apply when that feature is enabled in the Brazilian edition.

| First-release module | Deterministic pass condition |
| --- | --- |
| `lj-norm` | All seven G3 lookups match, including delayed commencement and missing evidence. Article, paragraph, inciso, and alínea keys resolve to the reviewed provision. |
| `lj-vocab` | The federal issuer, state `35`, city `3550308`, and DF each round-trip through stored ID, public route, and display label. |
| `lj-sources` | Replaying saved catalogue pages and bulk files produces the exact expected native ID set. A missing page fails enumeration. A missing act body yields a recorded fetch failure. |
| `lj-parse` | The three seed acts match independently reviewed provision trees. Superseded text, editorial notes, and current text occupy their expected fields. |
| `lj-store` | G2 and G4 pass after both fresh installation and upgrade. No duplicate canonical IDs or overlapping verified versions exist for the same provision and scope. |
| `lj-ingest` | G4 and G5 pass per publisher. Injecting a state-source failure leaves the federal and municipal refreshes able to finish. |
| `lj-core` | Fixed Brazilian date and title examples normalize to expected values while retaining source spelling. Existing French identity fixtures pass. |
| `lj-extract` | A labelled set of local, cross-jurisdiction, and ambiguous references yields the exact expected targets. The ambiguous case produces zero resolved edges. |
| `lj-extract-rows` | Every stored citation span selects the expected characters in the source text. A second extraction yields identical sorted rows. |
| `lj-versions` | A Brazilian rule-version change queues exactly the fixture IDs affected. A completed second pass queues zero. |
| `lj-fold` | Composed and decomposed forms of `São`, `ação`, and `Constituição` yield identical comparison keys and preserve display strings. |
| `lj-textsearch` | Accented and unaccented test queries retrieve the same expected IDs. Highlights point to the original accented text. Law and article numbers survive tokenization. |
| `lj-suggest` | With a fixed corpus and stable tie-break, `constituicao` returns the expected accented suggestion. Same-title state and municipal results carry distinct issuer labels. |
| `lj-dtos` | Existing response fixtures deserialize. Brazilian fixtures round-trip issuer, official source, text availability, and historical status without field loss. |
| `lj-api` | All G3 and G6 cases pass, including alternating state and municipal requests against a warm cache. |
| `lj-mcp-tools` | `search_norms` and `get_norm` expose the Brazilian filters and match the REST fixtures. Tool discovery lists the enabled collections. |
| `lj-web` | A browser test selects Estado and Município separately, opens both acts, and reproduces the municipal stipend transition before and after hydration. |
| `lj-server` | The same binary starts under Brazilian and existing-edition configuration. SSR, REST, and MCP use the expected edition, canonical origin, and enabled collections. |

| Shared module | Deterministic pass condition |
| --- | --- |
| `lj-pg` | Fresh and upgraded databases reach the same migration version. A second startup applies zero migrations. |
| `lj-bucket` | Same native ID from two publishers yields distinct keys. Both revisions of a corrected document can be read back with their original hashes. |
| `lj-chunk` | Every expected span containing `§`, `º`, or an accented letter maps back to the correct source characters and fits the token limit. |
| `lj-llm` | For semantic search enablement, use frozen vectors, a fixed query set, and reviewed relevance labels. Hybrid recall@10 must equal or exceed lexical recall@10. A model change requires a new evaluation. |
| `lj-telemetry` | An injected publisher failure and a successful zero-change refresh produce distinct recorded outcomes under the correct edition and publisher. |
| `lj-identity` | With a fixed clock and test salt, changing locale preserves the expected request identity and rotation behavior. |
| `lj-mail` | A rendered Brazilian account email matches the `pt-BR` fixture and contains the configured sender, support address, and action origin. |
| `lj-crawlers` | For every configured crawler category, generated robots and edge-policy outputs match the edition’s expected rules. |
| `lj-pdf` | The seed PDF yields the reviewed article in page order. An image-only fixture yields the scan-required outcome. |
| `lj-office` | An official Word fixture yields the reviewed headings, provision numbering, text, and footnotes in order. |
| `lj-image` | Fixed scan samples decode to expected dimensions and pixel hashes. The oversized sample returns the expected error. |
| `lj-draw` | With pinned fonts and renderer, selected paragraph bounds and their source anchors match the saved layout fixture. |

| Later module | Deterministic enablement gate |
| --- | --- |
| `lj-annonces` | Two copies of one procurement merge. Two distinct procurements from one buyer remain separate. Deadline, time zone, and currency match the source fixtures. |
| `lj-sources-annonces` | Replayed PNCP pages yield the expected control IDs. A corrected notice updates one record and retains both source revisions. [PNCP consultation API](https://pncp.gov.br/api/consulta/swagger-ui/index.html) |
| `lj-gazette` | The imported notice IDs equal the reviewed issue inventory. Every notice resolves to its issue, date, and source location. |
| `lj-summary` | With saved model responses, quoted excerpts match source spans exactly. A versioned review set checks court, outcome, and cited provisions before a model or prompt is enabled. |
| `lj-quantum` | On reviewed Brazilian judgments, beneficiary, award category, and BRL amount match the expected rows. Claimed and rejected amounts produce zero award rows. |
| `lj-redact-core` | Labelled synthetic CPF, phone, and address fixtures produce the expected suggestions. After redaction the selected values are absent. Negative examples preserve statute and case numbers. |
| `lj-redact` | A browser test exports and reopens redacted PDF and Word fixtures. The selected synthetic identifier is absent and surrounding text matches. |
| `lj-htr` | With pinned weights, lexicon, and transcription set, the Portuguese configuration yields lower word error rate than the existing French configuration. |
| `lj-workspace-hack` | The locked workspace builds for both editions and its dependency-consistency check passes. |

## 5. Rollout and verification status

1. **Clone and establish the baseline.** Clone `arthrod/librejustice` into `/workspace/librejustice`, record the checkout, and run the existing suite. The assessed revision was `1aad0099cf1f27b1a6beb24254ab8881a6a34a35`. [Reviewed repository](https://github.com/arthrod/librejustice/tree/1aad0099cf1f27b1a6beb24254ab8881a6a34a35)
2. **Deliver the three Brazilian acts end to end**, then expand the three publisher inventories. Add other states and municipalities publisher by publisher, preserving explicit coverage for each. For later case law, source opinions from a court’s published full-text collection. The public DataJud API supplies process metadata. [CNJ DataJud](https://datajud-wiki.cnj.jus.br/api-publica/)
3. **Run the Cabo Verde pilot.** For each of the two selected issues, the set of imported acts must equal the set in the official contents. Every act must resolve to its issue and official source with zero Brazilian territorial identifiers attached.

The official seed texts and boundary evidence were checked for this plan. The persistent clone, immutable captures, complete catalogue counts, and executable gate results remain pending. The six dated answers above are the first concrete acceptance targets.
