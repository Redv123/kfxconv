use super::kvg::{self, Drawing, PathBundles, PathRef};
use super::latex::to_latex;
use super::mathml;

fn draw(source: &str, paths: &mut PathBundles) -> Option<Drawing> {
    let math = mathml::parse(&format!("<math>{source}</math>")).unwrap();
    kvg::draw(&math, paths)
}

#[test]
fn equations_read_as_a_line_of_text_and_as_latex() {
    for (source, text, latex) in [
        (
            "<mi>x</mi><mo>=</mo><mfrac><mrow><mo>-</mo><mi>b</mi></mrow><mrow><mn>2</mn><mi>a</mi></mrow></mfrac>",
            "x = (−b)/(2a)",
            r"$x=\frac{-b}{2a}$",
        ),
        (
            "<mi>sin</mi><mo>&#x2061;</mo><mi>θ</mi>",
            "sin θ",
            r"$\sin θ$",
        ),
        (
            "<munderover><mo>∑</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi></munderover><msup><mi>i</mi><mn>2</mn></msup>",
            "∑ᵢ₌₁ⁿ i²",
            r"$\sum_{i=1}^ni^2$",
        ),
        (
            "<mroot><mi>x</mi><mn>3</mn></mroot><mo>+</mo><msqrt><mn>1</mn><mo>+</mo><mi>y</mi></msqrt>",
            "∛x + √(1 + y)",
            r"$\sqrt[3]{x}+\sqrt{1+y}$",
        ),
        (
            "<mo>(</mo><mtable><mtr><mtd><mi>a</mi></mtd><mtd><mi>b</mi></mtd></mtr><mtr><mtd><mi>c</mi></mtd><mtd><mi>d</mi></mtd></mtr></mtable><mo>)</mo>",
            "(a b; c d)",
            r"$\begin{pmatrix} a & b \\ c & d \end{pmatrix}$",
        ),
        (
            "<mo>(</mo><mfrac linethickness='0'><mi>n</mi><mi>k</mi></mfrac><mo>)</mo>",
            "(n k)",
            r"$\binom{n}{k}$",
        ),
        (
            "<mover><mi>v</mi><mo>→</mo></mover><mo>,</mo><mi mathvariant='double-struck'>R</mi>",
            "v⃗, R",
            r"$\vec{v},\mathbb{R}$",
        ),
        // An annotation restates the equation and is not part of it.
        (
            "<semantics><mi>x</mi><annotation encoding='application/x-tex'>x</annotation></semantics>",
            "x",
            "$x$",
        ),
    ] {
        let math = mathml::parse(&format!("<math>{source}</math>")).unwrap();
        assert_eq!(math.text(), text, "{source}");
        let written = to_latex(&math);
        let written = written.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(written, latex, "{source}");
    }
}

/// Kindle draws a path of one upright rectangle from its first point rightward
/// and upward, whichever corner that is.
#[test]
fn a_rectangle_starts_at_its_lower_left_corner() {
    for source in [
        "<mo>-</mo><mn>1</mn>",
        "<mo>|</mo><mi>x</mi><mo>|</mo>",
        "<mfrac><mn>1</mn><mn>2</mn></mfrac>",
        "<msqrt><mi>x</mi></msqrt>",
    ] {
        let mut paths = PathBundles::default();
        let drawing = draw(source, &mut paths).unwrap();
        let mut rectangles = 0;
        for shape in &drawing.shapes {
            let path = match &shape.path {
                PathRef::Bundled { bundle, index } => &paths.bundles()[*bundle][*index],
                PathRef::Inline(path) => path,
            };
            let Some((4.0, points)) = path.split_last().map(|(l, p)| (*l, p)) else {
                panic!("an open path in {source}");
            };
            if points.len() > 15 {
                continue;
            }
            rectangles += 1;
            let corners: Vec<_> = points.chunks(3).map(|p| (p[1], p[2])).collect();
            let (x, y) = corners[0];
            assert!(
                corners.iter().all(|c| c.0 >= x && c.1 >= y),
                "{source}: {corners:?}"
            );
            assert_eq!(corners.last(), corners.first(), "{source}");
            assert_eq!(corners[1].1, y, "{source}: along the bottom first");
        }
        assert!(rectangles > 0, "{source} has no rectangle to check");
    }
}

/// An 11th-generation Paperwhite crashes on a larger bundle.
#[test]
fn a_path_bundle_stays_under_its_limit() {
    let mut paths = PathBundles::default();
    for c in ('!'..='~').chain('α'..='ω').chain('∀'..='⋿') {
        let c = match c {
            '<' => "&lt;".to_string(),
            '&' => "&amp;".to_string(),
            c => c.to_string(),
        };
        draw(&format!("<mi>{c}</mi>"), &mut paths);
    }
    assert!(paths.bundles().len() > 1);
    for bundle in paths.bundles() {
        assert!(bundle.iter().map(Vec::len).sum::<usize>() <= 6000);
    }
}
