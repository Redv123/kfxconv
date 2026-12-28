//! Equations. A MathML `<math>` element parses into a [`MathExpr`] tree, and
//! each format takes what it can show: KFX the drawn shapes of [`kvg`],
//! Markdown LaTeX ([`latex`]), AZW3 the text of [`Math::text`]. The MathML
//! itself travels beside the tree, so EPUB output restates the source.

pub mod kvg;
pub mod latex;
pub mod mathml;

/// An equation, held in [`crate::model::Chapter::math`] by its `Role::Math` node.
#[derive(Debug, Clone, PartialEq)]
pub struct Math {
    /// The `<math>` element as XML, unprefixed and in the MathML namespace.
    pub mathml: String,
    /// Set on a line of its own (`display="block"`).
    pub display: bool,
    /// The author's `alttext`.
    pub alttext: Option<String>,
    pub expr: MathExpr,
}

/// What an `<mi>`, `<mn>` or `<mtext>` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Ident,
    Num,
    Text,
}

/// A `mathvariant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Normal,
    Bold,
    Italic,
    BoldItalic,
    DoubleStruck,
    Script,
    BoldScript,
    Fraktur,
    BoldFraktur,
    SansSerif,
    SansSerifBold,
    SansSerifItalic,
    SansSerifBoldItalic,
    Monospace,
}

/// An `<mo>` with the attributes that move it off the operator dictionary.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Operator {
    pub text: String,
    pub variant: Option<Variant>,
    pub stretchy: Option<bool>,
    pub movable_limits: Option<bool>,
    /// Space before and after, in em.
    pub lspace: Option<f32>,
    pub rspace: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColAlign {
    Left,
    Center,
    Right,
}

/// The lines an `<menclose>` draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Notation {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
    pub horizontal_strike: bool,
    pub vertical_strike: bool,
    pub up_diagonal: bool,
    pub down_diagonal: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    pub rows: Vec<Vec<MathExpr>>,
    /// Per column; a column past the end is centred.
    pub aligns: Vec<ColAlign>,
    /// `columnspacing`: the space after each column, in em.
    pub gaps: Vec<f32>,
    /// Whether a line follows each column and each row.
    pub column_lines: Vec<bool>,
    pub row_lines: Vec<bool>,
    pub frame: bool,
    pub display: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MathExpr {
    Row(Vec<MathExpr>),
    Token {
        kind: TokenKind,
        text: String,
        variant: Variant,
    },
    Op(Operator),
    /// `<msub>`, `<msup>`, `<msubsup>`.
    Scripts {
        base: Box<MathExpr>,
        sub: Option<Box<MathExpr>>,
        sup: Option<Box<MathExpr>>,
    },
    /// `<munder>`, `<mover>`, `<munderover>`.
    Limits {
        base: Box<MathExpr>,
        under: Option<Box<MathExpr>>,
        over: Option<Box<MathExpr>>,
    },
    Frac {
        num: Box<MathExpr>,
        den: Box<MathExpr>,
        /// False for `linethickness="0"`, a binomial.
        line: bool,
    },
    Sqrt(Box<MathExpr>),
    Root {
        radicand: Box<MathExpr>,
        index: Box<MathExpr>,
    },
    Table(Table),
    Enclose(Notation, Box<MathExpr>),
    /// Space kept, nothing drawn.
    Phantom(Box<MathExpr>),
    /// `displaystyle` set on a wrapper.
    Style {
        display: bool,
        body: Box<MathExpr>,
    },
    /// Horizontal space in em.
    Space(f32),
    /// An element with no drawing here. Holds its text.
    Unknown(String),
}

/// How a piece of a row spaces against its neighbours, as TeX classes atoms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Ord,
    /// A large operator or a function name.
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    /// An invisible operator or a space.
    None,
}

impl MathExpr {
    pub(crate) fn empty() -> Self {
        MathExpr::Row(Vec::new())
    }

    pub fn is_empty(&self) -> bool {
        match self {
            MathExpr::Row(items) => items.iter().all(MathExpr::is_empty),
            MathExpr::Token { text, .. } => text.is_empty(),
            MathExpr::Op(op) => op.text.is_empty(),
            MathExpr::Style { body, .. } => body.is_empty(),
            MathExpr::Unknown(text) => text.trim().is_empty(),
            _ => false,
        }
    }

    /// The operator this expression is built around: the `)` of `)²`.
    pub fn core_operator(&self) -> Option<&Operator> {
        match self {
            MathExpr::Op(op) => Some(op),
            MathExpr::Row(items) if items.len() == 1 => items[0].core_operator(),
            MathExpr::Scripts { base, .. } | MathExpr::Limits { base, .. } => base.core_operator(),
            MathExpr::Style { body, .. } => body.core_operator(),
            _ => None,
        }
    }

    fn class(&self) -> Class {
        if let Some(op) = self.core_operator() {
            return operator_class(&op.text);
        }
        match self {
            MathExpr::Space(_) => Class::None,
            MathExpr::Token {
                kind: TokenKind::Ident,
                text,
                ..
            } if text.chars().count() > 1 => Class::Op,
            MathExpr::Scripts { base, .. } | MathExpr::Limits { base, .. } => base.class(),
            MathExpr::Row(items) if items.len() == 1 => items[0].class(),
            _ => Class::Ord,
        }
    }
}

/// The class of each item, a sign with nothing to join read as part of the
/// operand after it.
pub fn classes(items: &[MathExpr]) -> Vec<Class> {
    let mut classes: Vec<Class> = items.iter().map(MathExpr::class).collect();
    // `|x|`: a bar opens where an operand is due, and closes after one.
    let mut previous = Class::None;
    for (item, class) in items.iter().zip(classes.iter_mut()) {
        let expects_operand = !matches!(previous, Class::Ord | Class::Close);
        if *class == Class::Bin && expects_operand {
            *class = Class::Ord;
        }
        if let Some(op) = item.core_operator()
            && is_bar(&op.text)
        {
            *class = if expects_operand {
                Class::Open
            } else {
                Class::Close
            };
        }
        if *class != Class::None {
            previous = *class;
        }
    }
    let mut next = Class::None;
    for class in classes.iter_mut().rev() {
        if *class == Class::Bin
            && matches!(next, Class::None | Class::Rel | Class::Close | Class::Punct)
        {
            *class = Class::Ord;
        }
        if *class != Class::None {
            next = *class;
        }
    }
    classes
}

pub(crate) fn is_bar(text: &str) -> bool {
    matches!(text, "|" | "∣" | "‖" | "∥")
}

/// Function application, invisible times, separator and plus.
pub(crate) fn is_invisible(text: &str) -> bool {
    matches!(text, "" | "\u{2061}" | "\u{2062}" | "\u{2063}" | "\u{2064}")
}

/// A brace, bracket or arc laid over or under what it spans.
pub(crate) fn is_brace(c: char) -> bool {
    matches!(c, '⏞' | '⏟' | '⏜' | '⏝' | '⎴' | '⎵' | '︷' | '︸')
}

pub(crate) fn is_integral(c: char) -> bool {
    matches!(c, '∫'..='∳' | '⨋'..='⨜')
}

/// An operator drawn large in display style.
pub(crate) fn is_large(c: char) -> bool {
    is_integral(c) || matches!(c, '∏'..='∑' | '⋀'..='⋃' | '⨀'..='⨊' | '⨝'..='⨟')
}

/// An operator whose limits move beside it outside display style.
pub(crate) fn has_movable_limits(text: &str) -> bool {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => is_large(c) && !is_integral(c),
        _ => matches!(
            text,
            "lim"
                | "max"
                | "min"
                | "sup"
                | "inf"
                | "lim sup"
                | "lim inf"
                | "limsup"
                | "liminf"
                | "det"
                | "gcd"
                | "Pr"
        ),
    }
}

fn operator_class(text: &str) -> Class {
    if is_invisible(text) {
        return Class::None;
    }
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return match text {
            ":=" | "==" | "!=" | "<=" | ">=" | "->" => Class::Rel,
            _ if text.chars().any(char::is_alphabetic) => Class::Op,
            _ => Class::Ord,
        };
    };
    match c {
        '(' | '[' | '{' | '⟨' | '⌊' | '⌈' | '⟦' | '⟮' | '⦃' | '⦅' => Class::Open,
        ')' | ']' | '}' | '⟩' | '⌋' | '⌉' | '⟧' | '⟯' | '⦄' | '⦆' | '!' => {
            Class::Close
        }
        ',' | ';' => Class::Punct,
        c if is_large(c) => Class::Op,
        '+'
        | '-'
        | '*'
        | '±'
        | '×'
        | '÷'
        | '·'
        | '•'
        | '−'
        | '∓'
        | '∔'
        | '∖'..='∙'
        | '∧'..='∪'
        | '∸'
        | '≀'
        | '⊌'..='⊎'
        | '⊓'..='⊡'
        | '⊹'..='⊽'
        | '⋄'..='⋇'
        | '⋉'..='⋌'
        | '⋎'..='⋏'
        | '⋒'..='⋓'
        | '⨢'..='⨾'
        | '⩀'..='⩓'
        | '†'
        | '‡' => Class::Bin,
        '='
        | '<'
        | '>'
        | ':'
        | '←'..='⇿'
        | '∈'..='∍'
        | '∝'
        | '∣'..='∦'
        | '∴'..='∷'
        | '∹'..='∿'
        | '≁'..='⊋'
        | '⊏'..='⊒'
        | '⊢'..='⊣'
        | '⊦'..='⊸'
        | '⋈'
        | '⋍'
        | '⋐'..='⋑'
        | '⋔'..='⋭'
        | '⟂'
        | '⟵'..='⟿'
        | '⤀'..='⥿'
        | '⩦'..='⫻' => Class::Rel,
        _ => Class::Ord,
    }
}

impl Math {
    /// The equation as a line of text: `x²`, `(a + b)/2`, `√(x + 1)`. `alttext`
    /// stands in where the tree holds no text.
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.expr.write_text(&mut out, true);
        let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
        if out.is_empty() {
            self.alttext.clone().unwrap_or_default()
        } else {
            out
        }
    }

    /// The MathML past `<math`, for a writer with attributes to add.
    pub fn after_tag_name(&self) -> &str {
        self.mathml.strip_prefix("<math").unwrap_or("/>")
    }

    /// What a screen reader says: the author's words, or the text form.
    pub fn spoken(&self) -> String {
        self.alttext.clone().unwrap_or_else(|| self.text())
    }
}

impl MathExpr {
    /// `spaced` sets the operators of a row apart. A script runs them together.
    fn write_text(&self, out: &mut String, spaced: bool) {
        match self {
            MathExpr::Row(items) => {
                let classes = classes(items);
                let mut after_name = false;
                for (item, class) in items.iter().zip(classes) {
                    if class == Class::None {
                        if matches!(item, MathExpr::Space(w) if *w > 0.0) {
                            out.push(' ');
                        }
                        continue;
                    }
                    let apart = spaced && matches!(class, Class::Bin | Class::Rel);
                    let named = matches!(class, Class::Op);
                    if apart
                        || (after_name && !matches!(class, Class::Open | Class::Close))
                        || (named && out.ends_with(char::is_alphanumeric))
                    {
                        out.push(' ');
                    }
                    item.write_text(out, spaced);
                    if apart || (spaced && class == Class::Punct) {
                        out.push(' ');
                    }
                    after_name = named;
                }
            }
            MathExpr::Token { text, .. } => out.push_str(text),
            MathExpr::Op(op) => {
                if !is_invisible(&op.text) {
                    out.push_str(if op.text == "-" { "−" } else { &op.text });
                }
            }
            MathExpr::Scripts { base, sub, sup } => {
                base.write_operand(out);
                if let Some(sub) = sub {
                    sub.write_script(out, '_', subscript);
                }
                if let Some(sup) = sup {
                    sup.write_script(out, '^', superscript);
                }
            }
            MathExpr::Limits { base, under, over } => {
                base.write_text(out, spaced);
                if let Some(mark) = over.as_deref().and_then(MathExpr::accent)
                    && under.is_none()
                {
                    out.push(mark);
                    return;
                }
                let label = |mark: &Option<Box<MathExpr>>| {
                    mark.clone().filter(|mark| {
                        mark.core_operator()
                            .is_none_or(|op| !op.text.chars().all(is_brace))
                    })
                };
                if let Some(under) = label(under) {
                    under.write_script(out, '_', subscript);
                }
                if let Some(over) = label(over) {
                    over.write_script(out, '^', superscript);
                }
            }
            MathExpr::Frac { num, den, line } => {
                num.write_operand(out);
                out.push(if *line { '/' } else { ' ' });
                den.write_operand(out);
            }
            MathExpr::Sqrt(body) => {
                out.push('√');
                body.write_operand(out);
            }
            MathExpr::Root { radicand, index } => {
                let mut degree = String::new();
                index.write_text(&mut degree, false);
                match degree.trim() {
                    "3" => out.push('∛'),
                    "4" => out.push('∜'),
                    degree => {
                        match degree.chars().map(superscript).collect::<Option<String>>() {
                            Some(raised) => out.push_str(&raised),
                            None => {
                                out.push('[');
                                out.push_str(degree);
                                out.push(']');
                            }
                        }
                        out.push('√');
                    }
                }
                radicand.write_operand(out);
            }
            MathExpr::Table(table) => {
                for (r, row) in table.rows.iter().enumerate() {
                    if r > 0 {
                        out.push_str("; ");
                    }
                    for (c, cell) in row.iter().enumerate() {
                        if c > 0 {
                            out.push(' ');
                        }
                        cell.write_text(out, spaced);
                    }
                }
            }
            MathExpr::Enclose(_, body) | MathExpr::Style { body, .. } => {
                body.write_text(out, spaced)
            }
            MathExpr::Phantom(_) | MathExpr::Space(_) => out.push(' '),
            MathExpr::Unknown(text) => out.push_str(text),
        }
    }

    /// The text of a piece that binds to its neighbour, bracketed where it is
    /// more than one operand.
    fn write_operand(&self, out: &mut String) {
        let mut inner = String::new();
        self.write_text(&mut inner, true);
        let inner = inner.trim();
        if self.is_compound() {
            out.push('(');
            out.push_str(inner);
            out.push(')');
        } else {
            out.push_str(inner);
        }
    }

    fn is_compound(&self) -> bool {
        match self {
            MathExpr::Row(items) => {
                let classes = classes(items);
                let shown: Vec<usize> = (0..items.len())
                    .filter(|&i| classes[i] != Class::None)
                    .collect();
                match shown[..] {
                    [] => false,
                    [only] => items[only].is_compound(),
                    // One bracketed group already reads as one operand.
                    [first, .., last] => {
                        classes[first] != Class::Open
                            || classes[last] != Class::Close
                            || shown[1..shown.len() - 1]
                                .iter()
                                .any(|&i| matches!(classes[i], Class::Open | Class::Close))
                    }
                }
            }
            MathExpr::Frac { line, .. } => *line,
            MathExpr::Style { body, .. } => body.is_compound(),
            _ => false,
        }
    }

    fn write_script(&self, out: &mut String, mark: char, map: fn(char) -> Option<char>) {
        let mut inner = String::new();
        self.write_text(&mut inner, false);
        let inner = inner.trim();
        if inner.is_empty() {
            return;
        }
        if let Some(mapped) = inner.chars().map(map).collect::<Option<String>>() {
            out.push_str(&mapped);
            return;
        }
        out.push(mark);
        if inner.chars().nth(1).is_some() {
            out.push('(');
            out.push_str(inner);
            out.push(')');
        } else {
            out.push_str(inner);
        }
    }

    /// The combining mark of a lone accent set over a base.
    pub(crate) fn accent(&self) -> Option<char> {
        let text = match self {
            MathExpr::Op(op) => &op.text,
            MathExpr::Token { text, .. } => text,
            MathExpr::Row(items) if items.len() == 1 => return items[0].accent(),
            MathExpr::Style { body, .. } => return body.accent(),
            _ => return None,
        };
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return None;
        };
        Some(match c {
            '^' | 'ˆ' | '\u{302}' => '\u{302}',
            '~' | '˜' | '\u{303}' => '\u{303}',
            '¯' | '‾' | '_' | 'ˉ' | '―' | '─' | '\u{304}' | '\u{305}' | '\u{332}' => {
                '\u{305}'
            }
            '˘' | '\u{306}' => '\u{306}',
            '.' | '˙' | '\u{307}' => '\u{307}',
            '¨' | '\u{308}' => '\u{308}',
            '˚' | '\u{30A}' => '\u{30A}',
            'ˇ' | '\u{30C}' => '\u{30C}',
            '´' | '\u{301}' => '\u{301}',
            '`' | '\u{300}' => '\u{300}',
            '→' | '⃗' => '\u{20D7}',
            '\u{20DB}' => '\u{20DB}',
            _ => return None,
        })
    }
}

fn subscript(c: char) -> Option<char> {
    Some(match c {
        '0'..='9' => char::from_u32('₀' as u32 + (c as u32 - '0' as u32))?,
        '+' => '₊',
        '-' | '−' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'i' => 'ᵢ',
        'j' => 'ⱼ',
        'k' => 'ₖ',
        'm' => 'ₘ',
        'n' => 'ₙ',
        'o' => 'ₒ',
        'r' => 'ᵣ',
        't' => 'ₜ',
        'x' => 'ₓ',
        _ => return None,
    })
}

fn superscript(c: char) -> Option<char> {
    Some(match c {
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '0' | '4'..='9' => char::from_u32('⁰' as u32 + (c as u32 - '0' as u32))?,
        '+' => '⁺',
        '-' | '−' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'i' => 'ⁱ',
        'n' => 'ⁿ',
        // A prime stands raised already.
        '′' | '″' | '‴' | '°' => c,
        '\'' => '′',
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
