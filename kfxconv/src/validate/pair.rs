//! The two books a conversion check compares, opened once: [`Epub`] and [`Kfx`]
//! hold what the checks of [`super::fidelity`] and [`super::coverage`] read, and
//! parse each part the first time one asks for it.

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::io::{self, Cursor, Read};

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::formats::epub::parser::OpfData;
use crate::formats::epub::structure::resolve_href;
use crate::formats::epub::{parse_container_xml, parse_opf};
use crate::formats::kfx::container::{
    EntityLoc, SymbolTable, parse_container_header, parse_container_info, parse_entity,
    parse_index_table, slice_at,
};
use crate::formats::kfx::ion::IonValue;
use crate::html::{
    Origin, Stylesheet, extract_stylesheets_from_dom, hidden_elements, inline_css_imports,
    parse_dom, resolve_path,
};
use crate::util::percent_decode;

/// An EPUB and a KFX, one converted from the other.
pub struct BookPair<'a> {
    pub epub: Epub<'a>,
    pub kfx: Kfx<'a>,
}

impl<'a> BookPair<'a> {
    pub fn open(
        epub: impl Into<Cow<'a, [u8]>>,
        kfx: impl Into<Cow<'a, [u8]>>,
    ) -> Result<Self, String> {
        Ok(Self {
            epub: Epub::open(epub)?,
            kfx: Kfx::open(kfx)?,
        })
    }
}

/// An EPUB's package and spine documents.
pub struct Epub<'a> {
    archive: RefCell<ZipArchive<Cursor<Cow<'a, [u8]>>>>,
    /// The OPF as text, for what [`parse_opf`] leaves out.
    pub(crate) opf_text: String,
    pub(crate) opf: OpfData,
    opf_dir: String,
    docs: OnceCell<Vec<SpineDoc>>,
}

/// A spine document the archive holds.
pub(crate) struct SpineDoc {
    /// As the manifest states it.
    pub href: String,
    pub media_type: String,
    /// The zip entry.
    pub path: String,
    pub xhtml: String,
    visible: OnceCell<String>,
}

impl<'a> Epub<'a> {
    pub fn open(bytes: impl Into<Cow<'a, [u8]>>) -> Result<Self, String> {
        let mut archive = ZipArchive::new(Cursor::new(bytes.into()))
            .map_err(|e| format!("not a valid zip: {}", e))?;
        let container = read_zip_entry(&mut archive, "META-INF/container.xml")
            .map_err(|e| format!("container.xml: {}", e))?;
        let opf_path =
            parse_container_xml(&container).map_err(|e| format!("container.xml parse: {:?}", e))?;
        let opf_bytes = read_zip_entry(&mut archive, &opf_path)
            .map_err(|e| format!("opf {}: {}", opf_path, e))?;
        let opf_text = decode(&opf_bytes);
        let opf = parse_opf(&opf_text).map_err(|e| format!("opf parse: {:?}", e))?;
        let opf_dir = opf_path.rfind('/').map_or("", |i| &opf_path[..=i]);
        Ok(Self {
            opf_dir: opf_dir.to_string(),
            archive: RefCell::new(archive),
            opf_text,
            opf,
            docs: OnceCell::new(),
        })
    }

    /// The zip entry an OPF href names.
    pub(crate) fn resolve(&self, href: &str) -> String {
        resolve_href(&self.opf_dir, href)
    }

    pub(crate) fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        read_zip_entry(&mut self.archive.borrow_mut(), path)
    }

    /// The entry at `path`, decoded by the encoding it declares.
    pub(crate) fn read_text(&self, path: &str) -> io::Result<String> {
        self.read(path).map(|bytes| decode(&bytes))
    }

    /// Up to the first 1024 bytes of the entry at `path`.
    pub(crate) fn read_head(&self, path: &str) -> Option<Vec<u8>> {
        let mut archive = self.archive.borrow_mut();
        let mut file = archive.by_name(path).ok()?;
        let mut buf = vec![0u8; 1024.min(file.size() as usize)];
        let n = file.read(&mut buf).ok()?;
        buf.truncate(n);
        Some(buf)
    }

    /// Every zip entry's name.
    pub(crate) fn entry_names(&self) -> HashSet<String> {
        let mut archive = self.archive.borrow_mut();
        (0..archive.len())
            .filter_map(|i| Some(archive.by_index(i).ok()?.name().ok()?.into_owned()))
            .collect()
    }

    /// The spine's documents in reading order, without those the archive lacks.
    pub(crate) fn docs(&self) -> &[SpineDoc] {
        self.docs.get_or_init(|| {
            self.opf
                .spine_ids
                .iter()
                .filter_map(|id| {
                    let (href, media_type) = self.opf.manifest.get(id)?;
                    let path = self.resolve(href);
                    Some(SpineDoc {
                        xhtml: self.read_text(&path).ok()?,
                        href: href.clone(),
                        media_type: media_type.clone(),
                        path,
                        visible: OnceCell::new(),
                    })
                })
                .collect()
        })
    }

    /// `doc` as [`visible_xhtml`] leaves it.
    pub(crate) fn visible<'d>(&self, doc: &'d SpineDoc) -> &'d str {
        doc.visible
            .get_or_init(|| visible_xhtml(self, &doc.path, &doc.xhtml))
    }
}

fn decode(bytes: &[u8]) -> String {
    let encoding = crate::util::extract_xml_encoding(bytes);
    crate::util::decode_text(bytes, encoding).into_owned()
}

fn read_zip_entry(
    archive: &mut ZipArchive<Cursor<Cow<'_, [u8]>>>,
    name: &str,
) -> io::Result<Vec<u8>> {
    let mut file = archive.by_name(name)?;
    let mut buf = Vec::with_capacity(file.size() as usize);
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

/// A KFX container's entities and symbols.
pub struct Kfx<'a> {
    bytes: Cow<'a, [u8]>,
    symbols: SymbolTable,
    entities: Vec<Entity>,
}

/// One entity of a container, read through [`Kfx::value`].
pub(crate) struct Entity {
    /// The symbol id of its fragment name.
    pub id: u32,
    pub type_id: u32,
    loc: EntityLoc,
    value: OnceCell<Option<IonValue>>,
}

impl<'a> Kfx<'a> {
    pub fn open(bytes: impl Into<Cow<'a, [u8]>>) -> Result<Self, String> {
        let bytes = bytes.into();
        let header = parse_container_header(&bytes).map_err(|e| format!("kfx header: {:?}", e))?;
        let info_data = slice_at(
            &bytes,
            header.container_info_offset,
            header.container_info_length,
        )
        .ok_or("container info out of bounds")?;
        let info =
            parse_container_info(info_data).map_err(|e| format!("kfx container info: {:?}", e))?;
        // SymbolTable::from_fragment seats doc-local ids at the container's
        // declared import max_id.
        let symbols = SymbolTable::from_fragment(
            info.doc_symbols
                .and_then(|(off, len)| slice_at(&bytes, off, len)),
        );
        let (idx_off, idx_len) = info.index.ok_or("kfx: no index table")?;
        let index_data = slice_at(&bytes, idx_off, idx_len).ok_or("kfx: index out of bounds")?;
        let entities = parse_index_table(index_data, header.header_len)
            .into_iter()
            .map(|loc| Entity {
                id: loc.id,
                type_id: loc.type_id,
                loc,
                value: OnceCell::new(),
            })
            .collect();
        Ok(Self {
            bytes,
            symbols,
            entities,
        })
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn entities(&self) -> &[Entity] {
        &self.entities
    }

    /// The Ion of `entity`; `None` where it holds none.
    pub(crate) fn value<'e>(&self, entity: &'e Entity) -> Option<&'e IonValue> {
        entity
            .value
            .get_or_init(|| parse_entity(&self.bytes, &entity.loc))
            .as_ref()
    }

    /// The text of symbol `id`, `?` for one the container does not define.
    pub(crate) fn resolve(&self, id: u64) -> String {
        self.symbols.resolve(id).to_string()
    }
}

/// Numbers each tag of a document, to find its element again in the DOM.
const TAG_NUMBER: &str = "data-kfxconv-tag";

/// `xhtml`, the document at `path`, without the elements its stylesheets set
/// to `display: none`. The converter drops those, and a check that counts them
/// reports a loss no reader sees.
fn visible_xhtml(epub: &Epub, path: &str, xhtml: &str) -> String {
    let tags = tag_ranges(xhtml);

    let mut numbered = String::with_capacity(xhtml.len() + tags.len() * 24);
    let mut copied = 0;
    for (n, tag) in tags.iter().enumerate() {
        numbered.push_str(&xhtml[copied..tag.name_end]);
        numbered.push_str(&format!(" {TAG_NUMBER}=\"{n}\""));
        copied = tag.name_end;
    }
    numbered.push_str(&xhtml[copied..]);

    let dom = parse_dom(&numbered);
    let (linked, inline) = extract_stylesheets_from_dom(&dom);
    let mut sheets: Vec<(Stylesheet, Origin)> = Vec::new();
    for href in linked {
        let css_path = resolve_path(path, &percent_decode(&href));
        if let Some(css) = read_css(epub, &css_path, &mut HashSet::new()) {
            sheets.push((Stylesheet::parse(&css), Origin::Author));
        }
    }
    for css in inline {
        sheets.push((Stylesheet::parse(&css), Origin::Author));
    }

    let mut hidden: Vec<&TagRange> = hidden_elements(&dom, &sheets)
        .into_iter()
        .filter_map(|id| tags.get(dom.get_attr(id, TAG_NUMBER)?.parse::<usize>().ok()?))
        .collect();
    hidden.sort_by_key(|tag| tag.start);

    let mut visible = String::with_capacity(xhtml.len());
    let mut copied = 0;
    for tag in hidden {
        if tag.start >= copied {
            visible.push_str(&xhtml[copied..tag.start]);
            copied = tag.end;
        }
    }
    visible.push_str(&xhtml[copied..]);
    visible
}

/// Where an element stands in its document, in bytes.
struct TagRange {
    start: usize,
    /// The end of the name in the start tag.
    name_end: usize,
    /// The end of the end tag, or of the start tag where nothing closes it.
    end: usize,
}

/// Every element of `xhtml`, in document order.
fn tag_ranges(xhtml: &str) -> Vec<TagRange> {
    let mut reader = Reader::from_str(xhtml);
    let mut tags: Vec<TagRange> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    loop {
        let event = reader.read_event();
        let end = reader.buffer_position() as usize;
        // The bytes a tag spends on its brackets, and on the slash of an empty one.
        let (tag, brackets) = match &event {
            Ok(Event::Start(tag)) => (tag, 2),
            Ok(Event::Empty(tag)) => (tag, 3),
            Ok(Event::End(_)) => {
                if let Some(n) = open.pop() {
                    tags[n].end = end;
                }
                continue;
            }
            Ok(Event::Eof) | Err(_) => return tags,
            Ok(_) => continue,
        };
        let start = end - tag.len() - brackets;
        if brackets == 2 {
            open.push(tags.len());
        }
        tags.push(TagRange {
            start,
            name_end: start + 1 + tag.name().as_ref().len(),
            end,
        });
    }
}

/// The stylesheet at `path` with its `@import`s inlined, each file once.
fn read_css(epub: &Epub, path: &str, visited: &mut HashSet<String>) -> Option<String> {
    if !visited.insert(path.to_string()) {
        return Some(String::new());
    }
    let bytes = epub.read(path).ok()?;
    let css = String::from_utf8_lossy(&bytes);
    Some(inline_css_imports(&css, path, |child| {
        read_css(epub, child, visited)
    }))
}
