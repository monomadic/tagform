//! Shared disposable media and native fixture tests (DESIGN §14).
//! Exercise file reads, planning and refusals without launching providers.
//! Successful writes with independent read-back belong in fixtures.rs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use frontload::mkv::edit as mkv_edit;

use crate::model::value::Value;
use crate::tags::plan::{self, Writer};
use crate::tags::probe::{self, FileTags};
use crate::tags::write;

/// A directory of this test's own, so tests that mutate their fixtures cannot
/// collide with each other under `cargo test`'s thread pool.
pub(super) fn workspace(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tagform-fixtures-{}/{test}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("making the fixture directory");
    dir
}

/// Use a writable copy even when the source checkout is read-only.
/// The filename matters to muxer selection, sibling discovery and renaming.
pub(crate) fn fixture(dir: &Path, source: &str, name: &str) -> PathBuf {
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(source);
    let path = dir.join(name);
    let data = std::fs::read(&input).unwrap_or_else(|e| panic!("reading {}: {e}", input.display()));
    std::fs::write(&path, data).unwrap();
    path
}

pub(super) fn staged(pairs: &[(&str, &str)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), Value::Text(v.to_string())))
        .collect()
}

/// Plan and execute, the way the form does.
pub(super) fn write_it(
    path: &Path,
    edits: &BTreeMap<String, Value>,
    faststart: bool,
) -> (Writer, Result<(), String>) {
    let tags = probe::probe(path).expect("probing the fixture");
    let plan = plan::build(&tags, edits, faststart);
    let mut on = |_: write::Step| {};
    let r = write::execute(&plan, &mut on).map_err(|e| e.to_string());
    (plan.writer, r)
}

/// Probed names are lower-cased; a key is asked for in the case it is written.
pub(super) fn text(t: &FileTags, key: &str) -> Option<String> {
    t.atoms.get(&key.to_ascii_lowercase()).map(|v| match v {
        Value::Text(s) => s.clone(),
        Value::List(l) => l.join(", "),
    })
}

/// The original error, turned around: an `.mkv` with an attachment, which
/// the MP4 muxer cannot carry and the remux therefore choked on. Written
/// by the Matroska backend it keeps the attachment, the streams and the
/// tags no field claims.
pub(super) fn matroska(dir: &Path, name: &str) -> PathBuf {
    fixture(dir, "attachment.mkv", name)
}

/// A global title is still readable if the segment has no usable title.
#[test]
fn matroska_title_falls_back_to_the_global_tag() {
    let dir = workspace("mkv-title-fallback");
    for (name, title) in [("absent.mkv", None), ("empty.mkv", Some(""))] {
        let path = matroska(&dir, name);
        let mut edit = mkv_edit::open(&path).unwrap();
        edit.set_title(title).unwrap();
        edit.set("TITLE", "Fallback").unwrap();
        edit.plan().unwrap().apply().unwrap();
        let file = probe::probe(&path).unwrap();
        assert_eq!(text(&file, "title").as_deref(), Some("Fallback"));
    }
}

/// A stream capture has no sizes. It is shown, and a write to it fails
/// with the reason and leaves it alone.
#[test]
fn a_matroska_file_that_cannot_be_edited_is_left_alone() {
    let dir = workspace("mkv-live");
    let live = fixture(&dir, "live.mkv", "live.mkv");
    let bytes = std::fs::read(&live).unwrap();

    let tags = probe::probe(&live).expect("it is still read");
    assert!(tags.read_only().is_some_and(|r| r.contains("unknown size")));
    assert_eq!(text(&tags, "category").as_deref(), Some("Footage"));
    let (_, r) = write_it(&live, &staged(&[("genre", "Test")]), true);
    let e = r.expect_err("it cannot be written");
    assert!(e.contains("unknown size"), "{e}");
    assert_eq!(std::fs::read(&live).unwrap(), bytes);
}

#[test]
fn a_matroska_file_is_not_converted_to_itself() {
    let dir = workspace("convert-mkv");
    let f = matroska(&dir, "m.mkv");
    let e = crate::convert::convert(&f, true, false)
        .unwrap_err()
        .to_string();
    assert!(e.contains("already a Matroska file"), "{e}");
}

#[test]
fn matroska_previews_for_both_padding_choices() {
    use crate::tags::mkv;
    use frontload::metadata::tagform::MatroskaLayout::{Append, InPlace, Reseat, Unchanged};
    let dir = workspace("preview-mkv");
    let path = matroska(&dir, "layout.mkv");
    let file = probe::probe(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let long = "long ".repeat(100);
    for (changes, expected) in [
        (staged(&[("title", "Original")]), [Unchanged, Unchanged]),
        (staged(&[("category", "Live")]), [InPlace, Reseat]),
        (staged(&[("title", &long)]), [Reseat, Reseat]),
        (
            staged(&[("synopsis", &long), ("location", "Porto")]),
            [Append, Reseat],
        ),
    ] {
        let (atoms, xmp) = frontload::metadata::tagform::keys(&file.xmp, &changes);
        for (pad, layout) in [false, true].into_iter().zip(expected) {
            let route = mkv::route(&file, &atoms, &xmp, pad).unwrap();
            assert_eq!(route, layout, "pad={pad}, {changes:?}");
        }
    }
    let unmapped = staged(&[("xmp:XMP-test:Private", "value")]);
    let refused = plan::build(&file, &unmapped, true);
    assert!(refused.refusal.as_deref().unwrap().contains("no mapping"));
    assert!(write::execute(&refused, &mut |_| {}).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

/// Native movie inspection can see the packet but must not infer that
/// its properties are empty when no XMP reader has been supplied.
#[test]
fn a_movie_without_a_property_reader_is_read_only() {
    use frontload::metadata::tagform::Snapshot;
    use frontload::tags::System;

    let dir = workspace("unprobed-xmp");
    let movie = fixture(&dir, "conflict.mp4", "conflict.mp4");
    let snapshot = Snapshot::read(&movie, None).unwrap();
    assert_eq!(snapshot.atoms["title"], Value::text("Original"));
    assert!(snapshot
        .tags
        .tags
        .iter()
        .any(|tag| tag.system == System::Xmp));
    assert!(snapshot.xmp.is_none());
    assert!(snapshot.source.read_only().is_some());
    assert!(snapshot.source.begin_edit(&movie).is_err());
}

#[test]
fn movie_xmp_reads_need_no_external_program() {
    use frontload::metadata::tagform::Snapshot;
    let dir = workspace("native-fields");
    let file = fixture(&dir, "fields.mp4", "fields.mp4");
    let tags = probe::probe(&file).unwrap();
    assert_eq!(tags.xmp["XMP-dc:Title"], Value::text("Other"));
    assert_eq!(tags.xmp["XMP-dc:Creator"], Value::text("Camera"));
    assert_eq!(
        tags.xmp["XMP-dc:Subject"],
        Value::List(vec!["Sea".into(), "Surf".into()])
    );
    let mov = fixture(&dir, "conflict.mov", "conflict.mov");
    let s = Snapshot::read_with_native_xmp(&mov, None).unwrap();
    assert_eq!(s.xmp.unwrap()["XMP-dc:Title"], Value::text("Other"));
    let empty = fixture(&dir, "bare.mp4", "empty.mp4");
    assert!(probe::probe(&empty).unwrap().xmp.is_empty());
}

#[test]
fn staged_movie_xmp_is_verified_before_publication() {
    let dir = workspace("native-packet");
    let file = fixture(&dir, "fields.mp4", "fields.mp4");
    let edits = vec![
        ("XMP-dc:Title".into(), vec!["Sea & <sky>".into()]),
        ("XMP-dc:Subject".into(), vec![]),
        (
            "XMP-iptcExt:LocationCreatedCity".into(),
            vec!["Lisbon".into()],
        ),
    ];
    let original = std::fs::read(&file).unwrap();
    let source = probe::probe(&file).unwrap().fingerprint.unwrap();
    for tamper in [true, false] {
        let tx = source.begin_edit(&file).unwrap();
        std::fs::copy(&file, tx.output()).unwrap();
        tx.movie_xmp(&edits).unwrap();
        if tamper {
            std::fs::write(tx.output(), &original).unwrap();
            assert!(tx.publish(&[], &edits, false).is_err());
            assert_eq!(std::fs::read(&file).unwrap(), original);
        } else {
            tx.publish(&[], &edits, false).unwrap();
        }
    }
    let got = probe::probe(&file).unwrap().xmp;
    assert_eq!(got["XMP-dc:Title"], Value::text("Sea & <sky>"));
    assert_eq!(
        got["XMP-iptcExt:LocationCreatedCity"],
        Value::text("Lisbon")
    );
    assert_eq!(got["XMP-dc:Creator"], Value::text("Camera"));
    assert!(!got.contains_key("XMP-dc:Subject"));
}

#[test]
fn verification_failure_or_stage_tampering_never_touches_the_locked_movie() {
    use std::os::unix::fs::MetadataExt;
    let dir = workspace("verify-in-place");
    let path = fixture(&dir, "conflict.mp4", "original.mp4");
    let before = std::fs::read(&path).unwrap();
    let id = path.metadata().unwrap().ino();
    let tags = probe::probe(&path).unwrap();
    let source = tags.fingerprint.as_ref().unwrap();
    let plan = plan::build(&tags, &staged(&[("title", "New")]), false);
    assert_eq!(plan.writer, Writer::InPlace);
    for tamper in [false, true] {
        let tx = source.begin_edit(&path).unwrap();
        let mut verified = false;
        let result = tx.movie_in_place(
            plan.edits.atoms(),
            plan.edits.xmp(),
            |_| panic!("unexpected provider"),
            |stage| {
                assert_ne!(stage.metadata()?.ino(), id);
                let proposed = probe::probe(stage)?;
                assert_eq!(proposed.atoms["title"], Value::text("New"));
                assert_eq!(proposed.xmp["XMP-dc:Title"], Value::text("New"));
                assert_eq!(std::fs::read(&path)?, before);
                verified = true;
                if tamper {
                    std::fs::write(stage, &before)?;
                    Ok(())
                } else {
                    Err("verification refused".into())
                }
            },
        );
        assert!(verified && result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(path.metadata().unwrap().ino(), id);
        assert!(!frontload::inplace::journal_path(&path).exists());
    }
}

#[test]
fn a_fragmented_movie_cannot_move_fragments_to_resize_its_title() {
    let path = fixture(&workspace("tight-fragments"), "fragment.mp4", "tight.mp4");
    let before = std::fs::read(&path).unwrap();
    let (writer, result) = write_it(&path, &staged(&[("title", "New")]), false);
    assert_eq!(writer, Writer::InPlace);
    let error = result.unwrap_err();
    assert!(error.contains("fragment"), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn explicit_movie_recovery_leaves_unknown_journals_alone() {
    let dir = workspace("recover-movie");
    let path = fixture(&dir, "subject.mp4", "subject.mp4");
    let run = || crate::recover(std::iter::once(path.to_string_lossy().into_owned()));
    let before = std::fs::read(&path).unwrap();
    run().unwrap();
    let journal = frontload::inplace::journal_path(&path);
    std::fs::write(&journal, b"pending").unwrap();
    assert!(run().is_err());
    assert_eq!(std::fs::read(&journal).unwrap(), b"pending");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(crate::recover(std::iter::empty()).is_err());
}

#[test]
fn movie_previews_use_frontload_layout_for_both_faststart_choices() {
    use frontload::metadata::tagform::Snapshot;
    use frontload::mp4::Layout;

    let dir = workspace("movie-layout");
    for (name, layout, enabled) in [
        ("fields.mp4", Layout::FastStart, Writer::InPlace),
        ("tagged.mp4", Layout::MoovAtEnd, Writer::Native),
        ("fragment-mdta.mp4", Layout::Fragmented, Writer::Ffmpeg),
    ] {
        let path = fixture(&dir, name, name);
        let before = std::fs::read(&path).unwrap();
        let snapshot = Snapshot::read_with_native_xmp(&path, None).unwrap();
        let file = FileTags {
            path,
            fingerprint: Some(snapshot.source),
            atoms: snapshot.atoms,
            xmp: snapshot.xmp.unwrap(),
        };
        for (faststart, expected) in [(false, Writer::InPlace), (true, enabled)] {
            let plan = plan::build(&file, &staged(&[("title", "Updated")]), faststart);
            assert_eq!(plan.layout, layout, "{name}");
            assert_eq!(plan.writer, expected, "{name}, faststart={faststart}");
        }
        assert_eq!(std::fs::read(&file.path).unwrap(), before);
    }
}

#[test]
fn movie_publication_rechecks_track_dates_after_staging() {
    use frontload::metadata::tagform::Snapshot;
    use frontload::mp4;

    let path = fixture(&workspace("movie-times"), "tagged.mp4", "copy.mp4");
    let original = std::fs::read(&path).unwrap();
    let source = Snapshot::read_with_native_xmp(&path, None).unwrap().source;
    let tx = source.begin_edit(&path).unwrap();
    // Simulate a remux that invented a date for just one track.
    let mut changed = original.clone();
    let at = changed.windows(4).position(|s| s == b"mdhd").unwrap() + 8;
    changed[at..at + 4].fill(0x33);
    assert_ne!(changed, original);
    std::fs::write(tx.output(), &changed).unwrap();
    tx.restore_movie_times().unwrap();
    assert_eq!(std::fs::read(tx.output()).unwrap(), original);

    // A later provider could undo the fix without touching mvhd.
    std::fs::write(tx.output(), changed).unwrap();
    assert_eq!(
        mp4::movie_times(tx.output()).unwrap(),
        mp4::movie_times(&path).unwrap()
    );
    let error = tx.publish(&[], &[], true).unwrap_err();
    assert!(error.to_string().contains("timestamps"), "{error}");
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn confirmed_plan_checks_clears_and_retained_properties_together() {
    let file = fixture(&workspace("confirmed-xmp"), "fields.mp4", "fields.mp4");
    let mut tags = probe::probe(&file).unwrap();
    let rows = staged(&[("xmp:XMP-dc:Title", "New"), ("xmp:XMP-dc:Subject", "")]);
    let plan = plan::build(&tags, &rows, false);
    assert_eq!(plan.writer, Writer::InPlace);
    assert!(plan.edits.atoms().is_empty());
    let before = std::fs::read(&file).unwrap();

    // A later refresh of the form must not change the queue's expectations.
    tags.xmp.clear();
    for missing in [Some("XMP-dc:Subject"), Some("XMP-dc:Creator"), None] {
        let tx = plan
            .fingerprint
            .as_ref()
            .unwrap()
            .begin_edit(&file)
            .unwrap();
        std::fs::copy(&file, tx.output()).unwrap();
        let mut changes = plan.edits.xmp().to_vec();
        match missing {
            Some("XMP-dc:Subject") => changes.retain(|(tag, _)| tag != "XMP-dc:Subject"),
            Some(tag) => changes.push((tag.into(), vec![])),
            None => {}
        }
        tx.movie_xmp(&changes).unwrap();
        let result = tx.verify_metadata(&plan.edits, None);
        if let Some(tag) = missing {
            let error = result.unwrap_err();
            assert!(error.to_string().contains(tag), "{error}");
            assert_eq!(std::fs::read(&file).unwrap(), before);
        } else {
            result.unwrap();
            tx.publish(plan.edits.atoms(), plan.edits.xmp(), false)
                .unwrap();
        }
    }
    let after = probe::probe(&file).unwrap();
    assert_eq!(after.xmp["XMP-dc:Title"], Value::text("New"));
    assert_eq!(after.xmp["XMP-dc:Creator"], Value::text("Camera"));
    assert!(!after.xmp.contains_key("XMP-dc:Subject"));
}
