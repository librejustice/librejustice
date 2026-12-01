//! An amending act read into instructions.

use std::sync::LazyLock;

use regex::Regex;

use crate::refs::{self, TextRef, Unit};
use crate::simplify::{canonical, clean_payload, mask, simplify};
use crate::wording::{collapse_spaces, label_of, Label};

pub struct ActArticle<'a> {
    pub num: &'a str,
    pub text: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

/// Which of the words' occurrences an instruction edits (« après chaque
/// occurrence des mots », « la deuxième occurrence du mot »).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occurrence {
    Every,
    At(refs::Rank),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub text: Option<TextRef>,
    /// Empty when the instruction reaches the text itself.
    pub articles: Vec<String>,
    /// Empty when the instruction reaches the whole article.
    pub paths: Vec<Vec<Unit>>,
    pub edge: Option<Edge>,
    pub occurrence: Option<Occurrence>,
    /// Every article of the text (« dans l'ensemble du code »).
    pub everywhere: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Rewrite(Vec<String>),
    Replace {
        old: String,
        new: String,
    },
    InsertWords {
        after: Option<String>,
        before: Option<String>,
        words: String,
    },
    DeleteWords(String),
    /// The unit's end, after words that stand once in it, worded anew.
    RewriteEnd {
        after: String,
        words: String,
    },
    AppendWords(String),
    AppendPhrases(String),
    InsertPhraseAfter(String),
    InsertParasAfter(Vec<String>),
    InsertParasBefore(Vec<String>),
    /// A labelled alinéa put in its label's order (« il est rétabli un 8° »).
    InsertLabelled(Vec<String>),
    Delete,
    CreateArticle(Vec<String>),
    RepealArticle,
    RepealText,
    /// Passages read « Au lieu de : … Lire : … », each replaced where it stands once.
    ReplacePassages(Vec<(Vec<String>, Vec<String>)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// An amending line whose operation the grammar does not read.
    Unread,
    /// A new text that elides what it keeps.
    Ellipsis,
    Renumbering,
    /// « dispositions contraires, notamment celles du décret X ».
    ContraryProvisions,
    NoPayload,
    Locator(String),
    /// Words replaced in every text, or every text of a kind, none named.
    EveryText,
    /// Another act carries the same body: a journal span filed under each act it prints.
    SharedBody,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub target: Target,
    pub op: Result<Op, Stop>,
    pub in_article: String,
    pub in_part: Option<String>,
    /// The numbered item of the act's article the instruction sits in (« 1° »).
    pub in_item: Option<String>,
    pub line: String,
}

#[derive(Clone, Debug, Default)]
struct Ctx {
    text: Option<TextRef>,
    articles: Vec<String>,
    paths: Vec<Vec<Unit>>,
    /// Under « dans l'ensemble des textes » or « dans toutes les dispositions législatives ».
    every_text: bool,
}

static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:est|sont)\s+(?:ainsi\s+)?(?:modifiee?s?|completee?s?)(?:\s+et\s+(?:completee?s?|modifiee?s?))?(?:\s+(?:comme suit|ainsi qu'il suit|de la maniere suivante|ainsi))?\s*:\s*$").unwrap()
});
static REWRITE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:est|sont)\s+(?:ainsi\s+|desormais\s+|nouvellement\s+)?(?:redigee?s?|libellee?s?|retablie?s?\s+dans\s+la\s+redaction\s+suivante)|redigee?s?\s+(?:comme suit|ainsi)|(?:est|sont)\s+(?:abrogee?s?\s+et\s+)?remplacee?s?\s+(?:comme suit|ainsi qu'il suit|par\s+(?:les dispositions|la disposition|le texte|ce qui|(?:celles?|ceux)\s+qui\s+suivent|celui\s+qui\s+suit|un|une|deux|trois|quatre|cinq|six|sept|huit|neuf|dix|\d+|des|les)\b)|(?:est|sont)\s+modifiee?s?(?:\s+et\s+completee?s?)?\s+(?:comme suit|ainsi qu'il suit|de la maniere suivante|par la disposition suivante|par les dispositions suivantes|ainsi\s*:)|se lit (?:desormais )?comme suit|(?:est|sont)\s+ainsi\s+retablie?s?\s*:").unwrap()
});
static REPLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"remplacee?s?\s+(?:respectivement\s+)?par|sont substitues?|est substitue|remplacer\s+(?:les?\s+mots?|la reference)|au lieu de").unwrap()
});
static DELETE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:est|sont)\s+(?:et\s+demeurent?\s+)?(?:supprimee?s?|abrogee?s?)|^(?:sont|est)\s+(?:supprimee?s?|abrogee?s?)|\bsupprimer\b").unwrap()
});
static INSERT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:il\s+est|sont|est)\s+(?:insere|inseree|inseres|inserees|ajoute|ajoutee|ajoutes|ajoutees|cree|creee|crees|retabli|retablie|retablis|introduit|introduite|introduits)\b|\binserer\b|\bajouter\b").unwrap()
});
static COMPLETE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:est|sont)\s+completee?s?\s+(?:par|comme suit|ainsi qu'il suit|ainsi\s*:)|\bcompleter\b").unwrap()
});
static RENUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bdevien(?:t|nent)\b|\brenumerote").unwrap());
static CONTRARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"dispositions\s+(?:reglementaires\s+|legislatives\s+)?(?:anterieures\s*,?\s*)?(?:et\s+)?contraires|\btoutes\s+(?:les\s+)?dispositions\s+(?:reglementaires\s+|legislatives\s+)?anterieures").unwrap()
});
/// The next operation of a line that holds several on one unit:
/// `les mots « a » sont remplacés par « b » et le mot « c » est supprimé`.
static NEXT_OPERATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[,;]?\s+et\s+(?:,\s*)?((?:(?:apres|avant)\s+)?(?:les mots|le mot|la reference|les references|le chiffre|les chiffres|le nombre|le montant|le taux|la date|la phrase)\b)").unwrap()
});

/// A masked line cut into its operations, each after the first under the
/// first one's locator; a line opening a new text is one operation.
fn operations(m: &str) -> Vec<String> {
    if m.trim_end().ends_with(':') {
        return vec![m.to_string()];
    }
    let mut parts: Vec<(usize, usize)> = vec![(0, m.len())];
    for c in NEXT_OPERATION.captures_iter(m) {
        let (cut, next) = (c.get(0).unwrap().start(), c.get(1).unwrap().start());
        let from = parts.last().unwrap().0;
        if OPERATION.is_match(&m[from..cut]) && OPERATION.is_match(&m[next..]) {
            parts.last_mut().unwrap().1 = cut;
            parts.push((next, m.len()));
        }
    }
    let locator = &m[..verb_start(m)];
    parts
        .iter()
        .enumerate()
        .map(|(k, &(a, b))| match k {
            0 => m[a..b].to_string(),
            _ => format!("{locator}{}", &m[a..b]),
        })
        .collect()
}

/// An article repealed before, written again (« L'article L. 551-4 est ainsi rétabli : »).
static RESTORED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:est|sont)\s+ainsi\s+retablie?s?\b").unwrap());
/// A second operation in the line after the first one's words.
static OPERATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:remplacee?s?|supprimee?s?|inseree?s?|ajoutee?s?|abrogee?s?)\b").unwrap()
});
/// `Après le mot : « famille », la fin de l'alinéa est ainsi rédigée`,
/// not `A la fin de l'alinéa, les mots …`.
static END_REWRITTEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bapres\b[^;]*(?:,|qq\d+qq)\s*la fin\b").unwrap());
/// An article named by the instruction before (« le même article »).
static SAME_ARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bmeme article\b|\b(?:dudit|audit|ledit|cet) article\b|\barticle precite\b")
        .unwrap()
});
/// An alinéa restated as the item it is (« le cinquième alinéa (4°) »).
static RESTATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b[\w-]+\s+alinea\s*\(\s*(\d+\s?°|[ivx]+|[a-h]\))\s*\)").unwrap()
});
/// A unit the line names again (« Ce même III est complété »).
static SAME_NUMBERED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(ce|le|au|du)\s+meme\s+([ivx]+\b|\d+\s?°)").unwrap());
/// A unit named by the instruction before (« Au même alinéa »).
static SAME_UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:au|du|le|la|a la|de la|dans le|dans la)\s+meme\s+(?:alinea|phrase)\b|\b(?:dudit|audit|ledit|cet)\s+alinea\b|\bcette\s+(?:meme\s+)?phrase\b").unwrap()
});
/// Words an instruction names by their wording (« les mots : « … » »).
static WORDS_NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:les mots|le mot|occurrences? (?:des mots|du mot)|la mention|les mentions|la reference|les references|le membre de phrase|les chiffres|le chiffre|le nombre|le montant|le taux|la date|la somme)\b").unwrap()
});
/// A unit named by the words it opens on (« l'alinéa commençant par les mots »).
static STARTING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bcommencant\b|\bcommence par\b|\bdebutant\b").unwrap());
/// A repeal that keeps part of what it names (« en ce qui concerne la nomination de … »).
static PARTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\ben ce qu(?:i|'(?:il|elle)s?)\s+concerne|\bpour ce qui concerne\b|\bexclusivement\b|\ba l'exception\b|\bsauf\b|\buniquement\b|\bseulement\b").unwrap()
});
/// A page's footer or count the journal's scan left in the text (« www.cnlegis.gov.mg 1/2 »).
static PAGE_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:www\.\S+(?:\s+\d+\s*/\s*\d+)?|\d+\s*/\s*\d+|\d+\s+sur\s+\d+)$").unwrap()
});
/// « Toutes dispositions antérieures non contraires … sont et demeurent inchangées »,
/// which an act closes on as it does on the contrary provisions it repeals.
static KEPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:toutes\s+)?(?:les\s+)?(?:autres\s+)?dispositions\b[^.]*\b(?:demeurent|restent)\s+(?:inchangee?s|en vigueur|sans changement)").unwrap()
});
/// « Toutes dispositions antérieures contraires … sont abrogées », an act's closing.
fn repeals_contrary(s: &str) -> bool {
    CONTRARY.is_match(s) && s.contains("abroge")
}

/// « … sont remplacés par les articles R. 21 à R. 29 ainsi rédigés »: the head names the new articles.
static NAMES_NEW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bremplacee?s?\s+par\s+(?:les\s+)?articles?\b").unwrap());
/// A repeal that puts other words in place of what it repeals (« abrogés et remplacés comme ci-après »).
static REPLACED_TOO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bet\s+remplacee?s?\s+(?:comme|ainsi|par)\b").unwrap());
/// … replaced by the repealing act itself, the repeal standing.
static BY_THIS_ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bremplacee?s?\s+par\s+(?:(?:les|la|le)\s+)?(?:dispositions?\s+(?:du|de la)\s+)?presente?s?\b").unwrap()
});
/// A division of the text (« les dispositions du titre III de la loi … »), whose articles the base does not place.
static DIVISION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:livres?|titres?|chapitres?|sections?|sous-sections?|parties?)\s+(?:[ivxlc]+|\d+(?:er|e)?|premiere?|unique|preliminaire)\b").unwrap()
});
static AMENDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"modifi|complet|abroge|remplac|insere|supprim|redige|ajoute|retabli|substitu|devien|renumerot|(?:est|sont)\s+precedee?s?\s+(?:par|de|d')").unwrap()
});
/// A reference rewritten in the article's words, not an article targeted:
/// `la référence à l'article 529 est remplacée par une référence à l'article L. 1211-5`.
static REFERENCE_TO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:la|les)\s+references?\s+(?:a|aux)\s+(?:l'|les\s+)?articles?\b").unwrap()
});
/// The act's closing formula and a promulgation, whose verbs amend nothing.
static FORMULA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bsera\s+(?:enregistr|publie|insere|communique|execute)|\bde l'execution du present\b|\b(?:est|sont)\s+promul").unwrap()
});
static EVERYWHERE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:dans|a)\s+(?:l'ensemble\s+(?:du|de la|des articles du|des dispositions du)|tout le|toute la|tous les articles du)\s").unwrap()
});
static EVERY_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:dans|a)\s+(?:(?:l'ensemble\s+des|tous\s+les|toutes\s+les)\s+(?:textes|dispositions|actes|parties)|les\s+(?:textes|parties)\s)").unwrap()
});
/// The heading a published article opens on (« Art. 3. - »).
static OWN_HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^art(?:icle|\.)\s*(?:\d+(?:er)?|premier|unique)(?:\s+(?:bis|ter|quater|quinquies|sexies))?\s*\.?\s*[\-\u{2013}\u{2014}:]\s*").unwrap()
});
static STRUCTURE_NEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:un|une|des|deux|trois)\s+(?:nouve(?:l|lle|aux|lles)\s+)?(?:livres?|titres?|chapitres?|sections?|sous-sections?)\b|\b(?:les|des|deux|trois|quatre|cinq|six|sept|huit|neuf|dix|\d+)\s+(?:nouveaux\s+)?articles\b|\bdispositions suivantes\b").unwrap()
});
static STRUCTURE_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[«\s]*(?:(?:livre|titre|chapitre|section|sous-section|paragraphe|sous-paragraphe)\s+(?:[ivxlc]+|\d+(?:er|e)?|premier|ier|unique|preliminaire)\b|\w+(?:eme|iere)\s+partie\b|partie\s+(?:legislative|reglementaire|arretes|[ivxlc]+|\d+)\b)").unwrap()
});
static POSITION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(apres|avant)\s").unwrap());
static ARTICLE_NEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"\b(?:un|une|des|deux|trois|quatre|cinq|six|sept|huit|neuf|dix)\s+(?:nouvel\s+|nouveaux\s+)?articles?\s+(?:nouveau\s+)?((?:{})(?:\s+(?:bis|ter|quater|quinquies|sexies|septies|octies|nonies|decies))?)",
        *refs::ARTICLE_NUM
    ))
    .unwrap()
});
static UNIT_OF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:alineas?|phrases?|paragraphes?|°|\b[ivx]+|\b[a-h]\))\s*$").unwrap()
});
/// A unit the line deletes or changes besides the words it names:
/// `les mots : « x » et la dernière phrase sont supprimés`.
/// Alinéas numbered by digits (« les alinéas 2 à 4 »), which the locator does not place.
static NUMBERED_ALINEA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\balineas?\s+\d").unwrap());
static ANOTHER_UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bet\s+(?:la|le|les)\s+(?:\w+\s+){0,2}(?:phrases?|alineas?)\b").unwrap()
});
static UNIT_NEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:un|une|deux|trois|quatre|cinq|six|sept|huit|neuf|dix|\d+)\s+(?:nouvel?\s+|nouveaux\s+|nouvelles?\s+|dernier\s+)?(alineas?|phrases?|paragraphes?|\d+\s?°|[ivx]+|[a-h]\)?)(?:\s|$|,|:)").unwrap()
});
static ELLIPSIS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"…|\.\.\.|\(alinea sans modification\)").unwrap());
/// A new text that names the alinéa it gives (« (2° alinéa nouveau) … »,
/// « Article 6. deuxième alinéa (Nouveau).- … »).
static ONE_ALINEA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:art(?:icle|\.)\s*[^\s.]+\s*[\.\-,]?\s*)?(?:\(\s*[^)]{0,30}\balineas?\b[^)]{0,20}\)|(?:\d+\s*(?:°|er|e|eme)?|premier|deuxieme|troisieme|quatrieme|cinquieme|dernier)\s+alinea\b|alinea\s+\d+\b|paragraphe\s+(?:[a-h]|\d+|[ivx]+)\b)").unwrap()
});
/// A unit inside an article: an alinéa, a phrase, an item, a roman part.
static UNIT_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\balineas?\b|\bphrases?\b|\d+\s?°|\b(?:du|au|le|les) [ivx]+\b").unwrap()
});
/// A unit inside an article the grammar does not read (« le paragraphe 2 de
/// l'article 3 », « la deuxième ligne du tableau »).
static UNREAD_UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"§|\b(?:du|au|le|les)\s+\d+(?:\s+(?:bis|ter|quater))?\s+(?:de l'article|de l'art\.|du present article|de cet article|du meme article|dudit article|du [ivx]+\b)|\b(?:sous-)?(?:paragraphes?|points?|tirets?)\b[^,;:]{0,20}\b(?:de l'article|de l'art\.|du present article|de cet article|dudit article)|\btableaux?\b|\b(?:lignes?|colonnes?)\b").unwrap()
});
/// A line of the new text that says where words go (« Après : », « Ajouter : »).
static PLACING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:apres|avant|ajouter|au lieu de|lire|mettre|remplacer|supprimer|inserer)\s*:?\s*$",
    )
    .unwrap()
});
static REST_UNCHANGED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\(\-\s«]*le\s+reste\s+(?:de\s+l'(?:article|alinea)\s+)?(?:est\s+)?sans\s+changement[\s\)\-\.»]*$").unwrap()
});
/// « Article 26 al. 1 (nouveau) »: a heading that names one alinéa.
const HEADED_ALINEA: &str = r"\bal(?:inea|\.)?\s*(?:\d+|premier|1er)\b";
static HEADED_ALINEA_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(HEADED_ALINEA).unwrap());
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&[
        r"^(?:«\s*)?(?:nouvel\s+)?(?:art(?:icle|\.|,)?)\s*(?:1\s?er\b|premier\b|(?:(?:l\.?\s?o\.?|l\.?|r\.?\*{0,2}|d\.?\*{0,2}|a\.?)\s?)?\d+(?:\s?[\-\.]\s?\d+)*(?:",
        refs::NUM_TAIL,
        r")|unique\b)(?:\s*,?\s*",
        HEADED_ALINEA,
        r"\s*\.?)?(?:\s*[\.\-])?(?:\s*\(?\s*(?:nouveau|modifie)\s*\)?)?(?:\s*[\.:\-\u{2013}\u{2014}\u{2015}])*\s*",
    ]
    .concat())
    .unwrap()
});
static NEW_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\(?\s*nouveau\s*\)?\s*[\.:\-\u{2013}\u{2014}]*\s*").unwrap());
static OPENS_NEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^[«"\u{201c}\s]*(?:\(nouveau\)|(?:nouvel\s+)?art(?:icle|\.)?\s*\S+\s*(?:bis|ter)?\s*\(?\s*nouveau)"#).unwrap()
});

fn is_quote_line(line: &str) -> bool {
    line.starts_with(['«', '\u{201c}', '"'])
}

/// An article that opens on « (nouveau) » after one ending on a colon is the
/// new text the source cut off that one and is folded back into it.
fn fold_split_payloads(articles: &[ActArticle]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for a in articles {
        if OPENS_NEW.is_match(&simplify(a.text.trim_start())) {
            if let Some(last) = out.last_mut() {
                if last.1.trim_end().ends_with(':') {
                    last.1.push('\n');
                    last.1.push_str(a.text);
                    continue;
                }
            }
        }
        out.push((a.num.to_string(), a.text.to_string()));
    }
    out
}

/// A head closing its article over the articles after it, which the source
/// cut under the numbers of the articles they change.
struct Umbrella {
    head: Target,
    owed: Vec<String>,
    line: String,
    in_article: String,
}

impl Umbrella {
    fn close(self, out: &mut Vec<Instruction>) {
        for key in self.owed {
            out.push(Instruction {
                target: Target {
                    articles: vec![key],
                    ..self.head.clone()
                },
                op: Err(Stop::NoPayload),
                in_article: self.in_article.clone(),
                in_part: None,
                in_item: None,
                line: self.line.clone(),
            });
        }
    }
}

/// A piece under an umbrella holds instructions when it opens on one that
/// points at its article; otherwise it is the article's new text.
fn instructs(first: &str, key: &str) -> bool {
    let m = mask(first).text;
    AMENDING.is_match(&m)
        && (m.contains("cet article")
            || m.trim_end().ends_with(':')
            || refs::articles(&m)
                .iter()
                .any(|(_, keys)| keys.as_ref().is_ok_and(|k| k.iter().any(|x| x == key))))
}

/// The instructions an act's articles hold, in order; `title` gives the text
/// an article names only as « le décret susvisé ».
pub fn read_act(title: &str, articles: &[ActArticle]) -> Vec<Instruction> {
    let mut named: Vec<TextRef> = refs::texts(&simplify(title), &[])
        .into_iter()
        .skip(1)
        .map(|(_, t)| t)
        .collect();
    let mut out = Vec::new();
    let pieces = fold_split_payloads(articles);
    let mut umbrella: Option<Umbrella> = None;
    for (k, (num, text)) in pieces.iter().enumerate() {
        let num = num.clone();
        let mut lines = split_after_quotes(unwrap_lines(
            text.lines()
                .map(|l| collapse_spaces(&canonical(l.trim())))
                .filter(|l| !l.is_empty() && !PAGE_MARK.is_match(l)),
        ));
        if let Some(first) = lines.first_mut() {
            *first = cut_match(first, &OWN_HEADING);
        }
        let key = refs::article_key(&num);
        let mut default: Option<Target> = None;
        match umbrella.as_mut() {
            Some(u) if u.owed.contains(&key) => {
                u.owed.retain(|x| *x != key);
                let target = Target {
                    articles: vec![key.clone()],
                    ..u.head.clone()
                };
                if lines.first().is_some_and(|f| instructs(f, &key)) {
                    default = Some(target);
                } else {
                    let mut paras = lines.clone();
                    let whole = target.paths.is_empty();
                    let headed = whole && headed_alinea(&paras);
                    strip_header(&mut paras);
                    paras.retain(|p| !p.is_empty());
                    let op = check_payload(&mut paras, whole).and_then(|()| {
                        if headed {
                            return Err(Stop::Unread);
                        }
                        match whole && one_alinea(&paras) {
                            true => Err(Stop::Ellipsis),
                            false => Ok(Op::Rewrite(paras)),
                        }
                    });
                    out.push(Instruction {
                        target,
                        op,
                        in_article: num.clone(),
                        in_part: None,
                        in_item: None,
                        line: u.line.clone(),
                    });
                    continue;
                }
            }
            Some(_) => umbrella.take().unwrap().close(&mut out),
            None => {}
        }
        let mut stack: Vec<(i8, Ctx)> = Vec::new();
        let mut part: Option<String> = None;
        let mut item: Option<String> = None;
        let mut i = 0;
        while i < lines.len() {
            let line = &lines[i];
            i += 1;
            if is_quote_line(line) {
                continue;
            }
            let (label, body) = match label_of(line) {
                Some((l, at)) => (Some(l), &line[at..]),
                None => (None, line.as_str()),
            };
            let level = label.as_ref().map_or(0, |l| l.level() as i8);
            match &label {
                Some(Label::Part(p)) => {
                    part = Some(p.clone());
                    item = None;
                }
                Some(Label::Item(n)) => item = Some(n.clone()),
                _ => {}
            }
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                stack.pop();
            }
            let masked = mask(body);
            for m in operations(&masked.text) {
                let m = m.as_str();
                let next_quoted = lines.get(i).is_some_and(|l| is_quote_line(l));
                let next_instruction = lines
                    .get(i)
                    .is_some_and(|l| label_of(l).is_some_and(|(lb, _)| lb.level() as i8 > level));
                let amending = AMENDING.is_match(m) && !FORMULA.is_match(m);
                if !amending && !(m.trim_end().ends_with(':') && next_instruction) {
                    continue;
                }
                let inherited = stack.last().map(|(_, c)| c.clone()).unwrap_or_default();
                let (locator, after_verb) = m.split_at(verb_start(m));
                let locator = &locator[PROVISO.find(locator).map_or(0, |p| p.end())..];
                let reference = REFERENCE_TO.find(locator).map(|r| r.start());
                let locator = &locator[..reference.unwrap_or(locator.len())];
                let mut own = read_locator(
                    if locator.trim().is_empty() && reference.is_none() {
                        after_verb
                    } else {
                        locator
                    },
                    &named,
                );
                // « l'arrêté n° 343 susvisé » is the one the title or a line before dates.
                if let Some(TextRef::Act {
                    nature,
                    number: Some(n),
                    date: None,
                }) = &own.text
                {
                    let dated = named.iter().rev().find(|t| {
                        matches!(t, TextRef::Act { nature: k, number: Some(m), date: Some(_) } if k == nature && m == n)
                    });
                    if let Some(t) = dated {
                        own.text = Some(t.clone());
                    }
                }
                if let Some(t) = &own.text {
                    named.push(t.clone());
                }
                let mut error = own.error.clone();
                if own.paths.is_empty() && NUMBERED_ALINEA.is_match(locator) {
                    error.get_or_insert_with(|| "alineas numbered by digits".into());
                }
                let own_ctx = Ctx::from(own.clone());
                let mut ctx = overlay(inherited, own);
                if let Some(d) = &default {
                    if ctx.text.is_none() && ctx.articles.is_empty() && !ctx.every_text {
                        ctx.text = d.text.clone();
                        ctx.articles = d.articles.clone();
                        if ctx.paths.is_empty() {
                            ctx.paths = d.paths.clone();
                        }
                    }
                }
                if ctx.articles.is_empty() && SAME_ARTICLE.is_match(locator) {
                    match out.last().filter(|p: &&Instruction| p.in_article == num) {
                        Some(p) => {
                            ctx.articles = p.target.articles.clone();
                            ctx.text = own_ctx.text.clone().or_else(|| p.target.text.clone());
                        }
                        None => error = Some("an article named by an earlier one".into()),
                    }
                }
                if SAME_UNIT.is_match(locator) {
                    let before = out
                        .last()
                        .filter(|p: &&Instruction| {
                            p.in_article == num && p.target.articles == ctx.articles
                        })
                        .map(|p| p.target.paths.clone());
                    match (before.as_deref(), own_ctx.paths.is_empty()) {
                        (Some([one]), true) => ctx.paths = vec![one.clone()],
                        (Some([one]), false) => {
                            ctx.paths = own_ctx
                                .paths
                                .iter()
                                .map(|p| one.iter().chain(p).cloned().collect())
                                .collect()
                        }
                        _ => error = Some("a unit named by an earlier instruction".into()),
                    }
                }
                let every_text = ctx.every_text;
                if !amending {
                    stack.push((level, ctx));
                    continue;
                }
                if HEAD.is_match(m) && !next_quoted {
                    if next_instruction {
                        stack.push((level, ctx));
                        continue;
                    }
                    if level == 0 && lines.get(i).is_some_and(|l| unlabelled_instruction(l)) {
                        // An unlabelled head replaces the one before it, never nests in it.
                        while stack.last().is_some_and(|(l, _)| *l < 0) {
                            stack.pop();
                        }
                        let base = stack.last().map(|(_, c)| c.clone()).unwrap_or_default();
                        stack.push((-1, overlay(base, own_ctx)));
                        continue;
                    }
                }
                let text = match ctx.text {
                    Some(t) => Some(t),
                    None if every_text || OWN_TEXT.is_match(locator) => None,
                    None => named.last().cloned(),
                };
                let everywhere =
                    ctx.articles.is_empty() && text.is_some() && EVERYWHERE.is_match(locator);
                let mut target = Target {
                    text,
                    articles: ctx.articles,
                    paths: ctx.paths,
                    edge: edge(locator),
                    occurrence: occurrence(m),
                    everywhere,
                };
                let closes = i == lines.len()
                    && !next_quoted
                    && m.trim_end().ends_with(':')
                    && (HEAD.is_match(m) || REWRITE.is_match(m));
                let next_key = pieces.get(k + 1).map(|(n, _)| refs::article_key(n));
                if closes && next_key.is_some_and(|n| target.articles.contains(&n)) {
                    umbrella = Some(Umbrella {
                        owed: target.articles.clone(),
                        head: target,
                        line: line.clone(),
                        in_article: num.clone(),
                    });
                    continue;
                }
                // An unquoted new text runs to the next instruction of the line's level or above.
                let scope_end = match level {
                    0 => lines.len(),
                    _ => (i..lines.len())
                        .find(|&k| {
                            label_of(&lines[k]).is_some_and(|(lb, _)| lb.level() as i8 <= level)
                                && AMENDING.is_match(&simplify(&lines[k]))
                        })
                        .unwrap_or(lines.len()),
                };
                let from = i;
                let op = match error {
                    Some(e) => Err(Stop::Locator(e)),
                    None if every_text => Err(Stop::EveryText),
                    None if reference.is_some() => Err(Stop::Unread),
                    None => read_op(
                        m,
                        &masked.quotes,
                        &lines[..scope_end],
                        &mut i,
                        &mut target,
                        next_quoted,
                        locator,
                    ),
                };
                // A whole text is repealed only when the line names it itself.
                let op = match op {
                    Ok(Op::RepealText) if own_ctx.text.is_none() => Err(Stop::Unread),
                    op => op,
                };
                // A new text quoted line by line holds none of the act's own articles.
                let quoted = next_quoted
                    && lines[from..i]
                        .iter()
                        .all(|l| is_quote_line(l) || !own_article(l));
                for (target, op) in per_article(target, op, NAMES_NEW.is_match(m), quoted) {
                    out.push(Instruction {
                        target,
                        op,
                        in_article: num.clone(),
                        in_part: part.clone(),
                        in_item: item.clone(),
                        line: line.clone(),
                    });
                }
            }
        }
    }
    if let Some(u) = umbrella {
        u.close(&mut out);
    }
    out
}

/// An article of the act itself (« l'article 3 du présent décret »).
/// « Sous réserve des dispositions de l'article 2 de la présente loi, … »: a proviso names no target.
static PROVISO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*sous\s+r[ée]serve\b[^,]*,").unwrap());
static OWN_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\barticles?\s[^,;:]*?\b(?:du|de la)\s+presente?\s+(?:loi|ordonnance|decret|arrete|deliberation|decision|texte)\b").unwrap()
});

static OPEN_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[^.;:!?»\x22]|\b(?:[A-Z]|art|Art|n)\.)$").unwrap());
/// A line cut on a word no sentence ends on (« … des ordres nationaux du » / « Bénin : »).
static DANGLING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\b(?:de|du|des|la|le|les|en|et|ou|au|aux|sur|pour|par|dans|portant|relatif|relative)|\b[ld]'|n°)$").unwrap()
});

/// The older JORF wraps its lines mid-sentence: a line left open is joined to
/// the next when that one starts in lower case or on a digit and bears no label.
fn unwrap_lines(lines: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        let dangling = out
            .last()
            .is_some_and(|prev| DANGLING.is_match(&simplify(prev)))
            && !is_quote_line(&line)
            && !HEADER.is_match(&simplify(&line))
            && !STRUCTURE_LINE.is_match(&simplify(&line));
        let continues = (dangling
            || line.starts_with(|c: char| c.is_lowercase() || c.is_ascii_digit()))
            && label_of(&line).is_none()
            && out.last().is_some_and(|prev| OPEN_END.is_match(prev));
        match out.last_mut() {
            Some(prev) if continues => {
                prev.push(' ');
                prev.push_str(&line);
            }
            _ => out.push(line),
        }
    }
    out
}

/// A quotation that closes mid-line on a labelled instruction of its own
/// (« … sont applicables.» II. - L'article … est abrogé. ») ends its line there.
fn split_after_quotes(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        let mut rest = line.as_str();
        while let Some(at) = close_before_label(rest) {
            out.push(rest[..at].trim_end().to_string());
            rest = &rest[at..];
        }
        out.push(rest.to_string());
    }
    out
}

fn close_before_label(line: &str) -> Option<usize> {
    if !is_quote_line(line) {
        return None;
    }
    let mut depth = 0i32;
    for (i, c) in line.char_indices() {
        match c {
            '«' | '\u{201c}' => depth += 1,
            '»' | '\u{201d}' => {
                depth -= 1;
                let after = &line[i + c.len_utf8()..];
                let next = after.trim_start_matches([' ', '.', ';', ',']);
                if depth == 0 && !next.is_empty() && label_of(next).is_some() {
                    return Some(line.len() - next.len());
                }
            }
            _ => {}
        }
    }
    None
}

/// A line under a head that carries no label: an instruction of its own, not
/// the head's new text opening on its article heading.
fn unlabelled_instruction(line: &str) -> bool {
    let s = simplify(line);
    label_of(line).is_none()
        && !is_quote_line(line)
        && AMENDING.is_match(&s)
        && !HEADER.is_match(&s)
}

/// The act's own article or closing, glued to the new text before it.
fn own_article(p: &str) -> bool {
    let mut q = vec![p.to_string()];
    strip_header(&mut q);
    let s = simplify(&q[0]);
    KEPT.is_match(&s)
        || repeals_contrary(&s)
        || (heading_key(p).is_some() && (names_and_amends(&q[0]) || FORMULA.is_match(&s)))
}

/// A new text that holds several articles, each opening on its heading, is
/// one instruction per article: the ones the target named are rewritten, the
/// others created.
fn per_article(
    target: Target,
    op: Result<Op, Stop>,
    names_new: bool,
    quoted: bool,
) -> Vec<(Target, Result<Op, Stop>)> {
    let (mut paras, rewrite) = match op {
        Ok(Op::Rewrite(p)) if target.paths.is_empty() => (p, true),
        Ok(Op::CreateArticle(p)) => (p, false),
        op => return vec![(target, op)],
    };
    let closing = |p: &String| {
        let mut q = vec![p.clone()];
        strip_header(&mut q);
        let s = simplify(&q[0]);
        KEPT.is_match(&s) || repeals_contrary(&s) || FORMULA.is_match(&s)
    };
    if paras.first().is_some_and(closing) {
        return vec![(target, Err(Stop::NoPayload))];
    }
    // The act's own next articles, glued to the new text, end it and are read as the act's.
    let own = paras.iter().skip(1).position(|p| own_article(p));
    let own = own.filter(|_| !quoted);
    let mut rest = Vec::new();
    if let Some(k) = own {
        let mut tail = paras.split_off(k + 1);
        strip_header(&mut tail);
        let tail = tail.join("\n");
        let piece = [ActArticle {
            num: "",
            text: &tail,
        }];
        rest = read_act("", &piece)
            .into_iter()
            .map(|i| (i.target, i.op))
            .collect();
    }
    let op = match rewrite {
        true => Ok(Op::Rewrite(paras)),
        false => Ok(Op::CreateArticle(paras)),
    };
    let mut out = divide(target, op, rewrite, names_new);
    out.extend(rest);
    out
}

fn divide(
    target: Target,
    op: Result<Op, Stop>,
    rewrite: bool,
    names_new: bool,
) -> Vec<(Target, Result<Op, Stop>)> {
    let paras = match &op {
        Ok(Op::Rewrite(p) | Op::CreateArticle(p)) => p.clone(),
        _ => return vec![(target, op)],
    };
    // A chunk headed « Article 12 alinéa 2 (nouveau) » words one alinéa, not the article.
    let mut chunks: Vec<(Option<String>, Vec<String>, bool)> = vec![(None, Vec::new(), false)];
    let mut open = true;
    for p in &paras {
        if STRUCTURE_LINE.is_match(&simplify(p)) {
            open = false;
            continue;
        }
        match heading_key(p) {
            Some(key) => {
                let mut body = vec![p.clone()];
                strip_header(&mut body);
                body.retain(|p| !p.is_empty());
                chunks.push((Some(key), body, headed_alinea(std::slice::from_ref(p))));
                open = true;
            }
            None if open => chunks.last_mut().unwrap().1.push(p.clone()),
            None => {}
        }
    }
    if chunks.len() == 1 {
        let op = match op {
            Ok(Op::Rewrite(p)) if rewrite && one_alinea(&p) => Err(Stop::Ellipsis),
            Ok(Op::Rewrite(_)) if rewrite && target.articles.len() > 1 => Err(Stop::Unread),
            op => op,
        };
        return vec![(target, op)];
    }
    // The new text divides among the articles when each has one heading, the first one a lead instead.
    let lead = !chunks[0].1.is_empty();
    let unheaded =
        target.articles.iter().enumerate().any(|(k, a)| {
            !(k == 0 && lead) && !chunks.iter().any(|(key, ..)| key.as_ref() == Some(a))
        });
    let mut keys: Vec<Option<&String>> = chunks[1..].iter().map(|(k, ..)| k.as_ref()).collect();
    if lead {
        keys.push(target.articles.first());
    }
    keys.sort();
    let twice = keys.windows(2).any(|w| w[0] == w[1]);
    if (rewrite && unheaded && !names_new) || twice {
        return vec![(target, Err(Stop::Unread))];
    }
    let mut out = Vec::new();
    for (k, (key, body, part)) in chunks.into_iter().enumerate() {
        let key = match (key, target.articles.first()) {
            (Some(key), _) => key,
            (None, Some(first)) if k == 0 => first.clone(),
            _ => continue,
        };
        if body.is_empty() {
            continue;
        }
        let op = match rewrite && target.articles.contains(&key) {
            _ if part => Err(Stop::Unread),
            _ if one_alinea(&body) => Err(Stop::Ellipsis),
            true => Ok(Op::Rewrite(body)),
            false => Ok(Op::CreateArticle(body)),
        };
        out.push((
            Target {
                articles: vec![key],
                ..target.clone()
            },
            op,
        ));
    }
    out
}

/// The articles a codification annex holds, each from its heading to the
/// next heading or the next division (« Chapitre II », « Section 1 »), whose
/// titles belong to no article.
pub fn annexed_articles(text: &str) -> Vec<(String, Vec<String>)> {
    let lines = unwrap_lines(
        text.lines()
            .map(|l| collapse_spaces(&canonical(l.trim())))
            .filter(|l| !l.is_empty()),
    );
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut open = false;
    for line in lines {
        if let Some(key) = heading_key(&line) {
            let mut body = vec![line];
            strip_header(&mut body);
            body.retain(|p| !p.is_empty());
            out.push((key, body));
            open = true;
        } else if STRUCTURE_LINE.is_match(&simplify(&line)) {
            open = false;
        } else if open {
            out.last_mut().unwrap().1.push(line);
        }
    }
    for (_, body) in &mut out {
        strip_source_notes(body);
    }
    out
}

fn heading_key(para: &str) -> Option<String> {
    let simple = simplify(para);
    let m = HEADER.find(&simple)?;
    let heading = m
        .as_str()
        .trim_start_matches(['«', ' '])
        .trim_start_matches("nouvel ");
    let heading = match heading
        .strip_prefix("art.")
        .or_else(|| heading.strip_prefix("art,"))
    {
        Some(rest) => format!("article {rest}"),
        None => heading.to_string(),
    };
    match refs::articles(&heading).into_iter().next() {
        Some((_, Ok(keys))) => keys.into_iter().next(),
        _ => None,
    }
}

fn cut_match(line: &str, rx: &Regex) -> String {
    let simple = simplify(line);
    match rx.find(&simple) {
        Some(m) => line[char_offset(line, simple[..m.end()].chars().count())..].to_string(),
        None => line.to_string(),
    }
}

fn occurrence(m: &str) -> Option<Occurrence> {
    static OCCURRENCE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(chaque|toutes les|[\w-]+)\s+occurrences?\b").unwrap());
    if m.contains("partout ou") {
        return Some(Occurrence::Every);
    }
    let c = OCCURRENCE.captures(m)?;
    match &c[1] {
        "chaque" | "toutes les" | "deux" | "trois" => Some(Occurrence::Every),
        w => refs::rank(w).map(Occurrence::At),
    }
}

fn edge(locator: &str) -> Option<Edge> {
    if locator.contains("au debut") {
        Some(Edge::Start)
    } else if locator.contains("a la fin") {
        Some(Edge::End)
    } else {
        None
    }
}

/// Where the operation starts: its verb, or the first quote before the verb
/// when the words it acts on are named first (« les mots « x » sont … »).
fn verb_start(m: &str) -> usize {
    let at = [
        &*REWRITE, &*REPLACE, &*DELETE, &*INSERT, &*COMPLETE, &*HEAD, &*RENUMBER,
    ]
    .iter()
    .filter_map(|r| r.find(m).map(|x| x.start()))
    .min()
    .unwrap_or(m.len());
    let before = &m[..at];
    // « après le mot : « x », la fin de la première phrase est … » names its unit after the words.
    if END_REWRITTEN.is_match(before) {
        return at;
    }
    let words = [
        "les mots",
        "le mot",
        "la reference",
        "les references",
        "la phrase",
        "le nombre",
        "le chiffre",
        "les chiffres",
        "le montant",
        "le taux",
        "la date",
        "l'annee",
        "la somme",
    ];
    words
        .iter()
        .filter_map(|w| before.find(w))
        .filter(|&p| before[p..].contains("qq"))
        .min()
        .unwrap_or(at)
}

#[derive(Clone, Debug, Default)]
struct Own {
    text: Option<TextRef>,
    articles: Vec<String>,
    paths: Vec<Vec<Unit>>,
    every_text: bool,
    error: Option<String>,
}

impl From<Own> for Ctx {
    fn from(o: Own) -> Ctx {
        Ctx {
            text: o.text,
            articles: o.articles,
            paths: o.paths,
            every_text: o.every_text,
        }
    }
}

/// A line's own target over the one its heads give: a text named anew drops
/// the inherited articles, an article named anew the inherited units.
fn overlay(base: Ctx, own: impl Into<Ctx>) -> Ctx {
    let own = own.into();
    let text_changed = own.text.is_some() && own.text != base.text;
    let every_text = own.every_text || (base.every_text && own.text.is_none());
    let mut out = Ctx { every_text, ..base };
    if let Some(t) = own.text {
        out.text = Some(t);
    }
    if !own.articles.is_empty() {
        out.articles = own.articles;
        out.paths = own.paths;
    } else if text_changed {
        out.articles.clear();
        out.paths = own.paths;
    } else if !own.paths.is_empty() {
        if out.paths.is_empty() {
            out.paths = own.paths;
        } else {
            out.paths = out
                .paths
                .iter()
                .flat_map(|p| {
                    own.paths.iter().map(move |q| {
                        let mut r = p.clone();
                        r.extend(q.iter().cloned());
                        r
                    })
                })
                .collect();
        }
    }
    out
}

fn read_locator(s: &str, named: &[TextRef]) -> Own {
    let texts = refs::texts(s, named);
    let articles = refs::articles(s);
    let every_text = EVERY_TEXT.is_match(s) && (texts.is_empty() || s.contains(" des codes"));
    let mut own = Own {
        text: if every_text {
            None
        } else {
            texts.first().map(|(_, t)| t.clone())
        },
        every_text,
        ..Own::default()
    };
    for (_, a) in &articles {
        match a {
            Ok(keys) => own.articles.extend(keys.iter().cloned()),
            Err(e) => own.error = Some(e.clone()),
        }
    }
    if articles.len() > 1 && UNIT_WORD.is_match(&cut_texts(s)) {
        own.error = Some("units of several articles".into());
    }
    if UNREAD_UNIT.is_match(&cut_texts(s)) {
        own.error = Some("a unit the grammar does not read".into());
    }
    let distinct = texts
        .iter()
        .filter(|(_, t)| Some(t) != texts.first().map(|(_, f)| f))
        .count();
    if articles.len() > 1 && distinct > 0 {
        own.error = Some("articles of several texts".into());
    }
    // The units on either side of the article: « Au 2° de l'article 5 », « A l'article 5, après le 2° ».
    let units = cut_texts(&refs::without_articles(s));
    let units = RESTATED.replace_all(&units, "$1");
    let units = SAME_NUMBERED.replace_all(&units, |c: &regex::Captures| {
        format!("{} {}", if &c[1] == "ce" { "le" } else { &c[1] }, &c[2])
    });
    match refs::unit_paths(&units) {
        Ok(p) => own.paths = p,
        Err(e) => own.error = Some(e),
    }
    own
}

fn cut_texts(s: &str) -> String {
    let stops = [
        " du code",
        " de la loi",
        " du decret",
        " de l'ordonnance",
        " de l'arrete",
    ];
    // A text's name runs to the next comma: « A l'article 5 du code civil, au 2°, ».
    let Some(start) = stops.iter().filter_map(|stop| s.find(stop)).min() else {
        return s.to_string();
    };
    match s[start..].find(',') {
        Some(end) => format!("{}{}", &s[..start], cut_texts(&s[start + end..])),
        None => s[..start].to_string(),
    }
}

fn quotes_in(m: &str, from: usize, to: usize, quotes: &[String]) -> Vec<String> {
    static Q: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"qq(\d+)qq").unwrap());
    Q.captures_iter(&m[from..to])
        .filter_map(|c| c[1].parse::<usize>().ok())
        .filter_map(|n| quotes.get(n).cloned())
        .collect()
}

/// The new text after an instruction line: the quoted lines that follow, or,
/// where none is quoted, the rest of the amending article.
fn block(lines: &[String], i: &mut usize, quoted: bool) -> Vec<String> {
    let mut out = Vec::new();
    if quoted {
        // A quotation opened on « runs to the » that closes it, over lines that open on nothing.
        let mut open = false;
        while let Some(line) = lines.get(*i) {
            let starts = is_quote_line(line);
            if !starts && !open {
                break;
            }
            open = match line.strip_prefix('«') {
                Some(body) => body.matches('«').count() >= body.matches('»').count(),
                None if starts => false,
                None => line.matches('«').count() >= line.matches('»').count(),
            };
            out.push(unquote(line));
            *i += 1;
        }
    } else {
        out.extend(lines[*i..].iter().cloned());
        *i = lines.len();
        if let Some(first) = out.first_mut() {
            *first = first
                .trim_start_matches(['«', '"', '\u{201c}'])
                .trim()
                .to_string();
        }
        if let Some(last) = out.last_mut() {
            *last = strip_close(last);
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

fn unquote(line: &str) -> String {
    strip_close(line.trim_start_matches(['«', '"', '\u{201c}']).trim_start())
}

fn strip_close(t: &str) -> String {
    let mut s = t.trim_end().to_string();
    loop {
        let before = s.len();
        for tail in [";", ".", ","] {
            if s.ends_with(tail)
                && s[..s.len() - tail.len()]
                    .trim_end()
                    .ends_with(['»', '"', '\u{201d}'])
            {
                s.truncate(s.len() - tail.len());
                s = s.trim_end().to_string();
            }
        }
        if s.ends_with(['»', '"', '\u{201d}']) && open_count(&s) < close_count(&s) {
            s.pop();
            s = s.trim_end().to_string();
        }
        if s.len() == before {
            break;
        }
    }
    clean_payload(&s)
}

fn open_count(s: &str) -> usize {
    s.chars().filter(|c| matches!(c, '«' | '\u{201c}')).count()
}

fn close_count(s: &str) -> usize {
    s.chars().filter(|c| matches!(c, '»' | '\u{201d}')).count()
        + usize::from(s.chars().filter(|c| *c == '"').count() % 2 == 1)
}

/// A new article's text without the heading it opens on (« Art. L. 111-2.- »).
/// « Article 12 alinéa 2 (nouveau) : » words one alinéa of the article.
fn headed_alinea(paras: &[String]) -> bool {
    paras.first().is_some_and(|p| {
        HEADER
            .find(&simplify(p))
            .is_some_and(|m| HEADED_ALINEA_RX.is_match(m.as_str()))
    })
}

pub fn strip_header(paras: &mut [String]) {
    if let Some(first) = paras.first_mut() {
        for rx in [&*HEADER, &*NEW_TAG] {
            *first = cut_match(first, rx).trim().to_string();
        }
    }
}

fn char_offset(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

fn one_alinea(paras: &[String]) -> bool {
    paras
        .first()
        .is_some_and(|p| ONE_ALINEA.is_match(&simplify(p)))
}

/// A paragraph of a new text that is itself an instruction (« Le 2° est ainsi rédigé : »):
/// the new text quotes an amending provision or misses its close.
fn instructs_inside(p: &str) -> bool {
    let s = mask(p).text;
    AMENDING.is_match(&s)
        && [&*HEAD, &*REWRITE, &*REPLACE, &*DELETE, &*INSERT, &*COMPLETE]
            .iter()
            .any(|r| r.is_match(&s))
        && (s.trim_end().ends_with(':') || (label_of(p).is_some() && NAMES_TARGET.is_match(&s)))
}

/// An article whose words amend a text they name (« Les dispositions de l'article 13 de la loi … sont abrogées »).
fn names_and_amends(p: &str) -> bool {
    let s = mask(p).text;
    AMENDING.is_match(&s)
        && NAMES_TARGET.is_match(&s)
        && [&*HEAD, &*REWRITE, &*REPLACE, &*DELETE, &*INSERT, &*COMPLETE]
            .iter()
            .any(|r| r.is_match(&s))
}

static NAMES_TARGET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:l'article|les articles|alineas?|phrases?|les mots|le mot|du code|de la loi|du decret|de l'ordonnance)\b").unwrap()
});
/// The source an annex gives under an article (« (Art. 3 du décret n° 91-687 …) »).
static SOURCE_NOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\(\s*(?:art(?:icle)?s?\.?\s|.*\b(?:decret|loi|ordonnance|arrete|code)\b).*\)\s*\.?$",
    )
    .unwrap()
});

/// An annexed article's paragraphs without the source notes that close it.
pub fn strip_source_notes(paras: &mut Vec<String>) {
    while paras
        .last()
        .is_some_and(|p| SOURCE_NOTE.is_match(&simplify(p)))
    {
        paras.pop();
    }
}

fn check_payload(paras: &mut Vec<String>, whole_article: bool) -> Result<(), Stop> {
    if paras
        .last()
        .is_some_and(|p| REST_UNCHANGED.is_match(&simplify(p)))
    {
        paras.pop();
        if whole_article {
            return Err(Stop::Ellipsis);
        }
    }
    if paras.iter().any(|p| ELLIPSIS.is_match(&simplify(p)))
        || (!whole_article && one_alinea(paras))
    {
        return Err(Stop::Ellipsis);
    }
    if paras.iter().any(|p| PLACING.is_match(simplify(p).trim()))
        || paras.iter().any(|p| instructs_inside(p))
    {
        return Err(Stop::Unread);
    }
    if paras.is_empty() {
        return Err(Stop::NoPayload);
    }
    Ok(())
}

static INSTEAD_OF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^au lieu de\b\s*:?\s*").unwrap());
static READ_AS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^lire\b\s*:?\s*").unwrap());
/// « Ancien article 9 », « Nouvel article 9 : », opening one side of the pair.
static SIDE_HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:«\s*)?(?:ancien|nouvel|nouveau)\s+art(?:icle|\.)?\s*[^\s:]+\s*[\.:\-]*\s*")
        .unwrap()
});

/// The pairs of « Au lieu de : … Lire : … » that follow a head, to the end of its scope.
fn instead_of(lines: &[String], i: &mut usize) -> Result<Op, Stop> {
    let mut pairs: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    let mut reading = false;
    let mut out_of_order = false;
    while let Some(line) = lines.get(*i) {
        let simple = simplify(line);
        let new_read = reading && pairs.last().is_some_and(|(_, n)| !n.is_empty());
        // The act's next article or its formula closes the last new text.
        if new_read && (FORMULA.is_match(&simple) || HEADER.is_match(&simple)) {
            break;
        }
        *i += 1;
        let rest = match (INSTEAD_OF.is_match(&simple), READ_AS.is_match(&simple)) {
            (true, _) => {
                pairs.push((Vec::new(), Vec::new()));
                reading = false;
                cut_match(line, &INSTEAD_OF)
            }
            (false, true) => {
                out_of_order |= reading || pairs.is_empty();
                reading = true;
                cut_match(line, &READ_AS)
            }
            _ => line.clone(),
        };
        let rest = unquote(rest.trim());
        if rest.is_empty() || REST_UNCHANGED.is_match(&simplify(&rest)) {
            continue;
        }
        match (pairs.last_mut(), reading) {
            (Some((old, _)), false) => old.push(rest),
            (Some((_, new)), true) => new.push(rest),
            (None, _) => out_of_order = true,
        }
    }
    if out_of_order || !reading {
        return Err(Stop::Unread);
    }
    for (old, new) in &mut pairs {
        for side in [&mut *old, &mut *new] {
            if let Some(first) = side.first_mut() {
                *first = cut_match(first, &SIDE_HEADING).trim().to_string();
            }
            strip_header(side);
            side.retain(|p| !p.is_empty());
            if side.iter().any(|p| ELLIPSIS.is_match(&simplify(p))) {
                return Err(Stop::Ellipsis);
            }
        }
        if old.is_empty() || new.is_empty() {
            return Err(Stop::NoPayload);
        }
    }
    Ok(Op::ReplacePassages(pairs))
}

fn one_or_block(
    words: &[String],
    lines: &[String],
    i: &mut usize,
    next_quoted: bool,
) -> Vec<String> {
    match words {
        [w] if !next_quoted => vec![w.clone()],
        _ => block(lines, i, next_quoted),
    }
}

fn read_op(
    m: &str,
    quotes: &[String],
    lines: &[String],
    i: &mut usize,
    target: &mut Target,
    next_quoted: bool,
    locator: &str,
) -> Result<Op, Stop> {
    let whole_article = target.paths.is_empty();
    if CONTRARY.is_match(m) {
        return Err(Stop::ContraryProvisions);
    }
    if let Some(r) = RENUMBER.find(m) {
        for (_, keys) in refs::articles(&m[r.end()..]) {
            target.articles.extend(keys.into_iter().flatten());
        }
        return Err(Stop::Renumbering);
    }
    if let Some(r) = REPLACE.find(m) {
        let olds = quotes_in(m, 0, r.start(), quotes);
        let news = quotes_in(m, r.end(), m.len(), quotes);
        match (olds.as_slice(), news.as_slice()) {
            ([_], [_]) if OPERATION.is_match(&m[r.end()..]) => return Err(Stop::Unread),
            ([o], [n]) => {
                return Ok(Op::Replace {
                    old: o.clone(),
                    new: n.clone(),
                })
            }
            ([], _) | (_, []) => {}
            _ => return Err(Stop::Unread),
        }
    }
    if let Some(r) = INSERT.find(m) {
        let words = quotes_in(m, r.end(), m.len(), quotes);
        let anchors = quotes_in(m, 0, r.start(), quotes);
        let position = POSITION.captures(locator).map(|c| c[1].to_string());
        let after = &m[r.start()..];
        // « avant le dernier alinéa des articles R. 412-8, R. 414-7 » places a unit, it creates no article.
        let created = ARTICLE_NEW.captures(after).filter(|c| {
            !(c[0].starts_with("des ") && UNIT_OF.is_match(&after[..c.get(0).unwrap().start()]))
        });
        if let Some(c) = created {
            let mut paras = one_or_block(&words, lines, i, next_quoted);
            strip_header(&mut paras);
            check_payload(&mut paras, true)?;
            target.articles = vec![refs::article_key(&c[1])];
            target.paths.clear();
            return Ok(Op::CreateArticle(paras));
        }
        if STRUCTURE_NEW.is_match(&m[r.start()..]) {
            let inside = position.as_deref().filter(|_| !target.paths.is_empty());
            return new_articles(lines, i, next_quoted, target, inside);
        }
        let unit = UNIT_NEW.captures(&m[r.start()..]).map(|c| c[1].to_string());
        return match (unit, words.as_slice(), anchors.as_slice()) {
            (Some(u), [w], _) if u.starts_with("phrase") => {
                match (position.as_deref(), target.edge) {
                    (Some("apres"), _) => Ok(Op::InsertPhraseAfter(w.clone())),
                    (None, Some(Edge::End)) | (None, None) => Ok(Op::AppendPhrases(w.clone())),
                    _ => Err(Stop::Unread),
                }
            }
            (Some(u), _, _) => {
                let labelled = u.contains('°') || is_part_or_letter(&u);
                let mut paras = one_or_block(&words, lines, i, next_quoted);
                check_payload(&mut paras, false)?;
                match position.as_deref() {
                    Some("avant") => Ok(Op::InsertParasBefore(paras)),
                    Some(_) => Ok(Op::InsertParasAfter(paras)),
                    None if target.edge == Some(Edge::Start) => Ok(Op::InsertParasBefore(paras)),
                    None if labelled => Ok(Op::InsertLabelled(paras)),
                    None if m[r.range()].contains("ajout") => Ok(Op::InsertParasAfter(paras)),
                    None => Err(Stop::Unread),
                }
            }
            (None, [w], [a]) => Ok(match position.as_deref() {
                Some("avant") => Op::InsertWords {
                    after: None,
                    before: Some(a.clone()),
                    words: w.clone(),
                },
                _ => Op::InsertWords {
                    after: Some(a.clone()),
                    before: None,
                    words: w.clone(),
                },
            }),
            (None, [w], []) => match target.edge {
                Some(Edge::Start) => Ok(Op::InsertWords {
                    after: None,
                    before: None,
                    words: w.clone(),
                }),
                Some(Edge::End) => Ok(Op::AppendWords(w.clone())),
                None => Err(Stop::Unread),
            },
            _ => Err(Stop::Unread),
        };
    }
    if (COMPLETE.is_match(m) || REWRITE.is_match(m))
        && lines
            .get(*i)
            .is_some_and(|l| INSTEAD_OF.is_match(&simplify(l)) || READ_AS.is_match(&simplify(l)))
    {
        if target.articles.len() > 1 {
            return Err(Stop::Unread);
        }
        return instead_of(lines, i);
    }
    if let Some(r) = COMPLETE.find(m) {
        let rest = &m[r.end()..];
        let words = quotes_in(m, r.end(), m.len(), quotes);
        if let Some(c) = ARTICLE_NEW.captures(rest) {
            let mut paras = block(lines, i, next_quoted);
            strip_header(&mut paras);
            check_payload(&mut paras, true)?;
            target.articles = vec![refs::article_key(&c[1])];
            target.paths.clear();
            return Ok(Op::CreateArticle(paras));
        }
        if STRUCTURE_NEW.is_match(rest) {
            // A heading of the article the line completes opens one of its units, no new article.
            let own = lines[*i..]
                .iter()
                .filter_map(|l| heading_key(&unquote(l)))
                .any(|k| target.articles.contains(&k));
            if own {
                return Err(Stop::Unread);
            }
            return new_articles(lines, i, next_quoted, target, Some("apres"));
        }
        if let Some(c) = UNIT_NEW.captures(rest) {
            if c[1].starts_with("phrase") {
                let paras = one_or_block(&words, lines, i, next_quoted);
                return match paras.is_empty() {
                    true => Err(Stop::NoPayload),
                    false => Ok(Op::AppendPhrases(paras.join(" "))),
                };
            }
            let mut paras = one_or_block(&words, lines, i, next_quoted);
            check_payload(&mut paras, false)?;
            return Ok(Op::InsertParasAfter(paras));
        }
        if let [w] = words.as_slice() {
            return Ok(Op::AppendWords(w.clone()));
        }
        let mut paras = block(lines, i, next_quoted);
        check_payload(&mut paras, false)?;
        return Ok(Op::InsertParasAfter(paras));
    }
    if let Some(r) = REWRITE.find(m) {
        let words = quotes_in(m, r.end(), m.len(), quotes);
        if END_REWRITTEN.is_match(&m[..r.start()]) {
            return match (
                quotes_in(m, 0, r.start(), quotes).as_slice(),
                words.as_slice(),
            ) {
                ([a], [w]) => Ok(Op::RewriteEnd {
                    after: a.clone(),
                    words: w.clone(),
                }),
                _ => Err(Stop::Unread),
            };
        }
        let mut paras = one_or_block(&words, lines, i, next_quoted);
        let one_heading = paras.iter().skip(1).all(|p| heading_key(p).is_none());
        if whole_article && one_heading && headed_alinea(&paras) {
            return Err(Stop::Unread);
        }
        strip_header(&mut paras);
        paras.retain(|p| !p.is_empty());
        check_payload(&mut paras, whole_article)?;
        if whole_article && RESTORED.is_match(m) {
            return Ok(Op::CreateArticle(paras));
        }
        return Ok(Op::Rewrite(paras));
    }
    if let Some(r) = DELETE.find(m) {
        let olds = quotes_in(m, 0, m.len(), quotes);
        let before = &m[..r.start()];
        let words = WORDS_NAMED.is_match(before) && !STARTING.is_match(before);
        let rest = &m[r.end()..];
        if ANOTHER_UNIT.is_match(before)
            || (ANOTHER_UNIT.is_match(rest) && OPERATION.is_match(rest))
        {
            return Err(Stop::Unread);
        }
        if END_REWRITTEN.is_match(before) {
            return match olds.as_slice() {
                [a] => Ok(Op::RewriteEnd {
                    after: a.clone(),
                    words: String::new(),
                }),
                _ => Err(Stop::Unread),
            };
        }
        if !olds.is_empty() && (words || !before.contains("alinea")) {
            return match olds.as_slice() {
                [o] => Ok(Op::DeleteWords(o.clone())),
                _ => Err(Stop::Unread),
            };
        }
        if m.trim_end().ends_with(':') {
            return Err(Stop::Unread);
        }
        if !target.paths.is_empty() {
            return Ok(Op::Delete);
        }
        if PARTIAL.is_match(m) || (REPLACED_TOO.is_match(rest) && !BY_THIS_ACT.is_match(rest)) {
            return Err(Stop::Unread);
        }
        if !target.articles.is_empty() {
            return Ok(Op::RepealArticle);
        }
        if DIVISION.is_match(before) {
            return Err(Stop::Unread);
        }
        if target.text.is_some() {
            return Ok(Op::RepealText);
        }
    }
    Err(Stop::Unread)
}

/// A chapter or a section inserted whole: the articles its headings open;
/// without a heading, alinéas placed `inside` the article named (« Après le d
/// sont ajoutées les dispositions suivantes »).
fn new_articles(
    lines: &[String],
    i: &mut usize,
    next_quoted: bool,
    target: &mut Target,
    inside: Option<&str>,
) -> Result<Op, Stop> {
    let mut paras = block(lines, i, next_quoted);
    if paras.iter().any(|p| instructs_inside(p)) {
        return Err(Stop::Unread);
    }
    if paras.iter().any(|p| heading_key(p).is_some()) {
        target.articles.clear();
        target.paths.clear();
        return Ok(Op::CreateArticle(paras));
    }
    if target.articles.is_empty() {
        return Err(Stop::Unread);
    }
    check_payload(&mut paras, false)?;
    match inside {
        Some("apres") => Ok(Op::InsertParasAfter(paras)),
        Some("avant") => Ok(Op::InsertParasBefore(paras)),
        _ => Err(Stop::Unread),
    }
}

fn is_part_or_letter(u: &str) -> bool {
    let t = u.trim_end_matches(')');
    !t.is_empty()
        && (t.chars().all(|c| matches!(c, 'i' | 'v' | 'x'))
            || (t.len() == 1 && t.chars().all(|c| c.is_ascii_lowercase())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refs::{Nature, Rank};

    #[test]
    fn a_heading_is_cut_whole() {
        for (heading, rest) in [
            (
                "Article 1 er . \u{2014} Les prisons sont :",
                "Les prisons sont :",
            ),
            (
                "Article 333bis: Quiconque aura subordonné.",
                "Quiconque aura subordonné.",
            ),
            (
                "Article 11quinquies : Sous l'autorité du Secrétaire d'Etat.",
                "Sous l'autorité du Secrétaire d'Etat.",
            ),
            (
                "« Article 55-bis nouveau : Le Bureau est composé.",
                "Le Bureau est composé.",
            ),
            (
                "Article 26 al 1.(nouveau) Sans considération de leur destination.",
                "Sans considération de leur destination.",
            ),
        ] {
            let mut p = vec![heading.to_string()];
            strip_header(&mut p);
            assert_eq!(p[0], rest);
        }
    }

    #[test]
    fn a_new_text_headed_by_an_alinea_the_head_does_not_name_stops() {
        let ins = read("Les dispositions de l'article 12 alinéa de l'Arrêté n°11970/2003 du 1er août 2003 sont modifiées comme suit :\nArticle 12 alinéa 2 (nouveau) :\nLe concours professionnel est ouvert.");
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.clone()))
            .collect();
        assert_eq!(got, vec![(vec!["12".to_string()], Err(Stop::Unread))]);
        let ins = read("Le Chapitre I du Titre II du Livre III du Code Pénal est modifié et complété comme suit :\nArticle 312 alinéa 1: Quiconque aura frappé ses parents.\nArticle 312 bis: Quiconque aura frappé une femme enceinte.\nArticle 333bis: Quiconque aura subordonné un service.");
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.is_ok()))
            .collect();
        assert_eq!(
            got,
            vec![
                (vec!["312-bis".to_string()], true),
                (vec!["333-bis".to_string()], true)
            ]
        );
    }

    #[test]
    fn a_first_article_headed_1er_loses_its_whole_heading() {
        let ins = read("Les dispositions des articles 1er et 2 de la loi organique n° 94-027 du 18 mars 1999 sont modifiées et complétées ainsi qu'il suit :\nArticle 1er nouveau : Un.\nArticle 2 nouveau : Deux.");
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (vec!["1".to_string()], Ok(Op::Rewrite(vec!["Un.".into()]))),
                (vec!["2".to_string()], Ok(Op::Rewrite(vec!["Deux.".into()]))),
            ]
        );
    }

    #[test]
    fn a_proviso_opening_the_head_names_no_target() {
        let ins = read("Sous réserve des dispositions de l'article 2 de la présente loi, le titre XX du livre III du code civil est ainsi rédigé :\n« Titre XX\n« De la prescription extinctive\n« Art. 2219. - Un.\n« Art. 2220. - Deux. »");
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.is_ok()))
            .collect();
        assert_eq!(
            got,
            vec![
                (vec!["2219".to_string()], true),
                (vec!["2220".to_string()], true)
            ]
        );
    }

    fn read(text: &str) -> Vec<Instruction> {
        read_act("", &[ActArticle { num: "1", text }])
    }

    const LAW: &str = "I.-Le livre Ier du code de l'organisation judiciaire est ainsi modifié :\n1° L'article L. 111-2 est ainsi rédigé :\n\n« Art. L. 111-2.-Le service public de la justice concourt à l'accès au droit et assure un égal accès à la justice.\n« Sa gratuité est assurée selon les modalités fixées par la loi et le règlement. » ;\n\n2° A l'article L. 111-4, les mots : « service de la justice » sont remplacés par les mots : « service public de la justice ».\nII.-La loi n° 91-647 du 10 juillet 1991 relative à l'aide juridique est ainsi modifiée :\n1° L'article 54 est ainsi modifié :\na) Après le premier alinéa, il est inséré un alinéa ainsi rédigé :\n« Il participe à la mise en œuvre d'une politique locale. » ;\nb) Le 10° est abrogé ;\n2° L'article 55 est ainsi modifié :\na) Le deuxième alinéa est complété par les mots : « de représentants » ;\nb) Il est rétabli un 8° ainsi rédigé :\n« 8° A Paris, de l'ordre des avocats ; »";

    #[test]
    fn a_repeal_that_replaces_or_names_a_division_is_no_plain_repeal() {
        let ins = read("Les dispositions de l'article 8 de la loi n°64-28 du 9 décembre 1964, portant Organisation Judiciaire, sont abrogées et remplacées par celles qui suivent.\n« Article 8 : La Cour suprême siège à Cotonou. »");
        assert_eq!(
            ins[0].op,
            Ok(Op::Rewrite(vec!["La Cour suprême siège à Cotonou.".into()]))
        );
        let ins = read("L'article 8 de la loi n°64-28 du 9 décembre 1964 est abrogé et remplacé par l'article 3 de la présente loi.");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = read("Les dispositions du titre III de la loi n° 64-19 du 11 août 1964 sont abrogées pour compter du 1er octobre 1974.");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = read("Est abrogée la loi n°65-31 du 14 Août 1965.");
        assert_eq!(ins[0].op, Ok(Op::RepealText));
        let ins = read("Les dispositions de la loi n°107/AN/05/5èmeL du 3 mars 2005 sont abrogées et remplacées par la présente loi.");
        assert_eq!(ins[0].op, Ok(Op::RepealText));
    }

    #[test]
    fn a_head_cut_on_a_word_no_sentence_ends_on_runs_on_the_next_line() {
        let ins = read("Sont modifiées ainsi qu'il suit, les dispositions de l'article 94 de\nla loi n° 2024-28 du 26 juillet 2024 portant création des ordres nationaux du\nBénin:\n« Article 94 nouveau : L'insigne est une médaille circulaire.\nLes phalanges de la main sont de couleur grise. »");
        assert_eq!(ins.len(), 1);
        assert_eq!(
            ins[0].op,
            Ok(Op::Rewrite(vec![
                "L'insigne est une médaille circulaire.".into(),
                "Les phalanges de la main sont de couleur grise.".into()
            ]))
        );
    }

    #[test]
    fn a_new_text_that_heads_not_every_article_the_head_names_is_not_divided() {
        let ins = read("Sont modifiés et complétés ainsi qu'il suit, les articles 36, 37,\n82 de la loi n° 2001-35 du 21 février 2003 portant statut de la magistrature en\nRépublique du Bénin.\nArticle 36 nouveau : Les magistrats sont classés dans la catégorie A.\n5- Parmi les magistrats du grade hors classe, sont nommés les avocats généraux.\nArticle 82 modifié : Les magistrats âgés de soixante ans sont admis à la retraite.");
        assert!(!ins.is_empty());
        assert!(ins.iter().all(|i| i.op == Err(Stop::Unread)));
        let ins = read("Les articles 3 et 4 de la loi n° 2001-35 du 21 février 2003 sont modifiés ainsi qu'il suit :\nArticle 3 nouveau : Le juge statue.\nArt, 4. modifié : Le greffier assiste le juge.");
        assert_eq!(ins.len(), 2);
        assert_eq!(ins[1].target.articles, vec!["4"]);
        assert_eq!(
            ins[1].op,
            Ok(Op::Rewrite(vec!["Le greffier assiste le juge.".into()]))
        );
    }

    #[test]
    fn a_range_replaced_by_the_articles_the_head_names_divides_by_heading() {
        let ins = read("Les articles R. 5142-21 à R. 5142-23 du code de la santé publique sont remplacés par les articles R. 5142-21 et R. 5142-22 ainsi rédigés :\n« Art. R. 5142-21. - Un.\n« Art. R. 5142-22. - Deux. »");
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    vec!["r5142-21".to_string()],
                    Ok(Op::Rewrite(vec!["Un.".into()]))
                ),
                (
                    vec!["r5142-22".to_string()],
                    Ok(Op::Rewrite(vec!["Deux.".into()]))
                ),
            ]
        );
    }

    #[test]
    fn a_code_article_inside_the_new_text_is_not_the_acts_own() {
        let ins = read("Il est inséré dans le code de procédure pénale un chapitre II ainsi rédigé :\n« Chapitre II\n« De la composition pénale\nen matière de contraventions\n« Art. R. 15-33-53. - La remise est faite au greffe.\n« Art. R. 15-33-54. - Lorsque la composition pénale comporte un travail non rémunéré, ce travail est inscrit sur la liste prévue par l'article 131-36 du code pénal. Le procureur de la République peut compléter cette liste en y inscrivant d'autres travaux, dans des conditions identiques à celles prévues par les articles R. 131-17 et R. 131-18 du code pénal.\n« Art. R. 15-33-56. - Le procureur s'assure que l'auteur répare le préjudice. »");
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.is_ok()))
            .collect();
        assert_eq!(
            got,
            vec![
                (vec!["r15-33-53".to_string()], true),
                (vec!["r15-33-54".to_string()], true),
                (vec!["r15-33-56".to_string()], true)
            ]
        );
    }

    #[test]
    fn the_acts_own_closing_article_glued_to_the_new_text_ends_it() {
        let ins = read_act(
            "",
            &[
                ActArticle { num: "1", text: "Les dispositions de l'article 2 de l'Arrêté n° 12235/2023 du 3 mars 2023 sont modifiées comme suit :" },
                ActArticle { num: "2", text: "(NOUVEAU).- Les stagiaires internés perçoivent un présalaire mensuel.\nARTICLE 2.- Toutes dispositions antérieurs, non contraires à celle du présent arrêté sont et demeurent\ninchangées" },
                ActArticle { num: "3", text: "Le présent arrêté sera enregistré et publié." },
            ],
        );
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.clone()))
            .collect();
        assert_eq!(
            got,
            vec![(
                vec!["2".to_string()],
                Ok(Op::Rewrite(vec![
                    "Les stagiaires internés perçoivent un présalaire mensuel.".into()
                ]))
            )]
        );
        let ins = read_act(
            "",
            &[
                ActArticle { num: "1", text: "Les dispositions des articles 2 et 6 de la loi n°2004-028 du 09 septembre 2004 sont modifiées et complétées ainsi qu'il suit :" },
                ActArticle { num: "2", text: "(nouveau). On entend par jeune toute personne de 14 à 30 ans.\nArticle 6. (nouveau). Des objectifs généraux sont à réaliser.\nArticle 2. Les dispositions de l'article 13 de la loi n° 2004-028 du 09 septembre 2004 susvisée sont abrogées." },
            ],
        );
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    vec!["2".to_string()],
                    Ok(Op::Rewrite(vec![
                        "On entend par jeune toute personne de 14 à 30 ans.".into()
                    ]))
                ),
                (
                    vec!["6".to_string()],
                    Ok(Op::Rewrite(vec![
                        "Des objectifs généraux sont à réaliser.".into()
                    ]))
                ),
                (vec!["13".to_string()], Ok(Op::RepealArticle)),
            ]
        );
    }

    #[test]
    fn a_completion_headed_by_the_article_it_completes_creates_no_article() {
        let ins = read("L'article 12 de l'arrêté n° 282/SG/CG est complété par les dispositions suivantes :\n« Article 12, 4, pour compter du 1° janvier 1973 :\n- Les chefs de garage des Cercles. »");
        assert_eq!(ins[0].op, Err(Stop::Unread));
    }

    #[test]
    fn a_passage_read_instead_of_another_replaces_it_where_it_stands_once() {
        use crate::apply::{apply, Failure};
        use crate::wording::Wording;
        let ins = read("L'article 15 de la loi organique n° 1/AN/92 est modifié comme suit :\nAu lieu de :\nAncien article 15\n« L'exercice de fonctions publiques est incompatible avec le mandat de député.\nTout agent public élu député est placé en détachement. »\nLire :\nNouvel article 15\n« Les fonctions de ministre sont incompatibles avec le mandat de député.\nTout agent public élu député est placé en détachement. »\nLa présente loi sera publiée au Journal officiel.");
        let old = vec![
            "L'exercice de fonctions publiques est incompatible avec le mandat de député."
                .to_string(),
            "Tout agent public élu député est placé en détachement.".to_string(),
        ];
        let new = vec![
            "Les fonctions de ministre sont incompatibles avec le mandat de député.".to_string(),
            "Tout agent public élu député est placé en détachement.".to_string(),
        ];
        assert_eq!(ins.len(), 1);
        assert_eq!(ins[0].target.articles, vec!["15"]);
        assert_eq!(ins[0].op, Ok(Op::ReplacePassages(vec![(old, new.clone())])));
        let w = Wording {
            paras: vec![
                "Le mandat de député est incompatible.".into(),
                "L'exercice de fonctions publiques est incompatible avec le mandat de député"
                    .into(),
                "Tout agent public élu député est  placé en détachement.".into(),
            ],
        };
        let op = ins[0].op.clone().unwrap();
        let got = apply(&w, &ins[0].target, &op).unwrap();
        assert_eq!(got.paras[1..], new[..]);
        let one = read("L'article 1er de l'arrêté n° 73-191 est modifié comme suit :\nAu lieu de : « dix pour cent.» ;\nLire : « vingt pour cent.»");
        let op = one[0].op.clone().unwrap();
        let w = Wording {
            paras: vec!["Le taux est fixé à dix pour cent.".into()],
        };
        assert_eq!(
            apply(&w, &one[0].target, &op).unwrap().paras,
            vec!["Le taux est fixé à vingt pour cent."]
        );
        let w = Wording {
            paras: vec!["Le taux est fixé à cinq pour cent.".into()],
        };
        assert!(matches!(
            apply(&w, &one[0].target, &op),
            Err(Failure::NoWords(_))
        ));
        let backwards = read("L'article 2 de l'arrêté n° 73-191 est modifié comme suit :\nLire : « vingt »\nAu lieu de : « dix »");
        assert_eq!(backwards[0].op, Err(Stop::Unread));
    }

    #[test]
    fn an_alinea_added_at_the_start_or_before_a_unit_of_several_articles_and_a_shared_deletion() {
        let ins = read("Au début de l'article R. 122-8 du code des ports maritimes, est ajouté un alinéa ainsi rédigé :\n« Le directeur du port est consulté. »");
        assert_eq!(ins[0].target.articles, vec!["r122-8"]);
        assert_eq!(
            ins[0].op,
            Ok(Op::InsertParasBefore(vec![
                "Le directeur du port est consulté.".into()
            ]))
        );
        let ins = read("II. - Il est inséré, avant le dernier alinéa des articles R. 412-8, R. 414-7 et R. 414-10 du code de la route, un alinéa ainsi rédigé :\n« Tout conducteur coupable de ce fait encourt la suspension du permis. »");
        assert!(!matches!(ins[0].op, Ok(Op::CreateArticle(_))));
        let ins = read("Au deuxième alinéa de l'article R. 313-2 du code de l'action sociale et des familles, les mots : « et doit être déposée six mois » et la dernière phrase sont supprimés.");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = read("Au I de l'article R. 135-9 du code de la sécurité sociale, le mot : « mensuels » est supprimé et le deuxième alinéa du II du même article est supprimé.");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = read("Au premier alinéa de l'article L. 1 du code civil, les mots : « a » sont remplacés par les mots : « b » et le mot : « c » est supprimé.");
        assert_eq!(ins.len(), 2);
        assert_eq!(ins[1].op, Ok(Op::DeleteWords("c".into())));
    }

    #[test]
    fn a_mark_put_before_a_unit_or_a_reference_rewritten_stops_its_article() {
        let ins = read("L'article D. 5121-42 du code du travail est ainsi modifié :\n1° Le premier alinéa est précédé par un : « I » ;\n2° Au deuxième alinéa, le mot : « a » est remplacé par le mot : « b ».");
        assert_eq!(ins[0].target.articles, vec!["d5121-42"]);
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = read("L'article L. 205-10 du code rural est ainsi modifié :\na) Au premier alinéa, le mot : « a » est remplacé par le mot : « b » ;\nb) La référence à l'article 529 est remplacée par une référence à l'article L. 1211-5.");
        assert_eq!(ins[1].target.articles, vec!["l205-10"]);
        assert_eq!(ins[1].op, Err(Stop::Unread));
        let ins = read("Au dernier alinéa de l'article L. 621-9-2 du code monétaire et financier, les deux occurrences des mots : « qui se soumet » sont supprimées.");
        assert_eq!(ins[0].op, Ok(Op::DeleteWords("qui se soumet".into())));
        assert_eq!(ins[0].target.occurrence, Some(Occurrence::Every));
        let ins = read("Les alinéas 2 à 4 de l'article R. * 421-19 du code de l'urbanisme sont remplacés par les dispositions suivantes :\n« a) Les lotissements ; »");
        assert!(matches!(ins[0].op, Err(Stop::Locator(_))));
    }

    #[test]
    fn a_french_law_article() {
        let ins = read(LAW);
        assert_eq!(
            ins[0].target.text,
            Some(TextRef::Code("code de l'organisation judiciaire".into()))
        );
        assert_eq!(ins[0].target.articles, vec!["l111-2"]);
        assert_eq!(
            ins[0].op,
            Ok(Op::Rewrite(vec![
                "Le service public de la justice concourt à l'accès au droit et assure un égal accès à la justice.".into(),
                "Sa gratuité est assurée selon les modalités fixées par la loi et le règlement.".into()
            ]))
        );
        assert_eq!(ins[1].target.articles, vec!["l111-4"]);
        assert_eq!(
            ins[1].op,
            Ok(Op::Replace {
                old: "service de la justice".into(),
                new: "service public de la justice".into()
            })
        );
        assert!(matches!(
            ins[2].target.text,
            Some(TextRef::Act {
                nature: Nature::Loi,
                ..
            })
        ));
        assert_eq!(ins[2].target.articles, vec!["54"]);
        assert_eq!(ins[2].target.paths, vec![vec![Unit::Alinea(Rank::Nth(1))]]);
        assert_eq!(
            ins[2].op,
            Ok(Op::InsertParasAfter(vec![
                "Il participe à la mise en œuvre d'une politique locale.".into()
            ]))
        );
        assert_eq!(ins[3].target.paths, vec![vec![Unit::Item("10".into())]]);
        assert_eq!(ins[3].op, Ok(Op::Delete));
        assert_eq!(ins[4].target.articles, vec!["55"]);
        assert_eq!(ins[4].op, Ok(Op::AppendWords("de représentants".into())));
        assert_eq!(
            ins[5].op,
            Ok(Op::InsertLabelled(vec![
                "8° A Paris, de l'ordre des avocats ;".into()
            ]))
        );
        assert_eq!(ins.len(), 6);
    }

    #[test]
    fn a_malagasy_decree_quoting_nothing() {
        let ins = read_act(
            "Décret n° 2026-1101 modifiant le décret n° 2023-051 du 18 janvier 2023",
            &[
                ActArticle {
                    num: "1",
                    text: "Les dispositions de l'article 3 du décret n° 2023-051 du 18 janvier 2023 sont modifiées ainsi qu'il suit :",
                },
                ActArticle {
                    num: "2",
                    text: "Article 3 (nouveau).- L'indemnité mensuelle est inscrite au budget.\nElle est payable trimestriellement.",
                },
                ActArticle { num: "3", text: "Le Ministre de l'Intérieur est chargé de l'exécution du présent décret." },
            ],
        );
        assert_eq!(ins.len(), 1);
        assert_eq!(ins[0].target.articles, vec!["3"]);
        assert_eq!(
            ins[0].op,
            Ok(Op::Rewrite(vec![
                "L'indemnité mensuelle est inscrite au budget.".into(),
                "Elle est payable trimestriellement.".into()
            ]))
        );
    }

    #[test]
    fn an_umbrella_over_the_articles_cut_under_their_numbers() {
        let loi = TextRef::Act {
            nature: Nature::Loi,
            number: Some("99-022".into()),
            date: jiff::civil::Date::new(1999, 8, 19).ok(),
        };
        let ins = read_act(
            "Loi n° 2005-021 modifiant la loi n° 99-022 du 19 août 1999",
            &[
                ActArticle {
                    num: "premier",
                    text: "Les dispositions des articles 3, 9, 14 et 22 de la loi n° 99-022 du 19 août 1999 sont modifiées comme suit :",
                },
                ActArticle { num: "3", text: "Tous les gîtes de substances minérales sont propriété de l'Etat." },
                ActArticle {
                    num: "9",
                    text: "La rédaction de cet article est modifiée comme suit :\n« Les titulaires sont tenus de déclarer. »",
                },
                ActArticle { num: "14", text: "Les dispositions de l'alinéa 2 de l'article 14 sont abrogées." },
                ActArticle { num: "2", text: "La présente loi sera publiée au Journal officiel." },
            ],
        );
        let got: Vec<_> = ins
            .iter()
            .map(|i| {
                (
                    i.target.articles.clone(),
                    i.target.text.clone(),
                    i.op.clone(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    vec!["3".to_string()],
                    Some(loi.clone()),
                    Ok(Op::Rewrite(vec![
                        "Tous les gîtes de substances minérales sont propriété de l'Etat.".into()
                    ]))
                ),
                (
                    vec!["9".to_string()],
                    Some(loi.clone()),
                    Ok(Op::Rewrite(vec![
                        "Les titulaires sont tenus de déclarer.".into()
                    ]))
                ),
                (vec!["14".to_string()], Some(loi.clone()), Ok(Op::Delete)),
                (vec!["22".to_string()], Some(loi), Err(Stop::NoPayload)),
            ]
        );
    }

    #[test]
    fn a_decree_naming_its_code_once() {
        let ins = read_act(
            "Décret n° 2016-1854 du 26 décembre 2016 modifiant le code de la sécurité intérieure",
            &[
                ActArticle {
                    num: "1",
                    text: "Art. 1er. - Le même code est modifié comme suit :\nL'article R.** 231-9 est abrogé.\nA l'article R. 231-10, les mots : « x » sont remplacés par les mots : « y ».",
                },
                ActArticle {
                    num: "2",
                    text: "I. - A l'article R. 231-11 :\nA. - Au premier alinéa, le mot : « préfet » est remplacé par le mot : « représentant de l'Etat » ;\nB. - Le troisième alinéa est supprimé.\nII. - Dans l'ensemble du code, les mots : « c » sont remplacés par les mots : « d ».",
                },
                ActArticle {
                    num: "3",
                    text: "Dans l'ensemble des textes réglementaires, les mots : « a » sont remplacés par les mots : « b ».",
                },
            ],
        );
        let code = Some(TextRef::Code("code de la securite interieure".into()));
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.text.clone(), i.target.articles.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (code.clone(), vec!["r231-9".to_string()]),
                (code.clone(), vec!["r231-10".to_string()]),
                (code.clone(), vec!["r231-11".to_string()]),
                (code.clone(), vec!["r231-11".to_string()]),
                (code.clone(), vec![]),
                (None, vec![]),
            ]
        );
        assert_eq!(ins[0].op, Ok(Op::RepealArticle));
        assert_eq!(ins[2].target.paths, vec![vec![Unit::Alinea(Rank::Nth(1))]]);
        assert_eq!(ins[3].target.paths, vec![vec![Unit::Alinea(Rank::Nth(3))]]);
        assert_eq!(ins[3].op, Ok(Op::Delete));
        assert!(ins[4].target.everywhere);
        assert_eq!(ins[5].op, Err(Stop::EveryText));
    }

    #[test]
    fn a_new_text_of_two_articles_is_one_instruction_each() {
        let ins = read(
            "1° L'article L. 232-9 est ainsi rédigé :\n« Art. L. 232-9.-Un sportif ne doit pas utiliser une substance interdite.\n« Art. L. 232-10.-Il est interdit à toute personne de prescrire. » ;\n2° L'article L. 232-11 est ainsi rédigé :\nArt. L. 232-11.-Le texte nouveau.\n3° L'article L. 232-12 est abrogé.",
        );
        let got: Vec<_> = ins
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.clone()))
            .collect();
        assert_eq!(
            got[..2],
            [
                (
                    vec!["l232-9".to_string()],
                    Ok(Op::Rewrite(vec![
                        "Un sportif ne doit pas utiliser une substance interdite.".into()
                    ]))
                ),
                (
                    vec!["l232-10".to_string()],
                    Ok(Op::CreateArticle(vec![
                        "Il est interdit à toute personne de prescrire.".into()
                    ]))
                ),
            ]
        );
        assert_eq!(got[2].1, Ok(Op::Rewrite(vec!["Le texte nouveau.".into()])));
        assert_eq!(got[3], (vec!["l232-12".to_string()], Ok(Op::RepealArticle)));
    }

    #[test]
    fn every_text_renumbering_and_a_new_section() {
        let ins = read(
            "Dans l'ensemble des dispositions législatives :\n1° Les mots : « conseil général » sont remplacés par les mots : « conseil départemental » ;\n2° Les mots : « a » sont remplacés par les mots : « b ».",
        );
        assert_eq!(
            ins.iter().map(|i| i.op.clone()).collect::<Vec<_>>(),
            vec![Err(Stop::EveryText); 2]
        );
        let renumbered = read("L'article R. 111-4 devient l'article R. 111-3.");
        assert_eq!(renumbered[0].target.articles, vec!["r111-4", "r111-3"]);
        let section = read(
            "Au chapitre III du titre IV du code du travail, il est inséré une section 1 ainsi rédigée :\n« Section 1\n« Art. R. 7343-39.-Le texte.\n« Art. R. 7343-40.-L'autre. »",
        );
        let got: Vec<_> = section
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    vec!["r7343-39".to_string()],
                    Ok(Op::CreateArticle(vec!["Le texte.".into()]))
                ),
                (
                    vec!["r7343-40".to_string()],
                    Ok(Op::CreateArticle(vec!["L'autre.".into()]))
                ),
            ]
        );
    }

    #[test]
    fn an_older_journal_quoting_with_chevrons_and_wrapping_lines() {
        let ins = read(
            "I. - Après l'article L. 145-16 du même code, il est inséré un article L.\n145-16-1 ainsi rédigé :\n<< Art. L. 145-16-1. - Nul ne peut se livrer à des prélèvements\nsans déclaration. >>\nII. - L'article L. 504-14 du code de la santé publique est ainsi modifié :\n1o Au 2o, les mots : << jusqu'au 25 juillet 1984 >> sont remplacés par les mots : << avant 1996 >> ;",
        );
        assert_eq!(ins[0].target.articles, vec!["l145-16-1"]);
        assert_eq!(
            ins[0].op,
            Ok(Op::CreateArticle(vec![
                "Nul ne peut se livrer à des prélèvements sans déclaration.".into()
            ]))
        );
        assert_eq!(ins[1].target.articles, vec!["l504-14"]);
        assert_eq!(ins[1].target.paths, vec![vec![Unit::Item("2".into())]]);
        assert_eq!(
            ins[1].op,
            Ok(Op::Replace {
                old: "jusqu'au 25 juillet 1984".into(),
                new: "avant 1996".into()
            })
        );
    }

    #[test]
    fn a_codification_annex() {
        let annex = "Nota. - La partie Réglementaire du livre VIII est annexée.\nTITRE Ier\nENSEIGNEMENT AGRICOLE\n\nChapitre Ier\nDispositions relatives à l'enseignement\net à la formation\n\nSection 1\nDispositions générales\n\nArticle R.* 811-1\nL'enseignement relève du ministre.\nIl apporte sa collaboration.\nArticle R. 811-2\nLe conseil est consulté.\nSection 2\nDu conseil\nArt. R. 811-3. - Il siège à Paris.";
        let got = annexed_articles(annex);
        let keys: Vec<&str> = got.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, vec!["r811-1", "r811-2", "r811-3"]);
        assert_eq!(
            got[0].1,
            vec![
                "L'enseignement relève du ministre.",
                "Il apporte sa collaboration."
            ]
        );
        assert_eq!(got[2].1, vec!["Il siège à Paris."]);
        let noted = annexed_articles("Article R. 3232-2\nLe service est dirigé par un commissaire.\n(Art. 3 du décret n° 91-687 du 14 juillet 1991 fixant les attributions des services.)");
        assert_eq!(
            noted[0].1,
            vec!["Le service est dirigé par un commissaire."]
        );
    }

    #[test]
    fn operations_in_a_line_and_a_paragraph_heading() {
        let ins = read("Au premier alinéa de l'article R. 123-110, les mots : « deux exemplaires » sont remplacés par les mots : « un exemplaire » et les mots : « sont déposés » sont remplacés par les mots : « est déposé ».");
        assert_eq!(ins.len(), 2);
        assert_eq!(ins[1].target.articles, vec!["r123-110"]);
        assert_eq!(ins[1].target.paths, ins[0].target.paths);
        assert_eq!(
            ins[1].op,
            Ok(Op::Replace {
                old: "sont déposés".into(),
                new: "est déposé".into()
            })
        );
        let ins = read("A l'article R. 122-8, les mots : « du deuxième alinéa » sont remplacés par les mots : « du II » et la référence à l'article L. 122-2 est remplacée par la référence à l'article L. 122-3.");
        assert_eq!(ins.last().unwrap().op, Err(Stop::Unread));
        let ins = read("A l'article 3, les mots : « a » sont remplacés par les mots : « b », les mots : « c » étant supprimés.");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = read("La sous-section 2 du code rural est remplacée par les dispositions suivantes :\n« Sous-section 2\n« Art. R. 717-78.-Les travaux sont organisés.\n« Paragraphe 1er\n« Mesures de coopération\n« Art. R. 717-78-1.-Le donneur d'ordre consigne. »");
        assert_eq!(
            ins[0].op,
            Ok(Op::CreateArticle(
                vec!["Les travaux sont organisés.".into()]
            ))
        );
    }

    #[test]
    fn an_alinea_added_and_an_article_restored() {
        let ins = read("A l'article D. 211-11 du code de l'éducation, il est ajouté un dernier alinéa ainsi rédigé :\n« Le recteur est informé. »");
        assert_eq!(
            ins[0].op,
            Ok(Op::InsertParasAfter(vec!["Le recteur est informé.".into()]))
        );
        let ins = read("I. - L'article L. 551-4 du code rural et de la pêche maritime est ainsi rétabli :\n« Art. L. 551-4. - Les organisations sont reconnues. »");
        assert_eq!(
            ins[0].op,
            Ok(Op::CreateArticle(vec![
                "Les organisations sont reconnues.".into()
            ]))
        );
    }

    #[test]
    fn the_same_article_is_the_one_before() {
        let ins = read("I. - Après le deuxième alinéa de l'article L. 621-54 du code de commerce, il est inséré un alinéa ainsi rédigé :\n« Le bilan est complété. »\nII. - Le même article est complété par un alinéa ainsi rédigé :\n« Ce projet tient compte du bilan. »");
        assert_eq!(ins[1].target.articles, vec!["l621-54"]);
        assert!(ins[1].target.paths.is_empty());
    }

    #[test]
    fn a_new_text_quoting_an_instruction_or_units_of_several_articles_stop() {
        let ins = read("L'article 177 est remplacé par les dispositions suivantes :\n« Le code est applicable sous réserve des adaptations suivantes :\n« 1° Le e du I de l'article 24 n'est pas applicable ;\n« 2° Le III de l'article 40 est rédigé comme suit :\n« III. - Le pouvoir adjudicateur émet un avis. »");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = read("Le code des douanes est modifié comme suit :\n« Le 2° est ainsi rédigé :\n« 2° Les autres agents de l'administration des finances. »");
        assert!(!ins.is_empty() && ins.iter().all(|i| i.op.is_err()));
        let ins = read("Après le dix-huitième alinéa de l'article L. 343-1 et le vingt et unième alinéa de l'article L. 344-1, il est inséré un alinéa ainsi rédigé :\n« Le présent article est applicable au créancier gagiste. »");
        assert_eq!(
            ins[0].op,
            Err(Stop::Locator("units of several articles".into()))
        );
        let ins =
            read("L'alinéa de l'article 5 commençant par les mots : « Le préfet » est supprimé.");
        assert!(!matches!(ins[0].op, Ok(Op::DeleteWords(_))));
    }

    #[test]
    fn a_quotation_closed_mid_line_a_heading_in_a_unit_and_a_table() {
        let ins = read("I. - L'article R. 755-14 du code de la sécurité sociale est remplacé par les dispositions suivantes:\n<<Art. R. 755-14. - Les articles R. 543-1 à R. 543-7 sont applicables.>> II. - L'article R. 755-14-1 est abrogé.");
        assert_eq!(
            ins[0].op,
            Ok(Op::Rewrite(vec![
                "Les articles R. 543-1 à R. 543-7 sont applicables.".into()
            ]))
        );
        assert_eq!(ins[1].target.articles, vec!["r755-14-1"]);
        assert_eq!(ins[1].op, Ok(Op::RepealArticle));
        let ins = read("6° Le premier alinéa de l'article L. 326-12 du code des assurances est remplacé par les dispositions suivantes :\n« Art. L. 326-12.-En cas de dissolution, les contrats cessent. »");
        assert_eq!(
            ins[0].op,
            Ok(Op::Rewrite(vec![
                "En cas de dissolution, les contrats cessent.".into()
            ]))
        );
        let ins = read("3° La deuxième ligne du tableau du second alinéa du I de l'article L. 783-12 du code monétaire et financier est ainsi rédigée :\n« L. 621-30 | la loi n° 2024-537 »");
        assert!(matches!(ins[0].op, Err(Stop::Locator(_))));
    }

    #[test]
    fn dispositions_placed_in_an_article_and_an_alinea_opening_on_la_partie() {
        let ins = read("6° A l'article L. 133-4 du code monétaire et financier :\na) Le a est remplacé par les dispositions suivantes :\n« a) Les données s'entendent des données fournies ; »\nc) Après le d sont ajoutées les dispositions suivantes :\n« e) Une authentification s'entend d'une procédure ; »\n« f) Un groupe s'entend d'une société. »");
        assert_eq!(ins[1].target.articles, vec!["l133-4"]);
        assert_eq!(
            ins[1].op,
            Ok(Op::InsertParasAfter(vec![
                "e) Une authentification s'entend d'une procédure ;".into(),
                "f) Un groupe s'entend d'une société.".into(),
            ]))
        );
        let ins = read("Le titre III du livre VII du code de l'entrée et du séjour des étrangers et du droit d'asile est remplacé par les dispositions suivantes :\n« Chapitre II\n« Art. R. 733-27.-Le membre se fait remplacer.\n« La partie qui veut récuser un membre le fait par un acte spécial.\n« Deuxième partie\n« Art. R. 733-28.-Le président statue.");
        assert_eq!(ins[0].target.articles, vec!["r733-27"]);
        assert_eq!(
            ins[0].op,
            Ok(Op::CreateArticle(vec![
                "Le membre se fait remplacer.".into(),
                "La partie qui veut récuser un membre le fait par un acte spécial.".into(),
            ]))
        );
    }

    #[test]
    fn the_same_alinea_and_a_numbered_paragraph() {
        let ins = read("L'article R. 114-14 du code de la sécurité sociale est ainsi modifié :\na) Au premier alinéa, les mots : « à » sont remplacés par les mots : « de » ;\nb) Au deuxième alinéa, le mot : « identiques » est supprimé ;\nc) Au même alinéa, le mot : « pénalité » est remplacé par le mot : « sanction » ;\nd) A la dernière phrase du même alinéa, le mot : « peine » est supprimé.");
        assert_eq!(ins[2].target.paths, vec![vec![Unit::Alinea(Rank::Nth(2))]]);
        assert_eq!(
            ins[3].target.paths,
            vec![vec![
                Unit::Alinea(Rank::Nth(2)),
                Unit::Phrase(Rank::FromEnd(0))
            ]]
        );
        let ins = read("1° Le dernier alinéa du 1 de l'article 150-0 D du code général des impôts est complété par les mots : « , ni au gain net » ;");
        assert!(matches!(ins[0].op, Err(Stop::Locator(_))));
        let ins = read("L'article L. 351-12 du code du travail est ainsi modifié :\n1° Les trois premiers alinéas sont complétés par les mots : « en France » ;\n2° Après le cinquième alinéa (4°), il est inséré un 5° ainsi rédigé :\n« 5° Les fonctionnaires ; »\n3° Au III, le mot : « agent » est supprimé ;\n4° Ce même III est complété par un 8° ainsi rédigé :\n« 8° Le document. »");
        let first = |n| vec![Unit::Alinea(Rank::Nth(n))];
        assert_eq!(ins[0].target.paths, vec![first(1), first(2), first(3)]);
        assert_eq!(ins[1].target.paths, vec![vec![Unit::Item("4".into())]]);
        assert_eq!(ins[3].target.paths, vec![vec![Unit::Part("III".into())]]);
    }

    #[test]
    fn a_reference_dated_by_the_title() {
        let ins = read_act(
            "Arrêté n° 42-468-1935 modifiant l'arrêté n° 343 bis du 7 juin 1929",
            &[ActArticle {
                num: "1",
                text: "L'article 2 de l'arrêté local n° 343 bis susvisé est abrogé.",
            }],
        );
        assert_eq!(
            ins[0].target.text,
            Some(TextRef::Act {
                nature: Nature::Arrete,
                number: Some("343 bis".into()),
                date: jiff::civil::Date::new(1929, 6, 7).ok(),
            })
        );
    }

    #[test]
    fn an_article_naming_no_text_amends_the_titles_text_but_not_the_act_itself() {
        let ins = read_act(
            "Décret n° 2020-1 du 2 janvier 2020 modifiant le code du cinéma et de l'image animée",
            &[
                ActArticle {
                    num: "2",
                    text:
                        "L'article 312-27 est ainsi modifié :\n1° Le premier alinéa est supprimé ;",
                },
                ActArticle {
                    num: "3",
                    text: "L'article 5 du présent décret est abrogé.",
                },
            ],
        );
        let code = TextRef::Code("code du cinema et de l'image animee".into());
        assert_eq!(ins[0].target.text, Some(code));
        assert_eq!(ins.last().unwrap().target.text, None);
    }

    #[test]
    fn stops() {
        let elided = read("L'article 3 du décret n° 95-214 est modifié comme suit :\n« Article 3 nouveau : Le comité … »");
        assert_eq!(elided[0].op, Err(Stop::Ellipsis));
        assert_eq!(
            read("L'article 5 du code civil devient l'article 6.")[0].op,
            Err(Stop::Renumbering)
        );
        let contrary = read("Toutes dispositions contraires, notamment celles du décret n° 2002-0062, sont abrogées.");
        assert_eq!(contrary[0].op, Err(Stop::ContraryProvisions));
    }

    #[test]
    fn a_closing_formula_and_a_promulgation_amend_nothing() {
        let ins = read("Est promulgué dans la Colonie pour y être exécuté suivant sa forme et teneur le décret du 5 décembre 1907 modifiant la solde des fonctionnaires.\nLe présent arrêté sera enregistré, communiqué partout où besoin sera et inséré au Journal Officiel de la Colonie.");
        assert!(ins.is_empty());
    }

    #[test]
    fn repeals() {
        let ins = read("Les articles 71 et 77 du décret n° 60-799 sont abrogés.");
        assert_eq!(ins[0].target.articles, vec!["71", "77"]);
        assert_eq!(ins[0].op, Ok(Op::RepealArticle));
        let ins = read("Est abrogé le décret n° 2018-713 du 12 juillet 2018.");
        assert_eq!(ins[0].op, Ok(Op::RepealText));
        let under = |text| {
            read_act(
                "Décret n° 93-842 modifiant le décret n° 76-132 du 31 mars 1976",
                &[ActArticle { num: "2", text }],
            )
        };
        let ins = under("Toutes dispositions antérieures, contraires à celles du présent décret sont et demeurent abrogées.");
        assert_eq!(ins[0].op, Err(Stop::ContraryProvisions));
        let ins = under("Les dispositions des décrets n° 85-207 du 1er juillet 1985 et n° 92-243 du 19 février 1992 sont et demeurent abrogées.");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = under("Sont abrogées les dispositions du décret n° 2002-451 du 18 juin 2002 exclusivement en ce qui concerne la nomination de Monsieur X.");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = under("Sont abrogées les dispositions des articles premier, 2 et 3 de l'ordonnance n° 73-014 du 30 mars 1973 ainsi que les dispositions des articles 4 et 5 de l'ordonnance n° 73-015 du 31 mars 1973.");
        assert_eq!(
            ins[0].op,
            Err(Stop::Locator("articles of several texts".into()))
        );
        let ins = under("Les articles 9 et 15 du décret n° 92-268 du 26 février 1992 sont modifiés comme suit :\n« Art. 9. - (2° alinéa nouveau) Le président bénéficie d'une indemnité.\nArt. 15. - Les membres sont élus. »");
        assert_eq!(ins[0].op, Err(Stop::Ellipsis));
        assert_eq!(
            ins[1].op,
            Ok(Op::Rewrite(vec!["Les membres sont élus.".into()]))
        );
        let ins = under("L'article premier du décret n° 71-078 du 19 février 1971 est complété comme suit :\n« Après :\nSecrétaire d'Etat\nAjouter :\nMinistre délégué »");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = under("Les articles premier et 2 du décret n° 97-842 du 18 juin 1997 sont modifiés ainsi qu'il suit :\n« Article premier.(nouveau) Il est créé un comité.\nArticle 2 (nouveau) : Le comité se réunit. »");
        assert_eq!(ins[0].target.articles, vec!["1"]);
        assert_eq!(
            ins[0].op,
            Ok(Op::Rewrite(vec!["Il est créé un comité.".into()]))
        );
        assert_eq!(
            ins[1].op,
            Ok(Op::Rewrite(vec!["Le comité se réunit.".into()]))
        );
        let ins = under("Les conditions des articles 2 et 4 du décret n° 97-656 du 7 mai 1997 sont modifiées comme suit :\n« Le marché est réservé aux intermédiaires agréés. »");
        assert_eq!(ins[0].op, Err(Stop::Unread));
        let ins = under("Les dispositions du paragraphe 2 de l'article 3 du décret n° 92-612 du 5 juin 1992 sont abrogées.");
        assert_eq!(
            ins[0].op,
            Err(Stop::Locator("a unit the grammar does not read".into()))
        );
        let ins = under("Est complété comme suit l'article 6, deuxième alinéa du décret n° 97-354 du 10 avril 1997 :\n« Article 6. deuxième alinéa (Nouveau).- Le chef est secondé par un adjoint. »");
        assert_eq!(ins[0].op, Err(Stop::Ellipsis));
        let ins = under("6° Art. 116. \u{2014} Supprimer :\na. Le troisième alinéa.");
        assert_eq!(ins[0].target.articles, vec!["116"]);
        assert_eq!(ins[0].op, Err(Stop::Unread));
    }

    #[test]
    fn a_quotation_opened_once_and_a_chapter_with_section_titles() {
        let ins = read(
            "III.-Après l'article R. 514-5, est créé un article R. 514-5-1 ainsi rédigé :\n« Art. R. 514-5-1.-Toute pièce est déposée au siège.\nLe directeur général peut imposer un dépôt électronique.\nL'institut apporte une assistance. »\nIV.-A l'article R. 612-7, les mots : « à Paris » sont supprimés.",
        );
        assert_eq!(ins.len(), 2);
        assert_eq!(
            ins[0].op,
            Ok(Op::CreateArticle(vec![
                "Toute pièce est déposée au siège.".into(),
                "Le directeur général peut imposer un dépôt électronique.".into(),
                "L'institut apporte une assistance.".into(),
            ]))
        );
        let chapter = read(
            "Le titre III du livre III de la sixième partie du code du travail est complété par un chapitre III ainsi rédigé :\n« Chapitre III\n« Ressources complémentaires\n« Section 1\n« Mobilisation des droits\n« Art. R. 6333-1.-Le texte.\n« Section 2\n« Modalités de financement\n« Art. R. 6333-2.-L'autre. »",
        );
        let got: Vec<_> = chapter
            .iter()
            .map(|i| (i.target.articles.clone(), i.op.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    vec!["r6333-1".to_string()],
                    Ok(Op::CreateArticle(vec!["Le texte.".into()]))
                ),
                (
                    vec!["r6333-2".to_string()],
                    Ok(Op::CreateArticle(vec!["L'autre.".into()]))
                ),
            ]
        );
    }
}
