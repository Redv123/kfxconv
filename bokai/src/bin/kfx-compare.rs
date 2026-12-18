//! Compare a KFX against a reference encoding of the same book, element by
//! element: typically bokai's EPUB→KFX against Kindle Previewer's KPF of the
//! same EPUB, or against a store book's `.kfx-zip`. Reads files only;
//! producing the KPF (Previewer, macOS/Windows) happens elsewhere.
//!
//! The reference should be the KPF (or its `book.kdf`), not a KFX packaged
//! from it by a third-party tool: such packagers rewrite styles on the way.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use bokai::formats::kfx::ion::IonValue;
use bokai::formats::kfx::package::KfxPackage;
use clap::{Parser, Subcommand};
use serde_json::{Map, Value, json};

#[derive(Parser)]
#[command(
    name = "kfx-compare",
    about = "Compare a KFX with a reference KFX/KPF/KDF"
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print one JSON line per fragment: `{type, id, v}`.
    Dump { file: PathBuf },
    /// Pair text elements by their text and report where the two encodings differ.
    Diff {
        /// The KFX under test.
        ours: PathBuf,
        /// The reference: a `.kpf`, `.kdf`, `.kfx` or `.kfx-zip`.
        reference: PathBuf,
        /// Compare each element's own properties, ancestors' not folded in.
        #[arg(long)]
        own: bool,
        /// Rows per section.
        #[arg(long, default_value_t = 60)]
        rows: usize,
    },
}

struct Frag {
    ty: String,
    id: String,
    v: Value,
}

fn to_json(v: &IonValue, name: &dyn Fn(u64) -> String) -> Value {
    match v {
        IonValue::Null => Value::Null,
        IonValue::Bool(b) => json!(b),
        IonValue::Int(i) => json!(i),
        IonValue::Float(f) => json!(f),
        IonValue::Decimal(d) => json!(d.parse::<f64>().unwrap_or(f64::NAN)),
        IonValue::Symbol(id) => json!(format!("${}", name(*id))),
        IonValue::String(s) => json!(s),
        IonValue::Blob(b) => json!(format!("<blob {}>", b.len())),
        IonValue::List(l) | IonValue::Sexp(l) => {
            Value::Array(l.iter().map(|x| to_json(x, name)).collect())
        }
        IonValue::Struct(fields) => {
            let mut m = Map::new();
            for (k, x) in fields {
                m.insert(name(*k), to_json(x, name));
            }
            Value::Object(m)
        }
        IonValue::Annotated(anns, inner) => json!({
            "@ann": anns.iter().map(|a| name(*a)).collect::<Vec<_>>(),
            "@v": to_json(inner, name),
        }),
    }
}

fn load_kfx(bytes: &[u8]) -> Result<Vec<Frag>, String> {
    let pkg = KfxPackage::parse(bytes).map_err(|e| format!("not a KFX container: {e}"))?;
    let name = |id: u64| pkg.symbols().resolve(id).to_string();
    Ok(pkg
        .entities()
        .iter()
        .map(|e| {
            let v = if e.is_raw_media() {
                json!(format!("<media {}>", e.media().len()))
            } else {
                e.parse_ion()
                    .map(|v| to_json(&v, &name))
                    .unwrap_or_else(|err| json!(format!("<err {err}>")))
            };
            Frag {
                ty: name(e.type_id() as u64),
                id: pkg.name_of(e).to_string(),
                v,
            }
        })
        .collect())
}

fn load_kdf(path: &Path) -> Result<Vec<Frag>, String> {
    let store = bokai::formats::nbk::read_kdf(path).map_err(|e| e.to_string())?;
    let name = |id: u64| {
        store
            .symbol_name(id)
            .map_or_else(|| format!("${id}"), str::to_string)
    };
    Ok(store
        .fragments
        .iter()
        .map(|(id, ty, v)| Frag {
            ty: ty.clone(),
            id: id.clone(),
            v: to_json(v, &name),
        })
        .collect())
}

/// A KPF's `resources/book.kdf`, copied out to a temporary file.
fn extract_kdf(kpf: &Path) -> Result<PathBuf, String> {
    let file = std::fs::File::open(kpf).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut entry = zip
        .by_name("resources/book.kdf")
        .map_err(|_| "no resources/book.kdf in the KPF".to_string())?;
    let out = std::env::temp_dir().join(format!("kfx-compare-{}.kdf", std::process::id()));
    let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
    std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
    Ok(out)
}

fn load(path: &Path) -> Result<Vec<Frag>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let head = {
        let mut buf = [0u8; 16];
        use std::io::Read;
        let n = std::fs::File::open(path)
            .and_then(|mut f| f.read(&mut buf))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        buf[..n].to_vec()
    };
    if ext == "kfx-zip" || (head.starts_with(b"PK") && ext != "kpf" && extract_kdf(path).is_err()) {
        let merged = bokai::formats::kfx::merge::merge_kfx_zip(path).map_err(|e| e.to_string())?;
        load_kfx(&merged)
    } else if ext == "kpf" || head.starts_with(b"PK") {
        let kdf = extract_kdf(path)?;
        let out = load_kdf(&kdf);
        let _ = std::fs::remove_file(&kdf);
        out
    } else if head.starts_with(b"SQLite format 3") {
        load_kdf(path)
    } else {
        load_kfx(&std::fs::read(path).map_err(|e| e.to_string())?)
    }
}

// ---- comparison ------------------------------------------------------------

/// A `kfx_id` reference becomes `$id`; other annotations unwrap; KDF
/// conversion bookkeeping drops.
fn unref(v: &Value) -> Value {
    match v {
        Value::Object(m) if m.contains_key("@ann") => {
            let anns = m["@ann"].as_array().cloned().unwrap_or_default();
            if anns.len() == 1 && anns[0] == "kfx_id" {
                json!(format!("${}", m["@v"].as_str().unwrap_or_default()))
            } else {
                unref(&m["@v"])
            }
        }
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(k, _)| *k != "kfx_id" && *k != "yj.conversion.offset_map")
                .map(|(k, x)| (k.clone(), unref(x)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(unref).collect()),
        other => other.clone(),
    }
}

/// KDF keeps each element in its own `structure` fragment, text inline;
/// inline them into their storylines so both sides read alike.
fn normalize(frags: Vec<Frag>) -> Vec<Frag> {
    if !frags.iter().any(|f| f.ty == "structure") {
        return frags;
    }
    let structs: HashMap<String, Value> = frags
        .iter()
        .filter(|f| f.ty == "structure")
        .map(|f| (f.id.clone(), unref(&f.v)))
        .collect();
    fn inline(x: &Value, structs: &HashMap<String, Value>) -> Value {
        if let Some(s) = x.as_str()
            && let Some(id) = s.strip_prefix('$')
            && let Some(el) = structs.get(id)
        {
            let mut el = el.clone();
            if let Some(Value::Array(children)) = el.get("content_list").cloned() {
                el["content_list"] =
                    Value::Array(children.iter().map(|c| inline(c, structs)).collect());
            }
            return el;
        }
        x.clone()
    }
    frags
        .into_iter()
        .map(|f| {
            let mut v = unref(&f.v);
            if f.ty == "storyline"
                && let Some(Value::Array(list)) = v.get("content_list").cloned()
            {
                v["content_list"] =
                    Value::Array(list.iter().map(|c| inline(c, &structs)).collect());
            }
            Frag {
                ty: f.ty,
                id: f.id,
                v,
            }
        })
        .collect()
}

fn sym(v: &Value) -> String {
    match v.as_str() {
        Some(s) => s.strip_prefix('$').unwrap_or(s).to_string(),
        None => v.to_string(),
    }
}

/// Python's `{:g}`: six significant digits, trailing zeros dropped.
fn fmt_g(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x}");
    }
    let digits = 6 - 1 - x.abs().log10().floor() as i32;
    let s = format!("{:.*}", digits.max(0) as usize, x);
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn fmt(v: &Value) -> String {
    match v {
        Value::Object(m) if m.contains_key("unit") && m.contains_key("value") => {
            format!(
                "{}{}",
                fmt_g(m["value"].as_f64().unwrap_or(f64::NAN)),
                sym(&m["unit"])
            )
        }
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{k}:{}", fmt(x)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Value::Array(a) => format!("[{}]", a.iter().map(fmt).collect::<Vec<_>>().join(",")),
        Value::Number(n) => n
            .as_f64()
            .filter(|_| !n.is_i64())
            .map_or_else(|| n.to_string(), fmt_g),
        other => sym(other),
    }
}

const STRUCTURAL: &[&str] = &[
    "id",
    "type",
    "content",
    "content_list",
    "style",
    "style_events",
    "word_boundary_list",
    "story_name",
    "resource_name",
    "yj.conditional_properties",
];

type Props = BTreeMap<String, String>;

struct Element {
    ty: String,
    text: Option<String>,
    props: Props,
    inherited: Props,
    depth: usize,
    /// `(covered chars, property set)` per style_event.
    events: Vec<(i64, Props)>,
    has_wbl: bool,
}

struct Book {
    elements: Vec<Element>,
}

fn style_props(styles: &HashMap<String, Value>, style: &Value) -> Props {
    styles
        .get(&sym(style))
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter(|(k, _)| *k != "style_name")
                .map(|(k, v)| (k.clone(), fmt(v)))
                .collect()
        })
        .unwrap_or_default()
}

fn build(frags: Vec<Frag>) -> Book {
    let frags = normalize(frags);
    let by_type = |t: &str| -> HashMap<String, Value> {
        frags
            .iter()
            .filter(|f| f.ty == t)
            .map(|f| (f.id.clone(), f.v.clone()))
            .collect()
    };
    let styles = by_type("style");
    let stories = by_type("storyline");
    let sections = by_type("section");
    let content: HashMap<String, Vec<Value>> = by_type("content")
        .into_iter()
        .map(|(k, v)| (k, v["content_list"].as_array().cloned().unwrap_or_default()))
        .collect();
    let doc = frags
        .iter()
        .find(|f| f.ty == "document_data")
        .map(|f| f.v.clone())
        .unwrap_or(Value::Null);

    let mut order = Vec::new();
    for ro in doc["reading_orders"].as_array().into_iter().flatten() {
        for sec in ro["sections"].as_array().into_iter().flatten() {
            let s = sections.get(&sym(sec)).cloned().unwrap_or(Value::Null);
            for pt in s["page_templates"].as_array().into_iter().flatten() {
                let n = sym(&pt["story_name"]);
                if stories.contains_key(&n) {
                    order.push(n);
                }
            }
        }
    }

    let text_of = |el: &Value| -> Option<String> {
        match &el["content"] {
            Value::String(s) => Some(s.clone()),
            Value::Object(c) => {
                let list = content.get(&sym(&c["name"]))?;
                let i = c.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                Some(
                    list.get(i)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                )
            }
            _ => None,
        }
    };

    let mut elements = Vec::new();
    fn walk(
        el: &Value,
        depth: usize,
        inherited: &Props,
        styles: &HashMap<String, Value>,
        text_of: &dyn Fn(&Value) -> Option<String>,
        out: &mut Vec<Element>,
    ) {
        let Some(obj) = el.as_object() else {
            return;
        };
        let mut props = obj
            .get("style")
            .map(|s| style_props(styles, s))
            .unwrap_or_default();
        for (k, v) in obj {
            if !STRUCTURAL.contains(&k.as_str()) {
                props.insert(k.clone(), fmt(v));
            }
        }
        let mut events = Vec::new();
        for ev in obj
            .get("style_events")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let mut p = ev
                .get("style")
                .map(|s| style_props(styles, s))
                .unwrap_or_default();
            for (k, v) in ev.as_object().into_iter().flatten() {
                match k.as_str() {
                    "ruby_id" | "ruby_name" => {
                        p.insert("ruby".into(), "y".into());
                    }
                    "ruby_id_list" => {
                        p.insert("ruby".into(), "list".into());
                    }
                    "link_to" => {
                        p.insert("(link)".into(), "y".into());
                    }
                    "offset" | "length" | "style" => {}
                    _ => {
                        p.insert(k.clone(), fmt(v));
                    }
                }
            }
            p.remove("language");
            events.push((ev["length"].as_i64().unwrap_or(0), p));
        }
        let mut child_inherited = inherited.clone();
        child_inherited.extend(props.clone());
        out.push(Element {
            ty: sym(&obj.get("type").cloned().unwrap_or(Value::Null)),
            text: text_of(el),
            props,
            inherited: inherited.clone(),
            depth,
            events,
            has_wbl: obj.contains_key("word_boundary_list"),
        });
        for child in obj
            .get("content_list")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if child.is_object() {
                walk(child, depth + 1, &child_inherited, styles, text_of, out);
            }
        }
    }
    for n in order {
        for el in stories[&n]["content_list"].as_array().into_iter().flatten() {
            walk(el, 0, &Props::new(), &styles, &text_of, &mut elements);
        }
    }
    Book { elements }
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{200b}' && *c != '\u{feff}')
        .collect()
}

fn counter<K: Ord + Clone>(items: impl IntoIterator<Item = (K, i64)>) -> BTreeMap<K, i64> {
    let mut m = BTreeMap::new();
    for (k, n) in items {
        *m.entry(k).or_insert(0) += n;
    }
    m
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn diff(ours: Book, reference: Book, own: bool, rows: usize) {
    let (a, b) = (&ours.elements, &reference.elements);
    let ta: Vec<String> = a
        .iter()
        .filter_map(|e| e.text.as_deref())
        .map(norm)
        .collect();
    let tb: Vec<String> = b
        .iter()
        .filter_map(|e| e.text.as_deref())
        .map(norm)
        .collect();
    let (ja, jb) = (ta.concat(), tb.concat());
    println!(
        "text elements: ours {}, reference {}; joined text identical: {}",
        ta.len(),
        tb.len(),
        ja == jb
    );
    if ja != jb {
        let ca: Vec<char> = ja.chars().collect();
        let cb: Vec<char> = jb.chars().collect();
        let i = ca.iter().zip(&cb).take_while(|(x, y)| x == y).count();
        let around = |c: &[char]| -> String {
            c[i.saturating_sub(20)..(i + 30).min(c.len())]
                .iter()
                .collect()
        };
        println!("  first divergence at char {i}:");
        println!("    ours      {:?}", around(&ca));
        println!("    reference {:?}", around(&cb));
    }
    for (label, side) in [("ours", a), ("reference", b)] {
        let types = counter(side.iter().map(|e| (e.ty.clone(), 1)));
        println!("element types {label}: {types:?}");
    }

    let mut pool: HashMap<String, Vec<&Element>> = HashMap::new();
    for e in b.iter().rev() {
        if let Some(t) = &e.text {
            pool.entry(norm(t)).or_default().push(e);
        }
    }
    let mut pairs = Vec::new();
    for e in a {
        if let Some(t) = &e.text
            && let Some(m) = pool.get_mut(&norm(t))
            && let Some(other) = m.pop()
        {
            pairs.push((e, other));
        }
    }
    println!("paired {} text elements", pairs.len());

    let view = |e: &Element| -> Props {
        if own {
            e.props.clone()
        } else {
            let mut m = e.inherited.clone();
            m.extend(e.props.clone());
            m
        }
    };
    let mut diffs: BTreeMap<(String, String, String), (i64, Vec<String>)> = BTreeMap::new();
    for (x, y) in &pairs {
        let (px, py) = (view(x), view(y));
        let keys: std::collections::BTreeSet<&String> = px.keys().chain(py.keys()).collect();
        for k in keys {
            let (vx, vy) = (
                px.get(k).cloned().unwrap_or("∅".into()),
                py.get(k).cloned().unwrap_or("∅".into()),
            );
            if vx != vy {
                let entry = diffs.entry((k.clone(), vx, vy)).or_default();
                entry.0 += 1;
                if entry.1.len() < 2 {
                    entry
                        .1
                        .push(short(x.text.as_deref().unwrap_or_default(), 24));
                }
            }
        }
    }
    let mut diffs: Vec<_> = diffs.into_iter().collect();
    diffs.sort_by(|p, q| q.1.0.cmp(&p.1.0).then(p.0.cmp(&q.0)));
    println!(
        "\n## property differences on paired elements ({}; ours → reference)",
        if own { "own" } else { "with ancestors" }
    );
    for ((k, vx, vy), (n, ex)) in diffs.iter().take(rows) {
        println!(
            "  {n:6}  {k:24} {:>24} → {:<24} e.g. {ex:?}",
            short(vx, 24),
            short(vy, 24)
        );
    }

    let events = |side: &[Element]| {
        counter(
            side.iter()
                .flat_map(|e| e.events.iter())
                .map(|(len, p)| (p.clone(), *len)),
        )
    };
    let event_counts = |side: &[Element]| {
        counter(
            side.iter()
                .flat_map(|e| e.events.iter())
                .map(|(_, p)| (p.clone(), 1)),
        )
    };
    let (ca, cb, na, nb) = (events(a), events(b), event_counts(a), event_counts(b));
    let mut keys: Vec<&Props> = ca.keys().chain(cb.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.sort_by_key(|k| -(ca.get(*k).unwrap_or(&0) + cb.get(*k).unwrap_or(&0)));
    println!("\n## style_events by property set: events ours/reference, chars ours/reference");
    for k in keys.iter().take(rows) {
        println!(
            "  {:6} {:6}  {:7} {:7}  {:?}",
            na.get(*k).unwrap_or(&0),
            nb.get(*k).unwrap_or(&0),
            ca.get(*k).unwrap_or(&0),
            cb.get(*k).unwrap_or(&0),
            k
        );
    }

    const NOTABLE: &[&str] = &["render", "text_combine", "text_orientation", "yj.display"];
    let nested = |side: &[Element]| {
        counter(side.iter().filter(|e| e.depth > 0).map(|e| {
            let notable: Vec<(String, String)> = e
                .props
                .iter()
                .filter(|(k, _)| NOTABLE.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            ((e.ty.clone(), notable), 1)
        }))
    };
    let (ka, kb) = (nested(a), nested(b));
    let mut keys: Vec<_> = ka.keys().chain(kb.keys()).cloned().collect();
    keys.sort();
    keys.dedup();
    println!("\n## nested elements (type, notable props): ours reference");
    for k in keys.iter().take(rows) {
        println!(
            "  {:6} {:6}  {k:?}",
            ka.get(k).unwrap_or(&0),
            kb.get(k).unwrap_or(&0)
        );
    }

    println!(
        "\nword_boundary_list on elements: ours {}, reference {}",
        a.iter().filter(|e| e.has_wbl).count(),
        b.iter().filter(|e| e.has_wbl).count()
    );
}

fn main() -> std::process::ExitCode {
    let args = Args::parse();
    let run = || -> Result<(), String> {
        match args.command {
            Command::Dump { file } => {
                for f in load(&file)? {
                    println!("{}", json!({"type": f.ty, "id": f.id, "v": f.v}));
                }
            }
            Command::Diff {
                ours,
                reference,
                own,
                rows,
            } => {
                diff(build(load(&ours)?), build(load(&reference)?), own, rows);
            }
        }
        Ok(())
    };
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kfx-compare: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
