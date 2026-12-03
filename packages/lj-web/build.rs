//! Compile the overlay's JSON catalogue into the same typed Ui as upstream locales.
use serde_json::Value;
use std::{env, fs, path::PathBuf};

fn string(v: &Value) -> &str {
    v.as_str().expect("catalogue string")
}
fn quote(v: &Value) -> String {
    format!("{:?}", string(v))
}
fn sequence(v: &Value, render: impl Fn(&Value) -> String) -> String {
    v.as_array()
        .expect("catalogue array")
        .iter()
        .map(render)
        .collect::<Vec<_>>()
        .join(", ")
}
fn template(v: &Value) -> String {
    format!("format!({})", quote(v))
}

struct Catalogue {
    dir: PathBuf,
    schema: Value,
}
impl Catalogue {
    fn read(&self, file: &str) -> Value {
        let path = self.dir.join(file);
        serde_json::from_slice(
            &fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
        )
        .unwrap()
    }

    fn structure(&self, ty: &str, data: &Value) -> String {
        let fields = self.schema["structs"][ty.trim_start_matches("seat::")]["fields"]
            .as_object()
            .expect("known Ui struct");
        let mut out = format!("{ty} {{");
        for (name, spec) in fields {
            let field_ty = string(&spec["rust_type"]);
            let value = data
                .get(name)
                .unwrap_or_else(|| panic!("missing {ty}.{name}"));
            let expr = match string(&spec["kind"]) {
                "struct" => match value.get("$ref") {
                    Some(file) => self.structure(field_ty, &self.read(string(file))),
                    None => self.structure(field_ty, value),
                },
                "delegates" => format!(
                    "|parts| seat::compose(&{}, parts)",
                    self.structure("seat::SeatWords", &self.read(string(&value["$ref"])))
                ),
                "fn" | "fn_or_fn_arms" | "fn_arms" | "match" => self.function(name, spec, value),
                _ => self.literal(field_ty, value),
            };
            out.push_str(&format!("{name}: {expr},\n"));
        }
        out + "}"
    }

    fn literal(&self, ty: &str, v: &Value) -> String {
        match ty {
            "char" => format!("{:?}", string(v).chars().next().unwrap()),
            "&'static str" => quote(v),
            "HeadCopy" | "LegalSection" => self.structure(ty, v),
            "(&'static str, &'static str)" => format!("({})", sequence(v, quote)),
            "Run" => {
                let variant = string(&v["type"]);
                let args = match variant {
                    "Text" | "Strong" | "Em" | "Code" => quote(&v["text"]),
                    "File" => format!("{}, {}", quote(&v["path"]), quote(&v["label"])),
                    "Link" | "Local" | "Download" => {
                        format!("{}, {}", quote(&v["href"]), quote(&v["label"]))
                    }
                    _ => panic!("unknown Run {variant}"),
                };
                format!("Run::{variant}({args})")
            }
            "Block" => {
                let variant = string(&v["type"]);
                let contents = if variant == "Para" {
                    self.literal("&'static [Run]", &v["runs"])
                } else {
                    self.literal("&'static [&'static [Run]]", &v["items"])
                };
                format!("Block::{variant}({contents})")
            }
            _ if ty.starts_with("&'static [") => {
                let item = &ty[10..ty.len() - 1];
                format!("&[{}]", sequence(v, |val| self.literal(item, val)))
            }
            _ if ty.starts_with('[') => format!("[{}]", sequence(v, quote)),
            _ => panic!("unsupported catalogue type {ty}"),
        }
    }

    fn function(&self, name: &str, spec: &Value, v: &Value) -> String {
        let mut params = sequence(&v["params"], |s| string(s).to_owned());
        if name == "located" && !string(&v["template"]).contains("{code}") {
            params = "_code, name".into();
        }
        let body = match string(&v["kind"]) {
            "fn" => {
                let setup = match name {
                    "short_date" => "let month_short = PT.dates.months_short.get(month.wrapping_sub(1) as usize).copied().unwrap_or_default();",
                    "long_date" => "let month_name = PT.dates.months.get(month.wrapping_sub(1) as usize).copied().unwrap_or_default().to_lowercase();",
                    "group" if params == "half" => "let half = (f64::from(half) / 2.0).to_string().replace('.', \",\" );",
                    "still_readable" => "let leaks = leaks.join(\", \");",
                    "mid" => return "seat::lower_first".into(),
                    _ => "",
                };
                format!("{setup} {}", template(&v["template"]))
            }
            "fn_arms" => branches(name, v),
            "match" => self.lookup(name, spec, v),
            other => panic!("unknown function {other}"),
        };
        format!("|{params}| {{ {body} }}")
    }

    fn lookup(&self, name: &str, spec: &Value, v: &Value) -> String {
        let arg = string(&v["params"][0]);
        let ty = string(&spec["return_type"]);
        let subject = if name == "chamber" {
            "(chamber, matters)"
        } else {
            arg
        };
        let mut out = format!("match {subject} {{");
        for (key, val) in v["arms"].as_object().unwrap() {
            let pat = match name {
                "missing" => format!("Missing::{key}"),
                "reading" => key.clone(),
                "container" => format!(
                    "SeatContainer::{key}{}",
                    if matches!(key.as_str(), "Pole" | "Section") {
                        "(n)"
                    } else {
                        ""
                    }
                ),
                "chamber" => match key.as_str() {
                    "Number" => "(SeatChamber::Number(n), None)",
                    "Number_matters" => "(SeatChamber::Number(n), Some(matters))",
                    "Letter" => "(SeatChamber::Letter(l), None)",
                    "Letter_matters" => "(SeatChamber::Letter(l), Some(matters))",
                    "Composed" => "(SeatChamber::Composed(a,b), _)",
                    _ => panic!("unknown chamber"),
                }
                .into(),
                "joined" => match key.as_str() {
                    "SubSections_1" => "SeatJoined::SubSections(nums) if nums.len()==1",
                    "SubSections_other" => "SeatJoined::SubSections(nums)",
                    "Chambers" => "SeatJoined::Chambers(nums)",
                    _ => panic!("unknown joined seat"),
                }
                .into(),
                "fault" => {
                    let payload = match key.as_str() {
                        "NotServed" => "(url,status)",
                        "ModuleUnloaded" => "(cause)",
                        "Said" => "(words)",
                        "NotExposed" => "(name)",
                        "FontWithoutSource" | "FontUndeclared" => "(family)",
                        "FontNotReceived" => "(file)",
                        "NotText" => "(folder)",
                        "HostLacks" => "(method)",
                        _ => "",
                    };
                    format!("Fault::{key}{payload}")
                }
                _ => format!("{key:?}"),
            };
            let expr = if ty.starts_with("Option") {
                format!("Some({})", quote(val))
            } else if ty == "String" {
                let setup = match (name, key.as_str()) {
                    ("joined", _) => "let numbers = seat::numbers(nums);",
                    ("fault", "ModuleUnloaded") => "let why = (PT.redact.fault)(cause);",
                    _ => "",
                };
                format!("{{ {setup} {} }}", template(val))
            } else if ty == "&str" {
                quote(val)
            } else {
                self.literal(ty, val)
            };
            out.push_str(&format!("{pat} => {expr},"));
        }
        if ty.starts_with("Option") {
            out.push_str("_ => None,");
        } else if !v["default"].is_null() {
            let fallback = if ty == "&str" {
                arg.to_owned()
            } else {
                self.literal(ty, &v["default"])
            };
            out.push_str(&format!("_ => {fallback},"));
        }
        out + "}"
    }
}

fn branches(name: &str, v: &Value) -> String {
    let arms = v["arms"].as_object().unwrap();
    let subject = match name {
        "list" => "items",
        "establishments_count" => "open",
        "site_description" => {
            "code.and_then(|code| if code == \"fr\" {Some(\"fr\")} else {(PT.law_adjective)(code)})"
        }
        "fond_intro" => "span",
        "year_description" | "year_intro" => "year",
        "headline" | "heading_law" => "adjective",
        "coverage" => "(total,placed)",
        "section_count" => "(in_force,repealed)",
        "group" => "band",
        _ if arms.contains_key("page_gt_1") => "page",
        _ if v["params"][0] == "count" || name == "places_and_more" || name == "cites_art_more" => {
            string(&v["params"][1])
        }
        _ => string(&v["params"][0]),
    };
    let mut out = format!("match {subject} {{");
    // Wildcards must follow the explicit arms.
    for (key, val) in arms
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "other" | "default" | "other_other"))
        .chain(
            arms.iter()
                .filter(|(k, _)| matches!(k.as_str(), "other" | "default" | "other_other")),
        )
    {
        let pat = match (name, key.as_str()) {
            ("list", "0") => "[]",
            ("list", "1") => "[only]",
            ("list", "other") => "[rest @ ..,last]",
            ("coverage", "0") => "(0,_)",
            ("coverage", "all_placed") => "(a,b) if a==b",
            ("establishments_count", "0") => "Some(0)",
            ("establishments_count", "1") => "Some(1)",
            ("establishments_count", "other") => "Some(open)",
            ("fond_intro", "some") => "Some((min,max))",
            ("site_description", "fr") => "Some(\"fr\")",
            ("site_description" | "heading_law" | "headline", "some") => "Some(adjective)",
            ("year_intro", "some") => "Some(_)",
            (_, "some") => "Some(year)",
            (_, "none") => "None",
            (_, "page_gt_1") => "2..",
            (_, "1_0") => "(1,0)",
            (_, "other_0") => "(_,0)",
            (_, "other_1") => "(_,1)",
            (_, "other" | "other_other" | "default") => "_",
            (_, n) if n.parse::<u32>().is_ok() => n,
            _ => panic!("unsupported branch {name}.{key}"),
        };
        let pre=match (name,key.as_str()) {
            ("coverage","other")=>"let missing = total.saturating_sub(placed); let pct = (100*u64::from(placed)+u64::from(total)/2)/u64::from(total);",
            ("list","other")=>"let head = rest.join(\", \");",
            ("group","other")=>"let min_age=band*10; let max_age=min_age+9;",
            _=>"",
        };
        out.push_str(&format!("{pat} => {{ {pre} {} }},", template(val)));
    }
    if name == "group" && !arms.contains_key("other") {
        out.push_str("_ => String::new(),");
    }
    out + "}"
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(brazil_overlay)");
    println!("cargo:rerun-if-env-changed=JL_OVERLAY");
    if env::var("JL_OVERLAY").as_deref() != Ok("1") {
        return;
    }
    println!("cargo:rustc-cfg=brazil_overlay");
    println!("cargo:rerun-if-env-changed=JL_PT_BR_LOCALE_DIR");
    let dir = env::var_os("JL_PT_BR_LOCALE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../overlay/locales/pt-BR"));
    println!("cargo:rerun-if-changed={}", dir.display());
    let schema = serde_json::from_slice(&fs::read(dir.join("base_schema.json")).unwrap()).unwrap();
    let catalogue = Catalogue { dir, schema };
    let ui = catalogue.structure("Ui", &catalogue.read("mod.json")["ui"]);
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("pt.rs"),
        format!("pub static PT: Ui = {ui};"),
    )
    .unwrap();
}
