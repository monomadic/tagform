//! Metadata comparison and raw restoration for the CLI (DESIGN §10). Frontload
//! determines differences from the stored bytes. Only the presentation
//! below asks for decoded names and values.

use anyhow::{bail, Result};
use frontload::metadata::{diff, Record, Span};
use std::io::{self, Write};
use std::path::Path;

const USAGE: &str = "\
Usage: tagform diff [--] SOURCE COPY

Compare stored tags byte for byte. Each record shows its file offset and
length as @offset+length. A minus line belongs to SOURCE, a plus line to
COPY. Slots and byte positions start at zero. Neither file is modified.

Exit: 0 complete match, 1 differences, 2 incomplete read or error.";

const RESTORE: &str = "\
Usage: tagform restore [--group PATH]... [--] SOURCE COPY

Restore original bytes on an existing copy of the same format. Use paths
from diff. Omit --group to restore all differing source groups.

For MP4/MOV select a whole table like '/moov[0]/udta[0]/meta[0]' or
'/moov[0]/meta[0]', a QuickTime text box, or a whole XMP packet such as
'/uuid[0]' or '/moov[0]/udta[0]/XMP_[0]'. Keep any track prefix shown by diff.
For Matroska select 'Segment/Tags[0]/Tag[0]' or 'Segment/Info[0]/Title[0]'.

Unrelated records and media packets are checked before replacement.
Unsupported groups abort the entire write.

Exit codes describe the remaining diff, even after a successful write.
0 complete match, 1 differences, 2 incomplete read or error.";

pub fn restore(args: impl IntoIterator<Item = String>) -> Result<i32> {
    let mut args = args.into_iter().peekable();
    if matches!(args.peek().map(String::as_str), Some("-h" | "--help")) {
        println!("{RESTORE}");
        return Ok(0);
    }
    let mut groups = Vec::new();
    while args.peek().is_some_and(|arg| arg == "--group") {
        args.next();
        let Some(path) = args.next() else {
            bail!("{RESTORE}")
        };
        groups.push(path);
    }
    let escaped = args.next_if(|arg| arg == "--").is_some();
    let files: Vec<_> = args.collect();
    let [src, dst] = files.as_slice() else {
        bail!("{RESTORE}")
    };
    if !escaped && files.iter().any(|s| s.starts_with('-')) {
        bail!("{RESTORE}");
    }
    let result = frontload::metadata::restore(Path::new(src), Path::new(dst), &groups)
        .map_err(anyhow::Error::from_boxed)?;
    if result.changed {
        println!("Restored metadata in {dst:?}.");
    } else {
        println!("No edits needed.");
    }
    show(&files, result.remaining)
}

fn describe(out: &mut impl Write, side: char, record: &Record) -> io::Result<()> {
    let span = |s: &Span| format!("@{}+{}", s.offset, s.bytes.len());
    write!(out, "  {side} {}", span(&record.data))?;
    if let Some(position) = record.position {
        write!(out, " slot {position}")?;
    }
    if let Some(context) = &record.context {
        write!(out, " context {}", span(context))?;
    }
    if let Some(a) = record.annotation() {
        write!(out, " {:?}", a.name)?;
        if let Some(v) = a.value {
            write!(out, " = {v:?}")?;
        }
    }
    writeln!(out)
}

// Show why two records differ even when they decode to identical text.
fn first_difference(out: &mut impl Write, label: &str, a: &Span, b: &Span) -> io::Result<()> {
    if let Some(i) = a.bytes.iter().zip(b.bytes.iter()).position(|(x, y)| x != y) {
        writeln!(
            out,
            "    {label} byte {i}  {:02X} → {:02X}",
            a.bytes[i], b.bytes[i]
        )?;
    } else if a.bytes.len() != b.bytes.len() {
        writeln!(
            out,
            "    {label} length  {} → {}",
            a.bytes.len(),
            b.bytes.len()
        )?;
    }
    Ok(())
}

pub fn run(args: impl IntoIterator<Item = String>) -> Result<i32> {
    let args: Vec<_> = args.into_iter().collect();
    if matches!(args.as_slice(), [flag] if flag == "-h" || flag == "--help") {
        println!("{USAGE}");
        return Ok(0);
    }
    let files = match args.as_slice() {
        [flag, paths @ ..] if flag == "--" => paths,
        paths if paths.iter().all(|s| !s.starts_with('-')) => paths,
        _ => bail!("{USAGE}"),
    };
    let [src, dst] = files else { bail!("{USAGE}") };
    let report = diff(Path::new(src), Path::new(dst))?;
    show(files, report)
}

fn show(files: &[String], report: frontload::metadata::Diff) -> Result<i32> {
    let mut out = io::stdout().lock();
    for change in &report.differences {
        writeln!(out, "{}", change.path)?;
        if let Some(record) = &change.left {
            describe(&mut out, '-', record)?;
        }
        if let Some(record) = &change.right {
            describe(&mut out, '+', record)?;
        }
        if let (Some(a), Some(b)) = (&change.left, &change.right) {
            first_difference(&mut out, "record", &a.data, &b.data)?;
            if let (Some(x), Some(y)) = (&a.context, &b.context) {
                first_difference(&mut out, "context", x, y)?;
            }
        }
    }
    for (file, issue) in files.iter().zip(&report.incomplete) {
        if let Some(reason) = issue {
            eprintln!("tagform: incomplete metadata for {file:?}: {reason}");
        }
    }
    if report.incomplete.iter().any(Option::is_some) {
        Ok(2)
    } else if report.identical() {
        writeln!(out, "Metadata bytes match.")?;
        Ok(0)
    } else {
        Ok(1)
    }
}
