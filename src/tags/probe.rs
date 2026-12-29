//! Read the shared Frontload snapshot for the form (DESIGN §4.1).
//!
//! MP4 and MOV require a successful ExifTool property read. An unreadable
//! packet must never look like an empty one to a writer choosing a remux.
//! Matroska uses the full tag walk and needs no external reader.

use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::model::value::Value;
use frontload::metadata::{tagform, Values};
pub use tagform::Source as Fingerprint;

#[derive(Debug, Clone)]
pub struct FileTags {
    pub path: PathBuf,
    /// What the file was when it was read. A write checks it first: the form
    /// stays open for hours and `rename-video`, yt-dlp, `clone` and a shell
    /// all touch the same files, and a plan or XMP snapshot made against an
    /// older file would write stale values over newer ones. `None` only for
    /// a file built in a test.
    pub fingerprint: Option<Fingerprint>,
    /// File-wide container tags with lower-case keys.
    pub atoms: BTreeMap<String, Value>,
    /// XMP tags as exiftool sees them, keyed `XMP-<ns>:<Tag>`.
    pub xmp: BTreeMap<String, Value>,
}

impl FileTags {
    /// Resolve one field, XMP first (DESIGN §4.1) — that is where rename-footage
    /// puts authored data, and a remux-written atom may be staler.
    ///
    /// The result is normalised to the shape the field's control expects. XMP
    /// stores a list as a real list, but an mdta atom stores it comma-joined
    /// (`actors=Sasha Grey, Manuel Ferrara`, `keywords=pov,hd`), so without this
    /// the same field would be a list on one file and one long string on the
    /// next, and every consumer would have to re-split it.
    pub fn lookup(&self, f: &crate::model::schema::FieldDef) -> Option<Value> {
        tagform::lookup(f, &self.atoms, &self.xmp)
    }

    /// The value on disk behind one form row: a field id, `custom:KEY` for an
    /// atom no field claims, or `xmp:TAG` for an unclaimed XMP tag. The same
    /// row keys `plan::build` takes, so a staged edit can be compared with
    /// what it would replace.
    pub fn row(&self, key: &str) -> Option<Value> {
        match key.split_once(':') {
            Some(("xmp", tag)) => self.xmp.get(tag).cloned(),
            Some((_, k)) => self.atoms.get(k).cloned(),
            None => crate::model::schema::field_by_id(key).and_then(|def| self.lookup(def)),
        }
    }

    /// Where the two readers disagree. Surfaced rather than silently resolved,
    /// because a disagreement usually means one writer clobbered the other.
    ///
    /// `creation_time` is left out: rename-footage writes `XMP-xmp:CreateDate`
    /// as the local-time rendering of exactly that `mvhd` instant, so the two
    /// differ on every footage file without anything having been clobbered.
    pub fn disputes(&self, f: &crate::model::schema::FieldDef) -> Option<(Value, Value)> {
        tagform::dispute(f, &self.atoms, &self.xmp)
    }

    /// A partial or ambiguous read may supply values to a clone but cannot
    /// authorise edits to the source file.
    pub fn read_only(&self) -> Option<&str> {
        self.fingerprint.as_ref()?.read_only()
    }
}

struct Readers;

impl tagform::Provider for Readers {
    fn xmp(&self, path: &Path) -> Result<Values, frontload::Cause> {
        probe_xmp(path).map_err(Into::into)
    }

    fn format_tags(&self, path: &Path) -> Result<Values, frontload::Cause> {
        probe_atoms(path).map_err(Into::into)
    }
}

pub fn probe(path: &Path) -> Result<FileTags> {
    if !path.is_file() {
        bail!("not a file: {}", path.display());
    }
    let snapshot = tagform::Snapshot::read(path, Some(&Readers))
        .map_err(anyhow::Error::from_boxed)
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(FileTags {
        path: path.to_path_buf(),
        fingerprint: Some(snapshot.source),
        atoms: snapshot.atoms,
        xmp: snapshot.xmp.context("missing XMP property read")?,
    })
}

/// Keep the pre-migration projection available for differential fixtures.
#[cfg(test)]
pub(super) fn legacy(path: &Path) -> Result<FileTags> {
    let (atoms, xmp) = if crate::tags::mkv::is_matroska(path) {
        let old = crate::tags::mkv::read(path)?;
        (old.atoms, old.xmp)
    } else {
        let mut xmp = probe_xmp(path)?;
        xmp.remove("SourceFile");
        xmp.remove("XMP-x:XMPToolkit");
        (probe_atoms(path)?, xmp)
    };
    Ok(FileTags {
        path: path.into(),
        fingerprint: None,
        atoms,
        xmp,
    })
}

pub(crate) fn probe_atoms(path: &Path) -> Result<BTreeMap<String, Value>> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format_tags", "-of", "json"])
        .arg("--")
        .arg(path)
        .output()
        .context("running ffprobe (is it installed?)")?;
    if !out.status.success() {
        bail!(
            "ffprobe failed on {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).context("parsing ffprobe json")?;
    let mut map = BTreeMap::new();
    if let Some(tags) = v
        .get("format")
        .and_then(|f| f.get("tags"))
        .and_then(|t| t.as_object())
    {
        for (k, val) in tags {
            let key = k.to_ascii_lowercase();
            if crate::model::schema::JUNK_KEYS.contains(&key.as_str()) {
                continue;
            }
            if let Some(mut s) = json_scalar(val) {
                // A file that has been through a `use_metadata_tags` remux
                // with its creation time intact carries it twice, in `mvhd`
                // and as a promoted mdta key, and ffprobe joins the two as
                // `X;X`. They are copies of one instant; show it once.
                if key == "creation_time" {
                    if let Some((first, _)) = s.split_once(';') {
                        s = first.to_string();
                    }
                }
                map.insert(key, Value::text(s));
            }
        }
    }
    Ok(map)
}

fn probe_xmp(path: &Path) -> Result<BTreeMap<String, Value>> {
    let out = Command::new("exiftool")
        .args(["-j", "-G1", "-n", "-XMP:all"])
        .arg("--")
        .arg(path)
        .output()
        .context("running exiftool (is it installed?)")?;
    // Measured: a file with no XMP at all exits 0 with a `SourceFile`-only
    // object. A missing, empty, unreadable or malformed file exits 1 -- and
    // still prints that same object, so stdout alone cannot tell the two
    // apart. Reading "no XMP" off a failure is how the planner would pick the
    // remux that destroys XMP (invariant 2), so anything but a clean exit is
    // an error here.
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!(
            "exiftool could not read {}: {}",
            path.display(),
            err.trim().lines().next().unwrap_or("(no output)")
        );
    }
    if out.stdout.is_empty() {
        bail!("exiftool printed nothing for {}", path.display());
    }
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).context("parsing exiftool json")?;
    parse_xmp(&v)
}

fn parse_xmp(v: &serde_json::Value) -> Result<Values> {
    let mut map = Values::new();
    let Some([entry]) = v.as_array().map(Vec::as_slice) else {
        bail!("expected one ExifTool result");
    };
    let obj = entry.as_object().context("invalid ExifTool result")?;
    if !obj.get("SourceFile").is_some_and(|v| v.is_string()) || obj.contains_key("Error") {
        bail!("incomplete ExifTool result");
    }
    for (k, val) in obj {
        // exiftool collapses a single-entry list to a scalar, so a list field
        // has to accept both shapes or a one-actor file reads as no list.
        let value = match val {
            serde_json::Value::Array(a) => Value::List(a.iter().filter_map(json_scalar).collect()),
            other => match json_scalar(other) {
                Some(s) => Value::text(s),
                None => continue,
            },
        };
        map.insert(k.clone(), value);
    }
    Ok(map)
}

fn json_scalar(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;
    use crate::model::schema::field_by_id;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    #[test]
    fn malformed_xmp_output_is_not_an_empty_packet() {
        use serde_json::json;
        for bad in [
            json!([]),
            json!([null]),
            json!([{}]),
            json!([{"SourceFile":"x","Error":"bad"}]),
        ] {
            assert!(parse_xmp(&bad).is_err());
        }
    }

    fn tagged(key: &str, value: &str) -> FileTags {
        let mut atoms = BTreeMap::new();
        atoms.insert(key.to_string(), Value::text(value));
        FileTags {
            fingerprint: None,
            path: PathBuf::from("/tmp/x.mp4"),
            atoms,
            xmp: BTreeMap::new(),
        }
    }

    /// A renamed set value has to *replace* the old spelling on screen, not sit
    /// beside it. Without normalising on read, a file tagged `Master` joins the
    /// set as an unknown value and the dropdown offers Master and Enhanced as
    /// though they were different things.
    #[test]
    fn an_old_variant_value_reads_as_its_current_name() {
        let def = field_by_id("variant").expect("variant field");
        assert_eq!(
            tagged("type", "Master").lookup(def),
            Some(Value::text("Enhanced"))
        );
        assert_eq!(
            tagged("variant", "Master").lookup(def),
            Some(Value::text("Enhanced"))
        );
        assert_eq!(
            tagged("variant", "Clip").lookup(def),
            Some(Value::text("Clip"))
        );
    }

    /// The same mechanism, and the case that was documented as working but
    /// never was: normalisation only ran on the yt-dlp config's literals, so a
    /// *file* tagged the long way round kept showing the long name.
    #[test]
    fn camera_footage_on_a_file_reads_as_footage() {
        let def = field_by_id("category").expect("category field");
        assert_eq!(
            tagged("category", "Camera Footage").lookup(def),
            Some(Value::text("Footage"))
        );
        assert_eq!(
            tagged("category", "VJ Clip").lookup(def),
            Some(Value::text("Live Visual"))
        );
    }

    /// Kind is an enum too, but its values are `stik` integers. Normalising
    /// them must be a no-op rather than a surprise.
    #[test]
    fn kind_integers_pass_through_normalisation() {
        let def = field_by_id("kind").expect("kind field");
        assert_eq!(
            tagged("media_type", "9").lookup(def),
            Some(Value::text("9"))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontload::metadata::{tagform::normalize, Shape};

    /// exiftool prints the same `SourceFile`-only object for a file it could
    /// not read as for one with no XMP, differing only in exit status. The
    /// old code read the first as the second and let the planner route a
    /// file it knew nothing about to a bare remux.
    #[test]
    fn an_unreadable_file_is_an_error_not_an_absence_of_xmp() {
        let dir = std::env::temp_dir().join(format!("tagform-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let empty = dir.join("empty.mp4");
        std::fs::write(&empty, b"").unwrap();
        assert!(
            probe_xmp(&empty).is_err(),
            "an empty file must not read as no XMP"
        );
        assert!(probe_xmp(&dir.join("missing.mp4")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mdta_joined_actors_become_a_list() {
        assert_eq!(
            normalize(Value::text("Sasha Grey, Manuel Ferrara"), Shape::List),
            Value::List(vec!["Sasha Grey".into(), "Manuel Ferrara".into()])
        );
    }

    #[test]
    fn tags_split_on_comma_or_space_and_lose_the_hash() {
        for input in ["pov,hd", "pov hd", "#pov #hd", "#pov, #hd"] {
            assert_eq!(
                normalize(Value::text(input), Shape::Hashtags),
                Value::List(vec!["pov".into(), "hd".into()]),
                "input: {input}"
            );
        }
    }

    /// XMP already stores a real list; it must survive untouched rather than
    /// being re-split on the commas inside a name.
    #[test]
    fn an_existing_list_is_left_alone() {
        let l = Value::List(vec!["Lee, Tom".into()]);
        assert_eq!(normalize(l.clone(), Shape::List), l);
    }

    #[test]
    fn scalar_controls_are_untouched() {
        assert_eq!(
            normalize(Value::text("a, b"), Shape::Text),
            Value::text("a, b")
        );
    }
}
