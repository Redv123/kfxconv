//! Compare a KFX against a reference encoding of the same book, character by
//! character: typically kfxconv's EPUB→KFX against Kindle Previewer's KPF of the
//! same EPUB, or against a store book's `.kfx-zip`. Reads files only;
//! producing the KPF (Previewer, macOS/Windows) happens elsewhere.
//!
//! The reference should be the KPF (or its `book.kdf`), not a KFX packaged
//! from it by a third-party tool: such packagers rewrite styles on the way.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use clap::{Parser, Subcommand};
use kfxconv::formats::kfx::ion::IonValue;
use kfxconv::formats::kfx::package::KfxPackage;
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
    /// Line both books up character by character and report where they differ.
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
    let store = kfxconv::formats::nbk::read_kdf(path).map_err(|e| e.to_string())?;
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
        let merged =
            kfxconv::formats::kfx::merge::merge_kfx_zip(path).map_err(|e| e.to_string())?;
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

/// A `kfx_id` reference becomes `$id`; other annotations unwrap; the
/// `kfx_id` a KDF names an element by becomes its `id`; KDF conversion
/// bookkeeping drops.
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
                .filter(|(k, _)| *k != "yj.conversion.offset_map")
                .map(|(k, x)| {
                    let k = if k == "kfx_id" { "id" } else { k };
                    (k.to_string(), unref(x))
                })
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

/// Four significant digits, trailing zeros dropped: encoders round lengths at
/// different places past that.
fn fmt_g(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x}");
    }
    let digits = 4 - 1 - x.abs().log10().floor() as i32;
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

/// Fields that carry an element's content or bookkeeping, compared through
/// the units they produce rather than as properties.
const STRUCTURAL: &[&str] = &[
    "id",
    "type",
    "content",
    "content_list",
    "style",
    "style_name",
    "style_events",
    "word_boundary_list",
    "story_name",
    "resource_name",
];

/// Properties of a box, not of the text in it: each box around a character
/// adds its own, so none hides another's.
fn is_box(key: &str) -> bool {
    const PREFIXES: &[&str] = &["margin", "padding", "border", "fixed_", "min_", "max_"];
    const NAMES: &[&str] = &[
        "width",
        "height",
        "sizing_bounds",
        "fit_width",
        "fit_tight",
        "layout",
        "render",
        "float",
        "box_align",
        "fill_color",
        "break_after",
        "break_before",
        "break_inside",
        "yj.vertical_align",
    ];
    NAMES.contains(&key) || PREFIXES.iter().any(|p| key.starts_with(p))
}

/// Values that say what a reader does with the property left out.
const DEFAULTS: &[(&str, &[&str])] = &[
    ("alt_text", &[""]),
    ("background_origin", &["border_bounds"]),
    ("baseline_style", &["normal"]),
    ("font_size", &["1rem", "1em"]),
    ("font_style", &["normal"]),
    ("font_weight", &["normal"]),
    ("letterspacing", &["0pt", "0em", "0lh"]),
    ("line_height", &["1lh", "1.2em"]),
    ("nobreak", &["false"]),
    ("outline_weight", &["0pt"]),
    ("overline", &["none"]),
    ("strikethrough", &["none"]),
    ("text_indent", &["0pt", "0em", "0lh", "0percent"]),
    ("text_transform", &["none"]),
    ("underline", &["none"]),
    ("word_break", &["normal"]),
    ("wordspacing", &["0pt", "0em", "0lh"]),
];

/// Stands for an image or a rule among the characters.
const OBJECT: char = '\u{fffc}';

type Props = BTreeMap<String, String>;

/// A character, image or rule, in reading order.
struct Unit {
    ch: char,
    /// Index into `Book::sets`.
    set: usize,
}

#[derive(Default)]
struct Book {
    units: Vec<Unit>,
    sets: Vec<Rc<Props>>,
    /// Unit → whether a page or a paragraph starts at it.
    starts: BTreeMap<usize, &'static str>,
    /// Unit → the space boxes leave in front of it, in the direction lines
    /// advance. A box's space after itself counts for the unit that follows.
    gaps: BTreeMap<usize, String>,
    /// Unit a page starts at → what its template states, under `--own`.
    pages: BTreeMap<usize, String>,
    /// Element id, a number in a KFX and a name in a KDF → (first unit, one
    /// past the last).
    ids: HashMap<String, (usize, usize)>,
    /// Kind, depth and label, and the text each entry leads to.
    nav: Vec<(String, String, String)>,
    types: BTreeMap<String, i64>,
    fragments: BTreeMap<String, i64>,
    /// Unit → length of the word the book says starts at it.
    words: BTreeMap<usize, i64>,
    metadata: Vec<(String, String)>,
    /// Content this program does not know how to read.
    unread: BTreeMap<String, i64>,
}

/// The fragments a walk looks things up in.
struct Tables {
    styles: HashMap<String, Value>,
    content: HashMap<String, Vec<Value>>,
    resources: HashMap<String, Value>,
    ruby: HashMap<(String, i64), String>,
    /// Text entries of `content` fragments read so far.
    read: HashSet<(String, usize)>,
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn is_zero(v: &str) -> bool {
    let unit = v.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-'));
    unit.len() < v.len() && v[..v.len() - unit.len()].parse::<f64>() == Ok(0.0)
}

/// `a` inside which `b` lies: lengths of one unit add up, others line up.
fn nest(key: &str, a: &str, b: &str) -> String {
    let split = |s: &str| -> Option<(f64, String)> {
        let unit = s.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-'));
        let n = s[..s.len() - unit.len()].parse().ok()?;
        (!unit.contains(' ')).then(|| (n, unit.to_string()))
    };
    if (key.starts_with("margin") || key.starts_with("padding"))
        && let (Some((x, u)), Some((y, w))) = (split(a), split(b))
        && u == w
    {
        return format!("{}{u}", fmt_g(x + y));
    }
    format!("{a} > {b}")
}

fn fold(outer: &Props, own: &Props) -> Props {
    let mut out = outer.clone();
    for (k, v) in own {
        if is_box(k) {
            if is_zero(v) {
                continue;
            }
            if let Some(o) = out.get(k) {
                let v = nest(k, o, v);
                out.insert(k.clone(), v);
                continue;
            }
        }
        out.insert(k.clone(), v.clone());
    }
    out
}

impl Tables {
    fn style_props(&self, style: &Value) -> Props {
        self.styles
            .get(&sym(style))
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter(|(k, _)| *k != "style_name")
                    .map(|(k, v)| match k.as_str() {
                        "language" => (k.clone(), fmt(v).to_ascii_lowercase()),
                        _ => (k.clone(), fmt(v)),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// What an element or a page template states, in its style and beside it,
    /// with a value for all four sides written out for each.
    fn own_props(&self, el: &Value) -> Props {
        let mut props = self.style_props(&el["style"]);
        for (k, v) in el.as_object().into_iter().flatten() {
            if !STRUCTURAL.contains(&k.as_str()) {
                props.insert(k.clone(), fmt(v));
            }
        }
        for all in [
            "margin",
            "padding",
            "border_style",
            "border_weight",
            "border_color",
        ] {
            if let Some(v) = props.remove(all) {
                for side in ["top", "right", "bottom", "left"] {
                    props.entry(format!("{all}_{side}")).or_insert(v.clone());
                }
            }
        }
        props
    }

    fn text(&mut self, v: &Value) -> Option<String> {
        if let Some(s) = v.as_str() {
            return Some(s.to_string());
        }
        let (name, i) = (sym(v.get("name")?), v["index"].as_u64().unwrap_or(0));
        let s = self.content.get(&name)?.get(i as usize)?.as_str()?;
        self.read.insert((name, i as usize));
        Some(s.to_string())
    }
}

/// Takes out of `props` the space a box leaves before and after itself in
/// the direction lines advance: a matter of its ends, not of its text.
fn take_gaps(props: &mut Props, outer: &Props) -> [Vec<String>; 2] {
    let mode = props.get("writing_mode").or(outer.get("writing_mode"));
    let (before, after) = match mode.map(String::as_str) {
        Some("vertical_rl") => ("right", "left"),
        Some("vertical_lr") => ("left", "right"),
        _ => ("top", "bottom"),
    };
    let size = props.get("font_size").or(outer.get("font_size"));
    let body_size = size.is_none_or(|v| v == "1rem" || v == "1em");
    // A line of body text is 1.2em, so one length has two spellings there.
    let in_lines = |v: String| match v.strip_suffix("em").map(str::parse::<f64>) {
        Some(Ok(n)) if body_size => format!("{}lh", fmt_g(n / 1.2)),
        _ => v,
    };
    [before, after].map(|side| {
        ["margin", "padding"]
            .iter()
            .filter_map(|k| props.remove(&format!("{k}_{side}")))
            .filter(|v| !is_zero(v))
            .map(in_lines)
            .collect()
    })
}

struct Event {
    start: i64,
    end: i64,
    props: Props,
}

/// An element's style events, one per reading where a ruby event groups several.
fn events_of(el: &Value, t: &Tables) -> Vec<Event> {
    let mut out = Vec::new();
    for ev in items(&el["style_events"]) {
        let start = ev["offset"].as_i64().unwrap_or(0);
        let end = start + ev["length"].as_i64().unwrap_or(0);
        let mut props = t.style_props(&ev["style"]);
        for (k, v) in ev.as_object().into_iter().flatten() {
            match k.as_str() {
                "offset" | "length" | "style" | "ruby_id" | "ruby_name" | "ruby_id_list" => {}
                _ => {
                    props.insert(k.clone(), fmt(v));
                }
            }
        }
        out.push(Event { start, end, props });
        let name = sym(&ev["ruby_name"]);
        let mut read = |id: &Value, start: i64, end: i64| {
            let key = (name.clone(), id.as_i64().unwrap_or(-1));
            let text = t.ruby.get(&key).map_or("(missing)", String::as_str);
            out.push(Event {
                start,
                end,
                props: [("(ruby)".to_string(), text.to_string())].into(),
            });
        };
        if ev.get("ruby_id").is_some() {
            read(&ev["ruby_id"], start, end);
        }
        for r in items(&ev["ruby_id_list"]) {
            let s = start + r["offset"].as_i64().unwrap_or(0);
            read(&r["ruby_id"], s, s + r["length"].as_i64().unwrap_or(0));
        }
    }
    // An event inside a longer one is the more specific.
    out.sort_by_key(|e| e.start - e.end);
    out
}

impl Book {
    fn push(&mut self, ch: char, props: &Rc<Props>) {
        if !self.sets.last().is_some_and(|s| Rc::ptr_eq(s, props)) {
            self.sets.push(props.clone());
        }
        let set = self.sets.len() - 1;
        self.units.push(Unit { ch, set });
    }

    fn gap(&mut self, at: usize, lengths: Vec<String>) {
        for v in lengths {
            let sum = match self.gaps.get(&at) {
                Some(was) => nest("margin", was, &v),
                None => v,
            };
            self.gaps.insert(at, sum);
        }
    }

    fn walk(&mut self, el: &Value, outer: &Props, inline: bool, own: bool, t: &mut Tables) {
        let first = self.units.len();
        let ty = sym(&el["type"]);
        *self.types.entry(ty.clone()).or_default() += 1;
        let mut stated = t.own_props(el);
        let [before, after] = if own || inline {
            Default::default()
        } else {
            take_gaps(&mut stated, outer)
        };
        self.gap(first, before);
        let mut props = if own { stated } else { fold(outer, &stated) };
        let mut children: Vec<Value> = Vec::new();
        if let Some(c) = el.get("content") {
            children.push(c.clone());
        }
        children.extend(items(&el["content_list"]).iter().cloned());

        let is_text = |c: &Value| c.is_string() || c.get("name").is_some();
        let holds_text = children.iter().any(is_text);
        if children.is_empty() {
            if let Some(r) = t.resources.get(&sym(&el["resource_name"])) {
                let px = format!("{}×{}", r["resource_width"], r["resource_height"]);
                props.insert("(pixels)".into(), px);
            }
            if el.get("resource_name").is_some() || ty == "horizontal_rule" {
                props.insert("(object)".into(), ty);
                self.push(OBJECT, &Rc::new(props.clone()));
            }
        }
        // Event offsets count each character of the element's own text, and
        // each child element as one.
        let events = events_of(el, t);
        let mut at = 0i64;
        let mut active: Option<(Vec<usize>, Rc<Props>)> = None;
        let mut props_at = |at: i64| -> Rc<Props> {
            let now: Vec<usize> = (0..events.len())
                .filter(|&i| events[i].start <= at && at < events[i].end)
                .collect();
            if active.as_ref().is_none_or(|(was, _)| *was != now) {
                let p = now
                    .iter()
                    .fold(props.clone(), |p, &i| fold(&p, &events[i].props));
                active = Some((now, Rc::new(p)));
            }
            active.as_ref().map(|(_, p)| p.clone()).unwrap_or_default()
        };
        // `word_boundary_list` alternates characters skipped and word length.
        let mut words = HashMap::new();
        let mut next = 0;
        for pair in items(&el["word_boundary_list"]).chunks(2) {
            let n = |i: usize| pair.get(i).and_then(Value::as_i64).unwrap_or(0);
            words.insert(next + n(0), n(1));
            next += n(0) + n(1);
        }
        for c in &children {
            if is_text(c) {
                let Some(s) = t.text(c) else {
                    *self.unread.entry("missing text".into()).or_default() += 1;
                    continue;
                };
                for ch in s.chars() {
                    if !matches!(ch, '\n' | '\r' | '\u{200b}' | '\u{feff}') {
                        if let Some(n) = words.get(&at) {
                            self.words.insert(self.units.len(), *n);
                        }
                        let p = props_at(at);
                        self.push(ch, &p);
                    }
                    at += 1;
                }
            } else if c.is_object() {
                self.walk(c, &props_at(at), inline || holds_text, own, t);
                at += 1;
            } else {
                *self.unread.entry(format!("child {}", fmt(c))).or_default() += 1;
            }
        }
        if let Some(id) = el.get("id") {
            self.ids.insert(sym(id), (first, self.units.len()));
        }
        self.gap(self.units.len(), after);
        if holds_text && !inline {
            self.starts.entry(first).or_insert("paragraph");
        }
    }
}

const NO_PROPS: &str = "∅";

fn build(frags: Vec<Frag>, own: bool) -> Book {
    let frags = normalize(frags);
    let by_type = |t: &str| -> HashMap<String, Value> {
        frags
            .iter()
            .filter(|f| f.ty == t)
            .map(|f| (f.id.clone(), unref(&f.v)))
            .collect()
    };
    let mut t = Tables {
        styles: by_type("style"),
        content: by_type("content")
            .into_iter()
            .map(|(k, v)| (k, items(&v["content_list"]).to_vec()))
            .collect(),
        resources: by_type("external_resource"),
        ruby: HashMap::new(),
        read: HashSet::new(),
    };
    for (name, v) in by_type("ruby_content") {
        for r in items(&v["content_list"]) {
            let text = t.text(&r["content"]).unwrap_or_default();
            t.ruby
                .insert((name.clone(), r["ruby_id"].as_i64().unwrap_or(-1)), text);
        }
    }
    let stories = by_type("storyline");
    let sections = by_type("section");
    let mut doc = Props::new();
    let mut order: Vec<String> = Vec::new();
    for f in &frags {
        if f.ty == "document_data" {
            for k in [
                "writing_mode",
                "direction",
                "font_family",
                "font_size",
                "line_height",
            ] {
                if let Some(v) = f.v.get(k).filter(|_| !own) {
                    doc.insert(k.into(), fmt(v));
                }
            }
        }
        if order.is_empty() && matches!(f.ty.as_str(), "document_data" | "metadata") {
            order = items(&f.v["reading_orders"])
                .iter()
                .flat_map(|ro| items(&ro["sections"]))
                .map(sym)
                .collect();
        }
    }

    let mut book = Book::default();
    for f in &frags {
        *book.fragments.entry(f.ty.clone()).or_default() += 1;
    }
    for name in &order {
        let Some(section) = sections.get(name) else {
            *book.unread.entry("missing section".into()).or_default() += 1;
            continue;
        };
        for page in items(&section["page_templates"]) {
            let first = book.units.len();
            let props = fold(&doc, &t.own_props(page));
            let children: Vec<Value> = items(&page["content_list"])
                .iter()
                .chain(
                    stories
                        .get(&sym(&page["story_name"]))
                        .map_or(&[][..], |s| items(&s["content_list"])),
                )
                .cloned()
                .collect();
            for el in &children {
                book.walk(el, if own { &doc } else { &props }, false, own, &mut t);
            }
            if own && book.units.len() > first {
                // Nothing folds a page's own properties into its units here.
                let page = props.iter().map(|(k, v)| format!("{k}: {v}"));
                let page = page.collect::<Vec<_>>().join("; ");
                book.pages.insert(first, page);
            }
            book.starts.insert(first, "page");
            if let Some(id) = page.get("id") {
                book.ids.insert(sym(id), (first, book.units.len()));
            }
        }
    }
    let unused = t
        .content
        .iter()
        .flat_map(|(k, v)| (0..v.len()).map(move |i| (k.clone(), i)))
        .filter(|key| !t.read.contains(key))
        .count();
    if unused > 0 {
        book.unread
            .insert("text no page uses".into(), unused as i64);
    }

    let anchors = by_type("anchor");
    for i in 0..book.sets.len() {
        let mut props = (*book.sets[i]).clone();
        if let Some(name) = props.get("link_to") {
            let a = anchors.get(name).unwrap_or(&Value::Null);
            let to = match a["uri"].as_str() {
                Some(uri) => uri.to_string(),
                None => book.text_at(&a["position"]),
            };
            props.insert("link_to".into(), to);
        }
        props.retain(|k, v| {
            !DEFAULTS
                .iter()
                .any(|(d, values)| d == k && values.contains(&v.as_str()))
        });
        book.sets[i] = Rc::new(props);
    }
    for f in &frags {
        for category in items(&unref(&f.v)["categorised_metadata"]) {
            for m in items(&category["metadata"]) {
                let key = format!("{} {}", fmt(&category["category"]), fmt(&m["key"]));
                book.metadata.push((key, fmt(&m["value"])));
            }
        }
        if matches!(f.ty.as_str(), "book_navigation" | "nav_container") {
            book.navigation(&unref(&f.v), "", 0);
        }
    }
    book
}

impl Book {
    /// The text a `{id, offset}` position leads to.
    fn text_at(&self, position: &Value) -> String {
        let Some(&(first, _)) = self.ids.get(&sym(&position["id"])) else {
            return "(nowhere)".into();
        };
        let at = first + position["offset"].as_u64().unwrap_or(0) as usize;
        self.around(at, 10)
    }

    fn around(&self, at: usize, n: usize) -> String {
        self.units.iter().skip(at).take(n).map(|u| u.ch).collect()
    }

    fn navigation(&mut self, v: &Value, kind: &str, depth: usize) {
        if let Value::Array(a) = v {
            for x in a {
                self.navigation(x, kind, depth);
            }
            return;
        }
        if !v.is_object() {
            return;
        }
        let own_kind = v.get("nav_type").map(sym);
        let kind = own_kind.as_deref().unwrap_or(kind);
        self.navigation(&v["nav_containers"], kind, depth);
        if v.get("target_position").is_some() {
            let label = v["representation"]["label"].as_str().unwrap_or_default();
            let mark = v.get("landmark_type").map(sym).unwrap_or_default();
            let entry = format!("{depth} {mark} {label:?}");
            let to = self.text_at(&v["target_position"]);
            self.nav.push((kind.to_string(), entry, to));
        }
        self.navigation(&v["entries"], kind, depth + 1);
    }

    fn text(&self) -> Vec<char> {
        self.units.iter().map(|u| u.ch).collect()
    }
}

/// Stretches of `a` and `b` that read alike, as `(start in a, start in b,
/// length)`, resuming after each place where they part.
fn align(a: &[char], b: &[char]) -> Vec<(usize, usize, usize)> {
    /// Characters that must agree again, and how far ahead to look for them.
    const AGREE: usize = 12;
    const AHEAD: usize = 4000;
    let same = |i: usize, j: usize| {
        let n = AGREE
            .min(a.len().saturating_sub(i))
            .min(b.len().saturating_sub(j));
        n > 0 && a[i..i + n] == b[j..j + n]
    };
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        let n = a[i..]
            .iter()
            .zip(&b[j..])
            .take_while(|(x, y)| x == y)
            .count();
        if n > 0 {
            out.push((i, j, n));
        }
        (i, j) = (i + n, j + n);
        let step = (1..AHEAD).find_map(|d| {
            (0..=d)
                .map(|x| (x, d - x))
                .find(|&(x, y)| same(i + x, j + y))
        });
        let Some((x, y)) = step else { break };
        (i, j) = (i + x, j + y);
    }
    out
}

/// One kind of difference: how many characters and places have it.
#[derive(Default)]
struct Row {
    chars: usize,
    places: usize,
    last: usize,
    examples: Vec<String>,
}

type Rows = BTreeMap<(String, String, String), Row>;

/// What the characters both books share state differently.
fn property_rows(a: &Book, b: &Book, same: &[(usize, usize, usize)]) -> Rows {
    type Differing = Rc<Vec<(String, String, String)>>;
    let mut known: HashMap<(usize, usize), Differing> = HashMap::new();
    let mut rows = Rows::new();
    let mut add = |key: &(String, String, String), i: usize| {
        if !rows.contains_key(key) {
            rows.insert(key.clone(), Row::default());
        }
        let Some(row) = rows.get_mut(key) else { return };
        row.chars += 1;
        if row.places == 0 || row.last + 1 != i {
            row.places += 1;
            if row.examples.len() < 2 {
                row.examples.push(a.around(i, 14));
            }
        }
        row.last = i;
    };
    let compare = |x: &Props, y: &Props| -> Vec<(String, String, String)> {
        let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
        let get = |p: &Props, k: &String| p.get(k).cloned().unwrap_or(NO_PROPS.into());
        keys.into_iter()
            .map(|k| (k.clone(), get(x, k), get(y, k)))
            .filter(|(_, v, w)| v != w)
            .collect()
    };
    for &(i, j, n) in same {
        for k in 0..n {
            let sets = (a.units[i + k].set, b.units[j + k].set);
            let differing = known
                .entry(sets)
                .or_insert_with(|| Rc::new(compare(&a.sets[sets.0], &b.sets[sets.1])))
                .clone();
            for key in differing.iter() {
                add(key, i + k);
            }
            let start = |s: Option<&&str>| s.map_or(NO_PROPS, |s| *s).to_string();
            let (x, y) = (start(a.starts.get(&(i + k))), start(b.starts.get(&(j + k))));
            if x != y {
                add(&("(starts)".into(), x, y), i + k);
            }
            let get =
                |m: &BTreeMap<usize, String>, i| m.get(&i).cloned().unwrap_or(NO_PROPS.into());
            for (key, of_a, of_b) in [
                ("(page)", &a.pages, &b.pages),
                ("(gap before)", &a.gaps, &b.gaps),
            ] {
                let (x, y) = (get(of_a, i + k), get(of_b, j + k));
                if x != y {
                    add(&(key.into(), x, y), i + k);
                }
            }
        }
    }
    rows
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn count<K: Ord + Clone>(items: impl IntoIterator<Item = K>) -> BTreeMap<K, i64> {
    let mut m = BTreeMap::new();
    for k in items {
        *m.entry(k).or_insert(0) += 1;
    }
    m
}

/// Prints the entries whose counts differ, `limit` at most.
fn print_counts<K: Ord + Clone + std::fmt::Debug>(
    title: &str,
    a: &BTreeMap<K, i64>,
    b: &BTreeMap<K, i64>,
    limit: usize,
) {
    let keys: BTreeSet<&K> = a.keys().chain(b.keys()).collect();
    let get = |m: &BTreeMap<K, i64>, k: &K| m.get(k).copied().unwrap_or(0);
    let differing: Vec<&K> = keys
        .into_iter()
        .filter(|k| get(a, k) != get(b, k))
        .collect();
    println!("\n## {title}: {} differ (ours, reference)", differing.len());
    for k in differing.iter().take(limit) {
        println!("  {:6} {:6}  {k:?}", get(a, k), get(b, k));
    }
    more(differing.len(), limit);
}

fn more(n: usize, limit: usize) {
    if n > limit {
        println!("  … {} more, see --rows", n - limit);
    }
}

fn diff(a: &Book, b: &Book, own: bool, limit: usize) {
    for (label, book) in [("ours", a), ("reference", b)] {
        if !book.unread.is_empty() {
            println!("NOT COMPARED in {label}: {:?}", book.unread);
        }
    }
    let (ta, tb) = (a.text(), b.text());
    let same = align(&ta, &tb);
    let shared: usize = same.iter().map(|s| s.2).sum();
    println!(
        "text and objects: ours {}, reference {}, shared {shared}; identical: {}",
        ta.len(),
        tb.len(),
        ta == tb
    );
    let mut gaps = Vec::new();
    let (mut i, mut j) = (0, 0);
    for &(x, y, n) in same.iter().chain(&[(ta.len(), tb.len(), 0)]) {
        if x > i || y > j {
            let part = |t: &[char], s: usize, e: usize| short(&String::from_iter(&t[s..e]), 40);
            gaps.push((part(&ta, i, x), part(&tb, j, y)));
        }
        (i, j) = (x + n, y + n);
    }
    println!(
        "\n## text on one side only: {} places (ours | reference)",
        gaps.len()
    );
    for (x, y) in gaps.iter().take(limit) {
        println!("  {x:?} | {y:?}");
    }
    more(gaps.len(), limit);

    let mut rows: Vec<_> = property_rows(a, b, &same).into_iter().collect();
    rows.sort_by(|p, q| q.1.chars.cmp(&p.1.chars).then(p.0.cmp(&q.0)));
    println!(
        "\n## properties of the shared text and objects ({}): {} kinds differ (characters, places; ours → reference)",
        if own { "own" } else { "with ancestors" },
        rows.len()
    );
    for ((k, x, y), row) in rows.iter().take(limit) {
        println!(
            "  {:7} {:6}  {k:24} {:>30} → {:<30} e.g. {:?}",
            row.chars,
            row.places,
            short(x, 60),
            short(y, 60),
            row.examples
        );
    }
    more(rows.len(), limit);

    let kinds = |book: &Book| count(book.nav.iter().map(|n| n.0.clone()));
    let (ka, kb) = (kinds(a), kinds(b));
    print_counts("navigation by kind", &ka, &kb, limit);
    // A kind only one side has is a row above, not one per entry.
    let entries = |book: &Book| {
        let both = |n: &&(String, String, String)| ka.contains_key(&n.0) && kb.contains_key(&n.0);
        count(book.nav.iter().filter(both).cloned())
    };
    print_counts("navigation entries", &entries(a), &entries(b), limit);
    print_counts("element types", &a.types, &b.types, limit);
    print_counts("fragment types", &a.fragments, &b.fragments, limit);
    print_counts(
        "metadata",
        &count(a.metadata.iter().cloned()),
        &count(b.metadata.iter().cloned()),
        limit,
    );
    let alike = same
        .iter()
        .flat_map(|&(i, j, n)| (0..n).map(move |k| (i + k, j + k)))
        .filter(|(i, j)| a.words.get(i).is_some_and(|w| b.words.get(j) == Some(w)))
        .count();
    println!(
        "\nwords: ours {}, reference {}, alike {alike}",
        a.words.len(),
        b.words.len()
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
                diff(
                    &build(load(&ours)?, own),
                    &build(load(&reference)?, own),
                    own,
                    rows,
                );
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Two paragraphs, a picture, a reading, a link and a table of contents.
    fn book() -> Value {
        json!({
            "document_data": {"d": {"writing_mode": "$vertical_rl", "reading_orders": [{"sections": ["$c0"]}]}},
            "section": {"c0": {"page_templates": [{"id": 1, "story_name": "$l0", "writing_mode": "$vertical_rl"}]}},
            "storyline": {"l0": {"content_list": [
                {"id": 2, "type": "$text", "style": "$s0", "content": {"name": "$t0", "index": 0},
                 "style_events": [
                     {"offset": 0, "length": 1, "ruby_name": "$r0", "ruby_id": 1},
                     {"offset": 2, "length": 1, "link_to": "$a0"}]},
                {"id": 3, "type": "$image", "resource_name": "$e0", "fit_width": true},
                {"id": 4, "type": "$text", "content": {"name": "$t0", "index": 1}, "word_boundary_list": [1, 1]}]}},
            "content": {"t0": {"content_list": ["春の、!?日", "\u{3000}夏"]}},
            "style": {"s0": {"margin_left": {"value": 1.0, "unit": "$lh"}}},
            "ruby_content": {"r0": {"content_list": [{"ruby_id": 1, "content": "はる"}]}},
            "anchor": {"a0": {"position": {"id": 4, "offset": 0}}},
            "external_resource": {"e0": {"resource_width": 30, "resource_height": 40}},
            "book_metadata": {"m": {"categorised_metadata": [{"category": "c", "metadata": [{"key": "k", "value": "v"}]}]}},
            "book_navigation": {"n": [{"nav_containers": [{"nav_type": "$toc", "entries": [
                {"representation": {"label": "一"}, "target_position": {"id": 4, "offset": 0}}]}]}]},
        })
    }

    fn built(v: &Value) -> Book {
        let mut frags = Vec::new();
        for (ty, of_type) in v.as_object().into_iter().flatten() {
            for (id, v) in of_type.as_object().into_iter().flatten() {
                let (ty, id, v) = (ty.clone(), id.clone(), v.clone());
                frags.push(Frag { ty, id, v });
            }
        }
        build(frags, false)
    }

    /// Every way the two books differ, by name.
    fn differing(a: &Value, b: &Value) -> Vec<String> {
        let (a, b) = (built(a), built(b));
        let (ta, tb) = (a.text(), b.text());
        let mut out: Vec<String> = property_rows(&a, &b, &align(&ta, &tb))
            .into_keys()
            .map(|(k, _, _)| k)
            .collect();
        out.extend((ta != tb).then(|| "text".into()));
        out.extend((a.nav != b.nav).then(|| "navigation".into()));
        out.extend((a.words != b.words).then(|| "words".into()));
        out.extend((a.metadata != b.metadata).then(|| "metadata".into()));
        out.extend((!a.unread.is_empty()).then(|| "unread".into()));
        out
    }

    #[test]
    fn what_a_book_loses_is_reported_and_how_it_is_split_is_not() {
        let paragraph = "/storyline/l0/content_list/0";
        let cases: [(&str, Value, &[&str]); 12] = [
            (
                "/storyline/l0/content_list/2/word_boundary_list",
                json!([0, 2]),
                &["words"],
            ),
            (
                "/book_metadata/m/categorised_metadata/0/metadata/0/value",
                json!("w"),
                &["metadata"],
            ),
            // One line is 1.2em.
            (
                "/style/s0/margin_left",
                json!({"value": 1.2, "unit": "$em"}),
                &[],
            ),
            (
                "/section/c0/page_templates/0/writing_mode",
                json!("$horizontal_tb"),
                // The axis also decides which side is the space between paragraphs.
                &["writing_mode", "margin_left", "(gap before)"],
            ),
            (
                "/storyline/l0/content_list/1/fit_width",
                json!(false),
                &["fit_width"],
            ),
            (
                "/external_resource/e0/resource_width",
                json!(31),
                &["(pixels)"],
            ),
            (
                "/ruby_content/r0/content_list/0/content",
                json!("しゅん"),
                &["(ruby)"],
            ),
            ("/anchor/a0/position/id", json!(2), &["link_to"]),
            (
                "/content/t0/content_list/1",
                json!("夏"),
                &["words", "link_to", "(starts)", "text", "navigation"],
            ),
            ("/style/s0/margin_left/value", json!(2.0), &["(gap before)"]),
            (
                "/storyline/l0/content_list/2/content_list",
                json!([7]),
                &["unread"],
            ),
            // The same paragraph with `!?` in an element of its own.
            (
                paragraph,
                json!({
                "id": 2, "type": "$text", "style": "$s0",
                "content_list": ["春の、", {"id": 9, "type": "$text", "content": "!?"}, "日"],
                "style_events": [
                    {"offset": 0, "length": 1, "ruby_name": "$r0", "ruby_id": 1},
                    {"offset": 2, "length": 1, "link_to": "$a0"}]}),
                &["unread"],
            ),
        ];
        assert_eq!(differing(&book(), &book()), [""; 0]);
        // The same book as a KDF: elements in fragments of their own, by name.
        let name = |id: &str| json!({"@ann": ["kfx_id"], "@v": id});
        let mut kdf = book();
        let mut names = Vec::new();
        for i in 0..3 {
            let el = &mut kdf["storyline"]["l0"]["content_list"][i];
            let id = format!("i{}", el["id"]);
            let mut structure = std::mem::replace(el, name(&id));
            structure.as_object_mut().unwrap().remove("id");
            structure["kfx_id"] = name(&id);
            kdf["structure"][&id] = structure;
            names.push(id);
        }
        kdf["anchor"]["a0"]["position"]["id"] = name(&names[2]);
        kdf["book_navigation"]["n"][0]["nav_containers"][0]["entries"][0]["target_position"]["id"] =
            name(&names[2]);
        assert_eq!(differing(&kdf, &book()), [""; 0]);
        assert_eq!(built(&kdf).nav[0].2, "\u{3000}夏");
        for (path, value, expected) in cases {
            let mut changed = book();
            match changed.pointer_mut(path) {
                Some(v) => *v = value,
                None => changed["storyline"]["l0"]["content_list"][2]["content_list"] = value,
            }
            let mut got = differing(&changed, &book());
            let mut expected = expected.to_vec();
            got.sort();
            expected.sort();
            assert_eq!(got, expected, "{path}");
        }
    }
}
