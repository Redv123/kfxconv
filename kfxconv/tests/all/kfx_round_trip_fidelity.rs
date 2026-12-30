//! What a KFX → IR → KFX round trip costs, measured entity by entity.
//! `validate source` asks whether a container is self-consistent; this asks
//! whether it is still the same book.

use kfxconv::Book;
use kfxconv::formats::kfx::diff;
use kfxconv::model::Format;

const FIXTURE: &str = "tests/fixtures/[小栗 虫太郎] 黒死館殺人事件 (2012).kfx";

fn round_trip(kfx: &[u8]) -> Vec<u8> {
    let mut book = Book::from_bytes(kfx, Format::Kfx).expect("import the fixture");
    let mut sink = std::io::Cursor::new(Vec::new());
    book.export(Format::Kfx, &mut sink).expect("export to KFX");
    sink.into_inner()
}

#[test]
fn a_round_trip_keeps_the_prose_element_ids_and_media() {
    let Ok(kfx) = std::fs::read(FIXTURE) else {
        return; // fixture not present in this checkout
    };
    let out = round_trip(&kfx);
    let d = diff::diff("source", &kfx, "round-trip", &out).expect("diff");

    assert!(
        d.text.identical,
        "prose must survive a round trip: {:?}",
        d.text.divergence
    );
    assert_eq!(
        d.text.zwsp.a, d.text.zwsp.b,
        "no zero-width space may be injected into the prose"
    );

    // Element ids are what a device's stored annotations and reading position
    // resolve through. An id that survives must still name the same text — a
    // reused id pointing at other words sends every highlight somewhere else.
    assert_eq!(
        d.eids.surviving, d.eids.same_text,
        "every surviving element id must still name the same text"
    );
    assert!(
        d.eids.same_text * 10 >= d.eids.count.a * 9,
        "at least 90% of element ids should survive with their text, got {} of {}",
        d.eids.same_text,
        d.eids.count.a
    );

    // No picture is dropped or invented. This fixture stores JPEG, which the
    // export re-encodes into the JPEG-XR plates a device reads, so its bytes
    // are expected to move; a JPEG-XR source is copied verbatim instead.
    assert_eq!(
        d.media.count.a, d.media.count.b,
        "no media file added or dropped"
    );

    // Ruby survives essentially intact. A handful of readings are lost, so
    // the bound keeps that from growing rather than asserting zero.
    assert!(
        d.ruby.lost * 100 <= d.ruby.readings.a,
        "at most 1% of ruby readings may be lost, got {} of {}",
        d.ruby.lost,
        d.ruby.readings.a
    );
}

/// `kfxconv convert` of a KFX to KFX changes nothing it is not asked to.
#[test]
fn converting_kfx_to_kfx_keeps_the_file() {
    let Ok(kfx) = std::fs::read(FIXTURE) else {
        return; // fixture not present in this checkout
    };
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.kfx");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_kfxconv"))
        .args(["convert", "--quiet", FIXTURE])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(std::fs::read(&out).unwrap() == kfx, "the bytes moved");

    let status = std::process::Command::new(env!("CARGO_BIN_EXE_kfxconv"))
        .args(["convert", "--quiet", FIXTURE, "-t", "kfx"])
        .status()
        .unwrap();
    assert_eq!(
        status.code(),
        Some(1),
        "no output path is an error, not a panic"
    );

    // A book short of a chapter fails, and the file already at the output stays.
    let broken = dir.path().join("broken.epub");
    let epub = std::fs::File::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
    let mut from = zip::ZipArchive::new(epub).unwrap();
    let mut to = zip::ZipWriter::new(std::fs::File::create(&broken).unwrap());
    for i in 0..from.len() {
        let entry = from.by_index_raw(i).unwrap();
        if entry.name().unwrap() != "OEBPS/c5S.xhtml" {
            to.raw_copy_file(entry).unwrap();
        }
    }
    to.finish().unwrap();
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_kfxconv"))
        .args(["convert", "--quiet"])
        .args([&broken, &out])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
    assert!(
        std::fs::read(&out).unwrap() == kfx,
        "a failed conversion replaced the book"
    );
}

/// Both location maps are written, parallel, and ordered — and the word
/// segmentation the source stated survives.
#[test]
fn a_round_trip_keeps_the_position_fragments() {
    let Ok(kfx) = std::fs::read(FIXTURE) else {
        return;
    };
    let out = round_trip(&kfx);
    let d = diff::diff("source", &kfx, "round-trip", &out).expect("diff");
    let p = &d.positions;

    assert!(
        p.locations.b > 0,
        "the round trip states location boundaries"
    );
    assert_eq!(
        p.locations.b, p.location_pids.b,
        "location_map and yj.location_pid_map must be parallel"
    );
    assert!(p.pids_ordered.b, "boundary pids must be non-decreasing");
    assert!(
        p.locations_inside_text.b * 2 > p.locations.b,
        "most boundaries must sit inside the text, got {} of {}",
        p.locations_inside_text.b,
        p.locations.b
    );

    // A `word_boundary_list` is a run-length walk of the element's offset space
    // (excluding any trailing newlines), so source lists matching the full or
    // newline-trimmed span survive, and none are invented beyond the source's.
    // An inline run the exporter adds (a short digit run set tate-chu-yoko)
    // states its own list, as Kindle's conversions do, so only block-level
    // lists are held to the source's count.
    let blocks = |all: usize, inline: usize| all - inline;
    assert!(
        blocks(p.word_boundaries.b, p.inline_word_boundaries.b)
            <= blocks(p.word_boundaries.a, p.inline_word_boundaries.a),
        "no block word_boundary_list may be invented: {} → {}",
        blocks(p.word_boundaries.a, p.inline_word_boundaries.a),
        blocks(p.word_boundaries.b, p.inline_word_boundaries.b)
    );
    assert!(
        p.inline_word_boundaries.b >= p.inline_word_boundaries.a,
        "the source's inline runs (tate-chu-yoko) must survive: {} → {}",
        p.inline_word_boundaries.a,
        p.inline_word_boundaries.b
    );
}
