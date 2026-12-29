//! `tagform convert FILE...`: an MP4 or MOV as a Matroska file, headless
//! (DESIGN §9.7).
//!
//! The streams are copied, never re-encoded, and the tags are carried as
//! field values and written under the Matroska rules -- one title, one
//! spelling of each key -- and not as whatever a muxer makes of the
//! source's atoms. The new file is re-seated before it is handed over, so
//! it starts life with its metadata at the front and room to edit it.
//!
//! The source is only read and is never removed. A Matroska file cannot
//! hold everything an MP4 can, and what it cannot hold is listed and
//! refused unless `--lossy` says the loss is acceptable: a conversion that
//! quietly left the subtitles behind would be the silent loss the whole
//! write path is built to prevent.

use anyhow::{bail, Result};
use frontload::metadata::tagform::{MatroskaConversion, MetadataLoss};
use std::path::{Path, PathBuf};

use crate::clone::name;
use crate::tags::mkv;
use crate::tags::probe::probe;
use crate::tags::write::{self, WriteError};

pub const USAGE: &str = "\
Usage: tagform convert [OPTIONS] FILE...

Make a Matroska copy of each MP4 or MOV, beside it and under the same name
with .mkv. Streams are copied, not re-encoded. Tags are carried over. The
source is left as it is.

  --lossy          convert even when something cannot be carried; what is
                   left behind is still listed
  -n, --dry-run    say what would be carried and what would not; write nothing
  -h, --help       show this message

Carries video and audio streams, chapters, populated fields and compatible
custom text tags.

Use --lossy to leave behind subtitles, timecode, timed metadata, cover art,
unmapped XMP properties, unclaimed reverse-DNS keys and custom tags whose
names Matroska reserves for mapped fields. The command lists each loss.

Exit: 0 every file converted, 1 a file failed or was refused, 2 bad
arguments, 3 the only failures were lack of space.";

struct Opts {
    files: Vec<PathBuf>,
    lossy: bool,
    dry_run: bool,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Opts>> {
    let (mut lossy, mut dry_run, mut rest) = (false, false, false);
    let mut files: Vec<PathBuf> = Vec::new();
    for a in args {
        if rest {
            files.push(a.into());
            continue;
        }
        match a.as_str() {
            "--" => rest = true,
            "--lossy" => lossy = true,
            "-n" | "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            s if s.starts_with('-') => bail!("unknown option: {s}\n\n{USAGE}"),
            _ => files.push(a.into()),
        }
    }
    if files.is_empty() {
        bail!("convert needs at least one file\n\n{USAGE}");
    }
    Ok(Some(Opts {
        files,
        lossy,
        dry_run,
    }))
}

#[derive(Debug)]
pub struct Outcome {
    pub dest: PathBuf,
    pub carried: Vec<String>,
    pub lost: Vec<String>,
}

/// Convert one file, or with `dry_run` only work out what would happen.
pub fn convert(src: &Path, lossy: bool, dry_run: bool) -> Result<Outcome, WriteError> {
    let fail = |e: anyhow::Error| WriteError::Failed(e);
    if mkv::is_matroska(src) {
        return Err(fail(anyhow::anyhow!("already a Matroska file")));
    }
    let dest = src.with_extension("mkv");
    if dest.exists() {
        return Err(fail(anyhow::anyhow!("{} already exists", dest.display())));
    }
    let tags = probe(src).map_err(fail)?;
    let metadata = MatroskaConversion::new(&tags.atoms, &tags.xmp);
    let streams = write::carried(src);
    if streams.kept.is_empty() {
        return Err(fail(anyhow::anyhow!("no video or audio stream to carry")));
    }

    let mut lost = streams.lost;
    lost.extend(metadata.losses.iter().map(|loss| match loss {
        MetadataLoss::DeviceKey(key) => format!("key {key}"),
        MetadataLoss::Xmp(tag) => format!("XMP tag {tag}"),
        MetadataLoss::ReservedKey(key) => format!("key {key} (reserved Matroska field)"),
    }));
    let outcome = Outcome {
        dest: dest.clone(),
        carried: metadata.carried.iter().map(|k| name(k)).collect(),
        lost,
    };
    if !outcome.lost.is_empty() && !lossy {
        let list = outcome.lost.join("\n  ");
        return Err(fail(anyhow::anyhow!(
            "a Matroska file cannot hold everything this one does; --lossy converts without:\n  {list}"
        )));
    }
    if dry_run {
        return Ok(outcome);
    }
    write::to_matroska(&tags, &dest, &streams.kept, &metadata, &mut |_| {})?;
    Ok(outcome)
}

pub fn run(args: impl IntoIterator<Item = String>) -> Result<i32> {
    let Some(opts) = parse(args)? else {
        return Ok(0);
    };
    let (mut failed, mut no_space) = (false, false);
    for src in &opts.files {
        let shown = src.display();
        match convert(src, opts.lossy, opts.dry_run) {
            Ok(o) => {
                let verb = if opts.dry_run { "would make" } else { "made" };
                println!("{shown}: {verb} {}", o.dest.display());
                println!("  carried: {}", o.carried.join(", "));
                for l in &o.lost {
                    println!("  left behind: {l}");
                }
            }
            Err(e) => {
                eprintln!("tagform: {shown}: {e}");
                match e {
                    WriteError::NoSpace { .. } => no_space = true,
                    WriteError::Changed | WriteError::Failed(_) => failed = true,
                }
            }
        }
    }
    Ok(if failed {
        1
    } else if no_space {
        3
    } else {
        0
    })
}
