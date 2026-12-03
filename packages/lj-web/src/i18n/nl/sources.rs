use crate::i18n::Run::{Link, Local, Text};
use crate::i18n::{SourceCopy, SourcesUi};

const LICENCE_OUVERTE: &str = "https://www.etalab.gouv.fr/licence-ouverte-open-licence/";

pub const SOURCES: SourcesUi = SourcesUi {
    title: "Gegevens & bronnen - LibreJustice",
    heading: "Gegevens & bronnen",
    intro: "LibreJustice brengt openbare juridische gegevens samen: rechterlijke beslissingen, teksten (wetboeken, wetten, verdragen, Unierecht), aankondigingen van overheidsopdrachten en registers. Hieronder wordt elke bron beschreven met haar herkomst en haar voorwaarden voor hergebruik. Tenzij anders vermeld, wordt elke bron dagelijks bijgewerkt. LibreJustice wijzigt de inhoud niet en garandeert niet dat het corpus volledig of actueel is.",
    reuse: "Voorwaarden voor hergebruik: ",
    case_law: "Rechtspraak",
    norms: "Regelgeving",
    commentaries: "Commentaren bij beslissingen",
    procurement: "Overheidsopdrachten",
    registers: "Ondernemingen, verenigingen en advocaten",
    judilibre: SourceCopy {
        title: "Judilibre, Cour de cassation",
        body: &[
            &[
                Text("Beslissingen van de Franse rechterlijke orde (Cour de cassation, hoven van beroep, rechtbanken, handelsrechtbanken en conseils de prud'hommes), die de Cour de cassation als open data verspreidt via de API Judilibre en vóór publicatie pseudonimiseert. LibreJustice neemt ze allemaal over. De Franse open data van de rechtspraak worden geleidelijk uitgebreid: de strafzaken in eerste aanleg worden in 2027 verwacht ("),
                Link("https://www.justice.gouv.fr/documentation/open-data-decisions-justice", "tijdpad van de openstelling"),
                Text(")."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte 2.0"),
            Text(", aangevuld met de "),
            Link("https://www.courdecassation.fr/conditions-generales-dutilisation-pour-la-reutilisation-des-donnees-issues-des-decisions-de-justice", "algemene gebruiksvoorwaarden"),
            Text(" van de Cour de cassation."),
        ],
    },
    administrative_open_data: SourceCopy {
        title: "Open data van de Franse administratieve rechtspraak, Conseil d'État",
        body: &[
            &[
                Text("Beslissingen van de Franse administratieve rechtscolleges (Conseil d'État, administratieve hoven van beroep, administratieve rechtbanken), die de Conseil d'État verspreidt als open data, vóór publicatie gepseudonimiseerd. De open data leveren de volledige tekst van de beslissingen, maar niet de analyses of de conclusies van de rapporteur public, die niet als open data worden verspreid. De analyses komen uit ArianeWeb, dat verderop wordt beschreven."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte 2.0"),
            Text(", aangevuld met de "),
            Link("https://opendata.justice-administrative.fr/cgu.html", "algemene gebruiksvoorwaarden"),
            Text(" van de Conseil d'État."),
        ],
    },
    arianeweb: SourceCopy {
        title: "ArianeWeb, Conseil d'État",
        body: &[
            &[
                Text("ArianeWeb is de rechtspraakdatabank van de Conseil d'État. LibreJustice neemt er de analyses over die voor zijn beslissingen zijn opgesteld (verzameling AJCE), het bestaan van conclusies van de rapporteur public en enkele beslissingen die via geen ander kanaal beschikbaar zijn. De lijst van belangrijke beslissingen die de Conseil d'État publiceert, geeft de beslissingen die erop staan ook hun gangbare naam."),
            ],
        ],
        reuse: &[
            Text("vrij herbruikbare overheidsinformatie, op voorwaarde dat ze niet wordt gewijzigd en dat de bron en de datum worden vermeld, volgens de "),
            Link("https://www.conseil-etat.fr/mentions-legales", "juridische informatie van de Conseil d'État"),
            Text("."),
        ],
    },
    consiliaweb: SourceCopy {
        title: "ConsiliaWeb, Conseil d'État",
        body: &[
            &[
                Text("ConsiliaWeb is de databank van de adviezen van de Conseil d'État: de adviezen die hij aan de regering en het parlement geeft over wetsontwerpen, decreten en de vragen die hem worden voorgelegd. LibreJustice neemt de adviezen over die de databank publiceert."),
            ],
        ],
        reuse: &[
            Text("vrij herbruikbare overheidsinformatie, op voorwaarde dat ze niet wordt gewijzigd, dat de datum wordt vermeld en dat de website van de Conseil d'État als bron wordt genoemd, volgens de "),
            Link("https://www.conseil-etat.fr/bas-de-page/mentions-legales", "juridische informatie van de Conseil d'État"),
            Text("."),
        ],
    },
    administrative_court_sites: SourceCopy {
        title: "Websites van de Franse administratieve rechtbanken en administratieve hoven van beroep",
        body: &[
            &[
                Text("Elke administratieve rechtbank en elk administratief hof van beroep publiceert op zijn website, onder \"Dernières décisions\", beslissingen die pas later of helemaal niet in de open data terechtkomen. LibreJustice neemt elke beslissing over zoals het rechtscollege ze heeft gepubliceerd."),
            ],
        ],
        reuse: &[
            Text("rechterlijke beslissingen die het rechtscollege ter beschikking van het publiek stelt, volgens artikel L. 10 van de code de justice administrative."),
        ],
    },
    constitutional_council_site: SourceCopy {
        title: "Website van de Conseil constitutionnel",
        body: &[
            &[
                Text("De Conseil constitutionnel publiceert zijn beslissingen op zijn website enkele weken voordat ze in de verzameling CONSTIT van de DILA verschijnen. LibreJustice neemt de beslissingen over die de website aankondigt en die nog niet in die verzameling staan."),
            ],
        ],
        reuse: &[
            Text("teksten die vrij mogen worden gereproduceerd, op voorwaarde dat de website als bron wordt vermeld en de teksten ongewijzigd blijven, volgens de "),
            Link("https://www.conseil-constitutionnel.fr/mentions-legales", "juridische informatie van de Conseil constitutionnel"),
            Text("."),
        ],
    },
    cnda: SourceCopy {
        title: "CNDA, Cour nationale du droit d'asile",
        body: &[
            &[
                Text("De beslissingen van de CNDA staan niet in Judilibre en ook niet in de administratieve open data. LibreJustice neemt de beslissingen over die het Hof op zijn website publiceert, met de analyse die het erbij opstelt."),
            ],
        ],
        reuse: &[
            Text("die van de website van de CNDA, zoals vastgelegd in de "),
            Link("https://www.cnda.fr/mentions-legales", "juridische informatie"),
            Text("."),
        ],
    },
    ddd: SourceCopy {
        title: "Défenseur des droits",
        body: &[
            &[
                Text("De Défenseur des droits publiceert in zijn juridische databank zijn beslissingen en die van de instanties die hij in 2011 heeft opgevolgd: de HALDE, de CNDS, de Défenseur des enfants en de Médiateur de la République. LibreJustice neemt de beslissingen over met hun fiche."),
            ],
            &[
                Text("Hij publiceert er ook de vonnissen en arresten in de zaken waarin hij is tussengekomen, door hemzelf gepseudonimiseerd. LibreJustice neemt die van de Franse rechtscolleges in eerste aanleg en in hoger beroep over, behalve zaken over een minderjarige."),
            ],
        ],
        reuse: &[
            Text("vrij herbruikbare overheidsinformatie in de zin van de code des relations entre le public et l'administration, volgens de "),
            Link("https://www.defenseurdesdroits.fr/mentions-legales-367", "juridische informatie van de Défenseur des droits"),
            Text("."),
        ],
    },
    adlc: SourceCopy {
        title: "Autorité de la concurrence",
        body: &[
            &[
                Text("De Autorité de la concurrence publiceert op data.gouv.fr de volledige tekst van haar beslissingen en van die van de Conseil de la concurrence sinds 1988. LibreJustice neemt er de beslissingen over mededingingsbeperkende praktijken, de voorlopige maatregelen en de concentratiebeslissingen over. De adviezen worden niet overgenomen. De gegevens worden wekelijks bijgewerkt."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte 2.0"),
            Text("."),
        ],
    },
    amf: SourceCopy {
        title: "Autorité des marchés financiers",
        body: &[
            &[
                Text("De beslissingen van de Commission des sanctions van de AMF zijn via geen enkel ander kanaal beschikbaar. LibreJustice neemt de beslissingen over die de AMF op haar website publiceert."),
            ],
            &[
                Text("Sinds 2017 kan een beslissing bepalen hoelang ze online blijft zonder te worden geanonimiseerd. LibreJustice verwijdert ze voordat die termijn afloopt en neemt daarna de geanonimiseerde versie over die de AMF vervolgens publiceert."),
            ],
        ],
        reuse: &[
            Text("gebruik voor persoonlijke, educatieve, beroeps- of verenigingsdoeleinden, met uitsluiting van elk commercieel of reclamegebruik, zonder de inhoud of de draagwijdte van de beslissingen te wijzigen, volgens de "),
            Link("https://www.amf-france.org/fr/mentions-legales-et-editoriales", "wettelijke en redactionele vermeldingen van de AMF"),
            Text(". Bron: Autorité des marchés financiers, amf-france.org, dagelijks bijgewerkt. ©Autorité des marchés financiers, alle rechten voorbehouden."),
        ],
    },
    cada: SourceCopy {
        title: "Commission d'accès aux documents administratifs",
        body: &[
            &[
                Text("De CADA publiceert op data.gouv.fr al haar adviezen en raadgevingen sinds 2013, en een selectie uit de jaren daarvoor, ongeveer twee jaar na hun zitting. Op haar website publiceert ze ook een selectie van haar recente adviezen. LibreJustice neemt beide over."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte"),
            Text(" voor het bestand op data.gouv.fr; vrij herbruikbare overheidsinformatie in de zin van de code des relations entre le public et l'administration voor de adviezen van de website."),
        ],
    },
    ccomptes: SourceCopy {
        title: "Juridictions financières",
        body: &[
            &[
                Text("De Cour des comptes publiceert op haar website, naast haar rapporten, de uitspraken van de Franse financiële rechtscolleges: vonnissen van de regionale en territoriale rekenkamers, arresten van de Cour des comptes, van de Cour d'appel financière sinds 2023 en van de Cour de discipline budgétaire et financière tot 2022. LibreJustice neemt deze uitspraken over, elk met datum, rechtscollege en een link naar de pagina."),
            ],
        ],
        reuse: &[
            Text("overname toegestaan met vermelding van www.ccomptes.fr als bron, met datum, titel en rechtsprekende formatie van elk document, zonder inhoud of strekking te wijzigen, volgens de "),
            Link("https://www.ccomptes.fr/fr/mentions-legales", "wettelijke vermeldingen van de Cour des comptes"),
            Text("."),
        ],
    },
    dila_case_law: SourceCopy {
        title: "DILA, rechtspraakverzamelingen",
        body: &[
            &[
                Text("De Direction de l'information légale et administrative verspreidt ook verzamelingen van beslissingen. LibreJustice haalt daaruit JADE (administratieve rechtspraak, waaronder die van de Conseil d'État met zijn analyses), CONSTIT (beslissingen van de Conseil constitutionnel), CNIL (beraadslagingen van de CNIL, waaronder haar sancties) en de gerechtelijke verzamelingen CASS, INCA en CAPP."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte"),
            Text("."),
        ],
    },
    hudoc: SourceCopy {
        title: "HUDOC, Europees Hof voor de Rechten van de Mens",
        body: &[
            &[
                Text("Arresten en beslissingen van het Europees Hof voor de Rechten van de Mens, die het Hof verspreidt in zijn databank HUDOC. LibreJustice neemt de Franse en de Engelse versie over."),
            ],
        ],
        reuse: &[
            Text("het Hof staat toe dat zijn teksten met bronvermelding kosteloos worden gereproduceerd voor privégebruik, informatie en onderwijs. Voor ander gebruik is zijn schriftelijke toestemming nodig ("),
            Link("https://www.echr.coe.int/fr/copyright-and-disclaimer", "voorwaarden van het Hof"),
            Text(")."),
        ],
    },
    hudoc_esc: SourceCopy {
        title: "HUDOC, Europees Comité voor Sociale Rechten",
        body: &[
            &[
                Text("Beslissingen van het Europees Comité voor Sociale Rechten over collectieve klachten, over ontvankelijkheid, gegrondheid en onmiddellijke maatregelen, die de Raad van Europa verspreidt in zijn databank HUDOC. LibreJustice neemt de Franse en de Engelse versie over, met de afwijkende meningen."),
            ],
        ],
        reuse: &[
            Text("de Raad van Europa staat toe dat de inhoud van zijn websites met bronvermelding kosteloos wordt gereproduceerd voor privégebruik, informatie en onderwijs. Voor ander gebruik is zijn schriftelijke toestemming nodig ("),
            Link("https://www.coe.int/fr/web/portal/copyright-licensing-permissions", "voorwaarden van de Raad van Europa"),
            Text(")."),
        ],
    },
    undl: SourceCopy {
        title: "Digitale bibliotheek van de Verenigde Naties",
        body: &[
            &[
                Text("Standpunten en beslissingen van de acht VN-comités die individuele klachten behandelen, van het Mensenrechtencomité tot het Comité inzake gedwongen verdwijningen, en adviezen van de Werkgroep inzake willekeurige detentie, verspreid in de digitale bibliotheek van de Verenigde Naties. LibreJustice neemt de Franse en de Engelse versie over."),
            ],
        ],
        reuse: &[
            Text("de documenten met een VN-documentsymbool behoren tot het publieke domein ("),
            Link("https://undocs.org/ST/AI/189/Add.9/Rev.2", "administratieve instructie ST/AI/189/Add.9/Rev.2"),
            Text(")."),
        ],
    },
    icj: SourceCopy {
        title: "Internationaal Gerechtshof",
        body: &[
            &[
                Text("Arresten, adviezen en beschikkingen van het Internationaal Gerechtshof sinds 1948, met de afwijkende en afzonderlijke meningen en verklaringen van zijn rechters, gepubliceerd op de website van het Hof. LibreJustice neemt de Franse en de Engelse versie over, zonder de beschikkingen die termijnen vaststellen of verlengen."),
            ],
        ],
        reuse: &[
            Text("de informatie op de website van het Hof mag niet voor commerciële doeleinden worden gereproduceerd of gebruikt ("),
            Link("https://www.icj-cij.org/disclaimer", "gebruiksvoorwaarden"),
            Text(")."),
        ],
    },
    contribution: SourceCopy {
        title: "Beslissingen ingestuurd door gebruikers",
        body: &[
            &[
                Text("Beslissingen die geen enkele open bron verspreidt, ingestuurd via de pagina "),
                Local("/decision/contribute", "Een beslissing insturen"),
                Text(". Elke beslissing wordt geanonimiseerd en nagelezen voordat ze wordt gepubliceerd."),
            ],
        ],
        reuse: &[],
    },
    dila: SourceCopy {
        title: "DILA, juridische databanken van de Franse Staat",
        body: &[
            &[
                Text("De Direction de l'information légale et administrative verspreidt de databanken van het Franse recht als open data. LibreJustice haalt daaruit LEGI (geconsolideerde wetboeken en wetten, met versies per artikel: elk artikel is te lezen in de geldende versie of op een datum in het verleden), het JORF (Journal officiel, waaronder de verdragen die bij decreet zijn bekendgemaakt), KALI (nationale collectieve arbeidsovereenkomsten) en CIRCULAIRES (omzendbrieven en instructies van de ministeries)."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte"),
            Text("."),
        ],
    },
    eur_lex: SourceCopy {
        title: "EUR-Lex, Unierecht en Hof van Justitie",
        body: &[
            &[
                Text("Het Publicatiebureau van de Europese Unie verspreidt het Unierecht en de rechtspraak van de rechtscolleges van de Unie. LibreJustice haalt daaruit de verordeningen en richtlijnen en, voor de geconsolideerde handelingen, hun opeenvolgende versies: elk artikel is te lezen op de gevraagde datum. Ook de arresten, beschikkingen en conclusies van de advocaten-generaal van het Hof van Justitie van de Europese Unie worden overgenomen, in de procestaal, in het Frans en in het Engels."),
            ],
        ],
        reuse: &[
            Text("vrij hergebruik, ook commercieel, volgens de "),
            Link("https://eur-lex.europa.eu/content/legal-notice/legal-notice.html", "juridische mededeling van EUR-Lex"),
            Text(". De geconsolideerde teksten vallen onder de licentie CC BY 4.0."),
        ],
    },
    service_public: SourceCopy {
        title: "Service-Public, praktische fiches",
        body: &[
            &[
                Text("LibreJustice neemt de fiches « Vos droits » over van Service-Public, de website van de Franse overheid."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte 2.0"),
            Text(", met vermelding van de bron en de datum van de laatste bijwerking."),
        ],
    },
    ctn: SourceCopy {
        title: "Code du travail numérique, antwoorden en fiches",
        body: &[
            &[
                Text("LibreJustice neemt de antwoorden en fiches over van de Code du travail numérique, de website van het Franse ministerie van Arbeid."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte 2.0"),
            Text(", met vermelding van de bron en de datum van de laatste bijwerking."),
        ],
    },
    fedlex: SourceCopy {
        title: "Fedlex, Zwitsers federaal recht",
        body: &[
            &[
                Text("Fedlex is het publicatieplatform van het federale recht, beheerd door de Bondskanselarij. LibreJustice neemt er de geldende akten van de Systematische Rechtsverzameling over, in het Frans, met hun opeenvolgende versies, en de akten van de Officiële Verzameling die ze hebben gepubliceerd of gewijzigd."),
            ],
        ],
        reuse: &[
            Text("Wetten en andere officiële akten worden niet beschermd door het Zwitserse auteursrecht (art. 5 LDA)."),
        ],
    },
    swiss_cantons: SourceCopy {
        title: "Zwitserse kantonnale wetgeving",
        body: &[
            &[
                Text("LibreJustice neemt de geldende akten van de Zwitserse kantons over met hun versies: die van negentien kantons uit LexWork, die van Vaud uit BLV en die van Genève, Zürich, Ticino, Neuchâtel, Schwyz en Jura uit de kopieën van LexFind."),
            ],
        ],
        reuse: &[
            Text("Officiële akten worden niet beschermd door het Zwitserse auteursrecht (art. 5 LDA)."),
        ],
    },
    justel: SourceCopy {
        title: "Justel en Belgisch Staatsblad, Belgisch recht",
        body: &[
            &[
                Text("Justel, de wetgevingsdatabank van de FOD Justitie, en het Belgisch Staatsblad publiceren het recht van de federale overheid, de gewesten en de gemeenschappen. LibreJustice neemt er de federale, Brusselse en gemeenschapsakten over, met hun versies en hun bekendmaking in het Staatsblad."),
            ],
        ],
        reuse: &[
            Text("Officiële akten van de overheid geven geen aanleiding tot auteursrecht (art. XI.172, § 2, van het Wetboek van economisch recht)."),
        ],
    },
    vlaamse_codex: SourceCopy {
        title: "Vlaamse Codex, Vlaams recht",
        body: &[
            &[
                Text("LibreJustice neemt de akten van het Vlaamse Gewest en de Vlaamse Gemeenschap over die de Vlaamse Codex publiceert."),
            ],
        ],
        reuse: &[
            Text("Modellicentie Gratis Hergebruik v1.0 van de Vlaamse overheid, met bronvermelding."),
        ],
    },
    gallilex_dglex: SourceCopy {
        title: "Gallilex en DGLex, Franse en Duitstalige Gemeenschap",
        body: &[
            &[
                Text("LibreJustice neemt de akten van de Franse Gemeenschap die Justel niet bevat over uit "),
                Link("https://gallilex.cfwb.be/", "Gallilex"),
                Text(", en de Duitse tekst van die van de Duitstalige Gemeenschap uit "),
                Link("https://ostbelgienlive.be/", "DGLex"),
                Text("."),
            ],
        ],
        reuse: &[
            Text("Officiële akten van de overheid geven geen aanleiding tot auteursrecht (art. XI.172, § 2, van het Wetboek van economisch recht)."),
        ],
    },
    legilux: SourceCopy {
        title: "Legilux, Luxemburgs recht",
        body: &[
            &[
                Text("Legilux is het officiële portaal van het Luxemburgse recht. LibreJustice neemt er de geldende akten over, die welke alleen het Mémorial publiceert en de arresten van het Grondwettelijk Hof."),
            ],
        ],
        reuse: &[
            Link("https://creativecommons.org/licenses/by/4.0/deed.fr", "CC BY 4.0"),
            Text("."),
        ],
    },
    wetten_overheid: SourceCopy {
        title: "wetten.overheid.nl, Nederlands recht",
        body: &[
            &[
                Text("wetten.overheid.nl publiceert het geconsolideerde Nederlandse recht, het Basiswettenbestand. LibreJustice neemt er de regelingen uit over."),
            ],
        ],
        reuse: &[
            Link("https://creativecommons.org/publicdomain/zero/1.0/deed.fr", "CC0 1.0"),
            Text("."),
        ],
    },
    justice_laws: SourceCopy {
        title: "Justice Laws, Canadees federaal recht",
        body: &[
            &[
                Text("De Justice Laws Website van het Canadese ministerie van Justitie publiceert de geconsolideerde federale wetten en reglementen. LibreJustice neemt elke wet en elk reglement over, in het Frans en in het Engels, met hun eerdere versies."),
            ],
        ],
        reuse: &[
            Text("Open Government Licence (Canada). Het Décret sur la reproduction de la législation fédérale et des décisions des tribunaux de constitution fédérale (TR/97-5) staat toe de federale wetten en reglementen kosteloos en zonder toestemming te reproduceren, op voorwaarde dat de reproductie juist is en niet als officiële versie wordt voorgesteld."),
        ],
    },
    canada_treaties: SourceCopy {
        title: "Verdragen van Canada",
        body: &[
            &[
                Text("Global Affairs Canada publiceert de bilaterale en multilaterale verdragen van Canada. LibreJustice neemt er de Franse tekst van over."),
            ],
        ],
        reuse: &[],
    },
    canadian_provinces: SourceCopy {
        title: "Wetten van de Canadese provincies en territoria",
        body: &[
            &[
                Text("LibreJustice neemt de wetten en reglementen over van "),
                Link("https://www.ontario.ca/lois", "Ontario"),
                Text(", "),
                Link("https://www.bclaws.gov.bc.ca/", "Brits-Columbia"),
                Text(", "),
                Link("https://kings-printer.alberta.ca/", "Alberta"),
                Text(", "),
                Link("https://lois.gnb.ca/", "New Brunswick"),
                Text(" en "),
                Link("https://laws.yukon.ca/", "Yukon"),
                Text(", in het Frans waar een versie bestaat."),
            ],
        ],
        reuse: &[
            Text("Vrije reproductie volgens de voorwaarden van elke provincie; King's Printer Licence voor Brits-Columbia."),
        ],
    },
    algeria_journal: SourceCopy {
        title: "Staatsblad van de Republiek Algerije",
        body: &[
            &[
                Text("Het Secretariaat-generaal van de Regering publiceert het staatsblad in het Frans en in het Arabisch, de authentieke versie. LibreJustice neemt de nummers sinds 1962 in beide versies over, opgesplitst in akten."),
            ],
        ],
        reuse: &[],
    },
    benin_laws: SourceCopy {
        title: "Nationale Assemblee en Secretariaat-generaal van de Regering, Beninees recht",
        body: &[
            &[
                Text("LibreJustice neemt de wetten van Benin over die het "),
                Link("https://documentation-anbenin.org/", "documentatiecentrum van de Nationale Assemblee"),
                Text(" publiceert en de wetten en ordonnanties die het "),
                Link("https://sgg.gouv.bj/", "Secretariaat-generaal van de Regering"),
                Text(" publiceert."),
            ],
        ],
        reuse: &[],
    },
    cnlegis: SourceCopy {
        title: "CNLEGIS, Malagassisch recht",
        body: &[
            &[
                Text("Het CNLEGIS publiceert de wetgevende en reglementaire teksten van Madagaskar. LibreJustice neemt er de wetten, ordonnanties, decreten en besluiten over, in het Frans."),
            ],
        ],
        reuse: &[],
    },
    adala: SourceCopy {
        title: "Adala, Marokkaans recht",
        body: &[
            &[
                Text("Adala, het juridische portaal van het Marokkaanse ministerie van Justitie, publiceert de wetgevende en reglementaire teksten. LibreJustice neemt er de teksten over in het Frans, met hun Arabische versie waar die bestaat."),
            ],
        ],
        reuse: &[],
    },
    morocco_bulletin: SourceCopy {
        title: "Staatsblad van het Koninkrijk Marokko",
        body: &[
            &[
                Text("Het Secretariaat-generaal van de Regering publiceert het Bulletin officiel in het Arabisch en in zijn officiële Franse vertaling. LibreJustice neemt de Franse uitgave sinds 1949 over, opgesplitst in akten."),
            ],
        ],
        reuse: &[],
    },
    senegallii: SourceCopy {
        title: "SenegalLII, Senegalees recht",
        body: &[
            &[
                Text("SenegalLII publiceert de wetgeving van Senegal. LibreJustice neemt er de teksten over."),
            ],
        ],
        reuse: &[],
    },
    togo_journal: SourceCopy {
        title: "Staatsblad van de Republiek Togo",
        body: &[
            &[
                Text("De website van het staatsblad van Togo publiceert zijn nummers met hun tekst en hun inhoudstafel. LibreJustice neemt de nummers over, opgesplitst in akten."),
            ],
        ],
        reuse: &[],
    },
    tunisia_codes: SourceCopy {
        title: "Ministerie van Justitie, Tunesische wetboeken",
        body: &[
            &[
                Text("Het Tunesische ministerie van Justitie publiceert de geldende wetboeken. LibreJustice neemt er acht wetboeken uit over, in het Frans en in het Arabisch."),
            ],
        ],
        reuse: &[],
    },
    tunisia_journal: SourceCopy {
        title: "Staatsblad van de Republiek Tunesië",
        body: &[
            &[
                Text("jort.tn publiceert het staatsblad van de Republiek Tunesië sinds 1957 in Franse vertaling en in het Arabisch, de authentieke versie. LibreJustice neemt de Franse uitgave over, en de Arabische uitgave van de nummers die jort.tn niet in het Frans publiceert, opgesplitst in akten."),
            ],
        ],
        reuse: &[],
    },
    curia: SourceCopy {
        title: "Curia, website van het Hof van Justitie van de Europese Unie",
        body: &[
            &[
                Text("Het Hof van Justitie van de Europese Unie publiceert de volledige tekst van zijn beslissingen op zijn website. LibreJustice neemt er de beslissingen over die EUR-Lex niet verspreidt en die waarvan EUR-Lex alleen de samenvatting geeft, in dezelfde talen."),
            ],
        ],
        reuse: &[
            Text("reproductie toegestaan met bronvermelding, volgens de "),
            Link("https://curia.europa.eu/site/jcms/d2_5167/fr/copyright", "auteursrechtpagina van het Hof"),
            Text("."),
        ],
    },
    comeu: SourceCopy {
        title: "Europese Commissie, mededingingszaken",
        body: &[
            &[
                Text("De Europese Commissie publiceert haar beslissingen over kartels en misbruik van machtspositie, concentraties, staatssteun, digitale markten en buitenlandse subsidies. LibreJustice neemt elke gepubliceerde beslissing over met haar document, in de oorspronkelijke taal, in het Frans en in het Engels."),
            ],
        ],
        reuse: &[
            Link("https://creativecommons.org/licenses/by/4.0/deed.fr", "CC BY 4.0"),
            Text(", volgens de "),
            Link("https://commission.europa.eu/legal-notice_fr", "juridische mededeling van de Commissie"),
            Text("."),
        ],
    },
    juricaf: SourceCopy {
        title: "JuriCAF, Association des hautes juridictions de cassation francophones",
        body: &[
            &[
                Text("JuriCAF is de rechtspraakdatabank van de AHJUCAF, gevoed door de aangesloten hooggerechtshoven. LibreJustice neemt er de beslissingen over die geen enkele officiële bron online verspreidt: hooggerechtshoven van een dertigtal landen en regionale Afrikaanse rechtscolleges (OHADA, UEMOA, CEMAC, CEDEAO, Afrikaans Hof voor de Rechten van de Mens en de Volkeren)."),
            ],
            &[
                Text("De arresten van het Hooggerechtshof van Madagaskar en de Marokkaanse beslissingen in het Arabisch, gepubliceerd door jurisprudence.ma, komen uit de kopieën die het Internet Archive bewaart."),
            ],
        ],
        reuse: &[
            Link("https://opendatacommons.org/licenses/odbl/1-0/", "ODbL 1.0"),
            Text(", volgens de "),
            Link("https://juricaf.org/static/donneespersonnelles", "juridische informatie van JuriCAF"),
            Text("."),
        ],
    },
    entscheidsuche: SourceCopy {
        title: "entscheidsuche.ch, Zwitserse rechtspraak",
        body: &[
            &[
                Text("entscheidsuche.ch is een Zwitserse vereniging van openbaar nut die elke dag de beslissingen verzamelt die de federale en kantonnale rechtbanken publiceren. LibreJustice haalt daaruit de beslissingen van de rechtbanken en de administratieve overheden, in het Frans, het Duits en het Italiaans: Tribunal fédéral, Tribunal administratif fédéral, Tribunal pénal fédéral, de kantonnale rechtbanken en de federale en kantonnale overheden."),
            ],
        ],
        reuse: &[
            Text("Rechterlijke beslissingen worden niet beschermd door het Zwitserse auteursrecht (art. 5 LDA); entscheidsuche.ch verspreidt ze zonder licentie."),
        ],
    },
    opencaselaw: SourceCopy {
        title: "OpenCaseLaw, rechtspraak van Obwalden (Zwitserland)",
        body: &[
            &[
                Text("OpenCaseLaw publiceert de beslissingen van Zwitserse rechtbanken en overheden als open data op Hugging Face. LibreJustice haalt daaruit de beslissingen van het kanton Obwalden, in het Duits, afkomstig uit zijn officiële verzamelingen: Obergericht, Verwaltungsgericht, Regierungsrat, departementen en commissies van het kanton. De gegevens worden wekelijks bijgewerkt."),
            ],
        ],
        reuse: &[
            Link("https://creativecommons.org/publicdomain/zero/1.0/deed.fr", "CC0 1.0"),
            Text(", volgens de "),
            Link("https://huggingface.co/datasets/voilaj/swiss-caselaw", "beschrijving van de dataset"),
            Text("."),
        ],
    },
    legimonaco: SourceCopy {
        title: "Légimonaco, Monegaskische rechtspraak",
        body: &[
            &[
                Text("Légimonaco is de officiële website van de Monegaskische wetgeving en rechtspraak. LibreJustice neemt er de rechterlijke beslissingen over, die geanonimiseerd worden gepubliceerd: Tribunal suprême, Cour de révision, Cour d'appel, Tribunal de première instance, Tribunal du travail en andere rechtscolleges van het Vorstendom."),
            ],
        ],
        reuse: &[],
    },
    juportal: SourceCopy {
        title: "Juportal, Belgische rechtspraak",
        body: &[
            &[
                Text("Juportal is de openbare databank van de Belgische rechtspraak, beheerd door de FOD Justitie. LibreJustice neemt er de beslissingen over die in het Frans en in het Nederlands zijn gewezen: Hof van Cassatie, Grondwettelijk Hof, Raad van State, hoven van beroep, arbeidshoven en rechtbanken."),
            ],
        ],
        reuse: &[
            Text("Officiële akten van de overheid geven geen aanleiding tot auteursrecht (art. XI.172, § 2, van het Wetboek van economisch recht)."),
        ],
    },
    rechtspraak: SourceCopy {
        title: "Rechtspraak.nl, Nederlandse rechtspraak",
        body: &[
            &[
                Text("Rechtspraak.nl is de website van de Nederlandse rechterlijke macht, die de gepseudonimiseerde uitspraken van de gerechten als open data publiceert. LibreJustice neemt er de uitspraken over van de Hoge Raad, de Raad van State, de Centrale Raad van Beroep, het College van Beroep voor het bedrijfsleven, de gerechtshoven en de rechtbanken."),
            ],
        ],
        reuse: &[
            Text("Op rechterlijke uitspraken rust geen auteursrecht (art. 11 Auteurswet). De dataset is gepubliceerd onder de Public Domain Mark 1.0."),
        ],
    },
    cce: SourceCopy {
        title: "RvV, Raad voor Vreemdelingenbetwistingen (België)",
        body: &[
            &[
                Text("De Raad voor Vreemdelingenbetwistingen is het Belgische administratieve rechtscollege voor het verblijf van vreemdelingen en voor asiel. Hij publiceert zijn arresten geanonimiseerd op zijn website. LibreJustice neemt er de arresten in het Frans, het Nederlands en het Duits over en haalt de tekst uit de gepubliceerde PDF."),
            ],
        ],
        reuse: &[
            Text("Officiële akten van de overheid geven geen aanleiding tot auteursrecht (art. XI.172, § 2, van het Wetboek van economisch recht)."),
        ],
    },
    raadvst_consetat: SourceCopy {
        title: "Raad van State (België)",
        body: &[
            &[
                Text("De Raad van State is het hoogste administratieve rechtscollege van België. Hij publiceert zijn arresten op zijn website, in het Frans, het Nederlands en het Duits, met hun vertalingen. LibreJustice neemt er de arresten over en haalt de tekst uit de gepubliceerde PDF."),
            ],
        ],
        reuse: &[
            Text("Officiële akten van de overheid geven geen aanleiding tot auteursrecht (art. XI.172, § 2, van het Wetboek van economisch recht)."),
        ],
    },
    justice_lu: SourceCopy {
        title: "data.public.lu, Luxemburgse rechtspraak",
        body: &[
            &[
                Text("De Administration judiciaire van het Groothertogdom Luxemburg publiceert elke week de gepseudonimiseerde beslissingen van de rechtscolleges van de rechterlijke orde op data.public.lu, het Luxemburgse portaal voor open data. LibreJustice neemt er de beslissingen over van de Cour de cassation, de Cour d'appel, de arrondissementsrechtbanken van Luxemburg en Diekirch, de vredegerechten en de Conseil supérieur de la sécurité sociale."),
            ],
        ],
        reuse: &[
            Link("https://creativecommons.org/licenses/by-nd/4.0/deed.fr", "CC BY-ND 4.0"),
            Text(", volgens de beschrijving van elke dataset, bijvoorbeeld die van de "),
            Link("https://data.public.lu/fr/datasets/cour-de-cassation-1/", "Cour de cassation"),
            Text("."),
        ],
    },
    canadian_court_sites: SourceCopy {
        title: "Websites van Canadese rechtscolleges",
        body: &[
            &[
                Text("Het "),
                Link("https://decisions.scc-csc.ca/scc-csc/scc-csc/fr/nav_date.do", "Hooggerechtshof van Canada"),
                Text(", het "),
                Link("https://decisions.fca-caf.gc.ca/fca-caf/decisions/fr/nav_date.do", "Federaal Hof van Beroep"),
                Text(", het "),
                Link("https://decisions.fct-cf.gc.ca/fc-cf/decisions/fr/nav_date.do", "Federaal Hof"),
                Text(", het "),
                Link("https://decision.tcc-cci.gc.ca/tcc-cci/decisions/fr/nav_date.do", "Belastinghof van Canada"),
                Text(" en het "),
                Link("https://decisions.cmac-cacm.ca/cmac-cacm/cmac-cacm/fr/nav_date.do", "Hof van Beroep voor de krijgsraad van Canada"),
                Text(" publiceren hun beslissingen op hun website, in het Frans en in het Engels, het "),
                Link("https://coadecisions.ontariocourts.ca/coa/coa/en/nav_date.do", "Court of Appeal for Ontario"),
                Text(" in het Engels. LibreJustice neemt er de recente beslissingen over."),
            ],
        ],
        reuse: &[
            Text("Het Décret sur la reproduction de la législation fédérale et des décisions des tribunaux de constitution fédérale (TR/97-5) staat toe de beslissingen van de federale rechtscolleges kosteloos en zonder toestemming te reproduceren, op voorwaarde dat de reproductie juist is en niet als officiële versie wordt voorgesteld."),
        ],
    },
    a2aj: SourceCopy {
        title: "A2AJ, Canadese rechtspraak",
        body: &[
            &[
                Text("Het project A2AJ (Access to Algorithmic Justice) van York University en Toronto Metropolitan University publiceert de beslissingen van Canadese rechtscolleges, verzameld op hun websites, als open data op Hugging Face. LibreJustice neemt daaruit, in het Frans en in het Engels, de beslissingen over van het Hooggerechtshof van Canada, het Federaal Hof van Beroep, het Federaal Hof, het Belastinghof van Canada, het Hof van Beroep voor de krijgsraad van Canada en federale administratieve rechtscolleges, waaronder het Tribunal de la sécurité sociale, de Commission de l'immigration et du statut de réfugié en het Tribunal canadien du commerce extérieur. Daarnaast neemt het, in het Engels, de beslissingen over van het Court of Appeal for Ontario en achttien administratieve rechtscolleges van Ontario, waaronder het Landlord and Tenant Board en het Human Rights Tribunal, het Court of Appeal en het Supreme Court van British Columbia, het Court of Appeal van Yukon, de vijf rechtscolleges van Nova Scotia en het Court of Appeal van Newfoundland en Labrador, en de door het Refugee Law Lab gepubliceerde beslissingen van de Refugee Protection Division. De gegevens worden wekelijks bijgewerkt."),
            ],
        ],
        reuse: &[
            Text("Het Décret sur la reproduction de la législation fédérale et des décisions des tribunaux de constitution fédérale (TR/97-5) staat toe ze kosteloos en zonder toestemming te reproduceren, op voorwaarde dat de reproductie juist is en niet als officiële versie wordt voorgesteld. De rechtscolleges van Nova Scotia geven aan dat het auteursrecht niet van toepassing is op hun gepubliceerde beslissingen, en die van Newfoundland en Labrador staan de vrije reproductie ervan toe. Het werk van A2AJ valt onder de MIT-licentie, volgens de "),
            Link("https://huggingface.co/datasets/a2aj/canadian-case-law", "beschrijving van de dataset"),
            Text("."),
        ],
    },
    algeria_courts: SourceCopy {
        title: "Cour constitutionnelle (Algerije)",
        body: &[
            &[
                Text("De Cour constitutionnelle van Algerije publiceert op haar website haar beslissingen en adviezen sinds 2021, en die van de Conseil constitutionnel, haar voorganger, sinds 1989. LibreJustice neemt de in het Frans gepubliceerde beslissingen en adviezen over."),
            ],
        ],
        reuse: &[],
    },
    benin_courts: SourceCopy {
        title: "Cour constitutionnelle (Benin)",
        body: &[
            &[
                Text("De Cour constitutionnelle van Benin publiceert haar beslissingen op haar website. LibreJustice neemt ze over in het Frans."),
            ],
        ],
        reuse: &[],
    },
    cote_divoire_courts: SourceCopy {
        title: "Rechtscolleges van Ivoorkust",
        body: &[
            &[
                Text("De "),
                Link("https://www.conseil-constitutionnel.ci/decisions", "Conseil constitutionnel"),
                Text(" en de "),
                Link("https://eservices.courdecassation.ci/search/stoppages?matter=civ_com", "Cour de cassation"),
                Text(" van Ivoorkust publiceren hun beslissingen op hun website. Het "),
                Link("https://www.cndj.ci/jurisprudences", "Centre national de documentation juridique"),
                Text(" stelt verzamelingen vrij beschikbaar van beslissingen die van 2017 tot 2019 in Abidjan zijn gewezen door de cour d'appel en de tribunal de commerce. LibreJustice neemt deze beslissingen over in het Frans."),
            ],
        ],
        reuse: &[],
    },
    djibouti_courts: SourceCopy {
        title: "Conseil constitutionnel (Djibouti)",
        body: &[
            &[
                Text("De Conseil constitutionnel van Djibouti publiceert zijn beslissingen op zijn website. LibreJustice neemt ze over in het Frans."),
            ],
        ],
        reuse: &[],
    },
    madagascar_courts: SourceCopy {
        title: "Rechtscolleges van Madagaskar",
        body: &[
            &[
                Text("De "),
                Link("https://www.hcc.gov.mg/", "Haute Cour constitutionnelle"),
                Text(" en de "),
                Link("https://jurisprudence.justice.gov.mg/", "Cour de cassation"),
                Text(" van Madagaskar publiceren hun beslissingen op hun website. LibreJustice neemt ze over in het Frans."),
            ],
        ],
        reuse: &[],
    },
    morocco_courts: SourceCopy {
        title: "Cour constitutionnelle (Marokko)",
        body: &[
            &[
                Text("De Cour constitutionnelle van Marokko publiceert op haar website haar beslissingen sinds 2017, die van de Conseil constitutionnel van 1994 tot 2017 en die van de constitutionele kamer van de Cour suprême van 1963 tot 1994. LibreJustice neemt ze over in het Arabisch."),
            ],
        ],
        reuse: &[],
    },
    tunisia_courts: SourceCopy {
        title: "Cour de cassation (Tunesië)",
        body: &[
            &[
                Text("De Cour de cassation van Tunesië publiceert op haar website haar arresten sinds 1991. LibreJustice neemt ze over in het Arabisch."),
            ],
        ],
        reuse: &[],
    },
    ccja: SourceCopy {
        title: "OHADA, Gemeenschappelijk Hof van Justitie en Arbitrage",
        body: &[
            &[
                Text("De OHADA publiceert de beslissingen van haar Gemeenschappelijk Hof van Justitie en Arbitrage in haar digitale bibliotheek. LibreJustice neemt ze over in het Frans."),
            ],
        ],
        reuse: &[],
    },
    african_court: SourceCopy {
        title: "Afrikaans Hof voor de Rechten van de Mens en de Volkeren",
        body: &[
            &[
                Text("Het Afrikaans Hof voor de Rechten van de Mens en de Volkeren publiceert zijn arresten en adviezen op zijn website. LibreJustice neemt ze over in het Frans."),
            ],
        ],
        reuse: &[],
    },
    djibouti_journal: SourceCopy {
        title: "Staatsblad van de Republiek Djibouti",
        body: &[
            &[
                Text("Het "),
                Link("https://www.journalofficiel.dj/", "Staatsblad van de Republiek Djibouti"),
                Text(" publiceert zijn nummers sinds 1900 online. LibreJustice neemt elke tekst over en rekent de beslissingen van de Conseil constitutionnel tot de rechtspraak."),
            ],
        ],
        reuse: &[],
    },
    legalis: SourceCopy {
        title: "Legalis, digitaal recht",
        body: &[
            &[
                Text("Legalis publiceert sinds 1995 rechterlijke beslissingen over digitaal recht, die het zelf pseudonimiseert. LibreJustice neemt de beslissingen over."),
            ],
        ],
        reuse: &[],
    },
    gallica: SourceCopy {
        title: "Gallica, Recueil des arrêts du Conseil d'État",
        body: &[
            &[
                Text("Gallica, de digitale bibliotheek van de Bibliothèque nationale de France, verspreidt de banden van het Recueil des arrêts du Conseil d'État, het zogeheten Recueil Lebon, van 1821 tot 1954. LibreJustice deelt de op de pagina's herkende tekst op in beslissingen van de Conseil d'État en het Tribunal des conflits, met hun nummer, datum, kamer en pagina in het Recueil."),
            ],
        ],
        reuse: &[
            Text("bronvermelding « Source gallica.bnf.fr / BnF » ("),
            Link("https://gallica.bnf.fr/edit/und/conditions-dutilisation-des-contenus-de-gallica", "gebruiksvoorwaarden van Gallica"),
            Text(")."),
        ],
    },
    rgd: SourceCopy {
        title: "Revue générale du droit",
        body: &[
            &[
                Text("De Revue générale du droit publiceert online beslissingen van de Conseil d'État en het Tribunal des conflits, van de negentiende eeuw tot vandaag."),
            ],
        ],
        reuse: &[],
    },
    bofip: SourceCopy {
        title: "BOFiP-Impôts, standpunten van de belastingadministratie",
        body: &[
            &[
                Text("Het Bulletin officiel des finances publiques bevat de standpunten van de DGFiP, de Franse belastingadministratie, die tegenstelbaar zijn aan de administratie. LibreJustice neemt de geldende publicaties over, die het ministerie van Economie als open data verspreidt."),
            ],
        ],
        reuse: &[
            Link("https://data.economie.gouv.fr/explore/dataset/bofip-vigueur/information/", "Licence Ouverte 2.0"),
            Text("."),
        ],
    },
    boss: SourceCopy {
        title: "BOSS, standpunten van de administratie over sociale bijdragen",
        body: &[
            &[
                Text("Het Bulletin officiel de la sécurité sociale bevat de standpunten van de administratie over de sociale bijdragen en heffingen, die tegenstelbaar zijn aan de administratie. LibreJustice neemt er elke rubriek paragraaf per paragraaf over, met de vroegere versies die de website bewaart: elke paragraaf is te lezen in de geldende versie of op een datum in het verleden."),
            ],
        ],
        reuse: &[
            Link("https://opendatacommons.org/licenses/odbl/1-0/", "ODbL 1.0"),
            Text(", volgens de "),
            Link("https://boss.gouv.fr/portail/accueil/mentions-legales.html", "juridische informatie van het BOSS"),
            Text("."),
        ],
    },
    bulletins: SourceCopy {
        title: "Officiële bulletins van de Franse ministeries",
        body: &[
            &[
                Text("De ministeries publiceren hun omzendbrieven, instructies en nota's op de websites die worden aangewezen door "),
                Local("/norm/fr/code-des-relations-entre-le-public-et-l-administration/d312-11", "artikel D. 312-11 van de code des relations entre le public et l'administration"),
                Text(". LibreJustice neemt de officiële bulletins over van de ministeries van Ecologie, Justitie, Defensie, Landbouw, Volksgezondheid en Arbeid, Cultuur, Buitenlandse Zaken, Onderwijs, Hoger Onderwijs, Sport, Binnenlandse Zaken en Economie, alsook de omzendbrieven van het openbaar ambt."),
            ],
        ],
        reuse: &[
            Text("vrij herbruikbare overheidsinformatie ("),
            Local("/norm/fr/code-des-relations-entre-le-public-et-l-administration/l321-1", "artikel L. 321-1 van de code des relations entre le public et l'administration"),
            Text(")."),
        ],
    },
    acpr: SourceCopy {
        title: "ACPR, officieel register",
        body: &[
            &[
                Text("De Autorité de contrôle prudentiel et de résolution publiceert haar handelingen in haar officiële register. LibreJustice neemt al die handelingen over. De instructies, aanbevelingen, standpunten, toelichtingen en richtsnoeren worden ook bij de regelgeving opgenomen."),
            ],
        ],
        reuse: &[
            Text("vrij herbruikbare overheidsinformatie ("),
            Local("/norm/fr/code-des-relations-entre-le-public-et-l-administration/l321-1", "artikel L. 321-1 van de code des relations entre le public et l'administration"),
            Text(")."),
        ],
    },
    cnil: SourceCopy {
        title: "CNIL, website cnil.fr",
        body: &[
            &[
                Text("De Commission nationale de l'informatique et des libertés publiceert op haar website haar praktische fiches, handleidingen, vragen en antwoorden, de antwoorden van CNIL Direct, modelbrieven en nieuwsberichten. LibreJustice neemt al die pagina's over. De fiches, handleidingen en antwoorden worden ook bij de regelgeving opgenomen, naast de besluiten van de CNIL."),
            ],
        ],
        reuse: &[
            Link("https://creativecommons.org/licenses/by-nd/4.0/deed.nl", "CC BY-ND 4.0"),
            Text(", volgens de "),
            Link("https://www.cnil.fr/fr/mentions-legales", "juridische vermeldingen van de CNIL"),
            Text("; elke overgenomen pagina vermeldt haar adres en de dag waarop ze werd gelezen."),
        ],
    },
    jafbase: SourceCopy {
        title: "JaFBase, internationaal privaatrecht in familiezaken",
        body: &[
            &[
                Text("Een databank die Cyril Roth, magistraat, sinds 2008 belangeloos bijhoudt, een van de weinige die het buitenlandse familierecht toegankelijk maken. Met toestemming van de auteur neemt LibreJustice er de buitenlandse wetboeken over (familie, staat van de personen, burgerlijk wetboek), per artikel opgesplitst en gekoppeld aan de beslissingen die ze aanhalen. JaFBase bundelt niet alleen teksten: het is ook een methode, een "),
                Link("http://jafbase.fr/instruments", "mindmap"),
                Text(" om de toepasselijke verwijzingsregel te bepalen. Die teksten zijn niet exhaustief en niet gegarandeerd actueel."),
            ],
        ],
        reuse: &[
            Text("overgenomen met toestemming van de auteur."),
        ],
    },
    hal: SourceCopy {
        title: "HAL, open archief",
        body: &[
            &[
                Text("LibreJustice koppelt de annotaties, kronieken en proefschriften in HAL aan de beslissingen die ze bespreken. De documenten blijven op HAL of bij hun uitgever en LibreJustice neemt alleen de link over."),
            ],
        ],
        reuse: &[
            Text("die van de auteur of de uitgever van elk document."),
        ],
    },
    cairn: SourceCopy {
        title: "Cairn",
        body: &[
            &[
                Text("De annotaties in Le Droit Ouvrier en de Revue critique de droit international privé worden gekoppeld aan de beslissingen die ze bespreken. De artikelen blijven op Cairn, sommige alleen voor abonnees, en LibreJustice neemt alleen de link over."),
            ],
        ],
        reuse: &[
            Text("metadata die vrij mogen worden geoogst; voor de artikelen gelden die van Cairn en van elk tijdschrift."),
        ],
    },
    hypotheses: SourceCopy {
        title: "Hypothèses, onderzoeksblogs",
        body: &[
            &[
                Text("De bijdragen van de blogs "),
                Link("https://dsf.hypotheses.org/", "Droit du travail et de la protection sociale"),
                Text(" en "),
                Link("https://m2dsplille.hypotheses.org/", "Droit de la protection sociale"),
                Text(", van de Université de Lille, worden op dezelfde manier gekoppeld."),
            ],
        ],
        reuse: &[
            Text("metadata onder licentie CC0; voor de bijdragen gelden die van elke blog."),
        ],
    },
    ajdc: SourceCopy {
        title: "Actualité juridique du dommage corporel",
        body: &[
            &[
                Text("De commentaren in dit tijdschrift van de Université Lumière Lyon 2 worden gekoppeld aan de beslissingen die ze bespreken."),
            ],
        ],
        reuse: &[
            Text("licentie CC BY."),
        ],
    },
    boamp: SourceCopy {
        title: "BOAMP",
        body: &[
            &[
                Text("Aankondigingen van lopende overheidsopdrachten en aankondigingen van gegunde opdrachten uit het Bulletin officiel des annonces des marchés publics."),
            ],
        ],
        reuse: &[
            Link("https://www.data.gouv.fr/fr/datasets/boamp/", "Licence Ouverte"),
            Text("."),
        ],
    },
    ted: SourceCopy {
        title: "TED",
        body: &[
            &[
                Text("De Franse aankondigingen van TED, het supplement bij het Publicatieblad van de Europese Unie."),
            ],
        ],
        reuse: &[
            Text("vrij herbruikbaar, ook voor commerciële doeleinden ("),
            Link("https://ted.europa.eu/fr/legal-notice", "voorwaarden van TED"),
            Text(")."),
        ],
    },
    decp: SourceCopy {
        title: "Données essentielles de la commande publique (DECP)",
        body: &[
            &[
                Text("Deze kerngegevens van de Franse overheidsopdrachten vermelden de opdrachtnemer van de gesloten opdrachten."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte 2.0"),
            Text("."),
        ],
    },
    buyer_platforms: SourceCopy {
        title: "Platformen van de aanbestedende overheden",
        body: &[
            &[
                Text("LibreJustice volgt ook de elektronische platformen van de aanbestedende overheden, waarop veel opdrachten volgens de procédure adaptée (een Franse vereenvoudigde procedure) verschijnen die niet in het BOAMP staan. Elke opdracht verwijst naar het dossier op het platform van de aanbestedende overheid."),
            ],
        ],
        reuse: &[],
    },
    sirene: SourceCopy {
        title: "SIRENE, Insee",
        body: &[
            &[
                Text("Het register van de ondernemingen en hun vestigingen, bijgehouden door het Insee, het Franse statistiekinstituut. LibreJustice neemt er de juridische eenheden over die mogen worden verspreid, zowel vennootschappen als eenmanszaken, en maakt er zijn entiteitsfiches van."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte 2.0"),
            Text("."),
        ],
    },
    rna: SourceCopy {
        title: "Répertoire national des associations (RNA)",
        body: &[
            &[
                Text("Dit register, bijgehouden door het Franse ministerie van Binnenlandse Zaken, vermeldt de geregistreerde verenigingen. LibreJustice maakt er een fiche per vereniging van."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte"),
            Text("."),
        ],
    },
    lawyers: SourceCopy {
        title: "Advocatengids, Conseil national des barreaux",
        body: &[
            &[
                Text("De nationale gids die de Conseil national des barreaux publiceert, vermeldt de advocaten die bij de Franse balies zijn ingeschreven. LibreJustice leest hem elke week opnieuw en maakt er een fiche per advocaat van."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte 2.0"),
            Text("."),
        ],
    },
    company_search: SourceCopy {
        title: "API Recherche d'entreprises",
        body: &[
            &[
                Text("De openbare dienst die de Annuaire des entreprises voedt. De fiche van een onderneming haalt daar de actuele identificatiegegevens, de bestuurders en de financiële gegevens op."),
            ],
        ],
        reuse: &[],
    },
    bodacc: SourceCopy {
        title: "BODACC",
        body: &[
            &[
                Text("Het Bulletin officiel des annonces civiles et commerciales, uitgegeven door de DILA, maakt de inschrijvingen, wijzigingen, verkopen en insolventieprocedures van ondernemingen bekend. De fiche van een onderneming toont die bekendmakingen in chronologische volgorde."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte"),
            Text("."),
        ],
    },
    joafe: SourceCopy {
        title: "Journal officiel des associations et fondations d'entreprise (JOAFE)",
        body: &[
            &[
                Text("Het wordt uitgegeven door de DILA en maakt de oprichting, de wijzigingen en de ontbinding van verenigingen bekend. De fiche van een vereniging toont die bekendmakingen."),
            ],
        ],
        reuse: &[
            Link(LICENCE_OUVERTE, "Licence Ouverte"),
            Text("."),
        ],
    },
};
