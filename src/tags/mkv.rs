//! Matroska detection and placement messages (DESIGN §9.6).
//!
//! Frontload owns the spelling, segment title and property rules used by
//! edits and conversions. Retain the original projection and placement
//! under test for comparison during the migration.

use anyhow::{anyhow, Result};
#[cfg(test)]
use std::collections::BTreeMap;
use std::path::Path;

#[cfg(test)]
use fastmkv::{Kind, Mkv};

#[cfg(test)]
use crate::model::schema::JUNK_KEYS;
#[cfg(test)]
use crate::model::value::Value;

#[cfg(test)]
use frontload::metadata::tagform::MKV_PROPERTIES as XMP_NAMES;

/// By the EBML magic, not the extension, for the same reason the MP4
/// backend is chosen from file contents (DESIGN §9.2).
pub fn is_matroska(path: &Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == [0x1A, 0x45, 0xDF, 0xA3]
}

#[cfg(test)]
pub struct Read {
    pub atoms: BTreeMap<String, Value>,
    pub xmp: BTreeMap<String, Value>,
}

#[cfg(test)]
fn project<'a>(title: Option<String>, tags: impl Iterator<Item = (&'a str, &'a str)>) -> Read {
    let mut atoms = BTreeMap::new();
    let mut xmp = BTreeMap::new();
    for (name, value) in tags {
        if let Some((tag, _)) = XMP_NAMES.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)) {
            xmp.insert(tag.to_string(), Value::text(value));
            continue;
        }
        let key = name.to_ascii_lowercase();
        if !JUNK_KEYS.contains(&key.as_str()) {
            // Plain insertion, so the last of a repeated name wins.
            atoms.insert(key, Value::text(value));
        }
    }
    if let Some(t) = title.filter(|t| !t.is_empty()) {
        atoms.insert("title".into(), Value::text(t));
    }
    Read { atoms, xmp }
}

/// What the form shows. From the full walk whenever the file allows one:
/// the quick reader does not visit what lies past the clusters, and a field
/// that looked empty because its tag was not found would be filled in and
/// the real value written over. A file the full walk refuses cannot be
/// written either, so the quick reader is safe for it.
#[cfg(test)]
pub fn read(path: &Path) -> Result<Read> {
    match fastmkv::open(path) {
        Ok(mkv) => Ok(project(mkv.title(), mkv.global())),
        Err(fastmkv::Error::Refused(_)) => {
            let m = fastmkv::read(path).map_err(|e| anyhow!("{e}"))?;
            Ok(project(m.title.clone(), m.global()))
        }
        Err(e) => anyhow::bail!("{e}"),
    }
}

/// How a plan will be carried out, decided without writing anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// The tags fit where they are.
    InPlace,
    /// They do not, and go to the end of the file.
    Append,
    /// A copy with the metadata at the front and room after it.
    Reseat,
}

impl Route {
    pub fn why(self) -> &'static str {
        match self {
            Route::InPlace => "the tags fit in the room the file has for them",
            Route::Append => "no room at the front, so the tags go to the end of the file",
            Route::Reseat => "copies the file with its tags at the front and room after them",
        }
    }
}

/// Every spelling of `key` among the global tags, in file order.
#[cfg(test)]
fn spellings(mkv: &Mkv, key: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (name, _) in mkv.global() {
        if name.eq_ignore_ascii_case(key) && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// One key, one value, one spelling. An empty value removes the key.
#[cfg(test)]
fn put(mkv: &mut Mkv, key: &str, new_name: &str, value: &str) -> fastmkv::Result<()> {
    let mut names = spellings(mkv, key);
    let name = names.pop().unwrap_or_else(|| new_name.to_string());
    for other in names {
        mkv.remove(&other)?;
    }
    match value.is_empty() {
        true => mkv.remove(&name),
        false => mkv.set(&name, value),
    }
}

#[cfg(test)]
fn stage(
    mkv: &mut Mkv,
    atoms: &[(String, String)],
    xmp: &[(String, Vec<String>)],
) -> fastmkv::Result<()> {
    for (key, value) in atoms {
        if key == "title" {
            mkv.set_title((!value.is_empty()).then_some(value.as_str()))?;
            for name in spellings(mkv, "title") {
                mkv.remove(&name)?;
            }
            continue;
        }
        put(mkv, key, &key.to_uppercase(), value)?;
    }
    for (tag, values) in xmp {
        // A tag with no name here has no home in this container. The
        // planner only stages the ones above, so this is not reached.
        if let Some((_, name)) = XMP_NAMES.iter().find(|(t, _)| t == tag) {
            put(mkv, name, name, &values.join(", "))?;
        }
    }
    Ok(())
}

#[cfg(test)]
fn decide(mkv: &Mkv, pad: bool) -> fastmkv::Result<Route> {
    let seat = mkv.seating();
    match mkv.plan() {
        Ok(p) if p.is_empty() => Ok(Route::InPlace),
        Ok(p) => {
            let appends = p.new_len != p.old_len;
            if pad && (appends || !seat.front || seat.tags_padding == 0) {
                Ok(Route::Reseat)
            } else if appends {
                Ok(Route::Append)
            } else {
                Ok(Route::InPlace)
            }
        }
        // Each of these is a file with no room where room is needed, which
        // is what a re-seat makes. A title that does not fit is the one
        // that cannot be had any other way, so it re-seats with the toggle
        // off as well: the alternative is refusing the edit.
        Err(e)
            if matches!(
                e.kind(),
                Some(Kind::NeedsReseat | Kind::NoRoom | Kind::SeekHead)
            ) =>
        {
            Ok(Route::Reseat)
        }
        Err(e) => Err(e),
    }
}

/// Estimate placement without executing or recovering anything.
pub fn route(
    file: &super::probe::FileTags,
    atoms: &[(String, String)],
    xmp: &[(String, Vec<String>)],
    pad: bool,
) -> Result<Route> {
    use frontload::metadata::tagform::MatroskaLayout;
    let source = file
        .fingerprint
        .as_ref()
        .ok_or_else(|| anyhow!("missing file identity"))?;
    let preview = source
        .preview_matroska(&file.path, atoms, xmp, pad)
        .map_err(anyhow::Error::from_boxed)?;
    Ok(match preview.layout {
        MatroskaLayout::InPlace | MatroskaLayout::Unchanged => Route::InPlace,
        MatroskaLayout::Append => Route::Append,
        MatroskaLayout::Reseat => Route::Reseat,
    })
}

#[cfg(test)]
pub(super) fn legacy_route(
    path: &Path,
    atoms: &[(String, String)],
    xmp: &[(String, Vec<String>)],
    pad: bool,
) -> fastmkv::Result<Route> {
    let mut mkv = fastmkv::open(path)?;
    stage(&mut mkv, atoms, xmp)?;
    decide(&mkv, pad)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(v: Option<&Value>) -> Option<String> {
        v.map(|v| match v {
            Value::Text(s) => s.clone(),
            Value::List(l) => l.join(", "),
        })
    }

    #[test]
    fn the_last_spelling_wins_and_junk_is_dropped() {
        let tags = [
            ("Artist", "first"),
            ("ARTIST", "second"),
            ("ENCODER", "Lavf"),
            ("artist", "third"),
            ("LOCATION_CITY", "Lisbon"),
        ];
        let r = project(None, tags.into_iter());
        assert_eq!(text(r.atoms.get("artist")).as_deref(), Some("third"));
        assert!(!r.atoms.contains_key("encoder"));
        assert!(
            !r.atoms.contains_key("location_city"),
            "it is not also a custom key"
        );
        assert_eq!(
            text(r.xmp.get("XMP-iptcExt:LocationCreatedCity")).as_deref(),
            Some("Lisbon")
        );
    }

    #[test]
    fn the_title_in_info_is_the_title() {
        let r = project(
            Some("from Info".into()),
            [("TITLE", "from a tag")].into_iter(),
        );
        assert_eq!(text(r.atoms.get("title")).as_deref(), Some("from Info"));
        let r = project(None, [("TITLE", "from a tag")].into_iter());
        assert_eq!(text(r.atoms.get("title")).as_deref(), Some("from a tag"));
        let r = project(Some(String::new()), [("TITLE", "from a tag")].into_iter());
        assert_eq!(text(r.atoms.get("title")).as_deref(), Some("from a tag"));
    }

    /// Every field that lives only in XMP has a name here, or an edit to it
    /// on a Matroska file would be dropped without a word.
    #[test]
    fn every_xmp_only_field_has_a_home() {
        for f in crate::model::schema::FIELDS
            .iter()
            .filter(|f| f.mdta.is_empty())
        {
            let tag = f.xmp.first().expect("an XMP-only field has an XMP tag");
            assert!(
                XMP_NAMES.iter().any(|(t, _)| t == tag),
                "{} ({tag}) has no Matroska tag name",
                f.id
            );
        }
    }
}
