//! Display definitions for the shared metadata profile (DESIGN §3).
//!
//! Frontload owns storage keys and precedence. Pair each definition with
//! its control and visibility here, so clients never inherit terminal UI.

use frontload::metadata::{tagform, Field};
pub use tagform::{claimed_atom_keys, claimed_xmp_tags, JUNK_KEYS};

/// The control a field is edited with (DESIGN §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Control {
    Text,
    TextArea,
    List,
    HashTags,
    Url,
    Stars,
    /// The same 0-5 score as Stars, drawn as ticks: Quality, beside Rating,
    /// and the glyph is what keeps the two rows from reading as one.
    Ticks,
    Enum,
    Date,
    /// Displayed, never edited — probed or write-once data.
    ReadOnly,
}

impl Control {
    /// A five-glyph 0-5 score. One editor and one set of keys (`h`/`l`,
    /// `0`-`5`) serve both; only the glyph differs.
    pub fn is_rating(self) -> bool {
        matches!(self, Control::Stars | Control::Ticks)
    }
}

/// The form adds presentation to a shared storage definition.
pub struct FieldDef {
    storage: &'static Field,
    pub label: &'static str,
    pub control: Control,
    /// Part of the footage profile: shown only when the value is actually
    /// present in the selection, not gated on any other field (DESIGN §3.6).
    pub footage_only: bool,
    /// Part of the adult-clip profile: shown when the selection agrees it is
    /// an Adult Clip, or when the value is present -- a track number on a
    /// file that is no longer tagged as a clip is still a value, and hiding it
    /// would hide a key the write carries (invariant 4).
    pub clip_only: bool,
    /// Part of the adult profile proper: shown when the selection agrees it
    /// is Adult, whatever the Variant, or when the value is present -- the
    /// same value-keeps-the-row rule as `clip_only`.
    pub adult_only: bool,
    /// The value is a number, so a bare digit in Select mode starts typing it
    /// rather than falling through to a command (DESIGN §5.9). A control flag
    /// would not do: Track is a plain Text control, and the digits mean
    /// something else on the one control that is numeric by construction
    /// (Stars name a rating outright).
    pub numeric: bool,
}

// Keep the original --print-schema order for scripts and saved schema diffs.
// Flattening the storage struct would move label and control below the keys.
impl serde::Serialize for FieldDef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut row = serializer.serialize_struct("FieldDef", 11)?;
        row.serialize_field("id", self.id)?;
        row.serialize_field("label", self.label)?;
        row.serialize_field("control", &self.control)?;
        row.serialize_field("mdta", self.mdta)?;
        row.serialize_field("read", self.read)?;
        row.serialize_field("xmp", self.xmp)?;
        row.serialize_field("ilst", &self.ilst)?;
        row.serialize_field("footage_only", &self.footage_only)?;
        row.serialize_field("clip_only", &self.clip_only)?;
        row.serialize_field("adult_only", &self.adult_only)?;
        row.serialize_field("numeric", &self.numeric)?;
        row.end()
    }
}

impl std::ops::Deref for FieldDef {
    type Target = Field;

    fn deref(&self) -> &Field {
        self.storage
    }
}

const fn field(storage: &'static Field, label: &'static str, control: Control) -> FieldDef {
    FieldDef {
        storage,
        label,
        control,
        footage_only: false,
        clip_only: false,
        adult_only: false,
        numeric: false,
    }
}

pub static FIELDS: &[FieldDef] = &[
    field(&tagform::CATEGORY, "Category", Control::Enum),
    field(&tagform::VARIANT, "Variant", Control::Enum),
    field(&tagform::TITLE, "Title", Control::Text),
    FieldDef {
        adult_only: true,
        ..field(&tagform::ORIENTATION, "Orientation", Control::Enum)
    },
    FieldDef {
        clip_only: true,
        numeric: true,
        ..field(&tagform::TRACK, "Track", Control::Text)
    },
    field(&tagform::ACTORS, "Actors", Control::List),
    field(&tagform::ARTIST, "Artist", Control::Text),
    field(&tagform::RATING, "Rating", Control::Stars),
    field(&tagform::QUALITY, "Quality", Control::Ticks),
    field(&tagform::DESCRIPTION, "Description", Control::TextArea),
    field(&tagform::URL, "URL", Control::Url),
    field(&tagform::CHANNEL, "Channel", Control::Text),
    field(&tagform::TAGS, "Tags", Control::HashTags),
    field(&tagform::GENRE, "Genre", Control::Text),
    field(&tagform::KIND, "Kind", Control::Enum),
    field(&tagform::DATE, "Date", Control::Date),
    field(&tagform::DATE_ADDED, "Date Added", Control::Date),
    field(&tagform::SYNOPSIS, "Synopsis", Control::TextArea),
    field(&tagform::ORIGIN, "Origin", Control::Text),
    field(&tagform::LOCATION_PLACE, "Place", Control::Text),
    FieldDef {
        footage_only: true,
        ..field(&tagform::LOCATION, "Location", Control::Text)
    },
    FieldDef {
        footage_only: true,
        ..field(&tagform::COORDINATES, "Coordinates", Control::Text)
    },
    FieldDef {
        footage_only: true,
        ..field(&tagform::LOCATION_STATE, "State", Control::Text)
    },
    FieldDef {
        footage_only: true,
        ..field(&tagform::LOCATION_COUNTRY, "Country", Control::Text)
    },
    FieldDef {
        footage_only: true,
        ..field(&tagform::PRESERVED_NAME, "Original name", Control::ReadOnly)
    },
];

/// The Category whose profile reshapes the form (§3.6).
pub const FOOTAGE: &str = "Footage";

/// Fields a footage clip has no use for. A camera file has no artist, no
/// channel and no URL -- it was not published anywhere -- and its one prose
/// field is Description. Hiding them is display only: an unshown key is still
/// read, still carried in the report, and still written back untouched
/// (invariant 4).
pub static FOOTAGE_HIDDEN: &[&str] = &["artist", "url", "channel", "synopsis"];

/// The order a footage clip is filled in: what it is, then when, then who,
/// then how good, then how to find it again, then where -- and only after
/// all that the prose, which is the part most clips never get. The remaining
/// fields keep their schema order below these.
pub static FOOTAGE_ORDER: &[&str] = &[
    "category",
    "variant",
    "date",
    "date_added",
    "actors",
    "rating",
    "quality",
    "tags",
    "location_place",
    "title",
    "description",
];

/// Where a footage clip wears a different name. `actors` is the container key
/// and stays one -- yt-dlp's cast list lands there -- but nobody filming a
/// street calls the people in it actors.
pub fn footage_label(id: &str) -> Option<&'static str> {
    (id == "actors").then_some("People")
}

/// Position in `FOOTAGE_ORDER`; see `profile_rank`.
pub fn footage_rank(id: &str) -> usize {
    profile_rank(FOOTAGE_ORDER, id)
}

/// The second Category with a profile of its own (§3.6).
pub const ADULT: &str = "Adult";

/// The Variant that adds a track number to an adult file: a clip is one cut
/// of a longer work, and the number says which.
pub const CLIP: &str = "Clip";

/// An adult file is published under a channel and credits its actors; there
/// is no separate artist, and no place it was shot that anyone types in.
/// Same display-only rule as `FOOTAGE_HIDDEN`.
pub static ADULT_HIDDEN: &[&str] = &["artist", "location_place"];

/// Categories whose files were never iTunes media. Kind is the `stik` media
/// kind -- Movie, TV Show, Music Video -- and a camera clip, a meme or a
/// texture has no honest answer to it, so the row goes. Display only, like
/// `FOOTAGE_HIDDEN`: the key is still read, carried and written back.
pub static KIND_HIDDEN_FOR: &[&str] = &[
    "Adult",
    "Footage",
    "Tutorial",
    "Meme",
    "Texture",
    "Live Visual",
];

/// Whether the Kind row is hidden under this Category.
pub fn hides_kind(category: Option<&str>) -> bool {
    category.is_some_and(|c| KIND_HIDDEN_FOR.iter().any(|k| k.eq_ignore_ascii_case(c)))
}

/// The order an adult file is filled in. Orientation sits with the other two
/// closed sets, because it is one; Track sits with Title because it
/// qualifies it -- "this work, cut N"; Date Added sits under Date, the two
/// dates read together. Kind and the footage fields are not
/// named and keep schema order behind these.
pub static ADULT_ORDER: &[&str] = &[
    "category",
    "variant",
    "orientation",
    "title",
    "track",
    "channel",
    "actors",
    "rating",
    "quality",
    "url",
    "tags",
    "date",
    "date_added",
    "description",
    "genre",
    "synopsis",
    "origin",
];

/// Position in a profile's order, or past its end for a field it does not
/// name. Sorting by this and nothing else keeps the unnamed fields in schema
/// order, because the sort is stable.
pub fn profile_rank(order: &[&str], id: &str) -> usize {
    order.iter().position(|f| *f == id).unwrap_or(order.len())
}

pub fn field_by_id(id: &str) -> Option<&'static FieldDef> {
    FIELDS.iter().find(|f| f.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_schema_matches_the_migration_baseline() {
        let schema = crate::Schema {
            fields: FIELDS,
            junk_keys: JUNK_KEYS,
        };
        assert_eq!(
            serde_json::to_string_pretty(&schema).unwrap(),
            include_str!("../../tests/metadata/schema.json").trim_end()
        );
    }

    #[test]
    fn every_storage_field_has_one_compatible_control() {
        use frontload::metadata::Shape;
        assert_eq!(FIELDS.len(), tagform::FIELDS.len());
        for storage in tagform::FIELDS {
            let display = field_by_id(storage.id).expect("missing display field");
            let shape = match display.control {
                Control::List => Shape::List,
                Control::HashTags => Shape::Hashtags,
                Control::Enum => Shape::Choice,
                _ => Shape::Text,
            };
            assert_eq!(storage.shape, shape, "{}", storage.id);
        }
    }

    /// The split Category made: the closed set is Category's, and `genre` is
    /// free text on the key every other player reads as a style. Neither reads
    /// the other -- there was never a file carrying a category under `genre`.
    #[test]
    fn category_holds_the_set_and_genre_is_free_text() {
        let cat = field_by_id("category").expect("category field");
        let genre = field_by_id("genre").expect("genre field");
        assert_eq!(cat.control, Control::Enum);
        assert_eq!(genre.control, Control::Text);
        assert_eq!(cat.mdta, ["category"]);
        assert_eq!(genre.mdta, ["genre"]);
        assert!(!cat.read.contains(&"genre"));
        assert!(!genre.read.contains(&"category"));
    }

    /// The order is load-bearing, not cosmetic: Category is the answer the rest
    /// of the form will be filtered by, and the renderer draws its group rule
    /// by finding it. A field inserted above it would silently take both.
    #[test]
    fn category_leads_the_form() {
        assert_eq!(FIELDS[0].id, "category");
    }

    /// Variant sits directly under Category, above the rule the form draws
    /// under the pair: the two closed sets say what the file is, and the
    /// open fields below describe it.
    #[test]
    fn variant_follows_category() {
        assert_eq!(FIELDS[1].id, "variant");
        assert_eq!(FIELDS[2].id, "title");
    }

    /// Same check as the footage profile: a name that is not a field would
    /// hide nothing and order nothing, silently.
    #[test]
    fn the_adult_profile_names_only_real_fields() {
        for id in ADULT_HIDDEN.iter().chain(ADULT_ORDER) {
            assert!(field_by_id(id).is_some(), "{id} is not a field");
        }
        for id in ADULT_HIDDEN {
            assert!(!ADULT_ORDER.contains(id), "{id} is both hidden and ordered");
        }
        assert_eq!(ADULT_ORDER[..2], ["category", "variant"]);
        assert!(ADULT_ORDER.contains(&"track"));
        assert!(field_by_id("track").unwrap().clip_only);
        assert!(ADULT_ORDER.contains(&"orientation"));
        let orientation = field_by_id("orientation").unwrap();
        assert!(orientation.adult_only && !orientation.clip_only);
        assert_eq!(orientation.control, Control::Enum);
        let added = field_by_id("date_added").unwrap();
        assert!(!added.adult_only, "every category has it");
        assert_eq!(added.control, Control::Date);
        assert_eq!(
            profile_rank(ADULT_ORDER, "date_added"),
            profile_rank(ADULT_ORDER, "date") + 1
        );
        assert!(profile_rank(ADULT_ORDER, "kind") > profile_rank(ADULT_ORDER, "origin"));
    }

    /// Every id the footage profile names has to be a real field, or the
    /// profile would silently hide nothing and order nothing.
    #[test]
    fn the_footage_profile_names_only_real_fields() {
        for id in FOOTAGE_HIDDEN.iter().chain(FOOTAGE_ORDER) {
            assert!(field_by_id(id).is_some(), "{id} is not a field");
        }
        for id in FOOTAGE_HIDDEN {
            assert!(
                !FOOTAGE_ORDER.contains(id),
                "{id} is both hidden and ordered"
            );
        }
        assert_eq!(
            FOOTAGE_ORDER[0], "category",
            "the answer that picks the profile leads it"
        );
        assert!(FOOTAGE_HIDDEN.contains(&"artist"));
    }

    /// The rank is what the sort reads, and an unnamed field must land after
    /// every named one rather than tying with the first.
    #[test]
    fn unnamed_fields_rank_after_the_ordered_ones() {
        assert_eq!(footage_rank("category"), 0);
        assert_eq!(footage_rank("description"), FOOTAGE_ORDER.len() - 1);
        assert!(footage_rank("genre") > footage_rank("description"));
        assert_eq!(
            footage_rank("genre"),
            footage_rank("origin"),
            "ties keep schema order"
        );
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = FIELDS.iter().map(|f| f.id).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate field id");
    }

    /// Every canonical write key must also be readable, or a value tagform
    /// wrote would not be seen on the next open.
    #[test]
    fn write_keys_round_trip_through_read() {
        for f in FIELDS {
            for k in f.mdta {
                // Probed names are lower-cased, so the read list holds the
                // lower-cased spelling of a reverse-DNS key.
                let read = k.to_ascii_lowercase();
                assert!(
                    f.read.contains(&read.as_str()),
                    "{}: writes {k} but cannot read it",
                    f.id
                );
            }
        }
    }

    #[test]
    fn junk_keys_are_not_claimed_by_any_field() {
        let claimed = claimed_atom_keys();
        for j in JUNK_KEYS {
            assert!(!claimed.contains(j), "{j} is both junk and a field key");
        }
    }
}
