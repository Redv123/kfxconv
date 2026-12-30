//! [`Math`] into LaTeX, for Markdown.

use super::{Class, ColAlign, Math, MathExpr, Table, TokenKind, Variant, classes, is_invisible};

/// `$…$`, or `$$…$$` on lines of its own for a display equation.
pub fn to_latex(math: &Math) -> String {
    let mut body = String::new();
    write(&math.expr, &mut body);
    let body = body.trim();
    if math.display {
        format!("$$\n{body}\n$$")
    } else {
        format!("${body}$")
    }
}

fn latex(expr: &MathExpr) -> String {
    let mut out = String::new();
    write(expr, &mut out);
    out.trim().to_string()
}

/// Write a command, or a symbol, apart from a letter that would join it.
fn push(out: &mut String, piece: &str) {
    if piece.starts_with(char::is_alphabetic) && ends_in_command(out) {
        out.push(' ');
    }
    out.push_str(piece);
}

fn ends_in_command(out: &str) -> bool {
    let name = out.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    name.len() < out.len() && name.ends_with('\\') && !name.ends_with("\\\\")
}

fn write(expr: &MathExpr, out: &mut String) {
    match expr {
        MathExpr::Row(items) => write_row(items, out),
        MathExpr::Token {
            kind,
            text,
            variant,
        } => write_token(*kind, text, *variant, out),
        MathExpr::Op(op) => {
            if !is_invisible(&op.text) {
                write_operator(&op.text, out);
            }
        }
        MathExpr::Scripts { base, sub, sup } => {
            push(out, &base_group(&latex(base)));
            write_scripts(sub.as_deref(), sup.as_deref(), out);
        }
        MathExpr::Limits { base, under, over } => {
            write_limits(base, under.as_deref(), over.as_deref(), out)
        }
        MathExpr::Frac { num, den, line } => {
            push(
                out,
                if *line {
                    "\\frac"
                } else {
                    "\\genfrac{}{}{0pt}{}"
                },
            );
            braced(num, out);
            braced(den, out);
        }
        MathExpr::Sqrt(body) => {
            push(out, "\\sqrt");
            braced(body, out);
        }
        MathExpr::Root { radicand, index } => {
            push(out, "\\sqrt[");
            out.push_str(&latex(index));
            out.push(']');
            braced(radicand, out);
        }
        MathExpr::Table(table) => write_array(table, out),
        MathExpr::Enclose(lines, body) => {
            let command = if lines.up_diagonal || lines.down_diagonal || lines.horizontal_strike {
                "\\cancel"
            } else if lines.top && lines.bottom && lines.left && lines.right {
                "\\boxed"
            } else if lines.top {
                "\\overline"
            } else if lines.bottom {
                "\\underline"
            } else {
                ""
            };
            push(out, command);
            braced(body, out);
        }
        MathExpr::Phantom(body) => {
            push(out, "\\phantom");
            braced(body, out);
        }
        MathExpr::Style { display, body } => {
            out.push('{');
            out.push_str(if *display {
                "\\displaystyle"
            } else {
                "\\textstyle"
            });
            write(body, out);
            out.push('}');
        }
        MathExpr::Space(width) => out.push_str(match *width {
            w if w >= 1.5 => "\\qquad ",
            w if w >= 0.75 => "\\quad ",
            w if w >= 0.25 => "\\;",
            w if w > 0.0 => "\\,",
            w if w < 0.0 => "\\!",
            _ => "",
        }),
        MathExpr::Unknown(text) => write_text(text, out),
    }
}

/// A row, its fences paired where what stands between them is tall.
fn write_row(items: &[MathExpr], out: &mut String) {
    if let [MathExpr::Op(open), MathExpr::Table(table), rest @ ..] = items
        && let Some(close) = match rest {
            [] => Some(""),
            [MathExpr::Op(close)] => Some(close.text.as_str()),
            _ => None,
        }
        && let Some(environment) = matrix_environment(&open.text, close)
        && table.column_lines.iter().all(|line| !line)
    {
        write_environment(environment, None, table, out);
        return;
    }
    if let [
        MathExpr::Op(open),
        MathExpr::Frac {
            num,
            den,
            line: false,
        },
        MathExpr::Op(close),
    ] = items
        && open.text == "("
        && close.text == ")"
    {
        push(out, "\\binom");
        braced(num, out);
        braced(den, out);
        return;
    }
    let classes = classes(items);
    // Each opening fence with the closing one that answers it.
    let mut pairs = vec![None; items.len()];
    let mut open = Vec::new();
    for (i, class) in classes.iter().enumerate() {
        match class {
            Class::Open => open.push(i),
            Class::Close if !is_factorial(&items[i]) => {
                if let Some(start) = open.pop()
                    && items[start + 1..i].iter().any(is_tall)
                {
                    pairs[start] = Some("\\left");
                    pairs[i] = Some("\\right");
                }
            }
            _ => {}
        }
    }
    // A brace over cases has no answer.
    if let [only] = open[..]
        && items[only + 1..].iter().any(is_tall)
    {
        pairs[only] = Some("\\left");
        for (item, sizing) in items.iter().zip(pairs) {
            write_sized(item, sizing, out);
        }
        out.push_str("\\right.");
        return;
    }
    for (item, sizing) in items.iter().zip(pairs) {
        write_sized(item, sizing, out);
    }
}

fn write_sized(item: &MathExpr, sizing: Option<&str>, out: &mut String) {
    let Some(sizing) = sizing else {
        return push(out, &{
            let mut piece = String::new();
            write(item, &mut piece);
            piece
        });
    };
    out.push_str(sizing);
    if item
        .core_operator()
        .is_some_and(|op| is_invisible(&op.text))
    {
        out.push('.');
    }
    write(item, out);
}

fn is_factorial(item: &MathExpr) -> bool {
    item.core_operator().is_some_and(|op| op.text == "!")
}

fn is_tall(expr: &MathExpr) -> bool {
    match expr {
        MathExpr::Row(items) => items.iter().any(is_tall),
        MathExpr::Frac { .. } | MathExpr::Table(_) => true,
        MathExpr::Limits { base, .. } => base
            .core_operator()
            .is_some_and(|op| op.text.chars().all(super::is_large)),
        MathExpr::Scripts { base, .. } => is_tall(base),
        MathExpr::Sqrt(body) | MathExpr::Enclose(_, body) | MathExpr::Style { body, .. } => {
            is_tall(body)
        }
        _ => false,
    }
}

fn matrix_environment(open: &str, close: &str) -> Option<&'static str> {
    Some(match (open, close) {
        ("(", ")") => "pmatrix",
        ("[", "]") => "bmatrix",
        ("{", "}") => "Bmatrix",
        ("{", "") => "cases",
        ("|" | "∣", "|" | "∣") => "vmatrix",
        ("‖" | "∥", "‖" | "∥") => "Vmatrix",
        _ => return None,
    })
}

fn write_array(table: &Table, out: &mut String) {
    let plain = table.aligns.iter().all(|&a| a == ColAlign::Center)
        && !table.column_lines.iter().any(|&line| line);
    if plain {
        return write_environment("matrix", None, table, out);
    }
    let mut columns = String::new();
    for (i, align) in table.aligns.iter().enumerate() {
        columns.push(match align {
            ColAlign::Left => 'l',
            ColAlign::Center => 'c',
            ColAlign::Right => 'r',
        });
        if table.column_lines.get(i) == Some(&true) {
            columns.push('|');
        }
    }
    write_environment("array", Some(&columns), table, out);
}

fn write_environment(name: &str, columns: Option<&str>, table: &Table, out: &mut String) {
    out.push_str(&format!("\\begin{{{name}}}"));
    if let Some(columns) = columns {
        out.push_str(&format!("{{{columns}}}"));
    }
    for (r, row) in table.rows.iter().enumerate() {
        if r > 0 {
            out.push_str(" \\\\ ");
            if table.row_lines.get(r - 1) == Some(&true) {
                out.push_str("\\hline ");
            }
        } else {
            out.push(' ');
        }
        for (c, cell) in row.iter().enumerate() {
            if c > 0 {
                out.push_str(" & ");
            }
            out.push_str(&latex(cell));
        }
    }
    out.push_str(&format!(" \\end{{{name}}}"));
}

fn write_limits(
    base: &MathExpr,
    under: Option<&MathExpr>,
    over: Option<&MathExpr>,
    out: &mut String,
) {
    let core = base.core_operator().map(|op| op.text.as_str());
    let name = match base {
        MathExpr::Token { text, .. } => Some(text.as_str()),
        _ => core,
    };
    if name.is_some_and(super::has_movable_limits)
        || core.is_some_and(|t| t.chars().all(super::is_large) && !t.is_empty())
    {
        write(base, out);
        if core.is_some_and(|t| t.chars().all(super::is_integral)) {
            out.push_str("\\limits");
        }
        return write_scripts(under, over, out);
    }
    let symbol = |expr: &MathExpr| expr.core_operator().map(|op| op.text.clone());
    if let (None, Some(over)) = (under, over) {
        let wide = latex(base).len() > 1;
        let command = match (over.accent(), symbol(over).as_deref()) {
            (Some('\u{302}'), _) if wide => "\\widehat",
            (Some('\u{303}'), _) if wide => "\\widetilde",
            (Some('\u{305}'), _) if wide => "\\overline",
            (Some('\u{20D7}'), _) if wide => "\\overrightarrow",
            (Some('\u{302}'), _) => "\\hat",
            (Some('\u{303}'), _) => "\\tilde",
            (Some('\u{305}'), _) => "\\bar",
            (Some('\u{20D7}'), _) => "\\vec",
            (Some('\u{306}'), _) => "\\breve",
            (Some('\u{307}'), _) => "\\dot",
            (Some('\u{308}'), _) => "\\ddot",
            (Some('\u{30A}'), _) => "\\mathring",
            (Some('\u{30C}'), _) => "\\check",
            (Some('\u{301}'), _) => "\\acute",
            (Some('\u{300}'), _) => "\\grave",
            (_, Some("⏞" | "︷")) => "\\overbrace",
            (_, Some("⏜" | "⌢" | "︵")) => "\\overset{\\frown}",
            _ => "",
        };
        if !command.is_empty() {
            push(out, command);
            return braced(base, out);
        }
    }
    if let (Some(under), None) = (under, over) {
        let command = match symbol(under).as_deref() {
            Some("_" | "¯" | "‾" | "\u{332}" | "―") => "\\underline",
            Some("⏟" | "︸") => "\\underbrace",
            _ => "",
        };
        if !command.is_empty() {
            push(out, command);
            return braced(base, out);
        }
    }
    // A brace takes its label as a script, not as a stacked line.
    if let MathExpr::Limits { over: brace, .. } = base
        && let Some(over) = over
        && under.is_none()
        && brace.as_deref().and_then(symbol).as_deref() == Some("⏞")
    {
        write(base, out);
        return write_scripts(None, Some(over), out);
    }
    if let MathExpr::Limits { under: brace, .. } = base
        && let Some(under) = under
        && over.is_none()
        && brace.as_deref().and_then(symbol).as_deref() == Some("⏟")
    {
        write(base, out);
        return write_scripts(Some(under), None, out);
    }
    if let Some(under) = under {
        push(out, "\\underset");
        braced(under, out);
        out.push('{');
    }
    if let Some(over) = over {
        push(out, "\\overset");
        braced(over, out);
        braced(base, out);
    } else {
        push(out, &latex(base));
    }
    if under.is_some() {
        out.push('}');
    }
}

fn write_scripts(sub: Option<&MathExpr>, sup: Option<&MathExpr>, out: &mut String) {
    if let Some(sub) = sub {
        out.push('_');
        out.push_str(&group(&latex(sub)));
    }
    if let Some(sup) = sup {
        let sup = latex(sup);
        if !sup.is_empty() && sup.chars().all(|c| c == '\'') {
            out.push_str(&sup);
        } else {
            out.push('^');
            out.push_str(&group(&sup));
        }
    }
}

fn braced(expr: &MathExpr, out: &mut String) {
    out.push('{');
    out.push_str(&latex(expr));
    out.push('}');
}

/// One character or one command stands as it is after `_` and `^`.
fn group(latex: &str) -> String {
    if latex.chars().count() == 1 || is_command(latex) {
        latex.to_string()
    } else {
        format!("{{{latex}}}")
    }
}

/// A base keeps a command with its argument together: `\mathbf{x}^2`.
fn base_group(latex: &str) -> String {
    let argument = latex.strip_prefix('\\').is_some_and(|rest| {
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        rest.starts_with('{') && rest.ends_with('}') && rest.matches('{').count() == 1
    });
    let number = latex.chars().all(|c| c.is_ascii_digit() || c == '.');
    if argument || number {
        latex.to_string()
    } else {
        group(latex)
    }
}

fn is_command(latex: &str) -> bool {
    latex.strip_prefix('\\').is_some_and(|name| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphabetic())
            || name.chars().count() == 1
    })
}

fn write_token(kind: TokenKind, text: &str, variant: Variant, out: &mut String) {
    if kind == TokenKind::Text {
        return write_text(text, out);
    }
    if kind == TokenKind::Ident && is_function(text) {
        push(out, &format!("\\{text}"));
        return;
    }
    let single = text.chars().count() == 1;
    let command = match variant {
        Variant::Normal if kind == TokenKind::Ident && !text.is_empty() => {
            // An upright letter differs from the italic one LaTeX sets.
            if text.chars().all(char::is_alphabetic) {
                "\\mathrm"
            } else {
                ""
            }
        }
        Variant::Normal => "",
        Variant::Italic if single => "",
        Variant::Italic => "\\mathit",
        Variant::Bold => "\\mathbf",
        Variant::BoldItalic => "\\boldsymbol",
        Variant::DoubleStruck => "\\mathbb",
        Variant::Script | Variant::BoldScript => "\\mathcal",
        Variant::Fraktur | Variant::BoldFraktur => "\\mathfrak",
        Variant::SansSerif
        | Variant::SansSerifBold
        | Variant::SansSerifItalic
        | Variant::SansSerifBoldItalic => "\\mathsf",
        Variant::Monospace => "\\mathtt",
    };
    if command.is_empty() {
        write_symbols(text, out);
        return;
    }
    push(out, command);
    out.push('{');
    write_symbols(text, out);
    out.push('}');
}

fn write_operator(text: &str, out: &mut String) {
    if is_function(text) {
        return push(out, &format!("\\{text}"));
    }
    if text.chars().count() > 1 && text.chars().any(char::is_alphabetic) {
        return push(out, &format!("\\operatorname{{{text}}}"));
    }
    write_symbols(text, out);
}

fn write_text(text: &str, out: &mut String) {
    if text.is_empty() {
        return;
    }
    out.push_str("\\text{");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            '{' | '}' | '$' | '%' | '&' | '#' | '_' => {
                out.push('\\');
                out.push(c);
            }
            '\u{a0}' => out.push(' '),
            _ => out.push(c),
        }
    }
    out.push('}');
}

/// The rest of Unicode passes through: the renderers of Markdown read it.
fn write_symbols(text: &str, out: &mut String) {
    for c in text.chars() {
        if let Some(command) = symbol(c) {
            push(out, command);
            continue;
        }
        match c {
            '\\' => push(out, "\\backslash"),
            '~' => push(out, "\\sim"),
            '^' => push(out, "\\wedge"),
            '{' | '}' | '$' | '%' | '&' | '#' | '_' => {
                out.push('\\');
                out.push(c);
            }
            '\u{a0}' => out.push('~'),
            _ => push(out, c.encode_utf8(&mut [0; 4])),
        }
    }
}

fn is_function(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "sinh"
            | "cosh"
            | "tanh"
            | "coth"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "log"
            | "ln"
            | "lg"
            | "exp"
            | "lim"
            | "max"
            | "min"
            | "sup"
            | "inf"
            | "limsup"
            | "liminf"
            | "det"
            | "gcd"
            | "deg"
            | "dim"
            | "ker"
            | "arg"
            | "hom"
            | "Pr"
    )
}

fn symbol(c: char) -> Option<&'static str> {
    Some(match c {
        '∑' => "\\sum",
        '∏' => "\\prod",
        '∐' => "\\coprod",
        '∫' => "\\int",
        '∬' => "\\iint",
        '∭' => "\\iiint",
        '∮' => "\\oint",
        '⋃' => "\\bigcup",
        '⋂' => "\\bigcap",
        '⋁' => "\\bigvee",
        '⋀' => "\\bigwedge",
        '⨁' => "\\bigoplus",
        '⨂' => "\\bigotimes",
        '−' => "-",
        '×' => "\\times",
        '÷' => "\\div",
        '⋅' | '·' => "\\cdot",
        '∗' => "*",
        '∘' => "\\circ",
        '±' => "\\pm",
        '∓' => "\\mp",
        '≤' => "\\leq",
        '≥' => "\\geq",
        '≠' => "\\neq",
        '≈' => "\\approx",
        '≡' => "\\equiv",
        '≅' => "\\cong",
        '∼' => "\\sim",
        '∝' => "\\propto",
        '≪' => "\\ll",
        '≫' => "\\gg",
        '→' => "\\to",
        '←' => "\\leftarrow",
        '↔' => "\\leftrightarrow",
        '⇒' => "\\Rightarrow",
        '⇐' => "\\Leftarrow",
        '⇔' => "\\Leftrightarrow",
        '↦' => "\\mapsto",
        '⟶' => "\\longrightarrow",
        '∞' => "\\infty",
        '∂' => "\\partial",
        '∇' => "\\nabla",
        '∈' => "\\in",
        '∉' => "\\notin",
        '∋' => "\\ni",
        '⊂' => "\\subset",
        '⊆' => "\\subseteq",
        '⊃' => "\\supset",
        '⊇' => "\\supseteq",
        '∪' => "\\cup",
        '∩' => "\\cap",
        '∅' => "\\emptyset",
        '∖' => "\\setminus",
        '∀' => "\\forall",
        '∃' => "\\exists",
        '¬' => "\\neg",
        '∧' => "\\wedge",
        '∨' => "\\vee",
        '⊕' => "\\oplus",
        '⊗' => "\\otimes",
        '⊥' => "\\perp",
        '∥' | '‖' => "\\|",
        '∣' => "|",
        '…' => "\\ldots",
        '⋯' => "\\cdots",
        '⋮' => "\\vdots",
        '⋱' => "\\ddots",
        '∠' => "\\angle",
        '△' => "\\triangle",
        '°' => "{}^\\circ",
        '′' => "'",
        '″' => "''",
        '‴' => "'''",
        '⟨' => "\\langle",
        '⟩' => "\\rangle",
        '⌊' => "\\lfloor",
        '⌋' => "\\rfloor",
        '⌈' => "\\lceil",
        '⌉' => "\\rceil",
        'ℝ' => "\\mathbb{R}",
        'ℕ' => "\\mathbb{N}",
        'ℤ' => "\\mathbb{Z}",
        'ℚ' => "\\mathbb{Q}",
        'ℂ' => "\\mathbb{C}",
        'ℓ' => "\\ell",
        'ℏ' => "\\hbar",
        _ => return None,
    })
}
