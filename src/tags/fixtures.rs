//! Integration tests (DESIGN §14). Real movie providers and independent
//! verification require ExifTool and FFmpeg, even on pre-generated inputs.
//! Run with `cargo test --features integration`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use frontload::mkv::edit as mkv_edit;
use frontload::mp4::tags as movie_tags;

use crate::model::schema::field_by_id;
use crate::model::value::Value;
use crate::tags::plan::{self, Writer};
use crate::tags::probe;
use crate::tags::test_media::{fixture, matroska, staged, text, workspace, write_it};
use crate::tags::write;
use frontload::mp4;

/// An mdta-tagged file with moov at the end.
fn tagged(dir: &Path, name: &str) -> PathBuf {
    fixture(dir, "tagged.mp4", name)
}

// ---------------------------------------------------------------------------
// the XMP regression -- §2.2, and the reason the write path has its shape
// ---------------------------------------------------------------------------

/// Write XMP with exiftool, then run a `tagform` write over it, and assert
/// every field is still there. An ffmpeg remux destroys all of this silently,
/// so this test failing means the tool is eating `rename-footage`'s data.
#[test]
fn every_xmp_field_survives_a_write() {
    let dir = workspace("xmp-survives");
    let f = fixture(&dir, "xmp.mp4", "xmp.mp4");
    // Four tags, not five: the two Subject values are one list.
    let before = probe::probe(&f).unwrap().xmp;
    assert_eq!(
        before.len(),
        4,
        "the fixture must carry XMP to be worth testing"
    );

    // A key the file does not have, so this cannot take the cheap in-place path.
    let (writer, r) = write_it(&f, &staged(&[("origin", "Camera")]), false);
    r.expect("the write must succeed");
    assert_ne!(
        writer,
        Writer::InPlace,
        "the fixture was meant to force a rewrite"
    );

    let after = probe::probe(&f).unwrap().xmp;
    assert_eq!(after, before, "XMP changed across a write");
    assert_eq!(
        text(&probe::probe(&f).unwrap(), "origin"),
        Some("Camera".into())
    );
}

/// The rule §9.2 encodes: a file carrying XMP must never be handed to a bare
/// ffmpeg remux, whatever else is true of it.
#[test]
fn a_file_carrying_xmp_never_routes_to_a_bare_remux() {
    let dir = workspace("xmp-routing");
    let f = fixture(&dir, "rating.mp4", "xmp.mp4");

    for edits in [
        staged(&[("title", "Updated")]), // update only
        staged(&[("origin", "Camera")]), // adds a key
    ] {
        let tags = probe::probe(&f).unwrap();
        for faststart in [false, true] {
            let plan = plan::build(&tags, &edits, faststart);
            assert_ne!(
                plan.writer,
                Writer::Ffmpeg,
                "a bare remux would destroy this file's XMP (why: {})",
                plan.why
            );
        }
    }
}

/// The other side of the same rule: a file with *no* XMP, handed a plan that
/// writes some. A bare remux writes atoms only, so a place typed on a plain
/// download used to be reported written and then read back as nothing. Found
/// by `tagform clone`, whose targets are all fresh ffmpeg output.
#[test]
fn xmp_written_to_a_file_without_any_is_not_dropped() {
    let dir = workspace("xmp-onto-plain");
    // ffmpeg's default mp4 path: iTunes `ilst`, no mdta box, no XMP.
    let f = fixture(&dir, "plain.mp4", "plain.mp4");
    let edits = staged(&[("origin", "Camera"), ("location_place", "Coro Hotel")]);

    let (_, r) = write_it(&f, &edits, false);
    r.expect("the write must succeed");

    let got = probe::probe(&f).unwrap();
    assert_eq!(text(&got, "origin"), Some("Camera".into()));
    assert_eq!(
        got.lookup(field_by_id("location_place").unwrap()),
        Some(Value::text("Coro Hotel")),
        "the XMP half of the plan was dropped"
    );
}

/// Both keys already exist. Independently check both representations
/// after publishing the verified edit through the original inode.
#[test]
fn an_in_place_write_verifies_its_xmp() {
    let dir = workspace("in-place-xmp");
    let f = fixture(&dir, "subject.mp4", "xmp.mp4");

    let mut edits = BTreeMap::new();
    edits.insert(
        "tags".to_string(),
        Value::List(vec!["new".into(), "newer".into()]),
    );
    let (writer, r) = write_it(&f, &edits, false);
    r.expect("the write must succeed");
    assert_eq!(
        writer,
        Writer::InPlace,
        "the fixture was meant to stay in place"
    );

    let got = probe::probe(&f).unwrap();
    assert_eq!(text(&got, "keywords"), Some("new, newer".into()));
    assert_eq!(
        got.xmp.get("XMP-dc:Subject"),
        Some(&Value::List(vec!["new".into(), "newer".into()])),
        "the XMP half of an in-place write was not written"
    );
}

/// A tag edit is not a modification of the footage, and a library sorted by
/// date-modified should not see one. Every writer promises this; for a long
/// while none delivered it, because `restore_mtime` set the file's mtime
/// from itself.
#[test]
fn the_mtime_survives_every_writer() {
    use std::time::{Duration, UNIX_EPOCH};
    let dir = workspace("mtime");
    let then = UNIX_EPOCH + Duration::from_secs(1_000_000_000);

    // In place: a key the file already has. Native: a key it does not.
    for (name, edits) in [
        ("in-place.mp4", staged(&[("title", "Updated")])),
        ("native.mp4", staged(&[("origin", "Camera")])),
    ] {
        let f = tagged(&dir, name);
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(then)
            .unwrap();
        let (writer, r) = write_it(&f, &edits, false);
        r.expect("the write must succeed");
        let after = std::fs::metadata(&f).unwrap().modified().unwrap();
        assert_eq!(after, then, "{writer:?} bumped the mtime");
    }
}

/// A plan is made against the file as it was probed; the write can come
/// much later, from a form that has been open all afternoon, and something
/// else may have written the file in between. The old plan -- and the XMP
/// snapshot the two-pass path restores from -- is then wrong for the file,
/// and must be refused rather than land.
#[test]
fn a_file_changed_since_it_was_probed_is_refused() {
    let dir = workspace("changed-since-probe");
    let f = tagged(&dir, "stale.mp4");
    let tags = probe::probe(&f).unwrap();
    assert!(tags.fingerprint.is_some(), "a probe records a fingerprint");
    let plan = plan::build(&tags, &staged(&[("title", "From the old plan")]), false);

    // Simulate an external in-place title edit between preview and write.
    fixture(&dir, "changed.mp4", "stale.mp4");
    let before = std::fs::read(&f).unwrap();

    let mut on = |_: write::Step| {};
    let r = write::execute(&plan, &tags.xmp, &mut on);
    assert!(
        matches!(r, Err(write::WriteError::Changed)),
        "expected a refusal, got {r:?}"
    );
    assert_eq!(
        std::fs::read(&f).unwrap(),
        before,
        "a refused write changed the file"
    );

    // Re-probed, the same edit goes through: the refusal is about staleness,
    // not about the file.
    let fresh = probe::probe(&f).unwrap();
    let plan = plan::build(&fresh, &staged(&[("title", "From the old plan")]), false);
    write::execute(&plan, &fresh.xmp, &mut on).expect("a fresh plan writes");
}

// ---------------------------------------------------------------------------
// round-trips
// ---------------------------------------------------------------------------

/// Write every field the schema claims, read it back through both readers.
/// This is what turns the mapping table into something checked rather than
/// assumed -- a key ffmpeg or exiftool silently drops fails here.
#[test]
fn every_field_round_trips() {
    let dir = workspace("round-trip");
    let f = tagged(&dir, "all.mp4");

    // One field per container key. `actors` and `artist` both write `artist`
    // (DESIGN §17.4), and staging both would be asking for two values in one
    // key -- which is its own test, below.
    let mut claimed: Vec<&str> = Vec::new();
    let mut edits: BTreeMap<String, Value> = BTreeMap::new();
    let mut fields: Vec<&crate::model::schema::FieldDef> = Vec::new();
    for def in crate::model::schema::FIELDS
        .iter()
        .filter(|d| !d.mdta.is_empty())
    {
        if def.mdta.iter().any(|k| claimed.contains(k)) {
            continue;
        }
        claimed.extend(def.mdta.iter().copied());
        edits.insert(def.id.to_string(), Value::Text(format!("v-{}", def.id)));
        fields.push(def);
    }
    assert!(
        edits.len() > 10,
        "the schema should have plenty of mdta-backed fields"
    );

    let (_, r) = write_it(&f, &edits, false);
    r.expect("the write must succeed");

    let got = probe::probe(&f).unwrap();
    let mut missing: Vec<String> = Vec::new();
    for def in fields {
        let want = format!("v-{}", def.id);
        for key in def.mdta {
            if text(&got, key).as_deref() != Some(want.as_str()) {
                missing.push(format!("{key} = {:?}, wanted {want:?}", text(&got, key)));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "keys did not round-trip:\n  {}",
        missing.join("\n  ")
    );
}

/// An emptied field must remove the key, not leave an empty one behind: an
/// empty string reads back as a present-but-blank value and shows in the form
/// as an edit that did nothing.
#[test]
fn an_emptied_field_removes_the_key() {
    let dir = workspace("delete");
    let f = tagged(&dir, "del.mp4");
    assert_eq!(
        text(&probe::probe(&f).unwrap(), "title"),
        Some("Original".into())
    );

    let (_, r) = write_it(&f, &staged(&[("title", "")]), false);
    r.expect("the write must succeed");

    let got = probe::probe(&f).unwrap();
    assert_eq!(
        text(&got, "title"),
        None,
        "the key should be gone, not empty"
    );
    assert_eq!(
        text(&got, "category"),
        Some("Footage".into()),
        "a neighbour was lost"
    );
}

/// A clear is an edit like any other, and has to land on the XMP copy too:
/// XMP wins on read, so a title removed from the atom alone comes straight
/// back. The verify used to read the missing tag as one that "did not
/// survive", which failed every deletion on a file carrying XMP.
#[test]
fn an_emptied_field_removes_its_xmp_too() {
    let dir = workspace("delete-xmp");
    for (name, edits) in [
        ("text.mp4", staged(&[("title", "")])),
        (
            "list.mp4",
            BTreeMap::from([("tags".to_string(), Value::List(Vec::new()))]),
        ),
    ] {
        let f = fixture(&dir, "delete.mp4", name);
        let (_, r) = write_it(&f, &edits, false);
        r.expect("the write must succeed");

        let got = probe::probe(&f).unwrap();
        let (key, tag) = if name == "text.mp4" {
            ("title", "XMP-dc:Title")
        } else {
            ("keywords", "XMP-dc:Subject")
        };
        assert_eq!(text(&got, key), None, "the key should be gone");
        assert_eq!(got.xmp.get(tag), None, "the XMP copy should be gone");
        assert_eq!(
            got.xmp.get("XMP-xmp:Rating"),
            Some(&Value::text("4")),
            "a neighbour was lost"
        );
    }
}

/// Unrecognised keys are never dropped (invariant 4): a key no field claims
/// has to survive a write aimed at a different field.
#[test]
fn a_key_no_field_claims_survives() {
    let dir = workspace("custom-key");
    let f = fixture(&dir, "custom.mp4", "custom.mp4");
    let (_, r) = write_it(&f, &staged(&[("origin", "Camera")]), false);
    r.expect("the write must succeed");
    assert_eq!(
        text(&probe::probe(&f).unwrap(), "sound_designer"),
        Some("Someone".into()),
        "a key the schema does not know was dropped"
    );
}

/// Two fields, one container key: `actors` and `artist` both write `artist`
/// (DESIGN §17.4). Setting them to different values cannot be honoured, and
/// what matters is that it **fails** rather than silently keeping whichever
/// value the plan happened to sort last.
///
/// Pinned rather than endorsed: if §17.4 is ever answered by making Artist
/// mirror Actors, this test is the one that should change.
#[test]
fn two_fields_writing_one_key_fail_rather_than_pick_a_winner() {
    let dir = workspace("collision");
    let f = tagged(&dir, "collide.mp4");
    let before = std::fs::read(&f).unwrap();

    let edits = staged(&[("actors", "One, Two"), ("artist", "Someone Else")]);
    // The form catches this before building a plan ...
    let c = plan::conflicts(&edits);
    assert_eq!(c.len(), 1, "the plan names the collision: {c:?}");
    assert_eq!(c[0].key, "artist");

    // ... and the verify is the backstop if a plan is built regardless.
    let (_, r) = write_it(&f, &edits, false);

    assert!(r.is_err(), "two values for one key must not report success");
    assert!(
        r.unwrap_err().contains("did not round-trip"),
        "the verify is what catches this, and its message is what explains it"
    );
    assert_eq!(
        std::fs::read(&f).unwrap(),
        before,
        "a failed write changed the file"
    );
}

// ---------------------------------------------------------------------------
// tracks and layout
// ---------------------------------------------------------------------------

/// A second audio track and a timecode track both survive. The timecode track
/// is the one that made an early remux fail outright, and the second audio
/// track is the one a careless `-map 0:a` would silently drop.
#[test]
fn extra_tracks_survive_a_write() {
    let dir = workspace("tracks");
    let f = fixture(&dir, "tracks.mp4", "two.mp4");
    let before = write::probe_streams(&f);
    assert_eq!(before.len(), 4, "video, two audio, timecode");

    let (_, r) = write_it(&f, &staged(&[("origin", "Camera")]), false);
    r.expect("the write must succeed");
    assert_eq!(
        write::probe_streams(&f),
        before,
        "a track changed across the write"
    );
}

/// A moov-at-end file is detected as such, and asking for faststart moves it.
#[test]
fn a_moov_at_end_file_is_detected_and_moved() {
    use frontload::mp4::{layout, Layout};
    let dir = workspace("faststart");
    let f = tagged(&dir, "slow.mp4");
    assert_eq!(
        layout(&f),
        Layout::MoovAtEnd,
        "ffmpeg's default should put moov last"
    );

    let (_, r) = write_it(&f, &staged(&[("title", "Updated")]), true);
    r.expect("the write must succeed");
    assert!(
        layout(&f).is_faststart(),
        "faststart was asked for and not delivered"
    );
    assert_eq!(
        text(&probe::probe(&f).unwrap(), "title"),
        Some("Updated".into())
    );
}

/// A fragmented file is declined by the native writer rather than written with
/// offsets it cannot remap. Whether ffmpeg then manages it is a separate
/// question; what matters here is that the native path does not try.
#[test]
fn a_fragmented_file_is_declined_by_the_native_writer() {
    let dir = workspace("fragmented");
    let f = fixture(&dir, "fragment-mdta.mp4", "frag.mp4");
    assert!(
        movie_tags::survey(&f).unwrap().is_none(),
        "a fragmented file must be declined"
    );

    let tags = probe::probe(&f).unwrap();
    let plan = plan::build(&tags, &staged(&[("origin", "Camera")]), false);
    assert_ne!(
        plan.writer,
        Writer::Native,
        "routed to a writer that cannot handle it"
    );
}

// ---------------------------------------------------------------------------
// failure paths -- what matters is that the original is left alone
// ---------------------------------------------------------------------------

/// A file that cannot be replaced fails, and fails without damage. This is the
/// invariant the whole write path exists to keep: a failed write leaves the
/// original exactly as it was.
#[test]
fn a_read_only_directory_fails_and_leaves_the_original_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = workspace("read-only");
    let f = tagged(&dir, "ro.mp4");
    let before = std::fs::read(&f).unwrap();

    let mut perms = std::fs::metadata(&dir).unwrap().permissions();
    perms.set_mode(0o500); // r-x: the file cannot be replaced
    std::fs::set_permissions(&dir, perms).unwrap();

    let (_, r) = write_it(&f, &staged(&[("origin", "Camera")]), false);

    let mut perms = std::fs::metadata(&dir).unwrap().permissions();
    perms.set_mode(0o700);
    std::fs::set_permissions(&dir, perms).unwrap();

    assert!(r.is_err(), "a write into a read-only directory must fail");
    assert_eq!(
        std::fs::read(&f).unwrap(),
        before,
        "the original was modified by a failed write"
    );
}

/// A truncated file is not a container. Every path must refuse it rather than
/// produce a plausible-looking result from half an atom chain.
#[test]
fn a_truncated_file_is_refused() {
    let dir = workspace("truncated");
    let f = tagged(&dir, "cut.mp4");
    let whole = std::fs::read(&f).unwrap();
    std::fs::write(&f, &whole[..whole.len() / 2]).unwrap();
    let before = std::fs::read(&f).unwrap();

    // Probing may fail outright, which is a refusal too.
    if let Ok(tags) = probe::probe(&f) {
        let plan = plan::build(&tags, &staged(&[("origin", "Camera")]), false);
        let mut on = |_: write::Step| {};
        assert!(
            write::execute(&plan, &tags.xmp, &mut on).is_err(),
            "a truncated file must not write successfully"
        );
    }
    assert_eq!(
        std::fs::read(&f).unwrap(),
        before,
        "a refused write still changed the file"
    );
}

// ---------------------------------------------------------------------------
// the muxer is chosen, not inferred
// ---------------------------------------------------------------------------

/// `.m4v` is an mp4 file, but ffmpeg infers the `ipod` muxer from that name and
/// `ipod` has no tag for HEVC -- so an ordinary HEVC `.m4v` failed the remux
/// outright with "could not find tag for codec hevc". The remux names its
/// muxer now; this is that, end to end.
///
/// The fixture is generated as `.mp4` and renamed, because the generator would
/// hit the very same inference. Fragmented, so the native writer declines it
/// and the plan actually reaches ffmpeg.
#[test]
fn an_hevc_m4v_can_be_remuxed() {
    let dir = workspace("hevc-m4v");
    let f = fixture(&dir, "hevc.mp4", "hevc.m4v");
    let (writer, r) = write_it(&f, &staged(&[("origin", "Camera")]), false);
    assert_ne!(
        writer,
        Writer::Native,
        "the fixture must reach ffmpeg to test anything"
    );
    r.expect("an HEVC .m4v must remux");
    assert_eq!(
        text(&probe::probe(&f).unwrap(), "origin"),
        Some("Camera".into())
    );
    assert_eq!(
        text(&probe::probe(&f).unwrap(), "title"),
        Some("Original".into())
    );
}

// ---------------------------------------------------------------------------
// the capture time -- where a camera that is not an iPhone keeps it
// ---------------------------------------------------------------------------

/// An Android clip stores when it was shot only in `mvhd`, which ffprobe
/// reports as `creation_time`. The Date field must read it, and a remux must
/// hand it back: ffmpeg zeroes it when the key is cleared, and when it is not,
/// promotes it to an mdta key that reads as `X;X` and zeroes `mvhd` on the
/// *next* remux instead. Two writes in a row, so both halves are checked.
#[test]
fn a_cameras_creation_time_is_the_date_and_survives_a_remux() {
    let dir = workspace("creation-time");
    // No `use_metadata_tags`: the time lands in `mvhd` and nowhere else, as
    // a camera leaves it. No mdta box either, so the native writer declines
    // and the remux is the path taken.
    let path = fixture(&dir, "date.mp4", "cam.mp4");
    let date = field_by_id("date").unwrap();
    let shot = Value::text("2024-02-04T03:18:59.000000Z");
    let before = probe::probe(&path).unwrap();
    assert_eq!(
        before.lookup(date),
        Some(shot.clone()),
        "the Date field reads mvhd"
    );
    let t = mp4::movie_times(&path).expect("a readable mvhd");
    assert_ne!(t.creation, 0);

    // A new key each round, so neither write can go in place. The first is
    // the remux; that gives the file an mdta box, so the native writer takes
    // the second and must leave `mvhd` alone rather than clear it as junk.
    for (round, key, value, writer) in [
        ("first", "title", "One", Writer::Ffmpeg),
        ("second", "genre", "Two", Writer::Native),
    ] {
        let (w, r) = write_it(&path, &staged(&[(key, value)]), false);
        assert_eq!(r, Ok(()), "{round} write");
        assert_eq!(w, writer, "{round} write took the expected path");
        assert_eq!(
            mp4::movie_times(&path).unwrap(),
            t,
            "{round} write kept mvhd"
        );
        let after = probe::probe(&path).unwrap();
        assert_eq!(
            after.lookup(date),
            Some(shot.clone()),
            "{round} write: Date still reads"
        );
        assert_eq!(text(&after, key).as_deref(), Some(value));
        assert!(
            !text(&after, "creation_time")
                .unwrap_or_default()
                .contains(';'),
            "{round} write promoted creation_time into a second, accumulating copy"
        );
    }
}

// ---------------------------------------------------------------------------
// matroska -- §9.6
// ---------------------------------------------------------------------------

fn stream_kinds(path: &Path) -> Vec<String> {
    write::probe_streams(path)
        .iter()
        .map(|s| s.kind.clone())
        .collect()
}

fn ffprobe_tags(path: &Path) -> BTreeMap<String, Value> {
    probe::probe_atoms(path).expect("ffprobe on the fixture")
}

#[test]
fn a_matroska_file_is_read_and_written() {
    let dir = workspace("mkv");
    let f = matroska(&dir, "a.mkv");
    let kinds = stream_kinds(&f);
    assert!(kinds.contains(&"attachment".to_string()), "{kinds:?}");

    let before = probe::probe(&f).unwrap();
    assert_eq!(text(&before, "title").as_deref(), Some("Original"));
    assert_eq!(text(&before, "yt_dlp_id").as_deref(), Some("12345"));
    assert!(
        text(&before, "encoder").is_none(),
        "muxer bookkeeping is not shown"
    );
    let url = field_by_id("url").unwrap();
    assert_eq!(
        before.lookup(url),
        Some(Value::text("https://example.com/a"))
    );

    let edits = staged(&[
        ("title", "A new title, longer than the old one"),
        ("url", "https://example.com/b"),
        ("genre", "Test"),
        ("location", "Lisbon"),
        ("custom:yt_dlp_id", "67890"),
    ]);
    let (writer, r) = write_it(&f, &edits, true);
    assert_eq!(writer, Writer::Matroska);
    r.expect("the write");

    let after = probe::probe(&f).unwrap();
    assert_eq!(
        text(&after, "title").as_deref(),
        Some("A new title, longer than the old one")
    );
    assert_eq!(
        after.lookup(url),
        Some(Value::text("https://example.com/b"))
    );
    assert_eq!(text(&after, "genre").as_deref(), Some("Test"));
    assert_eq!(text(&after, "yt_dlp_id").as_deref(), Some("67890"));
    assert_eq!(
        text(&after, "category").as_deref(),
        Some("Footage"),
        "untouched"
    );
    let city = field_by_id("location").unwrap();
    assert_eq!(after.lookup(city), Some(Value::text("Lisbon")));
    assert_eq!(stream_kinds(&f), kinds, "the attachment is still there");

    // Every key the URL field fans out to, as an independent reader sees them.
    let seen = ffprobe_tags(&f);
    for key in url.mdta {
        assert_eq!(
            seen.get(*key),
            Some(&Value::text("https://example.com/b")),
            "{key}"
        );
    }
    assert_eq!(
        seen.get("title"),
        Some(&Value::text("A new title, longer than the old one"))
    );

    // Padded by the first write, so the second costs nothing and moves nothing.
    let mkv = mkv_edit::open(&f).unwrap();
    assert!(mkv.seating().front);
    assert!(mkv.seating().tags_padding > 1024);
    let size = std::fs::metadata(&f).unwrap().len();
    let (_, r) = write_it(&f, &staged(&[("synopsis", "Something added later")]), true);
    r.expect("the second write");
    assert_eq!(std::fs::metadata(&f).unwrap().len(), size);
    assert_eq!(
        text(&probe::probe(&f).unwrap(), "synopsis").as_deref(),
        Some("Something added later")
    );
}

/// One title, in one place: a file that arrives with a `TITLE` tag as well
/// leaves without it, because mpv shows both.
#[test]
fn a_matroska_title_is_written_once() {
    let dir = workspace("mkv-title");
    let f = matroska(&dir, "t.mkv");
    let mut mkv = mkv_edit::open(&f).unwrap();
    mkv.set("Title", "a tag, and a stale one").unwrap();
    mkv.plan().unwrap().apply().unwrap();

    // Info wins while both are there.
    let both = probe::probe(&f).unwrap();
    assert_eq!(text(&both, "title").as_deref(), Some("Original"));

    let (_, r) = write_it(&f, &staged(&[("title", "The one title")]), false);
    r.expect("the write");
    let mkv = mkv_edit::open(&f).unwrap();
    assert_eq!(mkv.title().as_deref(), Some("The one title"));
    assert!(mkv.global().all(|(n, _)| !n.eq_ignore_ascii_case("title")));

    // Cleared, it is gone from both.
    let (_, r) = write_it(&f, &staged(&[("title", "")]), false);
    r.expect("clearing");
    assert!(text(&probe::probe(&f).unwrap(), "title").is_none());
}

/// Spellings that differ only in case are one key: the last is shown, and
/// a write leaves one.
#[test]
fn matroska_spellings_of_one_key_are_collapsed() {
    let dir = workspace("mkv-case");
    let f = matroska(&dir, "c.mkv");
    let mut mkv = mkv_edit::open(&f).unwrap();
    mkv.set("Genre", "first").unwrap();
    mkv.set("genre", "last").unwrap();
    mkv.plan().unwrap().apply().unwrap();
    assert_eq!(
        text(&probe::probe(&f).unwrap(), "genre").as_deref(),
        Some("last")
    );

    let (_, r) = write_it(&f, &staged(&[("genre", "only")]), false);
    r.expect("the write");
    let mkv = mkv_edit::open(&f).unwrap();
    let genres: Vec<_> = mkv
        .global()
        .filter(|(n, _)| n.eq_ignore_ascii_case("genre"))
        .collect();
    assert_eq!(genres, vec![("genre", "only")], "under the spelling it had");
}

/// With the switch off a write is an update: the file is not copied, and
/// tags that outgrow their place go to the end.
#[test]
fn matroska_without_padding_updates_in_place() {
    let dir = workspace("mkv-nopad");
    let f = matroska(&dir, "n.mkv");
    let (_, r) = write_it(&f, &staged(&[("synopsis", &"grown ".repeat(50))]), false);
    r.expect("the write");
    let mkv = mkv_edit::open(&f).unwrap();
    assert!(!mkv.seating().front, "sent to the end, not re-seated");
    assert_eq!(mkv.seating().tags_padding, 0);
}

/// mkvmerge puts the tags after the clusters and statistics on each track.
#[test]
fn a_file_from_mkvmerge_is_written() {
    let dir = workspace("mkvmerge");
    let f = fixture(&dir, "merged.mkv", "m.mkv");
    let kinds = stream_kinds(&f);

    let before = probe::probe(&f).unwrap();
    assert_eq!(text(&before, "title").as_deref(), Some("Original"));
    assert!(
        text(&before, "bps").is_none(),
        "a track's statistics are not the file's"
    );

    let (writer, r) = write_it(
        &f,
        &staged(&[("title", "Changed"), ("genre", "Test")]),
        true,
    );
    assert_eq!(writer, Writer::Matroska);
    r.expect("the write");
    let after = probe::probe(&f).unwrap();
    assert_eq!(text(&after, "title").as_deref(), Some("Changed"));
    assert_eq!(text(&after, "genre").as_deref(), Some("Test"));
    assert_eq!(stream_kinds(&f), kinds);

    let mkv = mkv_edit::open(&f).unwrap();
    assert!(
        mkv.seating().front,
        "re-seated: mkvmerge had them at the end"
    );
    let of_tracks = mkv
        .tags
        .iter()
        .flat_map(|t| t.tags.tags())
        .filter(|t| !t.is_global())
        .count();
    assert_eq!(of_tracks, 2, "the statistics came through");
    // All structural assertions run without MKVToolNix. Also ask its
    // own reader to validate the result when installed.
    let seen = match Command::new("mkvmerge").arg("-J").arg(&f).output() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        result => result.unwrap(),
    };
    assert!(seen.status.success());
    let seen: String = String::from_utf8_lossy(&seen.stdout)
        .split_whitespace()
        .collect();
    assert!(
        seen.contains("\"errors\":[]") && seen.contains("\"warnings\":[]"),
        "{seen}"
    );
    assert!(seen.contains("\"title\":\"Changed\""), "{seen}");
}

/// mkvpropedit rearranges a file as it edits: it moves the tags to the
/// end and `Info` into whatever padding it finds. Whatever shape it leaves,
/// the next write here reads the same values and puts the file back in
/// order. (The case where it splits the index in two depends on how much
/// room it finds, and is pinned down in fastmkv's own suite.)
#[test]
fn a_file_mkvpropedit_has_edited_is_written() {
    let dir = workspace("propedit");
    if Command::new("mkvpropedit")
        .arg("--version")
        .output()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return;
    }
    let f = fixture(&dir, "merged.mkv", "p.mkv");
    let (_, r) = write_it(&f, &staged(&[("genre", "Test")]), true);
    r.expect("seating it");
    let edit = |args: &[&str]| {
        let s = Command::new("mkvpropedit")
            .arg("-q")
            .arg(&f)
            .args(args)
            .status();
        assert!(s.is_ok_and(|s| s.success()));
    };
    let long = format!("title={}", "longer ".repeat(120));
    edit(&["--edit", "info", "--set", &long]);
    edit(&["--add-track-statistics-tags"]);
    assert!(
        !mkv_edit::open(&f).unwrap().seating().front,
        "mkvpropedit is expected to have moved the tags"
    );

    let tags = probe::probe(&f).unwrap();
    assert_eq!(text(&tags, "genre").as_deref(), Some("Test"));
    assert!(text(&tags, "title").is_some_and(|t| t.starts_with("longer longer")));
    let kinds = stream_kinds(&f);

    let (_, r) = write_it(&f, &staged(&[("synopsis", &"grown ".repeat(80))]), true);
    r.expect("the write");
    let mkv = mkv_edit::open(&f).unwrap();
    assert_eq!(mkv.survey.seek_heads, 1);
    assert!(mkv.seating().front);
    let after = probe::probe(&f).unwrap();
    assert_eq!(text(&after, "genre").as_deref(), Some("Test"));
    assert!(text(&after, "title").is_some_and(|t| t.starts_with("longer longer")));
    assert_eq!(text(&after, "synopsis").map(|s| s.len()), Some(6 * 80));
    assert_eq!(stream_kinds(&f), kinds);
}

// ---------------------------------------------------------------------------
// to matroska -- §9.7
// ---------------------------------------------------------------------------

fn codecs(path: &Path) -> Vec<(String, Option<String>)> {
    let mut v: Vec<_> = write::probe_streams(path)
        .into_iter()
        .map(|s| (s.kind, s.codec))
        .collect();
    v.sort();
    v
}

/// The values arrive whichever place the source kept them in -- an atom,
/// or XMP that ffmpeg cannot even see -- and the file that results is one
/// the Matroska backend would have left the same way.
#[test]
fn an_mp4_becomes_a_matroska_file() {
    let dir = workspace("convert");
    let f = fixture(&dir, "convert.mp4", "c.mp4");
    let source = std::fs::read(&f).unwrap();

    let o = crate::convert::convert(&f, false, false).expect("the conversion");
    assert_eq!(o.dest, dir.join("c.mkv"));
    assert!(o.lost.is_empty(), "{:?}", o.lost);
    assert_eq!(
        std::fs::read(&f).unwrap(),
        source,
        "the source is only read"
    );

    assert!(crate::tags::mkv::is_matroska(&o.dest));
    assert_eq!(codecs(&o.dest), codecs(&f));
    let got = probe::probe(&o.dest).unwrap();
    let value = |id: &str| got.lookup(field_by_id(id).unwrap());
    assert_eq!(value("title"), Some(Value::text("Original")));
    assert_eq!(value("category"), Some(Value::text("Footage")));
    assert_eq!(value("url"), Some(Value::text("https://example.com/a")));
    assert_eq!(value("rating"), Some(Value::text("4")));
    assert_eq!(value("location"), Some(Value::text("Lisbon")));
    assert_eq!(
        value("actors"),
        Some(Value::List(vec!["Person One".into(), "Person Two".into()]))
    );
    assert_eq!(text(&got, "yt_dlp_id").as_deref(), Some("12345"));

    let mkv = mkv_edit::open(&o.dest).unwrap();
    assert_eq!(mkv.title().as_deref(), Some("Original"));
    assert!(
        mkv.global().all(|(n, _)| !n.eq_ignore_ascii_case("title")),
        "one title"
    );
    assert!(
        mkv.global()
            .all(|(n, _)| !n.eq_ignore_ascii_case("major_brand")),
        "none of the muxer's bookkeeping"
    );
    assert!(mkv.seating().front);
    assert!(mkv.seating().tags_padding > 1024, "room to edit");

    // Nothing is left beside it, and it is not made twice.
    let strays: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(strays.is_empty(), "{strays:?}");
    let again = crate::convert::convert(&f, false, false)
        .unwrap_err()
        .to_string();
    assert!(again.contains("already exists"), "{again}");
}

/// A new source revision invalidates both the metadata mapping and consent
/// to any losses. A destination created while muxing belongs to its creator.
#[test]
fn conversion_checks_both_paths_at_publication() {
    let dir = workspace("conversion-race");
    let path = tagged(&dir, "source.mp4");
    let dest = path.with_extension("mkv");
    for replace_source in [true, false] {
        let tags = probe::probe(&path).unwrap();
        let metadata =
            frontload::metadata::tagform::MatroskaConversion::new(&tags.atoms, &tags.xmp);
        let streams = write::carried(&path);
        let mut reached = false;
        let result = write::to_matroska(&tags, &dest, &streams.kept, &metadata, &mut |step| {
            if step.label == "finishing" {
                reached = true;
                if replace_source {
                    let other = dir.join("other.mp4");
                    std::fs::copy(&path, &other).unwrap();
                    std::fs::rename(other, &path).unwrap();
                } else {
                    std::fs::write(&dest, b"another writer").unwrap();
                }
            }
        });
        assert!(reached && result.is_err(), "{result:?}");
        if replace_source {
            assert!(matches!(result, Err(write::WriteError::Changed)));
            assert!(!dest.exists());
        } else {
            assert_eq!(std::fs::read(&dest).unwrap(), b"another writer");
        }
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().starts_with('.')));
    }
}

/// What a Matroska file cannot hold is said, and is a refusal until the
/// loss is accepted.
#[test]
fn a_conversion_that_would_lose_something_is_refused() {
    let dir = workspace("convert-lossy");
    let f = fixture(&dir, "rights.mp4", "l.mp4");
    let e = crate::convert::convert(&f, false, false)
        .unwrap_err()
        .to_string();
    assert!(e.contains("XMP-dc:Rights"), "{e}");
    assert!(!dir.join("l.mkv").exists());

    let dry = crate::convert::convert(&f, true, true).expect("a dry run");
    assert_eq!(dry.lost, vec!["XMP tag XMP-dc:Rights".to_string()]);
    assert!(!dir.join("l.mkv").exists(), "a dry run writes nothing");

    let o = crate::convert::convert(&f, true, false).expect("with the loss accepted");
    assert_eq!(o.lost.len(), 1);
    let got = probe::probe(&o.dest).unwrap();
    assert_eq!(text(&got, "title").as_deref(), Some("Original"));
}

/// Pin the independent reads and the conflicts observed during the M3
/// comparison. A matching display can hide a lost atom.
#[test]
fn snapshots_preserve_movie_and_matroska_inputs() {
    let dir = workspace("snapshot-parity");
    let mdta = fixture(&dir, "fields.mp4", "fields.mp4");
    let apple = fixture(&dir, "common.mp4", "apple.mp4");
    let mov = fixture(&dir, "common.mov", "camera.mov");
    let date = fixture(&dir, "date.mp4", "date.mp4");
    let mkv = matroska(&dir, "segment.mkv");
    let mut edit = mkv_edit::open(&mkv).unwrap();
    for (key, value) in [
        ("TITLE", "Fallback"),
        ("LOCATION_CITY", "Lisbon"),
        ("PRESERVED_NAME", "camera.mov"),
        ("Custom", "One"),
        ("CUSTOM", "Two"),
    ] {
        edit.set(key, value).unwrap();
    }
    edit.plan().unwrap().apply().unwrap();
    for path in [&mdta, &apple, &mov, &date] {
        let file = probe::probe(path).unwrap();
        assert_eq!(file.atoms, ffprobe_tags(path), "{path:?}");
        if path != &mdta {
            assert!(file.xmp.is_empty(), "{path:?}");
        }
    }
    let file = probe::probe(&mdta).unwrap();
    let title = field_by_id("title").unwrap();
    assert_eq!(file.lookup(title), Some(Value::text("Other")));
    assert_eq!(
        file.disputes(title),
        Some((Value::text("Other"), Value::text("Original")))
    );
    assert_eq!(
        file.xmp,
        BTreeMap::from([
            ("XMP-dc:Creator".into(), Value::text("Camera")),
            (
                "XMP-dc:Subject".into(),
                Value::List(vec!["Sea".into(), "Surf".into()])
            ),
            ("XMP-dc:Title".into(), Value::text("Other")),
        ])
    );

    let file = probe::probe(&mkv).unwrap();
    assert_eq!(text(&file, "title").as_deref(), Some("Original"));
    assert_eq!(text(&file, "custom").as_deref(), Some("Two"));
    for key in ["encoder", "location_city", "preserved_name"] {
        assert!(!file.atoms.contains_key(key));
    }
    assert_eq!(
        file.xmp,
        BTreeMap::from([
            (
                "XMP-iptcExt:LocationCreatedCity".into(),
                Value::text("Lisbon")
            ),
            (
                "XMP-xmpMM:PreservedFileName".into(),
                Value::text("camera.mov")
            ),
        ])
    );
}

#[test]
fn a_journal_appearing_after_probe_blocks_previews_and_confirmed_writes() {
    let dir = workspace("pending-journal");
    for path in [matroska(&dir, "pending.mkv"), tagged(&dir, "pending.mp4")] {
        let file = probe::probe(&path).unwrap();
        let changes = staged(&[("title", "Changed")]);
        let confirmed = plan::build(&file, &changes, false);
        let before = std::fs::read(&path).unwrap();
        let journal = frontload::inplace::journal_path(&path);
        std::fs::write(&journal, b"pending").unwrap();
        assert!(probe::probe(&path).is_err());
        let next = plan::build(&file, &changes, false);
        assert!(next.refusal.as_deref().unwrap().contains("Recover"));
        assert!(write::execute(&confirmed, &file.xmp, &mut |_| {}).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(std::fs::read(&journal).unwrap(), b"pending");
        std::fs::remove_file(journal).unwrap();
    }
}

#[test]
fn movie_preview_matches_the_compatibility_routes_without_writing() {
    let dir = workspace("preview-movie");
    let mdta = tagged(&dir, "tail.mp4");
    let xmp = fixture(&dir, "conflict.mp4", "xmp.mp4");
    let apple = fixture(&dir, "conflict.mov", "camera.mov");
    let fragment = fixture(&dir, "fragment.mp4", "fragment.mp4");
    let iso = "+12.34500-123.45600+004.0/";
    // Observed before retiring the duplicate survey. Each row lists the
    // four edits in order, first with F off, then with F on.
    use Writer::{Ffmpeg, InPlace, Native, TwoPass};
    let edits = [
        ("title", "New"),
        ("coordinates", iso),
        ("location", "Lisbon"),
        ("genre", "Drama"),
    ];
    let native = [InPlace, Native, InPlace, Native];
    let remux_xmp = [InPlace, TwoPass, InPlace, TwoPass];
    for (path, off, on) in [
        (mdta, native, [Native; 4]),
        (xmp, native, native),
        (apple, remux_xmp, remux_xmp),
        (
            fragment,
            [InPlace, Ffmpeg, InPlace, Ffmpeg],
            [Ffmpeg, Ffmpeg, TwoPass, Ffmpeg],
        ),
    ] {
        let before = std::fs::read(&path).unwrap();
        let file = probe::probe(&path).unwrap();
        for (faststart, expected) in [(false, off), (true, on)] {
            for ((key, value), writer) in edits.into_iter().zip(expected) {
                let p = plan::build(&file, &staged(&[(key, value)]), faststart);
                assert!(p.refusal.is_none(), "{path:?} {:?}", p.refusal);
                assert_eq!(p.writer, writer, "{path:?} {key} faststart={faststart}");
                if key == "coordinates" {
                    assert_eq!(
                        p.atoms,
                        [("com.apple.quicktime.location.ISO6709".into(), iso.into())]
                    );
                }
                if key == "title" && !file.xmp.is_empty() {
                    assert_eq!(p.xmp, [("XMP-dc:Title".into(), vec!["New".into()])]);
                }
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn ambiguous_movie_tables_are_readable_but_not_writable() {
    let dir = workspace("ambiguous-movie");
    let path = fixture(&dir, "duplicate.mp4", "duplicate.mp4");
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes.windows(9).position(|w| w == b"mdtaother").unwrap();
    bytes[at + 4..at + 9].copy_from_slice(b"title");
    std::fs::write(&path, &bytes).unwrap();
    let file = probe::probe(&path).unwrap();
    assert!(file.read_only().unwrap().contains("ambiguous"));
    for faststart in [false, true] {
        let p = plan::build(&file, &staged(&[("title", "New")]), faststart);
        assert_eq!(p.writer, Writer::Refused);
        assert!(write::execute(&p, &file.xmp, &mut |_| {}).is_err());
    }
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

fn no_stages(dir: &Path) {
    assert!(std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .all(|e| !e.file_name().to_string_lossy().starts_with(".frontload-")));
}

#[test]
fn replacing_a_revision_during_verification_cancels_publication() {
    let dir = workspace("late-change");
    for path in [tagged(&dir, "clip.mp4"), matroska(&dir, "clip.mkv")] {
        let tags = probe::probe(&path).unwrap();
        let plan = plan::build(&tags, &staged(&[("origin", "Camera")]), true);
        let mut swapped = false;
        let result = write::execute(&plan, &tags.xmp, &mut |step| {
            if step.label == "replacing the original" {
                let replacement = dir.join("replacement");
                std::fs::write(&replacement, b"another writer").unwrap();
                std::fs::rename(replacement, &path).unwrap();
                swapped = true;
            }
        });
        assert!(swapped && result.is_err(), "{result:?}");
        assert_eq!(std::fs::read(path).unwrap(), b"another writer");
        no_stages(&dir);
    }
}

#[test]
fn mixed_provider_failure_discards_the_atom_edit_and_retains_attributes() {
    use std::os::unix::fs::MetadataExt;
    let dir = workspace("mixed-failure");
    let path = tagged(&dir, "mixed.mp4");
    let tags = probe::probe(&path).unwrap();
    let mut plan = plan::build(&tags, &staged(&[("origin", "Camera")]), false);
    assert_eq!(plan.writer, Writer::Native);
    plan.xmp
        .push(("XMP-invalid:UnknownTag".into(), vec!["no".into()]));
    let before = std::fs::read(&path).unwrap();
    let m = path.metadata().unwrap();
    let mut steps = vec![];
    let err = write::execute(&plan, &tags.xmp, &mut |s| steps.push(s.label)).unwrap_err();
    assert!(
        steps.contains(&"writing XMP") && !steps.contains(&"replacing the original"),
        "{steps:?}: {err}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let after = path.metadata().unwrap();
    assert_eq!(after.ino(), m.ino());
    assert_eq!(after.mode(), m.mode());
    assert_eq!(after.modified().unwrap(), m.modified().unwrap());
    no_stages(&dir);
}

#[test]
fn failed_packet_or_opaque_record_verification_discards_the_stage() {
    let dir = workspace("corrupt-stage");
    let path = tagged(&dir, "source.mp4");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(b"\x00\x00\x00\x20uuid0123456789abcdefvendor42");
    std::fs::write(&path, &bytes).unwrap();
    let tags = probe::probe(&path).unwrap();
    for needle in [b"vendor42".as_slice(), b"mdat"] {
        let tx = tags
            .fingerprint
            .as_ref()
            .unwrap()
            .begin_edit(&path)
            .unwrap();
        let mut bad = bytes.clone();
        let pos = bad.windows(needle.len()).position(|b| b == needle).unwrap();
        bad[pos + if needle == b"mdat" { 256 } else { 0 }] ^= 1;
        std::fs::write(tx.output(), bad).unwrap();
        let e = tx.publish(&[], &[], false).unwrap_err().to_string();
        assert!(
            e.contains("verification failed") || e.contains("unexpected metadata change"),
            "{e}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        no_stages(&dir);
    }
}

#[test]
fn staged_edits_keep_mode_mtime_and_unrelated_xmp() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = workspace("attributes");
    let movie = fixture(&dir, "unrelated.mp4", "attrs.mp4");
    for path in [movie, matroska(&dir, "attrs.mkv")] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let before = path.metadata().unwrap();
        let edits = staged(&[("origin", "Camera"), ("location_place", "Harbour")]);
        let (writer, r) = write_it(&path, &edits, true);
        r.unwrap();
        let after = path.metadata().unwrap();
        assert_eq!(before.mode(), after.mode());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        if writer == Writer::Native {
            assert_eq!(
                probe::probe(&path).unwrap().xmp["XMP-dc:Rights"],
                Value::text("Unrelated")
            );
        }
        no_stages(&dir);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn journaled_updates_keep_the_inode_and_extended_attributes() {
    use std::os::unix::fs::MetadataExt;
    let dir = workspace("inode");
    let path = fixture(&dir, "conflict.mp4", "in-place.mp4");
    let key = "org.tagform.fixture";
    assert!(Command::new("xattr")
        .args(["-w", key, "retained", "--"])
        .arg(&path)
        .status()
        .unwrap()
        .success());
    let inode = path.metadata().unwrap().ino();
    let (writer, r) = write_it(&path, &staged(&[("title", "Updated")]), false);
    assert_eq!(writer, Writer::InPlace);
    r.unwrap();
    assert_eq!(path.metadata().unwrap().ino(), inode);
    assert_eq!(
        probe::probe_xmp(&path).unwrap()["XMP-dc:Title"],
        Value::text("Updated")
    );
    let value = Command::new("xattr")
        .args(["-p", key, "--"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8(value.stdout).unwrap().trim(), "retained");
}

/// Synthetic phone-style timed track. The packet stays opaque. Give the
/// muxer's timecode track a metadata handler and a boxed metadata sample
/// entry so the test catches any attempt to send it through a remux.
#[test]
fn a_native_movie_edit_keeps_timed_metadata_and_a_vendor_uuid() {
    let dir = workspace("timed");
    let path = fixture(&dir, "timecode.mov", "phone.mov");
    let mut bytes = std::fs::read(&path).unwrap();
    let last = bytes.windows(4).rposition(|w| w == b"tmcd").unwrap();
    bytes[last..last + 4].copy_from_slice(b"mebx");
    let handler = bytes.windows(8).position(|w| w == b"mhlrtmcd").unwrap() + 4;
    bytes[handler..handler + 4].copy_from_slice(b"meta");
    let vendor = b"\x00\x00\x00\x20uuid0123456789abcdefvendor42";
    bytes.extend_from_slice(vendor);
    std::fs::write(&path, bytes).unwrap();
    let packets = frontload::verify::packets(&path).unwrap();
    assert_eq!(packets.len(), 3);
    assert!(!packets[2].packets.is_empty());
    let (writer, r) = write_it(&path, &staged(&[("origin", "Camera")]), true);
    assert_eq!(writer, Writer::Native);
    r.unwrap();
    let after = std::fs::read(&path).unwrap();
    assert!(after.windows(vendor.len()).any(|w| w == vendor));
    assert!(after.windows(4).any(|w| w == b"mebx"));
    let after = frontload::verify::packets(&path).unwrap();
    assert!(after[2]
        .packets
        .iter()
        .map(|p| (p.hash, p.pts_ns))
        .eq(packets[2].packets.iter().map(|p| (p.hash, p.pts_ns))));
}

/// A compatibility remux cannot reproduce an ilst cover in mdta. Refuse
/// its output even when the requested textual edit was successful.
#[test]
fn artwork_loss_is_refused_before_replacement() {
    let dir = workspace("cover");
    let path = fixture(&dir, "cover.mp4", "art.mp4");
    let before = std::fs::read(&path).unwrap();
    assert!(before.windows(4).any(|w| w == b"covr"));
    let (_, r) = write_it(&path, &staged(&[("origin", "Camera")]), false);
    assert!(r.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    no_stages(&dir);
}

/// Exercise a real camera layout on a copy only (DESIGN §9.5).
#[test]
#[ignore = "needs real media; set TAGFORM_FIXTURE"]
fn a_real_file_keeps_its_tracks_and_gains_a_key() {
    let dir = workspace("native-camera");
    let src = PathBuf::from(std::env::var_os("TAGFORM_FIXTURE").unwrap());
    let dst = dir.join("fixture.mov");
    std::fs::copy(src, &dst).unwrap();
    let before = write::probe_streams(&dst);
    let found = movie_tags::survey(&dst)
        .unwrap()
        .expect("a layout the writer handles");
    let out = dir.join("out.mov");
    movie_tags::rewrite(
        &dst,
        &out,
        &found,
        &[("origin".into(), "fixture".into())],
        false,
    )
    .unwrap();
    assert_eq!(write::probe_streams(&out), before, "a track changed");
    let after = movie_tags::survey(&out).unwrap().unwrap();
    assert_eq!(after.entries.len(), found.entries.len() + 1);
    assert_eq!(
        ffprobe_tags(&out).get("origin"),
        Some(&Value::text("fixture"))
    );
}

#[test]
fn exiftool_agrees_with_native_xmp_on_both_movie_formats() {
    let dir = workspace("xmp-independent");
    let edits = vec![
        ("XMP-dc:Title".into(), vec!["A & B <海>".into()]),
        (
            "XMP-dc:Subject".into(),
            vec!["one, two".into(), "three".into()],
        ),
        (
            "XMP-xmp:CreateDate".into(),
            vec!["2026:01:02 13:14:15+08:00".into()],
        ),
        (
            "XMP-iptcExt:LocationCreatedCity".into(),
            vec!["Lisbon".into()],
        ),
        (
            "XMP-iptcExt:LocationCreatedCountryName".into(),
            vec!["Portugal".into()],
        ),
        ("XMP-xmpDM:Album".into(), vec!["Ocean".into()]),
    ];
    for name in [
        "bare.mp4",
        "common.mov",
        "convert.mp4",
        "conflict.mov",
        "fields.mp4",
    ] {
        let path = fixture(&dir, name, name);
        let check = || {
            let mut external = probe::probe_xmp(&path).unwrap();
            external.remove("SourceFile");
            external.remove("XMP-x:XMPToolkit");
            let tags = probe::probe(&path).unwrap();
            assert_eq!(external, tags.xmp, "{name}");
            tags
        };
        let source = check().fingerprint.unwrap();
        let tx = source.begin_edit(&path).unwrap();
        std::fs::copy(&path, tx.output()).unwrap();
        tx.movie_xmp(&edits).unwrap();
        tx.publish(&[], &edits, false).unwrap();
        let got = check();
        assert_eq!(got.xmp["XMP-dc:Title"], Value::text("A & B <海>"));
    }
}

#[test]
fn custom_xmp_edits_keep_the_compatibility_writer() {
    let path = fixture(&workspace("custom-xmp"), "fields.mp4", "fields.mp4");
    let (writer, result) = write_it(
        &path,
        &staged(&[("origin", "sea"), ("xmp:XMP-xmp:CreatorTool", "Camera")]),
        false,
    );
    assert_eq!(writer, Writer::Native);
    result.unwrap();
    let tags = probe::probe(&path).unwrap();
    assert_eq!(tags.xmp["XMP-xmp:CreatorTool"], Value::text("Camera"));
    assert_eq!(tags.xmp["XMP-dc:Creator"], Value::text("Camera"));
}

#[test]
fn remux_restores_the_original_packet_byte_for_byte() {
    let path = fixture(&workspace("remux-xmp"), "plain.mp4", "plain.mp4");
    let source = probe::probe(&path).unwrap().fingerprint.unwrap();
    let edits = vec![("XMP-dc:Title".into(), vec!["Keep".into()])];
    let tx = source.begin_edit(&path).unwrap();
    std::fs::copy(&path, tx.output()).unwrap();
    tx.movie_xmp(&edits).unwrap();
    tx.publish(&[], &edits, false).unwrap();
    let packet = || {
        frontload::tags::read(&path)
            .unwrap()
            .tags
            .into_iter()
            .find(|tag| tag.system == frontload::tags::System::Xmp)
            .unwrap()
            .raw
    };
    let before = packet();
    let (writer, result) = write_it(&path, &staged(&[("genre", "Drama")]), false);
    assert_eq!(writer, Writer::TwoPass);
    result.unwrap();
    assert_eq!(packet(), before);
}

#[test]
fn restoring_xmp_does_not_authorize_losing_a_quicktime_title() {
    let path = fixture(
        &workspace("remux-mov-title"),
        "conflict.mov",
        "conflict.mov",
    );
    let before = std::fs::read(&path).unwrap();
    let (writer, result) = write_it(&path, &staged(&[("genre", "Drama")]), false);
    assert_eq!(writer, Writer::TwoPass);
    match result {
        Err(error) => {
            assert!(error.contains("%A9nam"), "{error}");
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
        Ok(()) => {
            let tags = probe::probe(&path).unwrap();
            assert_eq!(tags.atoms["title"], Value::text("Original"));
            assert_eq!(tags.xmp["XMP-dc:Title"], Value::text("Other"));
        }
    }
}

#[test]
fn in_place_title_edits_keep_each_movie_namespace_and_its_xmp() {
    use std::os::unix::fs::MetadataExt;
    let dir = workspace("in-place-namespaces");
    for name in ["conflict.mp4", "conflict.mov", "common.mp4", "fragment.mp4"] {
        let path = fixture(&dir, name, name);
        let before = path.metadata().unwrap();
        let old = probe::probe(&path).unwrap();
        let (writer, result) = write_it(&path, &staged(&[("title", "Revision")]), false);
        assert_eq!(writer, Writer::InPlace, "{name}");
        result.unwrap_or_else(|e| panic!("{name}: {e}"));
        let after = path.metadata().unwrap();
        assert_eq!(before.ino(), after.ino());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        assert_eq!(
            probe::probe_atoms(&path).unwrap()["title"],
            Value::text("Revision")
        );
        if old.xmp.contains_key("XMP-dc:Title") {
            assert_eq!(
                probe::probe_xmp(&path).unwrap()["XMP-dc:Title"],
                Value::text("Revision")
            );
        }
    }
}

#[test]
fn a_custom_xmp_writer_only_sees_the_stage() {
    use std::os::unix::fs::MetadataExt;
    let dir = workspace("in-place-custom");
    let path = fixture(&dir, "fields.mp4", "custom.mp4");
    let inode = path.metadata().unwrap().ino();
    let (writer, result) = write_it(
        &path,
        &staged(&[("title", "Both"), ("xmp:XMP-xmp:CreatorTool", "Camera")]),
        false,
    );
    assert_eq!(writer, Writer::InPlace);
    result.unwrap();
    assert_eq!(path.metadata().unwrap().ino(), inode);
    let external = probe::probe_xmp(&path).unwrap();
    assert_eq!(external["XMP-xmp:CreatorTool"], Value::text("Camera"));
    assert_eq!(external["XMP-dc:Title"], Value::text("Both"));
    let before = std::fs::read(&path).unwrap();
    let (_, result) = write_it(
        &path,
        &staged(&[("title", "Refuse"), ("xmp:XMP-invalid:UnknownTag", "no")]),
        false,
    );
    assert!(result.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    no_stages(&dir);
}

#[test]
fn repeated_remuxes_keep_the_camera_date_out_of_the_key_table() {
    let path = fixture(&workspace("repeat-remux"), "date.mp4", "camera.mp4");
    let times = mp4::movie_times(&path).unwrap();
    for (faststart, title) in [(false, "One"), (true, "Two")] {
        let before = probe::probe(&path).unwrap();
        let mut plan = plan::build(&before, &staged(&[("title", title)]), faststart);
        // The second edit would normally use the new native table. Exercise
        // the compatibility writer twice on this disposable, XMP-free input.
        assert!(before.xmp.is_empty() && plan.xmp.is_empty());
        plan.writer = Writer::Ffmpeg;
        write::execute(&plan, &before.xmp, &mut |_| {}).unwrap();
        assert_eq!(mp4::layout(&path).is_faststart(), faststart);
        assert_eq!(mp4::movie_times(&path).unwrap(), times);
        let stored = frontload::tags::read(&path).unwrap();
        assert!(!stored
            .tags
            .iter()
            .any(|t| t.key.eq_ignore_ascii_case("creation_time")));
        assert_eq!(
            ffprobe_tags(&path)["creation_time"],
            Value::text("2024-02-04T03:18:59.000000Z")
        );
    }
}
