//! What bokai writes in KFX for a piece of HTML and CSS, as text to read and
//! diff. Each `tests/snapshots/kfx/<theme>.cases` holds inputs, and the `.snap`
//! beside it the storyline each one exports to, through a whole EPUB → KFX
//! conversion of its own.
//!
//! ```text
//! css: .f::first-letter { float: left; font-size: 3em }
//!
//! === a floated letter is a drop cap
//! previewer: same
//! css: .f { color: red }
//! <p class="f">Word</p>
//! ```
//!
//! `css:` lines above the first case go to every case. `#` starts a comment.
//! `previewer:` says how Kindle Previewer converts the case, in what its name
//! is about: `same`, `differs: <how>`, or `unchecked`.
//!
//! `UPDATE_SNAP=1` rewrites the `.snap` files; read their diff before
//! committing it.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::path::Path;

use bokai::formats::kfx::ion::IonValue;
use bokai::formats::kfx::package::KfxPackage;
use bokai::{Book, Format};

#[test]
fn kfx_storylines_match_their_snapshots() {
    let update = std::env::var_os("UPDATE_SNAP").is_some();
    assert!(
        !(update && std::env::var_os("CI").is_some()),
        "UPDATE_SNAP accepts any output: never on CI"
    );
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/kfx");
    let mut themes: Vec<_> = std::fs::read_dir(&dir)
        .expect("snapshot directory")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "cases"))
        .collect();
    themes.sort();
    assert!(!themes.is_empty(), "no cases in {}", dir.display());

    let mut report = String::new();
    for path in themes {
        let theme = path.file_stem().unwrap().to_string_lossy().into_owned();
        let cases = parse_cases(&theme, &std::fs::read_to_string(&path).expect("cases"));
        let actual: Vec<(String, String)> = cases
            .iter()
            .map(|case| (case.name.clone(), Storylines::export(case).to_string()))
            .collect();
        let snap = path.with_extension("snap");
        if update {
            let text: Vec<String> = actual
                .iter()
                .map(|(name, tree)| format!("=== {name}\n{tree}"))
                .collect();
            std::fs::write(&snap, text.join("\n")).expect("write snapshot");
            continue;
        }
        let stored = std::fs::read_to_string(&snap).unwrap_or_default();
        let mut expected: BTreeMap<&str, &str> = sections(&stored).1.into_iter().collect();
        for (name, tree) in &actual {
            let want = expected.remove(name.as_str()).unwrap_or("(no snapshot)");
            if want.trim_end() != tree.trim_end() {
                let _ = writeln!(report, "\n{theme}: {name}");
                for line in want.trim_end().lines() {
                    let _ = writeln!(report, "  - {line}");
                }
                for line in tree.trim_end().lines() {
                    let _ = writeln!(report, "  + {line}");
                }
            }
        }
        for name in expected.keys() {
            let _ = writeln!(report, "\n{theme}: {name}\n  - (a snapshot of no case)");
        }
    }
    assert!(
        report.is_empty(),
        "KFX output changed (- snapshot, + now):\n{report}\n\
         If every change is meant, accept them with UPDATE_SNAP=1."
    );
}

struct Case {
    name: String,
    css: String,
    body: String,
}

/// The text above the first `=== name` line, and each name with the text under it.
fn sections(text: &str) -> (&str, Vec<(&str, &str)>) {
    let mut starts: Vec<usize> = text.match_indices("\n=== ").map(|(i, _)| i + 1).collect();
    if text.starts_with("=== ") {
        starts.insert(0, 0);
    }
    let head = &text[..starts.first().copied().unwrap_or(text.len())];
    let ends = starts.iter().skip(1).copied().chain([text.len()]);
    let cases = starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| {
            let part = &text[start + "=== ".len()..end];
            part.split_once('\n').unwrap_or((part, ""))
        })
        .collect();
    (head, cases)
}

fn parse_cases(theme: &str, text: &str) -> Vec<Case> {
    let lines = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
            .map(str::to_string)
            .collect()
    };
    let (head, cases) = sections(text);
    let shared: Vec<String> = lines(head)
        .iter()
        .map(|line| match line.strip_prefix("css:") {
            Some(css) => css.trim().to_string(),
            None => panic!("{theme}: only css: lines go above the first case, not {line:?}"),
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    cases
        .into_iter()
        .map(|(name, text)| {
            assert!(seen.insert(name), "{theme}: two cases named {name:?}");
            let (mut css, mut body, mut verdict) = (shared.clone(), Vec::new(), None);
            for line in lines(text) {
                if let Some(rule) = line.strip_prefix("css:") {
                    css.push(rule.trim().to_string());
                } else if let Some(v) = line.strip_prefix("previewer:") {
                    verdict = Some(v.trim().to_string());
                } else {
                    body.push(line);
                }
            }
            let known = verdict.as_deref().is_some_and(|v| {
                v == "same"
                    || v == "unchecked"
                    || v.strip_prefix("differs:")
                        .is_some_and(|how| !how.trim().is_empty())
            });
            assert!(
                known,
                "{theme}: {name}: `previewer:` is same, differs: <how>, or unchecked"
            );
            assert!(!body.is_empty(), "{theme}: {name}: no body");
            Case {
                name: name.to_string(),
                css: css.join("\n"),
                body: body.join("\n"),
            }
        })
        .collect()
}

/// The text of the second chapter, long enough to set the book's base font
/// size and language in place of the few words of a case.
const FILLER: &str = "Plain body text which is long enough to be the dominant style of this small \
    book, again and again, whatever size and face the case beside it takes.";

/// An EPUB whose first chapter is `case`'s body under its CSS, with an image
/// `i.png`, and whose second is [`FILLER`].
fn epub(case: &Case) -> Vec<u8> {
    let filler = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>f</title></head><body><p>{FILLER}</p></body></html>"#
    );
    let chapter = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>c</title>
<link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>{}</body></html>"#,
        case.body
    );
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(40, 30)
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("encode png");
    let members: [(&str, &[u8]); 7] = [
        ("mimetype", b"application/epub+zip"),
        (
            "META-INF/container.xml",
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        ),
        (
            "content.opf",
            br#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="i"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>t</dc:title><dc:identifier id="i">x</dc:identifier><dc:language>en</dc:language></metadata><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/><item id="f" href="f.xhtml" media-type="application/xhtml+xml"/><item id="s" href="style.css" media-type="text/css"/><item id="p" href="i.png" media-type="image/png"/></manifest><spine><itemref idref="c"/><itemref idref="f"/></spine></package>"#,
        ),
        ("c.xhtml", chapter.as_bytes()),
        ("f.xhtml", filler.as_bytes()),
        ("style.css", case.css.as_bytes()),
        ("i.png", png.get_ref()),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in members {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .expect("start member");
        zip.write_all(bytes).expect("write member");
    }
    zip.finish().expect("finish epub").into_inner()
}

/// The storylines of a KFX and what they refer to by name. Displays as one
/// line per element, `type "text" field=value | style-property=value`, its
/// style events (`@offset+length`) and its children indented under it.
///
/// Left out: element ids, names of styles, and the language of the book.
/// Every other field shows, known here or not.
struct Storylines {
    pkg: KfxPackage,
    styles: HashMap<String, IonValue>,
    content: HashMap<String, Vec<String>>,
}

impl Storylines {
    fn export(case: &Case) -> Self {
        let mut book = Book::from_bytes(&epub(case), Format::Epub).expect("open epub");
        let mut out = Cursor::new(Vec::new());
        book.export(Format::Kfx, &mut out).expect("export kfx");
        let mut this = Storylines {
            pkg: KfxPackage::parse(&out.into_inner()).expect("parse kfx"),
            styles: HashMap::new(),
            content: HashMap::new(),
        };
        for style in this.of_type("style") {
            let name = this.name(this.field(&style, "style_name").expect("style_name"));
            this.styles.insert(name, style);
        }
        for content in this.of_type("content") {
            let name = this.name(this.field(&content, "name").expect("content name"));
            let texts = this.list(&content, "content_list");
            let texts = texts
                .iter()
                .map(|t| t.as_string().expect("text").to_string());
            this.content.insert(name, texts.collect());
        }
        this
    }

    fn of_type(&self, ty: &str) -> Vec<IonValue> {
        self.pkg
            .entities()
            .iter()
            .filter(|e| self.pkg.symbols().resolve(e.type_id() as u64) == ty)
            .map(|e| e.parse_ion().expect("ion").unwrap_annotated().clone())
            .collect()
    }

    fn field<'a>(&self, v: &'a IonValue, name: &str) -> Option<&'a IonValue> {
        let fields = v.unwrap_annotated().as_struct()?;
        let (_, value) = fields
            .iter()
            .find(|(k, _)| self.pkg.symbols().resolve(*k) == name)?;
        Some(value.unwrap_annotated())
    }

    fn list<'a>(&self, v: &'a IonValue, name: &str) -> &'a [IonValue] {
        self.field(v, name)
            .and_then(|l| l.as_list())
            .unwrap_or_default()
    }

    fn int(&self, v: &IonValue, name: &str) -> usize {
        self.field(v, name)
            .and_then(|i| i.as_int())
            .expect("int field") as usize
    }

    fn name(&self, v: &IonValue) -> String {
        match v {
            IonValue::Symbol(s) => self.pkg.symbols().resolve(*s).to_string(),
            IonValue::String(s) => s.clone(),
            other => panic!("not a name: {other:?}"),
        }
    }

    /// `v`'s fields but `skip`, as ` name=value`, in order of name.
    fn fields(&self, v: &IonValue, skip: &[&str]) -> String {
        let mut shown: Vec<String> = v
            .unwrap_annotated()
            .as_struct()
            .unwrap_or_default()
            .iter()
            .map(|(k, x)| (self.pkg.symbols().resolve(*k), x))
            .filter(|(k, _)| !skip.contains(k))
            .map(|(k, x)| match x.unwrap_annotated() {
                IonValue::Int(c) if k.ends_with("color") => format!(" {k}=#{c:08x}"),
                x => format!(" {k}={}", self.value(x)),
            })
            .collect();
        shown.sort();
        shown.concat()
    }

    fn value(&self, v: &IonValue) -> String {
        let round = |f: f64| ((f * 1e3).round() / 1e3).to_string();
        match v.unwrap_annotated() {
            IonValue::Symbol(s) => self.pkg.symbols().resolve(*s).to_string(),
            IonValue::String(s) => quoted(s),
            IonValue::Int(i) => i.to_string(),
            IonValue::Bool(b) => b.to_string(),
            IonValue::Float(f) => round(*f),
            IonValue::Decimal(d) => round(d.replace(['d', 'D'], "e").parse().expect("decimal")),
            IonValue::List(l) => {
                let items: Vec<String> = l.iter().map(|x| self.value(x)).collect();
                format!("[{}]", items.join(" "))
            }
            v @ IonValue::Struct(fields) => match (self.field(v, "value"), self.field(v, "unit")) {
                (Some(n), Some(unit)) if fields.len() == 2 => {
                    format!("{}{}", self.value(n), self.value(unit))
                }
                _ => format!("{{{}}}", self.fields(v, &[]).trim_start()),
            },
            other => format!("{other:?}"),
        }
    }

    /// The properties of the style `v` names, as ` | name=value`.
    fn style(&self, v: &IonValue) -> String {
        let Some(name) = self.field(v, "style") else {
            return String::new();
        };
        let style = &self.styles[&self.name(name)];
        let book_language = self
            .field(style, "language")
            .is_some_and(|l| self.value(l).trim_matches('"') == "en");
        let skip: &[&str] = if book_language {
            &["style_name", "language"]
        } else {
            &["style_name"]
        };
        match self.fields(style, skip) {
            shown if shown.is_empty() => shown,
            shown => format!(" |{shown}"),
        }
    }

    fn element(&self, v: &IonValue, depth: usize, out: &mut String) {
        let v = v.unwrap_annotated();
        let pad = "  ".repeat(depth);
        if let Some(text) = v.as_string() {
            let _ = writeln!(out, "{pad}{}", quoted(text));
            return;
        }
        let text = self.field(v, "content").map(|c| {
            let name = self.name(self.field(c, "name").expect("content name"));
            self.content[&name][self.int(c, "index")].as_str()
        });
        let _ = writeln!(
            out,
            "{pad}{}{}{}{}",
            self.value(self.field(v, "type").expect("element type")),
            text.map(|t| format!(" {}", quoted(t))).unwrap_or_default(),
            self.fields(
                v,
                &[
                    "id",
                    "type",
                    "style",
                    "content",
                    "content_list",
                    "style_events"
                ]
            ),
            self.style(v),
        );
        for event in self.list(v, "style_events") {
            let (offset, length) = (self.int(event, "offset"), self.int(event, "length"));
            let covered: Option<String> =
                text.map(|t| t.chars().skip(offset).take(length).collect());
            let _ = writeln!(
                out,
                "{pad}  @{offset}+{length}{}{}{}",
                covered
                    .map(|t| format!(" {}", quoted(&t)))
                    .unwrap_or_default(),
                self.fields(event, &["offset", "length", "style"]),
                self.style(event),
            );
        }
        for child in self.list(v, "content_list") {
            self.element(child, depth + 1, out);
        }
    }
}

impl std::fmt::Display for Storylines {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mut out = String::new();
        for storyline in self.of_type("storyline") {
            let mut tree = String::new();
            for element in self.list(&storyline, "content_list") {
                self.element(element, 0, &mut tree);
            }
            if !tree.contains(FILLER) {
                out.push_str(&tree);
            }
        }
        f.write_str(&out)
    }
}

/// `text` in quotes, with the characters a reader cannot see escaped.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '"' => out.push_str("\\\""),
            '\u{A0}'
            | '\u{300}'..='\u{36F}'
            | '\u{2000}'..='\u{200F}'
            | '\u{3000}'
            | '\u{FEFF}' => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
