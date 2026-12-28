//! Chapter entities: content, storyline and section fragments, cover and illustration storylines.

use super::*;

// Entity Assembler: Packages Schema output into KFX Entity Hierarchy

/// The background half of `<body>`'s style, when it declares a picture. `None`
/// for the ordinary chapter whose body paints nothing.
pub(super) fn page_background_style(chapter: &Chapter) -> Option<crate::style::ComputedStyle> {
    let root = chapter.styles.get(chapter.node(chapter.root())?.style)?;
    root.background_image.as_ref()?;
    Some(crate::style::ComputedStyle {
        background_image: root.background_image.clone(),
        background_repeat: root.background_repeat,
        background_position_x: root.background_position_x,
        background_position_y: root.background_position_y,
        background_size: root.background_size,
        background_color: root.background_color,
        ..Default::default()
    })
}

/// The axis `chapter` is written along: the computed writing mode of its
/// outermost styled box.
fn chapter_axis(chapter: &Chapter) -> Option<crate::style::WritingMode> {
    use crate::style::StyleId;
    let node = chapter.iter_dfs().find(|id| {
        chapter
            .node(*id)
            .is_some_and(|n| n.style != StyleId::DEFAULT)
    })?;
    let style = chapter.styles.get(chapter.node(node)?.style)?;
    Some(style.writing_mode)
}

/// Build chapter entities separately for grouped emission:
/// (section, storyline, Option<content>).
pub(super) fn build_chapter_entities_grouped(
    chapter: &Chapter,
    chapter_id: ChapterId,
    section_name: &str,
    ctx: &mut ExportContext,
) -> (KfxFragment, KfxFragment, Option<KfxFragment>) {
    use crate::formats::kfx::storyline::{ir_to_tokens, tokens_to_ion};

    // A cover chapter (image-only) passes three gates: no standalone c0 (a set
    // `cover_fragment_id` owns the cover), one Image node and no text, and no
    // in-spine cover claimed yet.
    let is_cover = ctx.cover_fragment_id.is_none()
        && !ctx.inline_cover_emitted
        && is_image_only_chapter(chapter);

    // A page holding one image and declaring its own pixel box is a full-page
    // illustration or a two-page spread.
    let is_full_page_illustration = !is_cover
        && is_image_only_chapter(chapter)
        && ctx
            .survey
            .page_viewports
            .get(&chapter_id)
            .is_some_and(|&(w, h)| w > 0 && h > 0);

    // 1. SETUP: Naming for this chapter's entity triad
    let story_name = format!("story_{}", section_name);
    let content_name = format!("content_{}", section_name);

    let section_name_symbol = ctx.symbols.get_or_intern(section_name);
    let story_name_symbol = ctx.symbols.get_or_intern(&story_name);
    let content_name_symbol = ctx.symbols.get_or_intern(&content_name);

    // Tell tokens_to_ion what content name to use for references
    ctx.begin_chapter(&content_name);

    // Get the section fragment ID assigned during Pass 1
    let section_id = ctx
        .get_chapter_fragment(chapter_id)
        .unwrap_or_else(|| ctx.next_fragment_id());

    // For an in-spine cover, the `cover_page` landmark takes this section's
    // page-template id (== section_id), a real Amazon KFX's target. The IR
    // landmark resolver defaults it to the storyline id.
    if is_cover && let Some(target) = ctx.landmark_fragments.get_mut(&LandmarkType::Cover) {
        target.fragment_id = section_id;
    }

    // =========================================================================
    let (storyline_content_list, content_strings) = if is_cover {
        ctx.inline_cover_emitted = true;
        // For cover chapters, generate flat storyline with direct image
        let content_list = build_cover_storyline(chapter, ctx);
        let text = ctx.drain_text();
        (content_list, text)
    } else if is_full_page_illustration {
        let content_list = build_illustration_storyline(chapter, ctx);
        let text = ctx.drain_text();
        (content_list, text)
    } else {
        // Normal chapter: full token-based generation
        let tokens = ir_to_tokens(chapter, ctx);
        let content_list = tokens_to_ion(&tokens, ctx);
        let text = ctx.drain_text();
        (content_list, text)
    };

    // 3. ASSEMBLE: Package into three KFX Entities

    // Entity A: CONTENT ($145) - Holds the raw text strings
    let content_fragment = if !content_strings.is_empty() {
        let content_ion = IonValue::Struct(vec![
            (
                KfxSymbol::Name as u64,
                IonValue::Symbol(content_name_symbol),
            ),
            (
                KfxSymbol::ContentList as u64,
                IonValue::List(content_strings.into_iter().map(IonValue::String).collect()),
            ),
        ]);
        Some(KfxFragment::new(
            KfxSymbol::Content,
            &content_name,
            content_ion,
        ))
    } else {
        None
    };

    // Entity B: STORYLINE ($259) - Holds the structure, references Content by name
    let storyline_ion = IonValue::Struct(vec![
        (
            KfxSymbol::StoryName as u64,
            IonValue::Symbol(story_name_symbol),
        ),
        (KfxSymbol::ContentList as u64, storyline_content_list),
    ]);
    let storyline_fragment = KfxFragment::new(KfxSymbol::Storyline, &story_name, storyline_ion);

    // Entity C: SECTION ($260) - Entry point, references Storyline by story_name
    let page_template = if is_cover {
        // Cover page: container sized to the cover image's pixel dimensions,
        // matching the resource exactly as Amazon's encoder does. Falls back to
        // a generic book-cover aspect on a failed Pass-1 probe.
        let (cw, ch) = ctx.cover_dimensions.unwrap_or((1400, 2100));
        IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Int(section_id as i64)),
            (
                KfxSymbol::StoryName as u64,
                IonValue::Symbol(story_name_symbol),
            ),
            (
                KfxSymbol::Type as u64,
                IonValue::Symbol(KfxSymbol::Container as u64),
            ),
            (KfxSymbol::FixedWidth as u64, IonValue::Int(cw as i64)),
            (KfxSymbol::FixedHeight as u64, IonValue::Int(ch as i64)),
            (
                KfxSymbol::Layout as u64,
                IonValue::Symbol(KfxSymbol::ScaleFit as u64),
            ),
            (
                KfxSymbol::Float as u64,
                IonValue::Symbol(KfxSymbol::Center as u64),
            ),
        ])
    } else {
        // Normal text page
        let mut fields = vec![
            (KfxSymbol::Id as u64, IonValue::Int(section_id as i64)),
            (
                KfxSymbol::StoryName as u64,
                IonValue::Symbol(story_name_symbol),
            ),
            (
                KfxSymbol::Type as u64,
                IonValue::Symbol(KfxSymbol::Text as u64),
            ),
        ];
        // A picture `<body>` paints belongs to the page: the storyline walk
        // emits the root's children and never the root. Only a background
        // reaches the page template; body's margins and padding stay behind.
        let mut page_style = page_background_style(chapter);
        if let Some(axis) =
            chapter_axis(chapter).filter(|axis| *axis != ctx.ir_document_writing_mode())
        {
            page_style.get_or_insert_with(Default::default).writing_mode = axis;
        }
        if let Some(style) = page_style {
            let symbol = ctx.register_ir_style(&style, Some("page"));
            fields.push((KfxSymbol::Style as u64, IonValue::Symbol(symbol)));
        }
        IonValue::Struct(fields)
    };

    let section_ion = IonValue::Struct(vec![
        (
            KfxSymbol::SectionName as u64,
            IonValue::Symbol(section_name_symbol),
        ),
        (
            KfxSymbol::PageTemplates as u64,
            IonValue::List(vec![page_template]),
        ),
    ]);
    let section_fragment =
        KfxFragment::new_with_id(KfxSymbol::Section, section_id, section_name, section_ion);

    (section_fragment, storyline_fragment, content_fragment)
}

/// Land every link target the chapter holds on `content_id`. A chapter whose
/// storyline is one image keeps none of the elements an id was written on, and
/// `content_id` is the page a link into it reaches.
fn anchor_page_targets(chapter: &Chapter, content_id: u64, ctx: &mut ExportContext) {
    for node_id in chapter.iter_dfs() {
        ctx.create_anchor_if_needed(node_id, content_id, 0);
    }
}

/// Storyline for a full-page illustration: a container filling the page holding
/// one centred full-width image. Mirrors the shape Amazon gives an illustration
/// page in a reflowing book.
fn build_illustration_storyline(chapter: &Chapter, ctx: &mut ExportContext) -> IonValue {
    use crate::model::Role;
    use crate::style::{ComputedStyle, Length};

    // The source's own axis, keeping these two styles out of the per-style
    // `writing_mode` overrides a vertical book must not carry.
    let writing_mode = ctx.ir_style_baseline_writing_mode();
    let wrapper_style = ComputedStyle {
        width: Length::Percent(100.0),
        height: Length::Percent(100.0),
        writing_mode,
        ..Default::default()
    };
    // `margin: auto` on both sides resolves to `box_align: center` in the style
    // schema, which needs a definite width beside it.
    let image_style = ComputedStyle {
        width: Length::Percent(100.0),
        margin_left: Length::Auto,
        margin_right: Length::Auto,
        writing_mode,
        ..Default::default()
    };

    for node_id in chapter.iter_dfs() {
        let Some(node) = chapter.node(node_id) else {
            continue;
        };
        if node.role != Role::Image {
            continue;
        }
        let Some(src) = chapter.semantics.src(node_id) else {
            continue;
        };
        // `get_name` answers for the assets pass 1 registered; a `src` naming
        // none has no `external_resource` to reach.
        let Some(resource_name) = ctx.resource_registry.get_name(src).map(str::to_string) else {
            continue;
        };
        let resource_symbol = ctx.symbols.get_or_intern(&resource_name);
        let wrapper_symbol = ctx.register_ir_style(&wrapper_style, None);
        let image_symbol = ctx.register_ir_style(&image_style, None);

        let wrapper_id = ctx.fragment_ids.next_id();
        let image_id = ctx.fragment_ids.next_id();
        // Both elements the storyline holds take a reading position, in
        // document order: §10.2 gives every content element one, and the
        // chapter-start anchor lands on the wrapper.
        ctx.record_content_id(wrapper_id);
        ctx.record_content_slot(wrapper_id);
        ctx.record_content_id(image_id);
        ctx.record_content_slot(image_id);
        ctx.resolve_pending_chapter_anchor(wrapper_id);
        anchor_page_targets(chapter, wrapper_id, ctx);

        let image = IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Int(image_id as i64)),
            (KfxSymbol::Style as u64, IonValue::Symbol(image_symbol)),
            (
                KfxSymbol::Type as u64,
                IonValue::Symbol(KfxSymbol::Image as u64),
            ),
            (
                KfxSymbol::ResourceName as u64,
                IonValue::Symbol(resource_symbol),
            ),
        ]);
        return IonValue::List(vec![IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Int(wrapper_id as i64)),
            (
                KfxSymbol::Layout as u64,
                IonValue::Symbol(KfxSymbol::Vertical as u64),
            ),
            (KfxSymbol::Style as u64, IonValue::Symbol(wrapper_symbol)),
            (
                KfxSymbol::Type as u64,
                IonValue::Symbol(KfxSymbol::Container as u64),
            ),
            (KfxSymbol::ContentList as u64, IonValue::List(vec![image])),
        ])]);
    }
    IonValue::List(Vec::new())
}

/// Build a simplified storyline for cover chapters: the image directly in
/// content_list — `[{ type: image, resource_name, style }]`.
fn build_cover_storyline(chapter: &Chapter, ctx: &mut ExportContext) -> IonValue {
    use crate::model::Role;

    // Find the image node
    for node_id in chapter.iter_dfs() {
        let node = match chapter.node(node_id) {
            Some(n) => n,
            None => continue,
        };

        if node.role == Role::Image {
            // Get the image source, skipping one the book holds no bytes for
            if let Some(src) = chapter.semantics.src(node_id)
                && let Some(resource_name) = ctx.resource_registry.get_name(src).map(str::to_string)
            {
                let resource_name_symbol = ctx.symbols.get_or_intern(&resource_name);

                // Register style and get symbol. Cover image often has a
                // distinctive source class like `p-cover` — passing it as a
                // hint keeps that name in the KFX style symbol table.
                let style_symbol = ctx.register_block_style(
                    BlockStyle {
                        style: node.style,
                        class_hint: chapter.semantics.class(node_id),
                        ..Default::default()
                    },
                    &chapter.styles,
                );

                // Generate unique container ID
                let container_id = ctx.fragment_ids.next_id();

                // Record content ID for position_map and location_map
                ctx.record_content_id(container_id);
                // Record length of 1 for image (per kfx_output algorithm)
                ctx.record_content_slot(container_id);

                // The pending chapter-start anchor, skipped by the cover path
                ctx.resolve_pending_chapter_anchor(container_id);
                anchor_page_targets(chapter, container_id, ctx);

                // Build the image struct directly (no container wrapper)
                let image_struct = IonValue::Struct(vec![
                    (KfxSymbol::Id as u64, IonValue::Int(container_id as i64)),
                    (KfxSymbol::Style as u64, IonValue::Symbol(style_symbol)),
                    (
                        KfxSymbol::Type as u64,
                        IonValue::Symbol(KfxSymbol::Image as u64),
                    ),
                    (
                        KfxSymbol::ResourceName as u64,
                        IonValue::Symbol(resource_name_symbol),
                    ),
                ]);

                return IonValue::List(vec![image_struct]);
            }
        }
    }

    // Fallback: empty list if no image found
    IonValue::List(vec![])
}

/// Build the three KFX entities for a chapter: Content, Storyline, Section.
/// `ir_to_tokens` and `tokens_to_ion` carry the element semantics; this knows
/// the entity topology only.
#[allow(dead_code)]
fn build_chapter_entities(
    chapter: &Chapter,
    chapter_id: ChapterId,
    section_name: &str,
    ctx: &mut ExportContext,
) -> Vec<KfxFragment> {
    use crate::formats::kfx::storyline::{ir_to_tokens, tokens_to_ion};

    let mut fragments = Vec::new();

    // 1. SETUP: Naming for this chapter's entity triad
    let story_name = format!("story_{}", section_name);
    let content_name = format!("content_{}", section_name);

    let section_name_symbol = ctx.symbols.get_or_intern(section_name);
    let story_name_symbol = ctx.symbols.get_or_intern(&story_name);
    let content_name_symbol = ctx.symbols.get_or_intern(&content_name);

    // Tell tokens_to_ion what content name to use for references
    ctx.begin_chapter(&content_name);

    // Get the section fragment ID assigned during Pass 1
    let section_id = ctx
        .get_chapter_fragment(chapter_id)
        .unwrap_or_else(|| ctx.next_fragment_id());

    // 2. GENERATE: `ir_to_tokens` builds Tokens from the Schema;
    //    `tokens_to_ion` splits structure into Ion and text into `ctx.text_accumulator`.
    let tokens = ir_to_tokens(chapter, ctx);
    let storyline_content_list = tokens_to_ion(&tokens, ctx);

    // Drain the accumulated text strings (captured during tokens_to_ion)
    let content_strings = ctx.drain_text();

    // 3. ASSEMBLE: Package into three KFX Entities

    // Entity A: CONTENT ($145) - Holds the raw text strings
    if !content_strings.is_empty() {
        let content_ion = IonValue::Struct(vec![
            (
                KfxSymbol::Name as u64,
                IonValue::Symbol(content_name_symbol),
            ),
            (
                KfxSymbol::ContentList as u64,
                IonValue::List(content_strings.into_iter().map(IonValue::String).collect()),
            ),
        ]);
        fragments.push(KfxFragment::new(
            KfxSymbol::Content,
            &content_name,
            content_ion,
        ));
    }

    // Entity B: STORYLINE ($259) - Holds the structure, references Content by name
    let storyline_ion = IonValue::Struct(vec![
        (
            KfxSymbol::StoryName as u64,
            IonValue::Symbol(story_name_symbol),
        ),
        (KfxSymbol::ContentList as u64, storyline_content_list),
    ]);
    fragments.push(KfxFragment::new(
        KfxSymbol::Storyline,
        &story_name,
        storyline_ion,
    ));

    // Entity C: SECTION ($260) - Entry point, references Storyline by story_name
    let page_template = IonValue::Struct(vec![
        (KfxSymbol::Id as u64, IonValue::Int(section_id as i64)),
        (
            KfxSymbol::StoryName as u64,
            IonValue::Symbol(story_name_symbol),
        ),
        (
            KfxSymbol::Type as u64,
            IonValue::Symbol(KfxSymbol::Text as u64),
        ),
    ]);

    let section_ion = IonValue::Struct(vec![
        (
            KfxSymbol::SectionName as u64,
            IonValue::Symbol(section_name_symbol),
        ),
        (
            KfxSymbol::PageTemplates as u64,
            IonValue::List(vec![page_template]),
        ),
    ]);
    fragments.push(KfxFragment::new_with_id(
        KfxSymbol::Section,
        section_id,
        section_name,
        section_ion,
    ));

    fragments
}
