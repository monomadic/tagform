//! `tagform clone SOURCE TARGET...`: one file's tags onto others, headless
//! (DESIGN §10).
//!
//! For the scripts that derive one file from another. An interpolated or
//! re-encoded copy comes out of ffmpeg carrying at best the half of the tags
//! an `ilst` mux keeps (invariant 1), and none of the XMP. This puts them back.
//!
//! Nothing here writes. The source's values become staged edits on each
//! target, exactly as though they had been typed into the form, and go through
//! the same `plan::build` and `write::execute`: the backend is chosen from the
//! target's contents, and Frontload resolves shared keys
//! before filtering the source values against each target.
//!
//! Headless, so it never opens the terminal, and it reports with the exit
//! codes §10 gives `--apply`: a script has to be able to tell "no space",
//! which retrying cannot fix, from a failure it can.

use anyhow::{bail, Context, Result};
use frontload::metadata::tagform::{device_key, CloneSelection};
use std::path::PathBuf;

use crate::model::schema::{field_by_id, footage_label, FIELDS};
use crate::tags::plan;
use crate::tags::probe::probe;
use crate::tags::write::{self, WriteError};

pub const USAGE: &str = "\
Usage: tagform clone [OPTIONS] SOURCE TARGET...

Copy SOURCE's tags onto each TARGET, through the same planned and verified
write the form uses. Headless: nothing is asked, the terminal is never opened.

  --only=FIELDS    copy only these, comma-separated: field ids or labels as
                   --print-schema lists them (title, tags, actors, url, ...),
                   or custom:KEY / xmp:TAG for a key no field claims
  -n, --dry-run    print each target's write plan and write nothing
  --no-faststart   do not move a target's moov to the front
  -h, --help       show this message

Without --only, every field the source has a value for is copied, and every
key no field claims except reverse-DNS atoms (com.apple.quicktime.*), which
describe the device that recorded the source rather than the work. A field
the source lacks is left alone on the target, never cleared.

Exit: 0 every target written or already matching, 1 a target failed,
2 bad arguments or an unreadable source, 3 the only failures were lack of
space.";

struct Opts {
    source: PathBuf,
    targets: Vec<PathBuf>,
    /// Row keys to copy, as `plan::build` takes them. `None` is everything.
    only: Option<Vec<String>>,
    dry_run: bool,
    faststart: bool,
}

/// Run the subcommand; `args` is everything after `clone`. Returns the exit
/// code. An `Err` is a bad invocation or an unreadable source, which main
/// reports as `2`; a target that fails is reported here and counted instead,
/// so one bad target never stops the rest.
pub fn run(args: impl IntoIterator<Item = String>) -> Result<i32> {
    let Some(opts) = parse(args)? else {
        return Ok(0);
    };

    let src = probe(&opts.source).context("reading the source")?;
    if let Some(reason) = src.read_only() {
        eprintln!(
            "tagform: {}: using read-only metadata: {reason}",
            opts.source.display()
        );
    }
    let same = |t: &PathBuf| match (t.canonicalize(), opts.source.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if let Some(t) = opts.targets.iter().find(|t| same(t)) {
        bail!("{} is the source; it cannot also be a target", t.display());
    }

    let selection = CloneSelection::new(&src.atoms, &src.xmp, opts.only.as_deref());
    for key in &selection.missing {
        eprintln!(
            "tagform: the source has no {}; left alone on every target",
            name(key)
        );
    }

    let (mut failed, mut no_space) = (false, false);
    for path in &opts.targets {
        let target = match probe(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("tagform: {}: {e:#}", path.display());
                failed = true;
                continue;
            }
        };
        if let Some(reason) = target.read_only() {
            eprintln!("tagform: {}: read-only metadata: {reason}", path.display());
            failed = true;
            continue;
        }
        let edits = selection.changes(&target.atoms, &target.xmp);
        let plan = plan::build(&target, &edits, opts.faststart);
        let shown = path.display();
        if let Some(reason) = &plan.refusal {
            eprintln!("tagform: {shown}: {reason}");
            failed = true;
            continue;
        }
        if plan.is_empty() {
            println!("{shown}: already matches");
            continue;
        }
        if opts.dry_run {
            println!(
                "{shown}: would write via {} ({})",
                plan.writer.label(),
                plan.why
            );
            for (k, v) in plan.edits.atoms() {
                println!("  {k} = {v}");
            }
            for (k, v) in plan.edits.xmp() {
                println!("  {k} = {}", v.join(", "));
            }
            continue;
        }
        match write::execute(&plan, &mut |_| {}) {
            Ok(()) => {
                let names: Vec<String> = edits.keys().map(|k| name(k)).collect();
                println!("{shown}: {} · {}", names.join(", "), plan.writer.label());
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

/// `None` when `--help` was asked for and printed.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Opts>> {
    let mut it = args.into_iter();
    let mut only: Option<Vec<String>> = None;
    let (mut dry_run, mut faststart, mut rest) = (false, true, false);
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut add = |list: &str| -> Result<()> {
        let mut keys = list
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(resolve)
            .collect::<Result<Vec<_>>>()?;
        if keys.is_empty() {
            bail!("--only names no fields");
        }
        only.get_or_insert_with(Vec::new).append(&mut keys);
        Ok(())
    };
    while let Some(a) = it.next() {
        if rest {
            paths.push(a.into());
            continue;
        }
        match a.as_str() {
            "--" => rest = true,
            "--only" => add(&it.next().context("--only needs a list of fields")?)?,
            s if s.starts_with("--only=") => add(&s["--only=".len()..])?,
            "-n" | "--dry-run" => dry_run = true,
            "--no-faststart" => faststart = false,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            s if s.starts_with('-') => bail!("unknown option: {s}\n\n{USAGE}"),
            _ => paths.push(a.into()),
        }
    }
    if paths.len() < 2 {
        bail!("clone needs a source and at least one target\n\n{USAGE}");
    }
    let source = paths.remove(0);
    Ok(Some(Opts {
        source,
        targets: paths,
        only,
        dry_run,
        faststart,
    }))
}

/// A name from `--only` as the row key it stands for. A field answers to its
/// id or its label, in any case, so `--only="Title, Tags"` and
/// `--only=title,tags` are the same request.
fn resolve(name: &str) -> Result<String> {
    if let Some(key) = name.strip_prefix("custom:") {
        // Probed atom names are lower-cased, and so are the rows built from them.
        let key = key.to_ascii_lowercase();
        if device_key(&key) {
            bail!(
                "{name} is a reverse-DNS key; ffprobe reads those lower-cased and their typed \
                 values as text, so it cannot be copied faithfully"
            );
        }
        return Ok(format!("custom:{key}"));
    }
    if name.starts_with("xmp:") {
        return Ok(name.to_string());
    }
    let want = name.to_lowercase();
    FIELDS
        .iter()
        .find(|f| {
            f.id == want
                || f.label.to_lowercase() == want
                || footage_label(f.id).is_some_and(|l| l.to_lowercase() == want)
        })
        .map(|f| f.id.to_string())
        .with_context(|| {
            let ids: Vec<&str> = FIELDS.iter().map(|f| f.id).collect();
            format!("unknown field {name:?}; fields are {}", ids.join(", "))
        })
}

/// A row key as a person would name it: the field's label, or the key itself.
pub(crate) fn name(key: &str) -> String {
    field_by_id(key)
        .map(|f| f.label.to_string())
        .unwrap_or_else(|| key.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_takes_ids_and_labels_in_any_case() {
        let o = parse(args(&[
            "--only=Title, tags",
            "--only",
            "People,URL",
            "a.mp4",
            "b.mp4",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(o.only.unwrap(), ["title", "tags", "actors", "url"]);
        assert_eq!(o.source, PathBuf::from("a.mp4"));
        assert_eq!(o.targets, [PathBuf::from("b.mp4")]);
    }

    #[test]
    fn an_unknown_field_is_refused_with_the_list() {
        let e = parse(args(&["--only=titel", "a.mp4", "b.mp4"]))
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("titel") && e.contains("title"), "{e}");
    }

    #[test]
    fn a_source_alone_is_not_a_clone() {
        assert!(parse(args(&["a.mp4"])).is_err());
    }

    #[test]
    fn custom_names_are_normalized_and_device_keys_are_refused() {
        assert!(resolve("custom:com.apple.quicktime.make").is_err());
        assert_eq!(resolve("custom:Film_ID").unwrap(), "custom:film_id");
        assert_eq!(resolve("xmp:XMP-dc:Rights").unwrap(), "xmp:XMP-dc:Rights");
    }
}
