//! Transform ArenaDom to Chapter.

use html5ever::ns;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

use super::arena::{ArenaDom, ArenaNodeData, ArenaNodeId, Attribute};
use super::element_ref::{ElementRef, PseudoElement};
use super::is_html_whitespace;
use crate::math::mathml;
use crate::model::role_map::element_to_role_known;
use crate::model::{Chapter, Generated, Node, NodeId, Role, TextRange};
use crate::style::{
    CascadeIndex, CascadeScratch, ComputedStyle, Display, Float, Length, Origin, Stylesheet,
    TextAlign, WhiteSpace, compute_first_style, compute_generated_text, compute_styles_indexed,
    dimension_attr, inherit_from_parent,
};

/// User agent stylesheet.
const UA_CSS: &str = include_str!("data/styles.css");

pub fn user_agent_stylesheet() -> Stylesheet {
    // `UA_CSS` is parsed once per thread and cloned for each call.
    thread_local! {
        static UA_STYLESHEET: Stylesheet = Stylesheet::parse(UA_CSS);
    }
    UA_STYLESHEET.with(|ua| ua.clone())
}

/// The language an element states. `lang` is also `xml:lang`'s local name, and
/// wins over it where the two differ, as in Kindle Previewer's conversions.
fn lang_attribute(attrs: &[Attribute]) -> Option<&str> {
    let stated = |plain: bool| {
        attrs
            .iter()
            .find(|a| {
                &*a.name.local == "lang" && (a.name.ns == ns!()) == plain && !a.value.is_empty()
            })
            .map(|a| &*a.value)
    };
    stated(true).or_else(|| stated(false))
}

/// U+FFFC, the character an image or an inline-block counts as on its line.
const OBJECT: char = '\u{FFFC}';

/// The collapsible `' '` ending `node`'s text, kept or trimmed by what follows it.
#[derive(Clone, Copy)]
struct PendingSpace {
    node: NodeId,
    segment_break: bool,
}

/// White-space collapsing state across one inline formatting context.
#[derive(Clone, Copy, Default)]
struct InlineRun {
    /// The last character laid on the current line; `None` at a line start.
    last: Option<char>,
    pending: Option<PendingSpace>,
}

/// Context for the transform operation.
struct TransformContext<'a> {
    dom: &'a ArenaDom,
    /// Rules bucketed by their rightmost selector, built once per chapter.
    cascade_index: CascadeIndex<'a>,
    /// Reusable candidate list + selector caches, shared across every element.
    cascade_scratch: CascadeScratch,
    chapter: Chapter,
    /// Map from ArenaNodeId to Chapter NodeId
    node_map: std::collections::HashMap<ArenaNodeId, NodeId>,
    run: InlineRun,
    /// The inlines `::first-letter` rules made, which take no second one.
    first_letters: std::collections::HashSet<NodeId>,
    /// The outermost elements `display: none` drops.
    hidden: Vec<ArenaNodeId>,
}

impl<'a> TransformContext<'a> {
    fn new(dom: &'a ArenaDom, stylesheets: &'a [(Stylesheet, Origin)]) -> Self {
        Self {
            dom,
            cascade_index: CascadeIndex::build(stylesheets),
            cascade_scratch: CascadeScratch::default(),
            chapter: Chapter::new(),
            node_map: std::collections::HashMap::new(),
            run: InlineRun::default(),
            first_letters: std::collections::HashSet::new(),
            hidden: Vec::new(),
        }
    }

    /// Transform the DOM to IR, and list the elements left out as hidden.
    fn transform(mut self) -> (Chapter, Vec<ArenaNodeId>) {
        // Find the body element, or use document root
        let body = self.dom.find_by_tag("body").unwrap_or(self.dom.document());

        // The `lang` attribute of `<html>`, if any.
        let html_id_opt = self.dom.find_by_tag("html");
        let html_lang = html_id_opt.and_then(|html_id| {
            if let Some(node) = self.dom.get(html_id)
                && let ArenaNodeData::Element { attrs, .. } = &node.data
            {
                return lang_attribute(attrs).map(str::to_string);
            }
            None
        });

        // `html_style` is the parent context `body_style` inherits from.
        let html_style = html_id_opt.map(|html_id| {
            let elem_ref = ElementRef::new(self.dom, html_id);
            compute_styles_indexed(
                elem_ref,
                &self.cascade_index,
                None,
                Display::Block,
                &mut self.chapter.styles,
                &mut self.cascade_scratch,
            )
        });

        // `body_style` is the parent context of every child of `body`.
        let mut body_style = {
            let elem_ref = ElementRef::new(self.dom, body);
            compute_styles_indexed(
                elem_ref,
                &self.cascade_index,
                html_style.as_ref(),
                Display::Block,
                &mut self.chapter.styles,
                &mut self.cascade_scratch,
            )
        };

        // `html_lang` applies where `body` states no language of its own.
        if let Some(lang) = html_lang
            && body_style.language.is_none()
        {
            body_style.language = Some(lang);
        }

        // `body`'s `id` lands on `NodeId::ROOT`, where a link to the body resolves.
        if let Some(node) = self.dom.get(body)
            && let ArenaNodeData::Element { attrs, .. } = &node.data
        {
            for attr in attrs {
                if &*attr.name.local == "id" && !attr.value.is_empty() {
                    self.chapter.semantics.set_id(NodeId::ROOT, &attr.value);
                    break;
                }
            }
        }

        // `NodeId::ROOT` carries all of `body_style`, `background` and other
        // non-inherited properties included.
        let root_style = self.chapter.styles.intern(body_style.clone());
        if let Some(root) = self.chapter.node_mut(NodeId::ROOT) {
            root.style = root_style;
        }

        // Process body's children as children of IR root, inheriting body's style
        self.process_contents(body, NodeId::ROOT, &body_style);
        self.break_line();
        self.style_first_letter(body, NodeId::ROOT);

        (self.chapter, self.hidden)
    }

    /// Process children of a DOM element, between the text its `::before` and
    /// `::after` generate.
    fn process_contents(&mut self, dom_id: ArenaNodeId, ir_id: NodeId, style: &ComputedStyle) {
        self.generate_text(dom_id, PseudoElement::Before, ir_id, style);
        self.process_children(dom_id, ir_id, Some(style));
        self.generate_text(dom_id, PseudoElement::After, ir_id, style);
    }

    /// Append the text of `dom_id`'s `pseudo`, if it has any, to `ir_parent`:
    /// an inline, or a block of its own, holding one node marked as generated.
    fn generate_text(
        &mut self,
        dom_id: ArenaNodeId,
        pseudo: PseudoElement,
        ir_parent: NodeId,
        elem_style: &ComputedStyle,
    ) {
        let Some((style, text)) = compute_generated_text(
            ElementRef::new(self.dom, dom_id),
            pseudo,
            &self.cascade_index,
            elem_style,
            &mut self.cascade_scratch,
        ) else {
            return;
        };
        let block = !matches!(style.display, Display::Inline | Display::InlineBlock);
        // A clearfix draws its box with a blank.
        if block && text.chars().all(is_html_whitespace) {
            return;
        }
        if block {
            self.break_line();
        }
        let mut node = Node::new(if block { Role::Container } else { Role::Inline });
        node.style = self.chapter.styles.intern(style.clone());
        let id = self.chapter.alloc_node(node);
        self.chapter.append_child(ir_parent, id);
        match self.lay_text(id, &text, &style) {
            Some(text) => self.chapter.semantics.set_generated(text, Generated::Whole),
            None => self.chapter.detach(id),
        }
        if block {
            self.break_line();
        }
    }

    /// Set the first letter of the block `ir_id` in an inline of its own,
    /// styled by `dom_id`'s `::first-letter` over the run it opens. A floated
    /// one moves to the front of its block, where a drop cap stands, and takes
    /// the place of the white space there.
    fn style_first_letter(&mut self, dom_id: ArenaNodeId, ir_id: NodeId) {
        let mut blanks = Vec::new();
        let Some(text) = first_text(&self.chapter, ir_id, &mut blanks) else {
            return;
        };
        let Some(node) = self.chapter.node(text).cloned() else {
            return;
        };
        let Some(parent) = node.parent.filter(|p| !self.first_letters.contains(p)) else {
            return;
        };
        let parent_style = self
            .chapter
            .node(parent)
            .and_then(|p| self.chapter.styles.get(p.style))
            .cloned()
            .unwrap_or_default();
        let Some(style) = compute_first_style(
            ElementRef::new(self.dom, dom_id),
            PseudoElement::FirstLetter,
            &self.cascade_index,
            &parent_style,
            &mut self.cascade_scratch,
        ) else {
            return;
        };
        let (block, link, in_ruby) = self.inlines_around(text);
        let floated = style.float != Float::None;
        // Lifted out of its ruby, a letter would lose its reading.
        if floated && in_ruby {
            return;
        }

        let (lead, letter) = first_letter_len(self.chapter.text(node.text));
        let generated = self.chapter.semantics.generated(text);
        let mut inline = Node::new(Role::Inline);
        inline.style = self.chapter.styles.intern(style);
        let inline = self.chapter.alloc_node(inline);
        let piece = |ctx: &mut Self, start: u32, len: u32, part: Generated| {
            let id = ctx
                .chapter
                .alloc_node(Node::text(TextRange::new(start, len)));
            if generated.is_some() {
                ctx.chapter.semantics.set_generated(id, part);
            }
            id
        };
        let start = node.text.start;
        let letter_text = piece(self, start + lead, letter, Generated::FirstLetter);
        let mut parts = Vec::new();
        if !floated {
            if lead > 0 {
                parts.push(piece(self, start, lead, Generated::FirstLetter));
            }
            parts.push(inline);
        }
        let rest = lead + letter;
        if rest < node.text.len {
            let len = node.text.len - rest;
            parts.push(piece(self, start + rest, len, Generated::Rest));
        }
        self.chapter.replace_with(text, &parts);

        let mut holder = inline;
        if floated {
            // The letter leaves its link behind, but not where it leads.
            if let Some(href) = link.and_then(|l| self.chapter.semantics.href(l)) {
                let href = href.to_string();
                let mut link = Node::new(Role::Link);
                link.style = self
                    .chapter
                    .node(inline)
                    .map(|n| n.style)
                    .unwrap_or_default();
                holder = self.chapter.alloc_node(link);
                self.chapter.semantics.set_href(holder, &href);
                self.chapter.append_child(inline, holder);
            }
            for blank in blanks {
                if self.inlines_around(blank).0 == block {
                    self.chapter.detach(blank);
                }
            }
            let children: Vec<NodeId> = self.chapter.children(block).collect();
            for &child in &children {
                self.chapter.detach(child);
            }
            for child in std::iter::once(inline).chain(children) {
                self.chapter.append_child(block, child);
            }
        }
        self.first_letters.extend([inline, holder]);
        self.chapter.append_child(holder, letter_text);
    }

    /// The block `text` is set in, the link around it, and whether a ruby is.
    fn inlines_around(&self, text: NodeId) -> (NodeId, Option<NodeId>, bool) {
        let mut link = None;
        let mut in_ruby = false;
        let mut current = text;
        while let Some(parent) = self.chapter.node(current).and_then(|n| n.parent) {
            current = parent;
            match self.chapter.node(parent).map(|n| n.role) {
                Some(Role::Link) => link = Some(parent),
                Some(Role::Ruby) => in_ruby = true,
                Some(Role::Inline) => {}
                _ => break,
            }
        }
        (current, link, in_ruby)
    }

    /// Process children of a DOM node.
    fn process_children(
        &mut self,
        dom_parent: ArenaNodeId,
        ir_parent: NodeId,
        parent_style: Option<&ComputedStyle>,
    ) {
        let mut children: Vec<_> = self.dom.children(dom_parent).collect();
        if is_element(self.dom, dom_parent, "ruby") {
            children = pair_ruby(self.dom, &children);
        }
        for child_id in children {
            self.process_node(child_id, ir_parent, parent_style);
        }
    }

    /// Process a single DOM node.
    fn process_node(
        &mut self,
        dom_id: ArenaNodeId,
        ir_parent: NodeId,
        parent_style: Option<&ComputedStyle>,
    ) {
        let node = match self.dom.get(dom_id) {
            Some(n) => n,
            None => return,
        };

        match &node.data {
            ArenaNodeData::Text(text) => {
                let laid = match parent_style {
                    Some(style) => self.lay_text(ir_parent, text, style),
                    None => self.lay_text(ir_parent, text, &ComputedStyle::default()),
                };
                if let Some(ir_id) = laid {
                    self.node_map.insert(dom_id, ir_id);
                }
            }

            ArenaNodeData::Element { attrs, .. } if mathml::is_math(self.dom, dom_id) => {
                self.lay_math(dom_id, attrs, ir_parent, parent_style);
            }

            ArenaNodeData::Element { name, attrs, .. } => {
                let known = element_to_role_known(&name.local);
                let initial_display =
                    if known.is_none() && name.ns != ns!(svg) && name.ns != ns!(mathml) {
                        Display::Inline
                    } else {
                        Display::Block
                    };
                let elem_ref = ElementRef::new(self.dom, dom_id);
                let mut computed = compute_styles_indexed(
                    elem_ref,
                    &self.cascade_index,
                    parent_style,
                    initial_display,
                    &mut self.chapter.styles,
                    &mut self.cascade_scratch,
                );

                // A `lang` attribute sets `computed.language`.
                let lang = lang_attribute(attrs);
                if let Some(lang) = lang {
                    computed.language = Some(lang.to_string());
                }

                let block_box = matches!(computed.display, Display::Block | Display::ListItem);
                let role = match known {
                    Some(Role::Container | Role::Paragraph) | None
                        if computed.display == Display::Inline =>
                    {
                        Role::Inline
                    }
                    Some(Role::Inline | Role::Link) if block_box => Role::Container,
                    Some(role) => role,
                    None => Role::Container,
                };

                // `display: none` drops an element, `Role::Break` excepted.
                if computed.display == Display::None && role != Role::Break {
                    self.hidden.push(dom_id);
                    return;
                }

                let line_edge = role == Role::Break
                    || matches!(
                        computed.display,
                        Display::Block | Display::ListItem | Display::TableCell | Display::TableRow
                    );
                let atomic = role == Role::Image || computed.display == Display::InlineBlock;
                if line_edge {
                    self.break_line();
                }
                if atomic {
                    self.settle(OBJECT);
                }

                // Create IR node
                let mut ir_node = Node::new(role);
                ir_node.style = self.chapter.styles.intern(computed.clone());

                let ir_id = self.chapter.alloc_node(ir_node);
                self.chapter.append_child(ir_parent, ir_id);
                self.node_map.insert(dom_id, ir_id);
                let content_id = if known == Some(Role::Link) && role == Role::Container {
                    let link = self.chapter.alloc_node(Node::new(Role::Link));
                    self.chapter.append_child(ir_id, link);
                    link
                } else {
                    ir_id
                };

                if name.ns == ns!(svg) && role == Role::Image {
                    let (width, height) = svg_box(self.dom, dom_id);
                    self.chapter.semantics.set_svg_box(ir_id, width, height);
                }

                // Store semantic attributes
                for attr in attrs {
                    let attr_name = &*attr.name.local;
                    let attr_ns = &*attr.name.ns;
                    match attr_name {
                        // `href` on `Role::Image` is an SVG `<image>`'s source, `xlink:href` included.
                        "href" if role == Role::Image => {
                            self.chapter.semantics.set_src(ir_id, &attr.value);
                        }
                        "href" => {
                            self.chapter.semantics.set_href(content_id, &attr.value);
                        }
                        "src" => self.chapter.semantics.set_src(ir_id, &attr.value),
                        "alt" => self.chapter.semantics.set_alt(ir_id, &attr.value),
                        "id" => self.chapter.semantics.set_id(ir_id, &attr.value),
                        "title" => self.chapter.semantics.set_title(ir_id, &attr.value),
                        "lang" => self.chapter.semantics.set_lang(ir_id, lang.unwrap_or("")),
                        "start" if &*name.local == "ol" => {
                            if let Ok(start) = attr.value.parse::<u32>() {
                                self.chapter.semantics.set_list_start(ir_id, start);
                            }
                        }
                        "value" if &*name.local == "li" => {
                            if let Ok(value) = attr.value.parse::<u32>() {
                                self.chapter.semantics.set_list_start(ir_id, value);
                            }
                        }
                        "type" if attr_ns == "http://www.idpf.org/2007/ops" => {
                            self.chapter
                                .semantics
                                .set_epub_type(content_id, &attr.value);
                        }
                        "epub:type" => {
                            self.chapter
                                .semantics
                                .set_epub_type(content_id, &attr.value);
                        }
                        "role" => {
                            self.chapter.semantics.set_aria_role(ir_id, &attr.value);
                        }
                        "datetime" => {
                            self.chapter.semantics.set_datetime(ir_id, &attr.value);
                        }
                        "rowspan" if matches!(&*name.local, "td" | "th") => {
                            if let Ok(span) = attr.value.parse::<u32>() {
                                self.chapter.semantics.set_row_span(ir_id, span);
                            }
                        }
                        "colspan" if matches!(&*name.local, "td" | "th") => {
                            if let Ok(span) = attr.value.parse::<u32>() {
                                self.chapter.semantics.set_col_span(ir_id, span);
                            }
                        }
                        // `span` on `col` / `colgroup`: the number of columns the entry describes.
                        "span" if matches!(&*name.local, "col" | "colgroup") => {
                            if let Ok(span) = attr.value.parse::<u32>() {
                                self.chapter.semantics.set_col_span(ir_id, span);
                            }
                        }
                        // `class` is stored verbatim.
                        "class" => {
                            self.chapter.semantics.set_class(ir_id, &attr.value);
                            if matches!(&*name.local, "code" | "pre") {
                                for class in attr.value.split_whitespace() {
                                    if let Some(lang) = class.strip_prefix("language-") {
                                        self.chapter.semantics.set_language(ir_id, lang);
                                        break;
                                    }
                                    if let Some(lang) = class.strip_prefix("lang-") {
                                        self.chapter.semantics.set_language(ir_id, lang);
                                        break;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }

                // Mark th elements as header cells
                if &*name.local == "th" {
                    self.chapter.semantics.set_header_cell(ir_id, true);
                }

                let own_run =
                    (atomic || role == Role::RubyText).then(|| std::mem::take(&mut self.run));
                if generates_text(role) && name.ns == ns!(html) {
                    self.process_contents(dom_id, content_id, &computed);
                } else {
                    self.process_children(dom_id, content_id, Some(&computed));
                }
                if let Some(outer) = own_run {
                    self.break_line();
                    self.run = outer;
                }
                if line_edge {
                    self.break_line();
                    if takes_first_letter(role) {
                        self.style_first_letter(dom_id, ir_id);
                        if let Some(line) = compute_first_style(
                            elem_ref,
                            PseudoElement::FirstLine,
                            &self.cascade_index,
                            &computed,
                            &mut self.cascade_scratch,
                        ) {
                            let line = self.chapter.styles.intern(line);
                            self.chapter.semantics.set_first_line(ir_id, line);
                        }
                    }
                } else if atomic {
                    self.run.last = Some(OBJECT);
                }
            }

            // Skip other node types
            ArenaNodeData::Document | ArenaNodeData::Comment | ArenaNodeData::Doctype => {}
        }
    }

    /// Set an equation on its line, or in a centred block of its own.
    fn lay_math(
        &mut self,
        dom_id: ArenaNodeId,
        attrs: &[Attribute],
        ir_parent: NodeId,
        parent_style: Option<&ComputedStyle>,
    ) {
        let math = mathml::from_dom(self.dom, dom_id);
        let mut style = compute_styles_indexed(
            ElementRef::new(self.dom, dom_id),
            &self.cascade_index,
            parent_style,
            if math.display {
                Display::Block
            } else {
                Display::Inline
            },
            &mut self.chapter.styles,
            &mut self.cascade_scratch,
        );
        if style.display == Display::None {
            self.hidden.push(dom_id);
            return;
        }
        if math.expr.is_empty() && math.alttext.is_none() {
            return;
        }
        if let Some(lang) = lang_attribute(attrs) {
            style.language = Some(lang.to_string());
        }
        let block = matches!(style.display, Display::Block | Display::ListItem);
        let (parent, inline) = if block {
            self.break_line();
            style.text_align = TextAlign::Center;
            style.text_indent = Length::Px(0.0);
            let mut line = Node::new(Role::Container);
            line.style = self.chapter.styles.intern(style.clone());
            let line = self.chapter.alloc_node(line);
            self.chapter.append_child(ir_parent, line);
            (line, inherit_from_parent(&style))
        } else {
            self.settle(OBJECT);
            (ir_parent, style)
        };
        let mut node = Node::new(Role::Math);
        node.style = self.chapter.styles.intern(inline);
        let ir_id = self.chapter.append_math(parent, node, math);
        let outer = if block { parent } else { ir_id };
        self.node_map.insert(dom_id, outer);
        if let Some(id) = mathml::first_id(self.dom, dom_id) {
            self.chapter.semantics.set_id(outer, id);
        }
        if block {
            self.break_line();
        } else {
            self.run.last = Some(OBJECT);
        }
    }

    /// Append `text` to `ir_parent`, its white space treated as `style` says;
    /// `None` where none of it is left.
    fn lay_text(&mut self, ir_parent: NodeId, text: &str, style: &ComputedStyle) -> Option<NodeId> {
        let first = text.chars().next()?;
        if matches!(
            style.white_space,
            WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::PreLine
        ) {
            self.settle(first);
            self.run.last = text.chars().last().filter(|&c| c != '\n');
            return Some(self.append_text_node(ir_parent, text));
        }
        let (content, trailing) = self.collapse(text);
        if content.is_empty() {
            return None;
        }
        let node = self.append_text_node(ir_parent, &content);
        if let Some(segment_break) = trailing {
            self.run.pending = Some(PendingSpace {
                node,
                segment_break,
            });
        }
        Some(node)
    }

    fn append_text_node(&mut self, ir_parent: NodeId, text: &str) -> NodeId {
        let range = self.chapter.append_text(text);
        let ir_id = self.chapter.alloc_node(Node::text(range));
        self.chapter.append_child(ir_parent, ir_id);
        ir_id
    }

    /// Lay `text` under collapsible white space: the surviving text, and the
    /// segment-break flag of the run it ends on, if it ends on a space.
    fn collapse(&mut self, text: &str) -> (String, Option<bool>) {
        let mut out = String::with_capacity(text.len());
        let mut run: Option<bool> = None;
        for c in text.chars() {
            if is_html_whitespace(c) {
                run = Some(run.unwrap_or(false) || matches!(c, '\n' | '\r'));
                continue;
            }
            match run.take() {
                Some(segment_break) => self.space_before(&mut out, segment_break, c),
                None if out.is_empty() => self.settle(c),
                None => {}
            }
            out.push(c);
            self.run.last = Some(c);
        }
        let trailing = run.and_then(|segment_break| self.space_at_end(&mut out, segment_break));
        (out, trailing)
    }

    fn space_before(&mut self, out: &mut String, segment_break: bool, next: char) {
        if let Some(pending) = self.run.pending.as_mut() {
            pending.segment_break |= segment_break;
            self.settle(next);
            return;
        }
        let Some(prev) = self.run.last else {
            return;
        };
        if !(segment_break && removes_segment_break(prev, next)) {
            out.push(' ');
        }
    }

    fn space_at_end(&mut self, out: &mut String, segment_break: bool) -> Option<bool> {
        if let Some(pending) = self.run.pending.as_mut() {
            pending.segment_break |= segment_break;
            return None;
        }
        self.run.last?;
        out.push(' ');
        Some(segment_break)
    }

    /// Keep or trim the pending space, given `next` follows it.
    fn settle(&mut self, next: char) {
        let Some(pending) = self.run.pending.take() else {
            return;
        };
        if pending.segment_break
            && self
                .run
                .last
                .is_some_and(|prev| removes_segment_break(prev, next))
        {
            self.trim_pending(pending.node);
        }
    }

    fn break_line(&mut self) {
        if let Some(pending) = self.run.pending.take() {
            self.trim_pending(pending.node);
        }
        self.run.last = None;
    }

    fn trim_pending(&mut self, node: NodeId) {
        let Some(n) = self.chapter.node_mut(node) else {
            return;
        };
        n.text.len -= 1;
        if !n.text.is_empty() {
            return;
        }
        // Generated text goes with the box that holds it alone.
        let parent = n.parent;
        let holder = parent.filter(|_| self.chapter.semantics.is_generated(node));
        self.chapter.detach(holder.unwrap_or(node));
    }
}

fn is_element(dom: &ArenaDom, id: ArenaNodeId, tag: &str) -> bool {
    dom.element_name(id).is_some_and(|name| &**name == tag)
}

/// The children of a `<ruby>` with the nth `<rt>` of a run of them moved behind
/// the nth of the `<rb>`s it follows. The last `<rb>` takes any `<rt>` left
/// over, and one without an `<rt>` stays bare.
fn pair_ruby(dom: &ArenaDom, children: &[ArenaNodeId]) -> Vec<ArenaNodeId> {
    let is_rt = |id: &ArenaNodeId| is_element(dom, *id, "rt");
    let between_rts = |id: &ArenaNodeId| match dom.get(*id).map(|n| &n.data) {
        Some(ArenaNodeData::Text(text)) => text.chars().all(is_html_whitespace),
        Some(ArenaNodeData::Element { .. }) => is_rt(id) || is_element(dom, *id, "rp"),
        _ => true,
    };
    let mut paired = Vec::with_capacity(children.len());
    let mut rest = children;
    while let Some(first_rt) = rest.iter().position(is_rt) {
        let (bases, after) = rest.split_at(first_rt);
        let end = after.iter().position(|id| !between_rts(id));
        let (readings, next) = after.split_at(end.unwrap_or(after.len()));
        rest = next;
        let rbs: Vec<usize> = (0..bases.len())
            .filter(|&i| is_element(dom, bases[i], "rb"))
            .collect();
        let mut readings = readings.iter().copied();
        let mut start = 0;
        for &rb in rbs.iter().skip(1) {
            paired.extend(&bases[start..rb]);
            paired.extend(readings.by_ref().find(is_rt));
            start = rb;
        }
        paired.extend(&bases[start..]);
        paired.extend(readings);
    }
    paired.extend(rest);
    paired
}

/// The text node the first letter of `block` is in: none where a picture, a
/// line break or a table comes first. The text before it, all white space,
/// goes to `blanks`.
fn first_text(chapter: &Chapter, block: NodeId, blanks: &mut Vec<NodeId>) -> Option<NodeId> {
    /// `Err` ends the search.
    fn walk(chapter: &Chapter, id: NodeId, blanks: &mut Vec<NodeId>) -> Result<Option<NodeId>, ()> {
        for child in chapter.children(id) {
            let Some(node) = chapter.node(child) else {
                continue;
            };
            let found = match node.role {
                Role::Text if chapter.text(node.text).trim().is_empty() => {
                    blanks.push(child);
                    None
                }
                Role::Text => Some(child),
                Role::Image | Role::Math | Role::Break | Role::Rule | Role::Table => return Err(()),
                _ => walk(chapter, child, blanks)?,
            };
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }
    walk(chapter, block, blanks).ok().flatten()
}

/// The byte lengths of the white space `text` opens with, and of its first
/// letter with the punctuation on either side of it.
fn first_letter_len(text: &str) -> (u32, u32) {
    let punctuation = |c: char| c.general_category_group() == GeneralCategoryGroup::Punctuation;
    let trimmed = text.trim_start();
    let after_opening = trimmed.trim_start_matches(punctuation);
    let after_letter = match after_opening.graphemes(true).next() {
        Some(letter) if !letter.starts_with(char::is_whitespace) => {
            after_opening[letter.len()..].trim_start_matches(punctuation)
        }
        _ => after_opening,
    };
    let lead = text.len() - trimmed.len();
    (lead as u32, (trimmed.len() - after_letter.len()) as u32)
}

/// Whether a block of this role takes a `::first-letter`: not a table or a
/// part of one, but for its cells.
fn takes_first_letter(role: Role) -> bool {
    !matches!(
        role,
        Role::Table | Role::TableHead | Role::TableBody | Role::TableFoot | Role::TableRow
    )
}

/// Whether an element of this role takes `::before` and `::after` text: not
/// one that is replaced, nor one that holds only rows, items or ruby parts.
fn generates_text(role: Role) -> bool {
    !matches!(
        role,
        Role::Image
            | Role::Break
            | Role::Rule
            | Role::OrderedList
            | Role::UnorderedList
            | Role::DefinitionList
            | Role::Table
            | Role::ColumnGroup
            | Role::Column
            | Role::TableHead
            | Role::TableBody
            | Role::TableFoot
            | Role::TableRow
            | Role::Ruby
            | Role::RubyText
    )
}

/// The size of the `<svg>` that `image` is drawn in: 100% on a side it leaves
/// out, as SVG has it.
fn svg_box(dom: &ArenaDom, image: ArenaNodeId) -> (Length, Length) {
    let mut svg = image;
    while let Some(parent) = dom.get(svg).map(|n| n.parent) {
        svg = parent;
        if dom.element_name(svg).is_some_and(|n| &**n == "svg") {
            break;
        }
    }
    let side = |name| {
        dom.get_attr(svg, name)
            .and_then(dimension_attr)
            .unwrap_or(Length::Percent(100.0))
    };
    (side("width"), side("height"))
}

/// Transform an ArenaDom to Chapter.
pub fn transform(dom: &ArenaDom, stylesheets: &[(Stylesheet, Origin)]) -> Chapter {
    TransformContext::new(dom, stylesheets).transform().0
}

/// The outermost elements of the body [`transform`] drops as `display: none`.
#[cfg(feature = "validate")]
pub fn hidden_elements(dom: &ArenaDom, stylesheets: &[(Stylesheet, Origin)]) -> Vec<ArenaNodeId> {
    TransformContext::new(dom, stylesheets).transform().1
}

/// Whether a segment break between `before` and `after` is removed: beside
/// U+200B, or between two East Asian wide characters.
fn removes_segment_break(before: char, after: char) -> bool {
    before == '\u{200B}'
        || after == '\u{200B}'
        || (is_east_asian_wide(before) && is_east_asian_wide(after))
}

/// East Asian Width F, W or H in the CJK, kana, Bopomofo and Yi blocks and the
/// full/halfwidth forms, Hangul excluded.
fn is_east_asian_wide(c: char) -> bool {
    matches!(
        c,
        '\u{2E80}'..='\u{2FFF}'
            | '\u{3000}'..='\u{303E}'
            | '\u{3041}'..='\u{3096}'
            | '\u{3099}'..='\u{30FF}'
            | '\u{3105}'..='\u{312F}'
            | '\u{3190}'..='\u{31FF}'
            | '\u{3220}'..='\u{3247}'
            | '\u{3250}'..='\u{325F}'
            | '\u{327F}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{A000}'..='\u{A4CF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE10}'..='\u{FE19}'
            | '\u{FE30}'..='\u{FE6F}'
            | '\u{FF01}'..='\u{FF9F}'
            | '\u{FFE0}'..='\u{FFE6}'
            | '\u{FFE8}'..='\u{FFEE}'
            | '\u{1AFF0}'..='\u{1B16F}'
            | '\u{1F200}'..='\u{1F2FF}'
            | '\u{20000}'..='\u{2FFFD}'
            | '\u{30000}'..='\u{3FFFD}'
    )
}

#[cfg(test)]
mod tests {
    use html5ever::driver::ParseOpts;
    use html5ever::parse_document;
    use html5ever::tendril::TendrilSink;

    use super::*;
    use crate::html::tree_sink::ArenaSink;

    fn parse_html(html: &str) -> ArenaDom {
        let sink = ArenaSink::new();
        let result = parse_document(sink, ParseOpts::default())
            .from_utf8()
            .one(html.as_bytes());
        result.into_dom()
    }

    #[test]
    fn test_basic_transform() {
        let dom = parse_html("<html><body><p>Hello, World!</p></body></html>");
        let ua = user_agent_stylesheet();
        let stylesheets = vec![(ua, Origin::UserAgent)];

        let chapter = transform(&dom, &stylesheets);

        assert!(chapter.node_count() >= 3);

        // Find text nodes
        let mut found_text = false;
        for id in chapter.iter_dfs() {
            let node = chapter.node(id).unwrap();
            if node.role == Role::Text && !node.text.is_empty() {
                found_text = true;
                let text = chapter.text(node.text);
                assert!(text.contains("Hello"));
            }
        }
        assert!(found_text);
    }

    #[test]
    fn test_heading_levels() {
        let dom = parse_html("<html><body><h1>Title</h1><h2>Subtitle</h2></body></html>");
        let ua = user_agent_stylesheet();
        let stylesheets = vec![(ua, Origin::UserAgent)];

        let chapter = transform(&dom, &stylesheets);

        let mut h1_count = 0;
        let mut h2_count = 0;
        for id in chapter.iter_dfs() {
            match chapter.node(id).unwrap().role {
                Role::Heading(1) => h1_count += 1,
                Role::Heading(2) => h2_count += 1,
                _ => {}
            }
        }
        assert_eq!(h1_count, 1);
        assert_eq!(h2_count, 1);
    }

    #[test]
    fn test_link_semantics() {
        let dom = parse_html(r#"<a href="https://example.com">Link</a>"#);
        let ua = user_agent_stylesheet();
        let stylesheets = vec![(ua, Origin::UserAgent)];

        let chapter = transform(&dom, &stylesheets);

        // Find link node
        for id in chapter.iter_dfs() {
            if chapter.node(id).unwrap().role == Role::Link {
                assert_eq!(chapter.semantics.href(id), Some("https://example.com"));
                return;
            }
        }
        panic!("Link not found");
    }

    #[test]
    fn test_style_inheritance() {
        let dom = parse_html(
            r#"<html><body>
            <div style="color: red;"><p>Inherited</p></div>
        </body></html>"#,
        );
        let ua = user_agent_stylesheet();
        let author = Stylesheet::parse("div { color: red; }");
        let stylesheets = vec![(ua, Origin::UserAgent), (author, Origin::Author)];

        let chapter = transform(&dom, &stylesheets);

        let para = chapter
            .iter_dfs()
            .find(|&id| chapter.node(id).unwrap().role == Role::Paragraph)
            .unwrap();
        let color = chapter
            .styles
            .get(chapter.node(para).unwrap().style)
            .unwrap()
            .color;
        assert_eq!(color.map(|c| (c.r, c.g, c.b)), Some((255, 0, 0)));
    }

    #[test]
    fn test_font_size_computed_through_cascade() {
        let dom = parse_html(
            r#"<html><body>
            <h1>Introduction:<span class="big">The Shadow</span></h1>
            <h2 class="scaled">Nested<span class="half">half</span></h2>
        </body></html>"#,
        );
        let ua = user_agent_stylesheet();
        let author = Stylesheet::parse(
            ".big { font-size: 24px; } .scaled { font-size: 2em; } .half { font-size: 50%; }",
        );
        let stylesheets = vec![(ua, Origin::UserAgent), (author, Origin::Author)];

        let chapter = transform(&dom, &stylesheets);

        // `h1` is 2em of the 16px root.
        assert_eq!(font_px_of(&chapter, "Introduction"), 32.0);
        // `.big`'s 24px overrides the inherited `h1` size.
        assert_eq!(font_px_of(&chapter, "The Shadow"), 24.0);
        // `.scaled`'s 2em resolves against `body`; `.half`'s 50% halves it.
        assert_eq!(font_px_of(&chapter, "Nested"), 32.0);
        assert_eq!(font_px_of(&chapter, "half"), 16.0);
    }

    /// Computed font size (px) of the element enclosing the text `needle`, read
    /// off the `Role::Text` node's `parent`.
    fn font_px_of(chapter: &Chapter, needle: &str) -> f32 {
        for id in chapter.iter_dfs() {
            let node = chapter.node(id).unwrap();
            if node.role == Role::Text && chapter.text(node.text).contains(needle) {
                let parent = node.parent.expect("text node has a parent element");
                let style_id = chapter.node(parent).unwrap().style;
                match chapter.styles.get(style_id).unwrap().font_size {
                    crate::style::Length::Px(v) => return v,
                    other => panic!("expected computed px for {needle:?}, got {other:?}"),
                }
            }
        }
        panic!("text {needle:?} not found");
    }

    #[test]
    fn test_style_attribute_participates_in_cascade() {
        let dom = parse_html(
            r#"<html><body>
            <p class="a" style="font-size: 24px">attr beats selector</p>
            <p style="font-size: 1.5em">relative attr<span>inherits</span></p>
        </body></html>"#,
        );
        let ua = user_agent_stylesheet();
        let author = Stylesheet::parse("p.a { font-size: 12px; }");
        let stylesheets = vec![(ua, Origin::UserAgent), (author, Origin::Author)];

        let chapter = transform(&dom, &stylesheets);

        // style="" outranks any selector specificity
        assert_eq!(font_px_of(&chapter, "attr beats selector"), 24.0);
        // `1.5em` in `style=""` resolves to 24px, which the `span` inherits.
        assert_eq!(font_px_of(&chapter, "relative attr"), 24.0);
        assert_eq!(font_px_of(&chapter, "inherits"), 24.0);
    }

    #[test]
    fn test_important_beats_later_higher_specificity() {
        let dom = parse_html(r#"<html><body><p class="b">text</p></body></html>"#);
        let ua = user_agent_stylesheet();
        // `!important` wins over a later rule of higher specificity.
        let author =
            Stylesheet::parse(".b { font-size: 20px !important; } p.b { font-size: 10px; }");
        let stylesheets = vec![(ua, Origin::UserAgent), (author, Origin::Author)];

        let chapter = transform(&dom, &stylesheets);
        assert_eq!(font_px_of(&chapter, "text"), 20.0);
    }

    /// Each CSS-wide keyword undoes what the cascade set below it.
    #[test]
    fn css_wide_keywords_take_the_value_they_name() {
        use crate::style::{FontWeight, Length};
        let (normal, bold) = (FontWeight::NORMAL, FontWeight::BOLD);
        // The `h1` sits in a bold 20px `div` with a 3px margin; the UA sheet
        // gives it bold, 2em and 0.67em.
        for (css, weight, size, margin) in [
            ("", bold, 40.0, Length::Em(0.67)),
            (
                "div { font-weight: normal } h1 { font: inherit }",
                normal,
                20.0,
                Length::Em(0.67),
            ),
            (
                "h1 { font-weight: initial; margin: inherit }",
                normal,
                40.0,
                Length::Px(3.0),
            ),
            (
                "h1 { font-size: UNSET; margin: unset }",
                bold,
                20.0,
                Length::Px(0.0),
            ),
            (
                "h1 { font-weight: normal; margin: 9px } h1 { font-weight: revert; margin: revert }",
                bold,
                40.0,
                Length::Em(0.67),
            ),
            (
                "h1 { margin: inherit !important } h1 { margin: 9px }",
                bold,
                40.0,
                Length::Px(3.0),
            ),
        ] {
            let sheet = format!("div {{ font-weight: bold; font-size: 20px; margin: 3px }} {css}");
            let chapter = compile_styled(&sheet, "<div><h1>text</h1></div>");
            let heading = chapter
                .iter_dfs()
                .find(|&id| chapter.node(id).unwrap().role == Role::Heading(1))
                .unwrap();
            let style = chapter
                .styles
                .get(chapter.node(heading).unwrap().style)
                .unwrap();
            assert_eq!(
                (style.font_weight, style.font_size, style.margin_top),
                (weight, Length::Px(size), margin),
                "{css}"
            );
        }
    }

    /// A selector list is as specific, for an element, as the selector of it
    /// that matches.
    #[test]
    fn a_selector_list_takes_the_specificity_of_the_selector_that_matches() {
        for css in [
            ".z, p { font-size: 10px } p { font-size: 20px }",
            "p::before, p { font-size: 10px } p { font-size: 20px }",
            "p, .b { font-size: 20px } p { font-size: 10px }",
            "p, .b, #z { font-size: 20px } p.b { font-size: 20px } .b { font-size: 10px }",
        ] {
            let chapter = compile_styled(css, r#"<p class="b">text</p>"#);
            assert_eq!(font_px_of(&chapter, "text"), 20.0, "{css}");
        }
    }

    #[test]
    fn test_hidden_elements() {
        let dom = parse_html(
            r#"<html><head><title>Test</title></head><body><p>Visible</p></body></html>"#,
        );
        let ua = user_agent_stylesheet();
        let stylesheets = vec![(ua, Origin::UserAgent)];

        let chapter = transform(&dom, &stylesheets);

        // `title` is `display: none`.
        for id in chapter.iter_dfs() {
            let node = chapter.node(id).unwrap();
            if node.role == Role::Text {
                let text = chapter.text(node.text);
                assert!(!text.contains("Test"));
            }
        }
    }

    #[test]
    fn test_br_element() {
        let dom = parse_html(r#"<html><body><p>Line one<br/>Line two</p></body></html>"#);
        let ua = user_agent_stylesheet();
        let stylesheets = vec![(ua, Origin::UserAgent)];

        let chapter = transform(&dom, &stylesheets);

        let mut found_break = false;
        for id in chapter.iter_dfs() {
            if chapter.node(id).unwrap().role == Role::Break {
                found_break = true;
                break;
            }
        }
        assert!(found_break, "Break node not found");
    }

    #[test]
    fn test_br_element_xhtml_style() {
        // Test with XHTML-style self-closing br with namespace
        let dom = parse_html(
            r#"<?xml version="1.0" encoding="utf-8"?>
            <html xmlns="http://www.w3.org/1999/xhtml">
            <body><p><span>Line one</span><br/><span>Line two</span></p></body></html>"#,
        );
        let ua = user_agent_stylesheet();
        let stylesheets = vec![(ua, Origin::UserAgent)];

        let chapter = transform(&dom, &stylesheets);

        let mut found_break = false;
        for id in chapter.iter_dfs() {
            if chapter.node(id).unwrap().role == Role::Break {
                found_break = true;
                break;
            }
        }
        assert!(found_break, "Break node not found in XHTML-style input");
    }

    #[test]
    fn test_br_in_blockquote_verse() {
        // A blockquote of verse with <br/> line breaks between the lines.
        let dom = parse_html(
            r#"<html xmlns="http://www.w3.org/1999/xhtml">
            <body>
                <blockquote>
                    <p lang="la">
                        <span>Cui non conveniet sua res, ut calceus olim,</span>
                        <br/>
                        <span>Si pede major erit, subvertet; si minor, uret.</span>
                    </p>
                </blockquote>
            </body></html>"#,
        );
        let ua = user_agent_stylesheet();
        let stylesheets = vec![(ua, Origin::UserAgent)];

        let chapter = transform(&dom, &stylesheets);

        let mut found_break = false;
        for id in chapter.iter_dfs() {
            if chapter.node(id).unwrap().role == Role::Break {
                found_break = true;
                break;
            }
        }
        assert!(found_break, "Break node not found in blockquote verse");
    }

    fn compile(body: &str) -> Chapter {
        compile_styled("", body)
    }

    fn compile_styled(css: &str, body: &str) -> Chapter {
        let dom = parse_html(&format!("<html><body>{body}</body></html>"));
        let sheets = [
            (user_agent_stylesheet(), Origin::UserAgent),
            (Stylesheet::parse(css), Origin::Author),
        ];
        transform(&dom, &sheets)
    }

    #[test]
    fn before_and_after_generate_the_text_of_their_content() {
        let text = |css: &str, body: &str| block_texts(&compile_styled(css, body)).join("|");
        for (css, expected) in [
            (r#"p::before { content: "ONE " }"#, "ONE body"),
            (
                r#"p:before { content: "\201C" } p:after { content: "\201D" }"#,
                "\u{201C}body\u{201D}",
            ),
            ("p::before { content: attr(title) }", "TTbody"),
            (r#"p::before { content: "a\A b" }"#, "a bbody"),
            (
                r#"p::before { content: "x" } p.c::before { content: none }"#,
                "body",
            ),
            (r#"p::before { content: "x"; display: none }"#, "body"),
            (
                r#"p::after { content: "."; display: block; height: 0; visibility: hidden }"#,
                "body",
            ),
            (
                r#"p::after { content: ""; display: table; clear: both }"#,
                "body",
            ),
            (
                r#"p { counter-increment: c 2 } p::before { content: counter(c) ". " }"#,
                "2. body",
            ),
            (r#"p::before { color: red }"#, "body"),
            (r#"q::before { content: "x" }"#, "body"),
        ] {
            assert_eq!(
                text(css, r#"<p class="c" title="TT">body</p>"#),
                expected,
                "{css}"
            );
        }
        assert_eq!(text("", "<p>a <q>b</q></p>"), "a \"b\"");
        assert_eq!(
            text(
                r#".w::before { content: "W" }"#,
                r#"<p>a<br class="w"/>b<img class="w"/></p><ul class="w"><li>c</li></ul>
                <table class="w"><tr class="w"><td>d</td></tr></table>"#
            ),
            "a\nb|c|d"
        );
    }

    /// A counter counts the elements shown, in document order, over the whole
    /// document.
    #[test]
    fn counters_number_generated_text() {
        let text = |css: &str, body: &str| block_texts(&compile_styled(css, body)).join("|");
        let chapters = "<h1>A</h1><h2>a</h2><h2>b</h2><h1>B</h1><h2>c</h2>";
        for (css, expected) in [
            (
                "body { counter-reset: h } h2 { counter-increment: h }
                 h2::before { content: 'Ch ' counter(h) '. ' }",
                "A|Ch 1. a|Ch 2. b|B|Ch 3. c",
            ),
            (
                "h1 { counter-reset: s; counter-increment: c }
                 h1::before { content: counter(c) ' ' }
                 h2::before { counter-increment: s; content: counter(c) '.' counter(s) ' ' }",
                "1 A|1.1 a|1.2 b|2 B|2.1 c",
            ),
            (
                "h2 { counter-increment: h -1 } h2:first-of-type { display: none }
                 h2::after { content: counter(h) }",
                "A|b-1|B|c-2",
            ),
        ] {
            assert_eq!(text(css, chapters), expected, "{css}");
        }
        assert_eq!(
            text(
                "p::before { content: counter(n) }",
                "<p style='counter-reset: n 4'>x</p>"
            ),
            "4x"
        );
    }

    /// The micro clearfix draws nothing: it leaves no box behind, which would
    /// part the margins around it or hold a drop cap off its block's start.
    #[test]
    fn blank_generated_text_leaves_no_box() {
        let body = r#"<div class="c"><p>a</p></div><p class="c"><span>b</span>c</p>"#;
        let roles = |css: &str| -> Vec<Role> {
            let chapter = compile_styled(css, body);
            chapter
                .iter_dfs()
                .map(|id| chapter.node(id).unwrap().role)
                .collect()
        };
        for css in [
            r#".c::before, .c::after { content: " "; display: table; clear: both }"#,
            r#".c::before, .c::after { content: " " }"#,
            r#".c::before, .c::after { content: " "; display: inline-block }"#,
        ] {
            assert_eq!(roles(css), roles(""), "{css}");
        }
    }

    #[test]
    fn a_generated_table_is_a_block_of_its_own() {
        let chapter = compile_styled(
            r#"p::before { content: "B"; display: table }"#,
            "<p>body</p>",
        );
        let p = chapter.children(NodeId::ROOT).next().unwrap();
        let before = chapter.children(p).next().unwrap();
        assert_eq!(chapter.node(before).unwrap().role, Role::Container);
    }

    #[test]
    fn block_content_is_a_block_of_its_own() {
        let chapter = compile_styled(
            r#"p::before { content: "B"; display: block; text-align: right }"#,
            "<p>body</p>",
        );
        let p = chapter.children(NodeId::ROOT).next().unwrap();
        let before = chapter.children(p).next().unwrap();
        let node = chapter.node(before).unwrap();
        assert_eq!(node.role, Role::Container);
        let align = |style| chapter.styles.get(style).unwrap().text_align;
        assert_eq!(align(node.style), crate::style::TextAlign::Right);
        assert_ne!(
            align(chapter.node(p).unwrap().style),
            crate::style::TextAlign::Right
        );
    }

    /// The inner of two rules for one letter has it, a link or not.
    #[test]
    fn the_outer_of_two_first_letter_rules_leaves_a_linked_letter_alone() {
        let css = ".n::first-letter { color: blue } .f::first-letter { color: red; float: left }";
        for body in ["Link", r##"<a href="#z">Link</a>"##] {
            let body = format!(r#"<div class="n"><p class="f">{body}</p></div>"#);
            let chapter = compile_styled(css, &body);
            let blue = Some(crate::style::Color::rgb(0, 0, 255));
            let styled = chapter.iter_dfs().any(|id| {
                chapter
                    .styles
                    .get(chapter.node(id).unwrap().style)
                    .unwrap()
                    .color
                    == blue
            });
            assert!(!styled, "{body}");
        }
    }

    /// Each inline a `::first-letter` rule makes: its text, and the role of
    /// its parent.
    fn first_letters(css: &str, body: &str) -> Vec<(String, Role)> {
        let css = format!(
            "{css} .n::first-letter {{ color: red }} .f::first-letter {{ color: red; float: left; font-size: 3em }}"
        );
        let chapter = compile_styled(&css, body);
        let red = Some(crate::style::Color::rgb(255, 0, 0));
        let mut out = Vec::new();
        for id in chapter.iter_dfs() {
            let node = chapter.node(id).unwrap();
            if node.role == Role::Inline && chapter.styles.get(node.style).unwrap().color == red {
                let mut text = String::new();
                let mut at = id;
                while let Some(child) = chapter.children(at).next() {
                    at = child;
                    text.push_str(chapter.text(chapter.node(at).unwrap().text));
                }
                out.push((text, chapter.node(node.parent.unwrap()).unwrap().role));
            }
        }
        out
    }

    #[test]
    fn first_letter_takes_the_punctuation_beside_it() {
        for (body, letter) in [
            ("Plain", "P"),
            ("“Quoted", "“Q"),
            ("“‘Two", "“‘T"),
            ("(Paren)", "(P"),
            ("A. dot", "A."),
            ("— Dash", "—"),
            ("漢字", "漢"),
            ("「漢字」", "「漢"),
            ("e\u{301}t", "e\u{301}"),
            ("  spaced", "s"),
            ("A", "A"),
        ] {
            for class in ["n", "f"] {
                let body = format!(r#"<p class="{class}">{body}</p>"#);
                assert_eq!(
                    first_letters("", &body),
                    [(letter.to_string(), Role::Paragraph)],
                    "{body}"
                );
            }
        }
    }

    #[test]
    fn first_letter_is_found_through_inlines_and_blocks() {
        let one = |letter: &str, role| vec![(letter.to_string(), role)];
        for (body, expected) in [
            (r#"<p class="n"><b>Bold</b> x</p>"#, one("B", Role::Inline)),
            (
                r#"<p class="f"><b>Bold</b> x</p>"#,
                one("B", Role::Paragraph),
            ),
            (
                r##"<p class="f"><a href="#z">Link</a></p>"##,
                one("L", Role::Paragraph),
            ),
            (
                r#"<div class="n"> <p>One</p><p>Two</p></div>"#,
                one("O", Role::Paragraph),
            ),
            (
                r#"<div class="n"><p class="n">One</p></div>"#,
                one("O", Role::Paragraph),
            ),
            (
                r##"<div class="n"><p class="f"><a href="#z">Link</a></p></div>"##,
                one("L", Role::Paragraph),
            ),
            (
                r#"<div class="n"><ul><li>One</li></ul></div>"#,
                one("O", Role::ListItem),
            ),
            (
                r#"<p class="n"><ruby>漢<rt>x</rt></ruby></p>"#,
                one("漢", Role::Ruby),
            ),
            (r#"<p class="f"><ruby>漢<rt>x</rt></ruby></p>"#, vec![]),
            (r#"<p class="n"><img src="a.png"/>One</p>"#, vec![]),
            (r#"<p><span class="n">One</span></p>"#, vec![]),
            (r#"<p class="n"></p>"#, vec![]),
            (
                r#"<table class="n"><tr class="n"><td>One</td></tr></table>"#,
                vec![],
            ),
            (
                r#"<table><tr><td class="n">One</td></tr></table>"#,
                one("O", Role::TableCell),
            ),
        ] {
            assert_eq!(first_letters("", body), expected, "{body}");
        }
    }

    #[test]
    fn first_letter_leaves_the_text_as_it_was() {
        for body in [
            r#"<p class="f"><b>Bold</b> start</p>"#,
            r##"<p class="f"><a href="#z">L</a>ink</p>"##,
            r#"<div class="n"><p class="f">“Both rules</p></div>"#,
        ] {
            let css =
                ".n::first-letter { color: red } .f::first-letter { float: left; font-size: 3em }";
            assert_eq!(
                block_texts(&compile_styled(css, body)),
                block_texts(&compile(body)),
                "{body}"
            );
        }
        let linked = compile_styled(
            "p::first-letter { float: left; font-size: 3em }",
            r##"<p><a href="#z">Link</a></p>"##,
        );
        let hrefs = linked
            .iter_dfs()
            .filter(|&id| linked.semantics.href(id) == Some("#z"))
            .count();
        assert_eq!(hrefs, 2, "the letter leads where the rest of the link does");
    }

    /// Previewer drops the U+3000 or no-break spaces before a drop cap, which
    /// stands at the front of its block; any other letter keeps them.
    #[test]
    fn white_space_before_a_first_letter_never_lands_behind_it() {
        let css =
            ".n::first-letter { color: red } .f::first-letter { float: left; font-size: 3em }";
        let text = |body: &str| block_texts(&compile_styled(css, body)).join("|");
        for (body, expected) in [
            ("<p class='f'>\u{3000}漢字</p>", "漢字"),
            ("<p class='f'>\u{A0}\u{A0}Word</p>", "Word"),
            ("<p class='f'><b>\u{3000}</b>漢字</p>", "漢字"),
            ("<p class='n'>\u{3000}漢字</p>", "\u{3000}漢字"),
            (
                "<div class='f'><p>\u{3000}</p><p>漢字</p></div>",
                "\u{3000}漢字",
            ),
        ] {
            assert_eq!(text(body), expected, "{body}");
        }
        for class in ["n", "f"] {
            let body = format!("<p class='{class}'>\u{3000}</p>");
            let chapter = compile_styled(css, &body);
            let inlines = chapter
                .iter_dfs()
                .filter(|&id| chapter.node(id).unwrap().role == Role::Inline)
                .count();
            assert_eq!(inlines, 0, "no letter, no inline");
            assert_eq!(block_texts(&chapter), ["\u{3000}"]);
        }
    }

    /// The rule of a pseudo-element never styles the element, and leaves the
    /// element's own rule in the same selector list alone.
    #[test]
    fn a_pseudo_element_rule_does_not_style_its_element() {
        use crate::style::FontWeight;
        let chapter = compile_styled(
            r#"p::before { content: "x"; font-weight: bold }
               div, div::after { font-style: italic }
               ::before { text-decoration: underline }"#,
            "<p>body</p><div>body</div>",
        );
        let blocks: Vec<_> = chapter
            .children(NodeId::ROOT)
            .map(|id| {
                (
                    id,
                    chapter.styles.get(chapter.node(id).unwrap().style).unwrap(),
                )
            })
            .collect();
        assert_ne!(blocks[0].1.font_weight, FontWeight::BOLD);
        assert!(!blocks[0].1.text_decoration_underline);
        assert_eq!(blocks[1].1.font_style, crate::style::FontStyle::Italic);
        let before = chapter.children(blocks[0].0).next().unwrap();
        let before = chapter
            .styles
            .get(chapter.node(before).unwrap().style)
            .unwrap();
        assert_eq!(before.font_weight, FontWeight::BOLD);
        assert!(before.text_decoration_underline);
    }

    /// Text of each top-level block, ruby annotations left out and breaks as `\n`.
    fn block_texts(chapter: &Chapter) -> Vec<String> {
        fn gather(chapter: &Chapter, id: NodeId, out: &mut String) {
            let node = chapter.node(id).unwrap();
            match node.role {
                Role::Text => out.push_str(chapter.text(node.text)),
                Role::RubyText => {}
                Role::Break => out.push('\n'),
                _ => {
                    for child in chapter.children(id) {
                        gather(chapter, child, out);
                    }
                }
            }
        }
        chapter
            .children(NodeId::ROOT)
            .map(|block| {
                let mut text = String::new();
                gather(chapter, block, &mut text);
                text
            })
            .collect()
    }

    #[test]
    fn collapsible_spaces_collapse_across_inlines_and_leave_line_edges() {
        let chapter = compile(concat!(
            "<p>a <span>\n  b</span></p>",
            "<p>\n  Lead and trail  \n</p>",
            "<p>\n<em>Hello</em>\n<em>world</em>\n</p>",
            "<div><em>a</em> <em>b</em></div>",
            "<p>a <br/>\n b</p>",
            r#"<p><img src="x.png"/> text</p>"#,
            r#"<div><img style="display: block" src="x.png"/>
              text</div>"#,
        ));
        assert_eq!(
            block_texts(&chapter),
            [
                "a b",
                "Lead and trail",
                "Hello world",
                "a b",
                "a\nb",
                " text",
                "text"
            ]
        );
    }

    #[test]
    fn segment_break_between_east_asian_characters_is_removed() {
        let chapter = compile(concat!(
            "<p>漢字\n漢字</p>",
            "<p>漢字 漢字</p>",
            "<p>word\nword</p>",
            "<p>行\u{200B}\nword</p>",
            "<p>先生に<ruby>\n    <rb>\n     訊\n    </rb><rt>\n き\n</rt></ruby>かれて</p>",
        ));
        assert_eq!(
            block_texts(&chapter),
            [
                "漢字漢字",
                "漢字 漢字",
                "word word",
                "行\u{200B}word",
                "先生に訊かれて"
            ]
        );
        let annotation = chapter
            .iter_dfs()
            .find(|&id| chapter.node(id).unwrap().role == Role::RubyText)
            .unwrap();
        let text: String = chapter
            .children(annotation)
            .map(|id| chapter.text(chapter.node(id).unwrap().text))
            .collect();
        assert_eq!(text, "き");
    }

    #[test]
    fn white_space_between_blocks_leaves_no_text() {
        let chapter = compile("<div>\n  <p>a</p>\n  <p>b</p>\n</div>\n<ul>\n  <li>c</li>\n</ul>\n");
        let blank = chapter
            .iter_dfs()
            .map(|id| chapter.node(id).unwrap())
            .filter(|n| n.role == Role::Text)
            .filter(|n| {
                chapter
                    .text(n.text)
                    .chars()
                    .all(|c| c.is_ascii_whitespace())
            })
            .count();
        assert_eq!(blank, 0);
    }

    #[test]
    fn link_rules_apply_and_state_rules_keep_their_selector_list() {
        let dom =
            parse_html(r#"<html><body><p class="y"><a href="x.xhtml">to</a></p></body></html>"#);
        let author = Stylesheet::parse("a:link { color: #0000ff } p:hover, .y { font-size: 20px }");
        let chapter = transform(
            &dom,
            &[
                (user_agent_stylesheet(), Origin::UserAgent),
                (author, Origin::Author),
            ],
        );
        assert_eq!(font_px_of(&chapter, "to"), 20.0);
        let link = chapter
            .iter_dfs()
            .find(|&id| chapter.node(id).unwrap().role == Role::Link)
            .unwrap();
        let color = chapter
            .styles
            .get(chapter.node(link).unwrap().style)
            .unwrap()
            .color;
        assert_eq!(color.map(|c| (c.r, c.g, c.b)), Some((0, 0, 255)));
    }

    #[test]
    fn inherited_break_properties_reach_nested_elements() {
        let dom = parse_html(
            r#"<html><body><div class="w"><p><span>text</span></p></div></body></html>"#,
        );
        let author = Stylesheet::parse(
            ".w { word-break: break-all; overflow-wrap: anywhere; orphans: 3; widows: 4 }",
        );
        let chapter = transform(
            &dom,
            &[
                (user_agent_stylesheet(), Origin::UserAgent),
                (author, Origin::Author),
            ],
        );
        let span = chapter
            .iter_dfs()
            .find(|&id| chapter.node(id).unwrap().role == Role::Inline)
            .unwrap();
        let style = chapter
            .styles
            .get(chapter.node(span).unwrap().style)
            .unwrap();
        assert_eq!(style.word_break, crate::style::WordBreak::BreakAll);
        assert_eq!(style.overflow_wrap, crate::style::OverflowWrap::Anywhere);
        assert_eq!((style.orphans, style.widows), (3, 4));
    }

    #[test]
    fn preserved_white_space_reaches_nested_elements() {
        let chapter = compile("<pre><code>  x\n    y</code></pre>");
        assert_eq!(block_texts(&chapter), ["  x\n    y"]);
    }

    #[test]
    fn every_element_the_ua_lays_out_inline_takes_an_inline_role() {
        use selectors::parser::Component;

        let ua = user_agent_stylesheet();
        let inline: Vec<String> = ua
            .rules
            .iter()
            .filter(|rule| {
                rule.declarations
                    .iter()
                    .any(|d| matches!(d, crate::style::Declaration::Display(Display::Inline)))
            })
            .flat_map(|rule| &rule.selectors)
            .filter_map(|selector| {
                selector.iter().find_map(|component| match component {
                    Component::LocalName(name) => Some(name.lower_name.as_ref().to_string()),
                    _ => None,
                })
            })
            .collect();
        assert!(inline.iter().any(|name| name == "big"));
        for name in &inline {
            let role = element_to_role_known(&html5ever::LocalName::from(name.as_str()));
            assert!(
                matches!(
                    role,
                    Some(Role::Inline | Role::Link | Role::Image | Role::Ruby | Role::RubyText)
                ),
                "<{name}> lays out inline but takes {role:?}"
            );
        }
    }

    #[test]
    fn presentational_align_applies_under_author_rules() {
        use crate::style::{TextAlign, VerticalAlign};

        let style_of = |chapter: &Chapter, role: Role| {
            let node = chapter
                .iter_dfs()
                .map(|id| chapter.node(id).unwrap())
                .find(|n| n.role == role)
                .unwrap();
            chapter.styles.get(node.style).unwrap().clone()
        };
        let compile_with = |html: &str, css: &str| {
            let dom = parse_html(html);
            transform(
                &dom,
                &[
                    (user_agent_stylesheet(), Origin::UserAgent),
                    (Stylesheet::parse(css), Origin::Author),
                ],
            )
        };

        // `align=` alone centres; any matching author rule outranks it.
        let chapter = compile_with(r#"<html><body><p align="center">x</p></body></html>"#, "");
        assert_eq!(
            style_of(&chapter, Role::Paragraph).text_align,
            TextAlign::Center
        );
        let chapter = compile_with(
            r#"<html><body><p align="center">x</p></body></html>"#,
            "p { text-align: right }",
        );
        assert_eq!(
            style_of(&chapter, Role::Paragraph).text_align,
            TextAlign::Right
        );

        // `valign=` only on table parts.
        let chapter = compile_with(
            r#"<html><body><table><tr><td valign="middle">x</td></tr></table></body></html>"#,
            "",
        );
        assert_eq!(
            style_of(&chapter, Role::TableCell).vertical_align,
            VerticalAlign::Middle
        );
    }

    #[test]
    fn an_element_with_no_role_flows_inline_unless_a_rule_says_otherwise() {
        let roles = |chapter: &Chapter| -> Vec<Role> {
            chapter
                .iter_dfs()
                .map(|id| chapter.node(id).unwrap().role)
                .collect()
        };

        let chapter = compile("<p>He lived in <place>Boston</place> for years.</p>");
        assert_eq!(block_texts(&chapter), ["He lived in Boston for years."]);
        assert_eq!(
            roles(&chapter),
            [
                Role::Root,
                Role::Paragraph,
                Role::Text,
                Role::Inline,
                Role::Text,
                Role::Text
            ]
        );

        let dom = parse_html("<html><body><p>a <place>b</place> c</p></body></html>");
        let author = Stylesheet::parse("place { display: block }");
        let chapter = transform(
            &dom,
            &[
                (user_agent_stylesheet(), Origin::UserAgent),
                (author, Origin::Author),
            ],
        );
        assert!(roles(&chapter).contains(&Role::Container));

        let chapter = compile("<svg><g><text>t</text></g></svg>");
        assert!(!roles(&chapter).contains(&Role::Inline));
    }

    #[test]
    fn a_generic_element_takes_the_box_its_display_gives_it() {
        let dom = crate::html::parse_dom(concat!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><body>"#,
            r#"<h1>Title<span class="sub">Subtitle</span></h1>"#,
            r##"<div><a class="toc" href="#a">One</a><a class="toc" href="#b">Two</a></div>"##,
            r#"<p>a <div class="run">b</div> c</p>"#,
            "</body></html>"
        ));
        let author = Stylesheet::parse(".sub, .toc { display: block } .run { display: inline }");
        let chapter = transform(
            &dom,
            &[
                (user_agent_stylesheet(), Origin::UserAgent),
                (author, Origin::Author),
            ],
        );

        let roles: Vec<Role> = chapter
            .iter_dfs()
            .map(|id| chapter.node(id).unwrap().role)
            .collect();
        assert_eq!(
            roles,
            [
                Role::Root,
                Role::Heading(1),
                Role::Text,
                Role::Container,
                Role::Text,
                Role::Container,
                Role::Container,
                Role::Link,
                Role::Text,
                Role::Container,
                Role::Link,
                Role::Text,
                Role::Paragraph,
                Role::Text,
                Role::Inline,
                Role::Text,
                Role::Text,
            ]
        );
        let hrefs: Vec<(Role, Option<&str>, Option<&str>)> = chapter
            .iter_dfs()
            .filter(|&id| {
                chapter.semantics.href(id).is_some() || chapter.semantics.class(id) == Some("toc")
            })
            .map(|id| {
                (
                    chapter.node(id).unwrap().role,
                    chapter.semantics.class(id),
                    chapter.semantics.href(id),
                )
            })
            .collect();
        assert_eq!(
            hrefs,
            [
                (Role::Container, Some("toc"), None),
                (Role::Link, None, Some("#a")),
                (Role::Container, Some("toc"), None),
                (Role::Link, None, Some("#b")),
            ]
        );
        assert_eq!(block_texts(&chapter)[2], "a b c");
    }

    #[test]
    fn a_big_initial_stays_in_its_line_at_its_larger_size() {
        let chapter = compile(
            r#"<p><big><big><big>T</big></big></big><span class="small">HE</span> Shah</p>"#,
        );
        let roles: Vec<Role> = chapter
            .iter_dfs()
            .map(|id| chapter.node(id).unwrap().role)
            .collect();
        assert_eq!(
            roles,
            [
                Role::Root,
                Role::Paragraph,
                Role::Inline,
                Role::Inline,
                Role::Inline,
                Role::Text,
                Role::Inline,
                Role::Text,
                Role::Text,
            ]
        );
        assert_eq!(block_texts(&chapter), ["THE Shah"]);
        assert!((font_px_of(&chapter, "T") - 16.0 * 1.2f32.powi(3)).abs() < 1e-3);
        assert!((font_px_of(&compile("<p><small>s</small></p>"), "s") - 16.0 * 0.833).abs() < 1e-3);
    }
}
