//! Replaces a KFX book's metadata and cover, leaving its text, its identity
//! and so a Kindle's reading position untouched.

use image::DynamicImage;

use crate::formats::kfx::container::get_field;
use crate::formats::kfx::error::KfxError;
use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::package::{KfxPackage, set_field};
use crate::formats::kfx::resource_index::first_content_resource_name;
use crate::formats::kfx::symbols::KfxSymbol;
use crate::image::{ImageFormat, ImageLimit, jpeg};
use crate::model::{Contributor, Metadata};

/// What [`set_metadata`] replaces. `None` leaves a field as it is, and an empty
/// string takes it out of the book.
#[derive(Debug, Default, Clone)]
pub struct MetadataEdit {
    pub title: Option<String>,
    /// The title's reading. Without one, the book's own stays if the title does.
    pub title_sort: Option<String>,
    /// Every author, replacing the book's list unless empty. One without a
    /// `file_as` keeps the reading the book has for that name.
    pub creators: Vec<Contributor>,
    pub publisher: Option<String>,
    pub date: Option<String>,
    pub description: Option<String>,
    /// A picture in any raster format, stored as JPEG.
    pub cover: Option<Vec<u8>>,
}

type Fields = Vec<(u64, IonValue)>;

/// `kfx` with `edit` applied. Every entity it does not concern is copied
/// verbatim.
pub fn set_metadata(kfx: &[u8], edit: &MetadataEdit) -> Result<Vec<u8>, KfxError> {
    let mut pkg = KfxPackage::parse(kfx)?;
    let mut cover_name = None;
    let mut found = false;

    for at in pkg.positions_of_type(KfxSymbol::BookMetadata as u32) {
        let mut value = pkg.entities()[at].parse_ion()?;
        let Some(entries) = title_entries(&mut value) else {
            continue;
        };
        found = true;
        cover_name = cover_name.or_else(|| {
            let value = entries.iter().find_map(|e| entry(e, "cover_image"))?;
            first_text(value, &pkg)
        });
        edit_entries(entries, edit);
        pkg.set_ion(at, &value)?;
    }
    // An old book states these in `$258 metadata`, beside its reading orders.
    for at in pkg.positions_of_type(KfxSymbol::Metadata as u32) {
        let mut value = pkg.entities()[at].parse_ion()?;
        let Some(fields) = fields_mut(&mut value) else {
            continue;
        };
        let states = |key: KfxSymbol| get_field(fields, key as u64).is_some();
        if !states(KfxSymbol::Title) && !states(KfxSymbol::Author) {
            continue;
        }
        found = true;
        cover_name = cover_name
            .or_else(|| first_text(get_field(fields, KfxSymbol::CoverImage as u64)?, &pkg));
        edit_flat(fields, edit);
        pkg.set_ion(at, &value)?;
    }
    if !found {
        return Err(KfxError::InvalidKfx("the book states no metadata".into()));
    }

    match (&edit.cover, cover_name) {
        (Some(picture), Some(name)) => set_cover(&mut pkg, &name, picture)?,
        // The rest is worth having without it.
        (Some(_), None) => eprintln!("Warning: the book has no cover to replace"),
        (None, _) => {}
    }
    Ok(pkg.into_bytes())
}

/// The entries of `kindle_title_metadata` in a `book_metadata` fragment.
fn title_entries(value: &mut IonValue) -> Option<&mut Vec<IonValue>> {
    let categories = list_mut(fields_mut(value)?, KfxSymbol::CategorisedMetadata)?;
    let title = categories.iter_mut().filter_map(fields_mut).find(|f| {
        get_field(f, KfxSymbol::Category as u64).and_then(IonValue::as_string)
            == Some("kindle_title_metadata")
    })?;
    list_mut(title, KfxSymbol::Metadata)
}

fn edit_entries(entries: &mut Vec<IonValue>, edit: &MetadataEdit) {
    let texts = |entries: &[IonValue], key: &str| -> Vec<String> {
        entries
            .iter()
            .filter_map(|e| entry(e, key)?.as_string().map(str::to_string))
            .collect()
    };

    let title = edit.title.as_ref().filter(|t| !t.is_empty());
    let renamed = title.is_some_and(|t| texts(entries, "title").first() != Some(t));
    if let Some(title) = title {
        set_entries(entries, "title", vec![title.clone()]);
    }
    match &edit.title_sort {
        Some(reading) => set_entries(entries, "title_pronunciation", vec![reading.clone()]),
        None if renamed => set_entries(entries, "title_pronunciation", Vec::new()),
        None => {}
    }

    if !edit.creators.is_empty() {
        let names = texts(entries, "author");
        let readings = texts(entries, "author_pronunciation");
        let mut new = Metadata {
            creators: edit.creators.clone(),
            ..Default::default()
        };
        for creator in &mut new.creators {
            let own = names.iter().position(|n| *n == creator.name);
            let own = own.and_then(|i| readings.get(i).cloned());
            creator.file_as = creator.file_as.take().or(own).filter(|r| !r.is_empty());
        }
        set_entries(entries, "author", new.creator_names());
        set_entries(entries, "author_pronunciation", new.creator_sort_keys());
    }

    for (key, value) in [
        ("publisher", &edit.publisher),
        ("issue_date", &edit.date),
        ("description", &edit.description),
    ] {
        if let Some(value) = value {
            set_entries(entries, key, vec![value.clone()]);
        }
    }
}

/// `$258 metadata` states the same as fields of its own, and no readings.
fn edit_flat(fields: &mut Fields, edit: &MetadataEdit) {
    let authors = (!edit.creators.is_empty()).then(|| {
        let names = edit.creators.iter().map(|c| c.name.clone());
        match get_field(fields, KfxSymbol::Author as u64) {
            Some(IonValue::List(_)) => IonValue::List(names.map(IonValue::String).collect()),
            _ => IonValue::String(names.collect::<Vec<_>>().join(" & ")),
        }
    });
    let text = |value: &Option<String>| value.clone().map(IonValue::String);
    for (key, value) in [
        (KfxSymbol::Title, text(&edit.title)),
        (KfxSymbol::Author, authors),
        (KfxSymbol::Publisher, text(&edit.publisher)),
        (KfxSymbol::IssueDate, text(&edit.date)),
        (KfxSymbol::Description, text(&edit.description)),
    ] {
        match value {
            Some(IonValue::String(s)) if s.is_empty() => {
                if key != KfxSymbol::Title {
                    fields.retain(|(k, _)| *k != key as u64);
                }
            }
            Some(value) => set_field(fields, key as u64, value),
            None => {}
        }
    }
}

/// Put `picture` where the book keeps the picture `name`, with its thumbnail,
/// and fit the page showing nothing else to it.
fn set_cover(pkg: &mut KfxPackage, name: &str, picture: &[u8]) -> Result<(), KfxError> {
    let (jpeg, img) = as_jpeg(picture)?;
    let resource = replace_picture(pkg, name, &jpeg, img.width(), img.height())?;

    let thumbnail = get_field(&resource, KfxSymbol::Thumbnails as u64)
        .and_then(|v| first_text(v, pkg))
        .and_then(|name| Some((resource_fields(pkg, &name).ok()?.1, name)));
    if let Some((old, name)) = thumbnail {
        let side = |key: KfxSymbol| {
            let px = get_field(&old, key as u64).and_then(IonValue::as_int);
            px.and_then(|px| u32::try_from(px).ok())
                .filter(|px| *px > 0)
        };
        let limit = ImageLimit {
            width: side(KfxSymbol::ResourceWidth).unwrap_or(512),
            height: side(KfxSymbol::ResourceHeight).unwrap_or(512),
        };
        let small = limit.shrink(img.clone());
        let jpeg = jpeg::encode_as_jpeg(&small)
            .ok_or_else(|| KfxError::JpegEncode("cover thumbnail".into()))?;
        replace_picture(pkg, &name, &jpeg, small.width(), small.height())?;
    }

    // The cover's page scales to the screen from the size it states.
    let mut stories = Vec::new();
    for at in pkg.positions_of_type(KfxSymbol::Storyline as u32) {
        let mut value = pkg.entities()[at].parse_ion()?;
        if first_content_resource_name(&value, pkg.symbols()).as_deref() != Some(name) {
            continue;
        }
        let Some(fields) = fields_mut(&mut value) else {
            continue;
        };
        let lone = matches!(
            get_field(fields, KfxSymbol::ContentList as u64).and_then(IonValue::as_list),
            Some([only]) if only.get(KfxSymbol::ResourceName as u64).is_some()
        );
        if let (true, Some(story)) = (lone, get_field(fields, KfxSymbol::StoryName as u64)) {
            stories.push(story.clone());
        }
    }
    for at in pkg.positions_of_type(KfxSymbol::Section as u32) {
        let mut value = pkg.entities()[at].parse_ion()?;
        let mut changed = false;
        let pages = fields_mut(&mut value).and_then(|f| list_mut(f, KfxSymbol::PageTemplates));
        for page in pages.into_iter().flatten().filter_map(fields_mut) {
            let shows = get_field(page, KfxSymbol::StoryName as u64);
            if !shows.is_some_and(|story| stories.contains(story)) {
                continue;
            }
            for (key, px) in [
                (KfxSymbol::FixedWidth, img.width()),
                (KfxSymbol::FixedHeight, img.height()),
            ] {
                if get_field(page, key as u64).is_some() {
                    set_field(page, key as u64, IonValue::Int(px.into()));
                    changed = true;
                }
            }
        }
        if changed {
            pkg.set_ion(at, &value)?;
        }
    }
    Ok(())
}

/// `picture` as a JPEG a Kindle shows, and decoded.
fn as_jpeg(picture: &[u8]) -> Result<(Vec<u8>, DynamicImage), KfxError> {
    let unreadable = || KfxError::JpegEncode("the new cover is no picture kfxconv can read".into());
    let img = image::load_from_memory(picture).map_err(|_| unreadable())?;
    // A book has to declare a JPEG with restart markers, so none keeps them.
    let restarts = |data: &[u8]| {
        data.windows(2)
            .any(|w| w[0] == 0xFF && (0xD0..=0xD7).contains(&w[1]))
    };
    let jpeg = if ImageFormat::sniff(picture) == Some(ImageFormat::Jpeg) && !restarts(picture) {
        jpeg::sanitize_for_kfx(picture).unwrap_or_else(|| picture.to_vec())
    } else {
        jpeg::encode_as_jpeg(&img).ok_or_else(unreadable)?
    };
    Ok((jpeg, img))
}

/// Store `jpeg` as the picture `name`. Returns the fields that describe it.
fn replace_picture(
    pkg: &mut KfxPackage,
    name: &str,
    jpeg: &[u8],
    width: u32,
    height: u32,
) -> Result<Fields, KfxError> {
    let (at, mut fields) = resource_fields(pkg, name)?;
    let media = get_field(&fields, KfxSymbol::Location as u64)
        .and_then(|v| first_text(v, pkg))
        .and_then(|location| pkg.find(KfxSymbol::Bcrawmedia as u32, &location))
        .ok_or_else(|| KfxError::InvalidKfx(format!("the picture {name} is missing")))?;
    pkg.set_media(media, jpeg)?;

    let mime = match get_field(&fields, KfxSymbol::Mime as u64).and_then(IonValue::as_string) {
        Some("image/jpg") => "image/jpg", // Amazon's own spelling
        _ => "image/jpeg",
    };
    for (key, value) in [
        (KfxSymbol::Format, IonValue::Symbol(KfxSymbol::Jpg as u64)),
        (KfxSymbol::Mime, IonValue::String(mime.into())),
        (KfxSymbol::ResourceWidth, IonValue::Int(width.into())),
        (KfxSymbol::ResourceHeight, IonValue::Int(height.into())),
    ] {
        set_field(&mut fields, key as u64, value);
    }
    pkg.set_ion(at, &IonValue::Struct(fields.clone()))?;
    Ok(fields)
}

/// Where the `external_resource` called `name` is, and its fields.
fn resource_fields(pkg: &KfxPackage, name: &str) -> Result<(usize, Fields), KfxError> {
    for at in pkg.positions_of_type(KfxSymbol::ExternalResource as u32) {
        let mut value = pkg.entities()[at].parse_ion()?;
        if let Some(fields) = fields_mut(&mut value)
            && let Some(own) = get_field(fields, KfxSymbol::ResourceName as u64)
            && pkg.symbols().text_of_opt(own) == Some(name)
        {
            return Ok((at, std::mem::take(fields)));
        }
    }
    Err(KfxError::InvalidKfx(format!("no picture named {name}")))
}

/// The value of a metadata entry, if it is the one for `key`.
fn entry<'a>(entry: &'a IonValue, key: &str) -> Option<&'a IonValue> {
    (entry.get(KfxSymbol::Key as u64)?.as_string()? == key)
        .then(|| entry.get(KfxSymbol::Value as u64))
        .flatten()
}

/// State `key` once per value, where it stood or at the end. Empty values are
/// left out.
fn set_entries(entries: &mut Vec<IonValue>, key: &str, values: Vec<String>) {
    let at = entries.iter().position(|e| entry(e, key).is_some());
    let at = at.unwrap_or(entries.len());
    entries.retain(|e| entry(e, key).is_none());
    let new = values.into_iter().filter(|v| !v.is_empty()).map(|value| {
        IonValue::Struct(vec![
            (KfxSymbol::Key as u64, IonValue::String(key.to_string())),
            (KfxSymbol::Value as u64, IonValue::String(value)),
        ])
    });
    entries.splice(at..at, new);
}

/// A name stated as text, as a symbol, or as a list holding one.
fn first_text(value: &IonValue, pkg: &KfxPackage) -> Option<String> {
    let value = value.unwrap_annotated();
    let value = value.as_list().map_or(Some(value), <[_]>::first)?;
    pkg.symbols().text_of_opt(value).map(str::to_string)
}

fn fields_mut(value: &mut IonValue) -> Option<&mut Fields> {
    match value {
        IonValue::Annotated(_, inner) => fields_mut(inner),
        IonValue::Struct(fields) => Some(fields),
        _ => None,
    }
}

fn list_mut(fields: &mut Fields, key: KfxSymbol) -> Option<&mut Vec<IonValue>> {
    match fields.iter_mut().find(|(k, _)| *k == key as u64) {
        Some((_, IonValue::List(items))) => Some(items),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Book, Format};

    const FIXTURE: &str = "tests/fixtures/[太宰 治] 人間失格.kfx";

    fn named(name: &str, file_as: Option<&str>) -> Contributor {
        Contributor {
            file_as: file_as.map(str::to_string),
            ..Contributor::named(name)
        }
    }

    /// A reading stays with the name it was given for, and goes with it.
    #[test]
    fn a_reading_stays_with_its_name() {
        let kfx = std::fs::read(FIXTURE).unwrap();
        let read = |edit: &MetadataEdit| {
            let out = set_metadata(&kfx, edit).unwrap();
            let book = Book::from_bytes(&out, Format::Kfx).unwrap();
            let m = book.metadata();
            (m.title.clone(), m.title_sort.clone(), m.creators.clone())
        };
        let own = ("人間失格", Some("にんげんしっかく"));
        let dazai = named("太宰 治", Some("だざい おさむ"));
        for (title, title_sort, creators, expected_title, expected_creators) in [
            (None, None, vec![], own, vec![dazai.clone()]),
            (
                Some("人間失格"),
                None,
                vec![named("太宰 治", None)],
                own,
                vec![dazai.clone()],
            ),
            (
                Some("新題"),
                None,
                vec![named("別人", None)],
                ("新題", None),
                vec![named("別人", None)],
            ),
            (
                Some("新題"),
                Some("シンダイ"),
                vec![named("太宰 治", None), named("別人", Some("ベツジン"))],
                ("新題", Some("シンダイ")),
                vec![dazai.clone(), named("別人", Some("ベツジン"))],
            ),
        ] {
            let edit = MetadataEdit {
                title: title.map(str::to_string),
                title_sort: title_sort.map(str::to_string),
                creators,
                ..Default::default()
            };
            let (title, sort, creators) = read(&edit);
            assert_eq!((title.as_str(), sort.as_deref()), expected_title);
            assert_eq!(creators, expected_creators);
        }
    }

    /// Only the metadata and the cover's own entities change.
    #[test]
    fn the_rest_of_the_book_is_untouched() {
        let kfx = std::fs::read(FIXTURE).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(300, 400, image::Rgb([200, 30, 30]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let edit = MetadataEdit {
            description: Some("一行目\n二行目".into()),
            publisher: Some(String::new()),
            cover: Some(png.into_inner()),
            ..Default::default()
        };
        let out = set_metadata(&kfx, &edit).unwrap();

        let (before, after) = (
            KfxPackage::parse(&kfx).unwrap(),
            KfxPackage::parse(&out).unwrap(),
        );
        assert_eq!(before.container_id(), after.container_id());
        assert_eq!(before.entities().len(), after.entities().len());
        let changed: Vec<u32> = before
            .entities()
            .iter()
            .zip(after.entities())
            .filter(|(a, b)| a.raw() != b.raw())
            .map(|(a, _)| a.type_id())
            .collect();
        let mut expected = [
            KfxSymbol::BookMetadata,
            KfxSymbol::ExternalResource,
            KfxSymbol::Bcrawmedia,
            KfxSymbol::Section,
        ]
        .map(|t| t as u32);
        expected.sort_unstable();
        let mut sorted = changed;
        sorted.sort_unstable();
        assert_eq!(sorted, expected);

        let mut book = Book::from_bytes(&out, Format::Kfx).unwrap();
        assert_eq!(
            book.metadata().description.as_deref(),
            Some("一行目\n二行目")
        );
        assert_eq!(book.metadata().publisher, None);
        assert_eq!(book.metadata().title, "人間失格");
        let cover = book.metadata().cover_image.clone().unwrap();
        let cover = book.load_asset(std::path::Path::new(&cover)).unwrap();
        assert_eq!(
            crate::util::extract_image_dimensions(&cover),
            Some((300, 400))
        );
        assert!(crate::formats::kfx::converts_to_epub(&out));

        let edit = MetadataEdit {
            cover: Some(b"no picture".to_vec()),
            ..Default::default()
        };
        assert!(set_metadata(&kfx, &edit).is_err());
    }
}
