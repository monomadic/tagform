//! Translate Frontload's Matroska placement preview for the form (DESIGN §9.6).
//! Placement describes the metadata in the verified copy, even when the
//! tags fit in the space they originally occupied.

use anyhow::{anyhow, Result};
use frontload::metadata::tagform::MatroskaLayout;
use std::path::Path;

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

pub fn why(layout: MatroskaLayout) -> &'static str {
    match layout {
        MatroskaLayout::Unchanged | MatroskaLayout::InPlace => {
            "the tags fit in the room the file has for them"
        }
        MatroskaLayout::Append => "no room at the front, so the tags go to the end of the file",
        MatroskaLayout::Reseat => "copies the file with its tags at the front and room after them",
    }
}

/// Estimate placement without executing or recovering anything.
pub fn route(
    file: &super::probe::FileTags,
    atoms: &[(String, String)],
    xmp: &[(String, Vec<String>)],
    pad: bool,
) -> Result<MatroskaLayout> {
    let source = file
        .fingerprint
        .as_ref()
        .ok_or_else(|| anyhow!("missing file identity"))?;
    let preview = source
        .preview_matroska(&file.path, atoms, xmp, pad)
        .map_err(anyhow::Error::from_boxed)?;
    Ok(preview.layout)
}

#[cfg(test)]
mod tests {
    use frontload::metadata::tagform::MKV_PROPERTIES;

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
                MKV_PROPERTIES.iter().any(|(t, _)| t == tag),
                "{} ({tag}) has no Matroska tag name",
                f.id
            );
        }
    }
}
