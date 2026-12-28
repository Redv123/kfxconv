//! MathML into [`Math`].

use std::borrow::Cow;

use super::{ColAlign, Math, MathExpr, Notation, Operator, Table, TokenKind, Variant};
use crate::export::epub::synth::escape_xml_into;
use crate::html::{ArenaDom, ArenaNodeData, ArenaNodeId};

pub const NAMESPACE: &str = "http://www.w3.org/1998/Math/MathML";

/// Elements past this depth read as [`MathExpr::Unknown`].
const MAX_DEPTH: usize = 48;

/// The equation a string of MathML states, as KFX carries it.
pub fn parse(source: &str) -> Option<Math> {
    let (dom, root) = parse_root(source)?;
    Some(from_dom(&dom, root))
}

fn parse_root(source: &str) -> Option<(ArenaDom, ArenaNodeId)> {
    // The XHTML root sends the string to the XML parser.
    let dom = crate::html::parse_dom(&format!(
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body>{source}</body></html>"
    ));
    let root = dom.find(|node| {
        matches!(&node.data, ArenaNodeData::Element { name, .. } if local_name(&name.local) == "math")
    })?;
    Some((dom, root))
}

/// Whether the element is an equation, whatever prefix it is written with.
pub fn is_math(dom: &ArenaDom, id: ArenaNodeId) -> bool {
    dom.element_name(id)
        .is_some_and(|name| local_name(name) == "math")
}

pub fn from_dom(dom: &ArenaDom, id: ArenaNodeId) -> Math {
    let attr = |name| dom.get_attr(id, name).map(str::trim);
    let display = attr("display") == Some("block") || attr("mode") == Some("display");
    let body = Parser { dom }.row(id, Context::default(), 0);
    let expr = match attr("displaystyle") {
        Some(value) if (value == "true") != display => MathExpr::Style {
            display: value == "true",
            body: Box::new(body),
        },
        _ => body,
    };
    let mut mathml = String::new();
    write_xml(dom, id, true, &mut mathml);
    Math {
        mathml,
        display,
        alttext: attr("alttext").filter(|s| !s.is_empty()).map(collapse),
        expr,
    }
}

/// `document` with each equation set as a line of text, for a format whose
/// readers draw no MathML.
pub fn as_text(document: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut copied = 0;
    let mut at = 0;
    while let Some(open) = document[at..].find('<').map(|i| at + i) {
        at = open + 1;
        let name_end = document[at..]
            .find(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))
            .map_or(document.len(), |i| at + i);
        let name = &document[at..name_end];
        if local_name(name) != "math" {
            continue;
        }
        let close = format!("</{name}>");
        let Some(end) = document[name_end..].find(&close) else {
            continue;
        };
        let end = name_end + end + close.len();
        let source = &document[open..end];
        let Some((dom, root)) = parse_root(source) else {
            continue;
        };
        let math = from_dom(&dom, root);
        out.push_str(&document[copied..open]);
        out.push_str("<span");
        if let Some(id) = first_id(&dom, root) {
            out.push_str(" id=\"");
            escape_xml_into(&mut out, id);
            out.push('"');
        }
        if math.display {
            out.push_str(" style=\"display:block;text-align:center;text-indent:0\"");
        }
        out.push('>');
        escape_xml_into(&mut out, &math.text());
        out.push_str("</span>");
        copied = end;
        at = end;
    }
    if copied == 0 {
        return Cow::Borrowed(document);
    }
    out.push_str(&document[copied..]);
    Cow::Owned(out)
}

/// The id of an equation, or of the first part of one that has none: where a
/// link to a numbered line lands.
pub fn first_id(dom: &ArenaDom, id: ArenaNodeId) -> Option<&str> {
    dom.element_id(id)
        .or_else(|| dom.children(id).find_map(|child| first_id(dom, child)))
}

/// `m:mrow` as an HTML parser leaves it, or `mrow`.
fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Restate an element without prefixes or ids. An id belongs to the element
/// that stands for the equation.
fn write_xml(dom: &ArenaDom, id: ArenaNodeId, root: bool, out: &mut String) {
    let Some(node) = dom.get(id) else { return };
    let (name, attrs) = match &node.data {
        ArenaNodeData::Text(text) => {
            // White space between elements is indentation.
            if !text.trim().is_empty() {
                escape_xml_into(out, text);
            }
            return;
        }
        ArenaNodeData::Element { name, attrs, .. } => (local_name(&name.local), attrs),
        _ => return,
    };
    out.push('<');
    out.push_str(name);
    if root {
        out.push_str(" xmlns=\"");
        out.push_str(NAMESPACE);
        out.push('"');
    }
    for attr in attrs {
        let key: &str = &attr.name.local;
        if key == "id"
            // Kindle Previewer numbers the elements it reads.
            || key == "amzn-src-id"
            || key.starts_with("xmlns") || key.contains(':') || !attr.name.ns.is_empty()
        {
            continue;
        }
        out.push(' ');
        out.push_str(key);
        out.push_str("=\"");
        escape_xml_into(out, &attr.value);
        out.push('"');
    }
    if dom.children(id).next().is_none() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for child in dom.children(id) {
        write_xml(dom, child, false, out);
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

/// What a wrapper sets for the tokens inside it.
#[derive(Clone, Copy, Default)]
struct Context {
    variant: Option<Variant>,
}

struct Parser<'a> {
    dom: &'a ArenaDom,
}

impl Parser<'_> {
    fn name(&self, id: ArenaNodeId) -> &str {
        self.dom.element_name(id).map_or("", |n| local_name(n))
    }

    fn attr(&self, id: ArenaNodeId, name: &str) -> Option<&str> {
        self.dom.get_attr(id, name).map(str::trim)
    }

    fn flag(&self, id: ArenaNodeId, name: &str) -> Option<bool> {
        match self.attr(id, name)? {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    fn elements(&self, id: ArenaNodeId) -> Vec<ArenaNodeId> {
        self.dom
            .children(id)
            .filter(|&c| self.dom.is_element(c))
            .collect()
    }

    fn text(&self, id: ArenaNodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out);
        out
    }

    fn collect_text(&self, id: ArenaNodeId, out: &mut String) {
        for child in self.dom.children(id) {
            match self.dom.text_content(child) {
                Some(text) => out.push_str(text),
                None => self.collect_text(child, out),
            }
        }
    }

    /// The children of `id` side by side; one child stands alone.
    fn row(&self, id: ArenaNodeId, cx: Context, depth: usize) -> MathExpr {
        let mut items: Vec<MathExpr> = self
            .elements(id)
            .into_iter()
            .map(|c| self.expr(c, cx, depth + 1))
            .collect();
        if items.len() == 1 {
            items.remove(0)
        } else {
            MathExpr::Row(items)
        }
    }

    fn expr(&self, id: ArenaNodeId, mut cx: Context, depth: usize) -> MathExpr {
        if depth > MAX_DEPTH {
            return MathExpr::Unknown(collapse(&self.text(id)));
        }
        if let Some(variant) = self.attr(id, "mathvariant").and_then(variant) {
            cx.variant = Some(variant);
        }
        let kids = self.elements(id);
        let child = |i: usize| -> Box<MathExpr> {
            Box::new(
                kids.get(i)
                    .map_or_else(MathExpr::empty, |&c| self.expr(c, cx, depth + 1)),
            )
        };
        let script = |i: usize| Some(child(i)).filter(|e| !e.is_empty());
        match self.name(id) {
            "mi" => self.token(id, TokenKind::Ident, cx),
            "mn" => self.token(id, TokenKind::Num, cx),
            "mtext" => self.token(id, TokenKind::Text, cx),
            "ms" => {
                let quote = |name| self.attr(id, name).unwrap_or("\"");
                MathExpr::Token {
                    kind: TokenKind::Text,
                    text: format!("{}{}{}", quote("lquote"), self.text(id), quote("rquote")),
                    variant: cx.variant.unwrap_or(Variant::Normal),
                }
            }
            "mo" => MathExpr::Op(Operator {
                text: collapse(&self.text(id)),
                variant: cx.variant,
                stretchy: self.flag(id, "stretchy"),
                movable_limits: self.flag(id, "movablelimits"),
                lspace: self.attr(id, "lspace").and_then(length),
                rspace: self.attr(id, "rspace").and_then(length),
            }),
            "mrow" | "mpadded" | "merror" => self.row(id, cx, depth),
            "mstyle" => {
                let body = self.row(id, cx, depth);
                match self.flag(id, "displaystyle") {
                    Some(display) => MathExpr::Style {
                        display,
                        body: Box::new(body),
                    },
                    None => body,
                }
            }
            "mphantom" => MathExpr::Phantom(Box::new(self.row(id, cx, depth))),
            "semantics" | "maction" => *child(0),
            "msub" => MathExpr::Scripts {
                base: child(0),
                sub: script(1),
                sup: None,
            },
            "msup" => MathExpr::Scripts {
                base: child(0),
                sub: None,
                sup: script(1),
            },
            "msubsup" => MathExpr::Scripts {
                base: child(0),
                sub: script(1),
                sup: script(2),
            },
            "munder" => MathExpr::Limits {
                base: child(0),
                under: script(1),
                over: None,
            },
            "mover" => MathExpr::Limits {
                base: child(0),
                under: None,
                over: script(1),
            },
            "munderover" => MathExpr::Limits {
                base: child(0),
                under: script(1),
                over: script(2),
            },
            "mmultiscripts" => self.multiscripts(&kids, cx, depth),
            "mfrac" => MathExpr::Frac {
                num: child(0),
                den: child(1),
                line: !self
                    .attr(id, "linethickness")
                    .is_some_and(|w| length(w) == Some(0.0)),
            },
            "msqrt" => MathExpr::Sqrt(Box::new(self.row(id, cx, depth))),
            "mroot" => MathExpr::Root {
                radicand: child(0),
                index: child(1),
            },
            "mfenced" => self.fenced(id, &kids, cx, depth),
            "mtable" => self.table(id, &kids, cx, depth),
            "menclose" => {
                let body = Box::new(self.row(id, cx, depth));
                match notation(self.attr(id, "notation").unwrap_or("longdiv")) {
                    Some(Enclosure::Lines(lines)) => MathExpr::Enclose(lines, body),
                    Some(Enclosure::Radical) => MathExpr::Sqrt(body),
                    None => MathExpr::Unknown(collapse(&self.text(id))),
                }
            }
            "mspace" => MathExpr::Space(self.attr(id, "width").and_then(length).unwrap_or(0.0)),
            "none" | "mprescripts" => MathExpr::empty(),
            _ => MathExpr::Unknown(collapse(&self.text(id))),
        }
    }

    fn token(&self, id: ArenaNodeId, kind: TokenKind, cx: Context) -> MathExpr {
        let raw = self.text(id);
        let mut text = collapse(&raw);
        // `<mtext> if </mtext>` is spaced by its own no-break spaces and by
        // plain ones authors write for them.
        if kind == TokenKind::Text && !text.is_empty() {
            if raw.starts_with(char::is_whitespace) {
                text.insert(0, ' ');
            }
            if raw.ends_with(char::is_whitespace) {
                text.push(' ');
            }
        }
        let default = if kind == TokenKind::Ident && text.chars().count() == 1 {
            Variant::Italic
        } else {
            Variant::Normal
        };
        MathExpr::Token {
            kind,
            text,
            variant: cx.variant.unwrap_or(default),
        }
    }

    /// `base (sub sup)* <mprescripts/> (sub sup)*`, the pairs before the base
    /// hung on an empty one.
    fn multiscripts(&self, kids: &[ArenaNodeId], cx: Context, depth: usize) -> MathExpr {
        let Some((&base, rest)) = kids.split_first() else {
            return MathExpr::empty();
        };
        let split = rest
            .iter()
            .position(|&k| self.name(k) == "mprescripts")
            .unwrap_or(rest.len());
        let (after, before) = rest.split_at(split);
        let hang = |mut base: MathExpr, pairs: &[ArenaNodeId]| {
            for pair in pairs.chunks(2) {
                let script = |i: usize| {
                    pair.get(i)
                        .map(|&k| Box::new(self.expr(k, cx, depth + 1)))
                        .filter(|e| !e.is_empty())
                };
                base = MathExpr::Scripts {
                    base: Box::new(base),
                    sub: script(0),
                    sup: script(1),
                };
            }
            base
        };
        let main = hang(self.expr(base, cx, depth + 1), after);
        match before.get(1..) {
            Some(pairs) if !pairs.is_empty() => {
                MathExpr::Row(vec![hang(MathExpr::empty(), pairs), main])
            }
            _ => main,
        }
    }

    /// `<mfenced>` is the row of operators it abbreviates.
    fn fenced(&self, id: ArenaNodeId, kids: &[ArenaNodeId], cx: Context, depth: usize) -> MathExpr {
        let op = |text: &str| {
            MathExpr::Op(Operator {
                text: text.to_string(),
                ..Operator::default()
            })
        };
        let separators: Vec<char> = self
            .attr(id, "separators")
            .unwrap_or(",")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let mut body = Vec::new();
        for (i, &kid) in kids.iter().enumerate() {
            if let Some(last) = separators.len().checked_sub(1)
                && i > 0
            {
                body.push(op(&separators[(i - 1).min(last)].to_string()));
            }
            body.push(self.expr(kid, cx, depth + 1));
        }
        let mut row = vec![op(self.attr(id, "open").unwrap_or("("))];
        row.append(&mut body);
        row.push(op(self.attr(id, "close").unwrap_or(")")));
        MathExpr::Row(row)
    }

    fn table(&self, id: ArenaNodeId, kids: &[ArenaNodeId], cx: Context, depth: usize) -> MathExpr {
        let mut table = Table {
            display: self.flag(id, "displaystyle") == Some(true),
            frame: self.attr(id, "frame").is_some_and(|f| f != "none"),
            gaps: self
                .attr(id, "columnspacing")
                .into_iter()
                .flat_map(str::split_whitespace)
                .filter_map(length)
                .collect(),
            ..Table::default()
        };
        let table_aligns = self.attr(id, "columnalign").map(column_aligns);
        for &row in kids {
            let label = match self.name(row) {
                "mtr" => false,
                "mlabeledtr" => true,
                _ => return MathExpr::Unknown(collapse(&self.text(id))),
            };
            let row_aligns = self.attr(row, "columnalign").map(column_aligns);
            let mut cells = self.elements(row);
            // A label opens its row and prints at the far end.
            if label && !cells.is_empty() {
                cells.rotate_left(1);
            }
            let mut out = Vec::new();
            for (col, &cell) in cells.iter().enumerate() {
                let spans = |name| self.attr(cell, name).is_some_and(|v| v != "1");
                if spans("columnspan") || spans("rowspan") {
                    return MathExpr::Unknown(collapse(&self.text(id)));
                }
                let listed = |list: &Option<Vec<ColAlign>>| {
                    let list = list.as_ref()?;
                    list.get(col).or(list.last()).copied()
                };
                let align = self
                    .attr(cell, "columnalign")
                    .map(|v| column_aligns(v)[0])
                    .or_else(|| listed(&row_aligns))
                    .or_else(|| listed(&table_aligns))
                    .unwrap_or(ColAlign::Center);
                // The first row with the column aligns it.
                if table.aligns.len() == col {
                    table.aligns.push(align);
                }
                out.push(self.row(cell, cx, depth + 1));
            }
            table.rows.push(out);
        }
        let lines = |name, count: usize| -> Vec<bool> {
            let styles: Vec<bool> = self
                .attr(id, name)
                .unwrap_or("none")
                .split_whitespace()
                .map(|style| style != "none")
                .collect();
            let last = styles.last().copied().unwrap_or(false);
            (0..count.saturating_sub(1))
                .map(|i| styles.get(i).copied().unwrap_or(last))
                .collect()
        };
        table.column_lines = lines("columnlines", table.aligns.len());
        table.row_lines = lines("rowlines", table.rows.len());
        MathExpr::Table(table)
    }
}

fn column_aligns(value: &str) -> Vec<ColAlign> {
    let list: Vec<ColAlign> = value
        .split_whitespace()
        .map(|align| match align {
            "left" => ColAlign::Left,
            "right" => ColAlign::Right,
            _ => ColAlign::Center,
        })
        .collect();
    if list.is_empty() {
        vec![ColAlign::Center]
    } else {
        list
    }
}

enum Enclosure {
    Lines(Notation),
    Radical,
}

fn notation(value: &str) -> Option<Enclosure> {
    let mut lines = Notation::default();
    for word in value.split_whitespace() {
        match word {
            "box" | "roundedbox" => {
                lines.top = true;
                lines.bottom = true;
                lines.left = true;
                lines.right = true;
            }
            "top" => lines.top = true,
            "bottom" => lines.bottom = true,
            "left" => lines.left = true,
            "right" => lines.right = true,
            "actuarial" => {
                lines.top = true;
                lines.right = true;
            }
            "madruwb" => {
                lines.bottom = true;
                lines.right = true;
            }
            "horizontalstrike" => lines.horizontal_strike = true,
            "verticalstrike" => lines.vertical_strike = true,
            "updiagonalstrike" => lines.up_diagonal = true,
            "downdiagonalstrike" => lines.down_diagonal = true,
            "radical" => return Some(Enclosure::Radical),
            _ => return None,
        }
    }
    Some(Enclosure::Lines(lines))
}

fn variant(value: &str) -> Option<Variant> {
    Some(match value {
        "normal" => Variant::Normal,
        "bold" => Variant::Bold,
        "italic" => Variant::Italic,
        "bold-italic" => Variant::BoldItalic,
        "double-struck" => Variant::DoubleStruck,
        "script" => Variant::Script,
        "bold-script" => Variant::BoldScript,
        "fraktur" => Variant::Fraktur,
        "bold-fraktur" => Variant::BoldFraktur,
        "sans-serif" => Variant::SansSerif,
        "bold-sans-serif" => Variant::SansSerifBold,
        "sans-serif-italic" => Variant::SansSerifItalic,
        "sans-serif-bold-italic" => Variant::SansSerifBoldItalic,
        "monospace" => Variant::Monospace,
        _ => return None,
    })
}

/// A MathML length in em.
fn length(value: &str) -> Option<f32> {
    let named = match value {
        "veryverythinmathspace" => 1.0,
        "verythinmathspace" => 2.0,
        "thinmathspace" => 3.0,
        "mediummathspace" => 4.0,
        "thickmathspace" => 5.0,
        "verythickmathspace" => 6.0,
        "veryverythickmathspace" => 7.0,
        _ => 0.0,
    };
    if named > 0.0 {
        return Some(named / 18.0);
    }
    let split = value
        .find(|c: char| !matches!(c, '0'..='9' | '.' | '-' | '+'))
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let number: f32 = number.parse().ok()?;
    let em = match unit.trim() {
        "em" => 1.0,
        "ex" => 0.45,
        "px" => 1.0 / 16.0,
        "pt" => 1.0 / 12.0,
        "pc" => 1.0,
        "cm" => 96.0 / 2.54 / 16.0,
        "mm" => 9.6 / 2.54 / 16.0,
        "in" => 6.0,
        "" if number == 0.0 => 0.0,
        _ => return None,
    };
    // Far wider than any page, so a stray value cannot size the picture.
    Some((number * em).clamp(-20.0, 20.0))
}
