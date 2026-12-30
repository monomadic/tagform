//! tagform — a form-based metadata tagger for MP4/MOV.
//!
//! Milestone 3: probe -> model -> aggregate -> editable form with validation
//! and undo. Edits are staged in memory; nothing is written to disk yet.
//! See DESIGN.md for the design and docs/CONTAINER.md for the measured container
//! behaviour the design rests on.

mod clone;
mod config;
mod convert;
mod diff;
mod fetch;
mod geocode;
mod model;
mod tags;
mod thumb;
mod ui;

use anyhow::{bail, Result};
use std::collections::BTreeMap;
use std::path::PathBuf;

use model::schema::{claimed_atom_keys, claimed_xmp_tags, FIELDS, JUNK_KEYS};
use model::value::{Agg, Value};
use tags::probe::{probe, FileTags};

/// The field schema itself, with no file involved (DESIGN §3).
///
/// Emitted rather than transcribed: a table of the same facts kept by hand in
/// a document is a second source of truth, and the one that goes stale first.
#[derive(serde::Serialize)]
struct Schema {
    fields: &'static [model::schema::FieldDef],
    /// Muxer bookkeeping: never shown, and actively cleared on every write.
    junk_keys: &'static [&'static str],
}

#[derive(serde::Serialize)]
struct Report {
    files: Vec<String>,
    fields: BTreeMap<String, FieldReport>,
    /// Keys found on disk that no field claims. Never dropped — losing an
    /// unrecognised tag by failing to recognise it is the bug this guards.
    custom: BTreeMap<String, Agg>,
    /// Fields these files carry that have no iTunes atom at all, so they are
    /// exactly what `--compat ilst` would silently drop. Measured, not guessed:
    /// the default `.mp4` path keeps 11 of 20 keys (docs/CONTAINER.md §1.1).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ilst_lossy: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    disputes: Vec<Dispute>,
}

#[derive(serde::Serialize)]
struct FieldReport {
    label: &'static str,
    control: model::schema::Control,
    #[serde(flatten)]
    agg: Agg,
}

#[derive(serde::Serialize)]
struct Dispute {
    file: String,
    field: &'static str,
    xmp: Value,
    atom: Value,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("tagform: {e:#}");
        std::process::exit(2);
    }
}

/// A journal may cover a partially written header. Recover before any
/// container probe, and only on an explicit request (DESIGN §9.3.3).
fn recover(mut args: impl Iterator<Item = String>) -> Result<()> {
    use frontload::inplace::{recover_movie, Recovery};
    let usage = "Usage: tagform recover FILE";
    let Some(name) = args.next() else {
        bail!("{usage}")
    };
    if args.next().is_some() {
        bail!("{usage}");
    }
    if matches!(name.as_str(), "-h" | "--help") {
        println!(
            "{usage}\nFinish or roll back a journaled MP4/MOV edit. Use the original file path."
        );
        return Ok(());
    }
    if name.starts_with('-') {
        bail!("{usage}");
    }
    let message = match recover_movie(std::path::Path::new(&name))? {
        Recovery::Clean => "no pending edit",
        Recovery::Completed => "verified and completed the edit",
        Recovery::RolledBack => "restored the original movie",
        Recovery::Discarded => bail!("incomplete journal"),
    };
    println!("{name}: {message}");
    Ok(())
}

fn run() -> Result<()> {
    // A subcommand only in first position, so a file that happens to be named
    // `clone` is still openable as `./clone`.
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("diff") {
        args.next();
        std::process::exit(diff::run(args)?);
    }
    if args.peek().map(String::as_str) == Some("recover") {
        args.next();
        return recover(args);
    }
    if args.peek().map(String::as_str) == Some("restore") {
        args.next();
        std::process::exit(diff::restore(args)?);
    }
    if args.peek().map(String::as_str) == Some("clone") {
        args.next();
        let code = clone::run(args)?;
        std::process::exit(code);
    }
    if args.peek().map(String::as_str) == Some("convert") {
        args.next();
        let code = convert::run(args)?;
        std::process::exit(code);
    }

    let mut paths: Vec<PathBuf> = Vec::new();
    let mut print_json = false;
    let mut print_schema = false;
    let mut no_thumbnail = false;
    let mut theme: Option<String> = None;

    for arg in args {
        match arg.as_str() {
            "--print-json" => print_json = true,
            "--print-schema" => print_schema = true,
            "--no-thumbnail" => no_thumbnail = true,
            a if a.starts_with("--theme=") => theme = Some(a[8..].to_string()),
            "-h" | "--help" => {
                println!("{}", usage());
                return Ok(());
            }
            a if a.starts_with('-') => bail!("unknown option: {a}"),
            a => paths.push(PathBuf::from(a)),
        }
    }

    if let Some(name) = &theme {
        if !ui::theme::set_by_name(name) {
            bail!(
                "unknown theme {name:?}; try one of: {}",
                ui::theme::names().join(", ")
            );
        }
    }

    // Takes no files: it describes the schema, not a selection.
    if print_schema {
        println!(
            "{}",
            serde_json::to_string_pretty(&Schema {
                fields: FIELDS,
                junk_keys: JUNK_KEYS
            })?
        );
        return Ok(());
    }

    if paths.is_empty() {
        bail!("no files given\n\n{}", usage());
    }
    let files: Vec<FileTags> = paths.iter().map(|p| probe(p)).collect::<Result<_>>()?;

    if print_json {
        for file in &files {
            if let Some(reason) = file.read_only() {
                eprintln!(
                    "tagform: {}: read-only metadata: {reason}",
                    file.path.display()
                );
            }
        }
        let report = build_report(&files);
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    let custom = custom_keys(&files);
    ui::app::run(files, custom, no_thumbnail)
}

fn build_report(files: &[FileTags]) -> Report {
    let mut fields = BTreeMap::new();
    let mut disputes = Vec::new();
    let mut ilst_lossy = Vec::new();

    for f in FIELDS {
        let per_file: Vec<Option<Value>> = files.iter().map(|t| t.lookup(f)).collect();
        let agg = Agg::fold(per_file);
        if matches!(agg, Agg::Absent) && (f.footage_only || f.clip_only || f.adult_only) {
            continue; // profile fields stay hidden until they hold something
        }
        if !matches!(agg, Agg::Absent) && f.ilst.is_none() {
            ilst_lossy.push(f.id);
        }
        fields.insert(
            f.id.to_string(),
            FieldReport {
                label: f.label,
                control: f.control,
                agg,
            },
        );
        for t in files {
            if let Some((xmp, atom)) = t.disputes(f) {
                disputes.push(Dispute {
                    file: t.path.display().to_string(),
                    field: f.id,
                    xmp,
                    atom,
                });
            }
        }
    }

    let custom = custom_keys(files);

    Report {
        files: files.iter().map(|t| t.path.display().to_string()).collect(),
        fields,
        custom,
        ilst_lossy,
        disputes,
    }
}

/// Keys on disk that no field claims. Aggregated and carried through rather
/// than dropped -- losing an unrecognised tag by failing to recognise it is
/// exactly the bug this guards against.
pub(crate) fn custom_keys(files: &[FileTags]) -> BTreeMap<String, Agg> {
    let atoms = claimed_atom_keys();
    let xmp = claimed_xmp_tags();
    let mut keys: Vec<String> = Vec::new();
    for t in files {
        keys.extend(
            t.atoms
                .keys()
                .filter(|k| !atoms.contains(&k.as_str()))
                .map(|k| format!("custom:{k}")),
        );
        // XMP too. rename-footage keeps growing the set it writes -- the IPTC
        // location block gained a province, a country and coordinates -- and a
        // tag no field claims used to be invisible here: preserved on write,
        // but nothing on screen said it existed.
        keys.extend(
            t.xmp
                .keys()
                .filter(|k| !xmp.contains(&k.as_str()))
                .map(|k| format!("xmp:{k}")),
        );
    }
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .map(|k| {
            let per_file = files
                .iter()
                .map(|t| match k.split_once(':') {
                    Some(("xmp", tag)) => t.xmp.get(tag).cloned(),
                    Some((_, key)) => t.atoms.get(key).cloned(),
                    None => None,
                })
                .collect();
            (k, Agg::fold(per_file))
        })
        .collect()
}

const USAGE_HEAD: &str = "\
Usage: tagform [OPTIONS] FILE...
       tagform diff SOURCE COPY                         (diff --help for more)
       tagform recover FILE                             (interrupted movie edit)
       tagform restore SOURCE.mkv COPY.mkv              (restore --help for more)
       tagform clone [--only=FIELDS] SOURCE TARGET...   (clone --help for more)
       tagform convert [--lossy] FILE...                (convert --help for more)

  --print-json     dump the aggregated tag model and exit
  --print-schema   dump the field schema as JSON and exit (takes no files)
  --no-thumbnail   do not render a thumbnail
  --theme=NAME     colour scheme; `t` cycles them at runtime
  -h, --help       show this message

Keys — the form is modal. `?` shows this map inside the form.";

const USAGE_TAIL: &str = "
Edits are staged until `w`; the original is only replaced by a
result that has been read back and verified.";

/// `--help` and the in-form `?` overlay render the same table (DESIGN §11);
/// only the framing around it is written here.
fn usage() -> String {
    format!("{USAGE_HEAD}\n{}{USAGE_TAIL}", ui::keymap::usage())
}
