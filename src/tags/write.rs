//! Executing a plan (DESIGN §9.2, §9.3).
//!
//! The rule the whole module is built around: the original file is never
//! modified until a verified replacement exists. A remux writes to a sibling
//! temp, proves the result carries the same duration, the tags that were asked
//! for, and the requested layout, and only then renames over the original. A
//! failure anywhere leaves the original untouched.

use anyhow::{anyhow, bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::model::value::Value;
use crate::tags::atoms;
use crate::tags::mkv;
use crate::tags::native;
use crate::tags::plan::{exiftool_name, junk_clears, FilePlan, Writer};
use crate::tags::probe;
use crate::tags::rename::NAME_MAX;

/// What a remux has to reproduce exactly: one entry per stream the file
/// carries, so the result can be checked against the source rather than hoped
/// about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamShape {
    pub index: usize,
    pub kind: String,
    pub tag: String,
    /// Cover art: a video stream that is one picture.
    pub attached_pic: bool,
    /// ffmpeg reports a timecode track's codec as `none`, which is also what
    /// makes it unmappable.
    pub codec: Option<String>,
}

impl StreamShape {
    /// A track ffmpeg synthesises rather than carries: the chapter text track
    /// and the timecode track. Mapping them explicitly is what caused a
    /// duplicate chapter track on every write, and what made a remux fail
    /// outright on any file with a timecode track ("Could not find tag for
    /// codec none"). Both are rebuilt from metadata instead.
    ///
    /// A codec-less `data` track that is *not* one of those two -- an iPhone's
    /// `mebx` timed-metadata tracks -- is not rebuilt by anything, and cannot
    /// be carried either: mapping it by index copies the samples but writes a
    /// sample description ffmpeg has no encoder tag for, so the track comes
    /// out as `stts` with its `tref` to the video track and its `MetaFormat`
    /// gone. Measured on a real iPhone 13 MOV; `-copy_unknown` and
    /// `-tag:d copy` make no difference. So they are skipped here and
    /// `verify_streams` refuses the result -- no remux can serve such a file,
    /// and saying so is better than replacing an original with a poorer one.
    fn is_synthesised(&self) -> bool {
        self.kind == "data" && (self.codec.is_none() || self.tag == "text")
    }
}

pub fn probe_streams(path: &Path) -> Vec<StreamShape> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_streams", "-of", "json", "--"])
        .arg(path)
        .output();
    let Ok(out) = out else { return Vec::new() };
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    v.get("streams")
        .and_then(|s| s.as_array())
        .map(|arr| {
            arr.iter()
                .enumerate()
                .map(|(i, s)| StreamShape {
                    index: s.get("index").and_then(|x| x.as_u64()).unwrap_or(i as u64) as usize,
                    kind: s
                        .get("codec_type")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    tag: s
                        .get("codec_tag_string")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    attached_pic: s
                        .get("disposition")
                        .and_then(|d| d.get("attached_pic"))
                        .and_then(|x| x.as_u64())
                        == Some(1),
                    codec: s
                        .get("codec_name")
                        .and_then(|x| x.as_str())
                        .filter(|c| *c != "none")
                        .map(|c| c.to_string()),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The source's timecode, so a skipped tmcd track can be rebuilt.
fn timecode(path: &Path) -> Option<String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format_tags=timecode:stream_tags=timecode",
            "-of",
            "json",
            "--",
        ])
        .arg(path)
        .output()
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let from = |o: Option<&serde_json::Value>| {
        o.and_then(|t| t.get("timecode"))
            .and_then(|t| t.as_str())
            .map(String::from)
    };
    from(v.get("format").and_then(|f| f.get("tags"))).or_else(|| {
        v.get("streams")?
            .as_array()?
            .iter()
            .find_map(|s| from(s.get("tags")))
    })
}

/// Space for a second full-size copy, plus room to breathe.
const HEADROOM: u64 = 64 * 1024 * 1024;
/// Remuxed duration may differ by a frame or two of rounding, never by more.
const DURATION_TOLERANCE: f64 = 5.0;

#[derive(Debug)]
pub enum WriteError {
    /// Its own case because the remux is atomic-by-copy: a 10 GB file on a
    /// volume with 4 GB free fails with nothing wrong with the container at
    /// all, and calling that "could not write tags" sends you hunting for
    /// corruption that is not there.
    NoSpace {
        need: u64,
        avail: u64,
    },
    /// The file is not the one the plan was made against. Its own case
    /// because the fix is specific -- re-read the file and look at the
    /// edit again -- and nothing on disk is wrong.
    Changed,
    Failed(anyhow::Error),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteError::NoSpace { need, avail } => write!(
                f,
                "not enough space: needs {} MB, {} MB free",
                need / 1_048_576,
                avail / 1_048_576
            ),
            WriteError::Changed => write!(
                f,
                "the file changed since it was opened; reopen it and review the edit"
            ),
            WriteError::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

fn config_path() -> PathBuf {
    asset_path("tagform.exiftool.cfg")
}

/// A file from `assets/`: installed beside the binary, or the repo copy as the
/// fallback for `cargo run`. The path is returned whether or not it exists,
/// so a caller with an embedded copy can decide what to do without one.
pub fn asset_path(name: &str) -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        for up in [1usize, 2, 3] {
            let mut p = exe.clone();
            for _ in 0..up {
                p.pop();
            }
            let c = p.join("assets").join(name);
            if c.exists() {
                return c;
            }
        }
    }
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/assets")).join(name)
}

/// How far a write has got, as a fraction of one file's work and a phrase to
/// put next to the bar.
///
/// Reported rather than estimated: a remux of a multi-gigabyte file is minutes
/// of silence otherwise, and the silence reads as a hang. The fractions are
/// weights over the stages of a write, not a clock -- the remux dominates, so
/// it gets most of the bar and is driven by ffmpeg's own `-progress` output.
#[derive(Debug, Clone, Copy)]
pub struct Step {
    pub label: &'static str,
    pub frac: f64,
}

/// The remux owns this much of the bar; the verifies and the swap share the
/// rest.
const REMUX_SHARE: f64 = 0.75;

type OnStep<'a> = &'a mut dyn FnMut(Step);

fn step(on: &mut dyn FnMut(Step), label: &'static str, frac: f64) {
    on(Step { label, frac });
}

/// Execute a plan against one file, reporting each stage to `on` as it starts.
///
/// `xmp_snapshot` is everything the file's XMP held when it was read. It is
/// what the two-pass writer puts back after a remux has destroyed it, so it
/// must come from the read, not from a re-probe of the remuxed file.
pub fn execute(
    plan: &FilePlan,
    xmp_snapshot: &BTreeMap<String, Value>,
    on: OnStep<'_>,
) -> Result<(), WriteError> {
    if plan.is_empty() {
        return Ok(());
    }
    // Every writer, including the one that edits in place: the plan and the
    // XMP snapshot both date from the probe, and either is wrong for a file
    // something else has written since.
    if let Some(source) = &plan.fingerprint {
        if let Some(reason) = source.read_only() {
            return Err(WriteError::Failed(anyhow!("read-only metadata: {reason}")));
        }
        if !source
            .is_current(&plan.path)
            .map_err(|e| WriteError::Failed(e.into()))?
        {
            return Err(WriteError::Changed);
        }
    }
    if let Some(reason) = &plan.refusal {
        return Err(WriteError::Failed(anyhow!("{reason}")));
    }
    match plan.writer {
        Writer::Exiftool => in_place(plan, on),
        Writer::Native => native_write(plan, on),
        Writer::Ffmpeg => remux(plan, None, on),
        Writer::TwoPass => remux(plan, Some(xmp_snapshot), on),
        Writer::Matroska => matroska(plan, on),
        Writer::Refused => Err(WriteError::Failed(anyhow!("no approved write route"))),
    }
}

// ---------------------------------------------------------------------------
// to matroska
// ---------------------------------------------------------------------------

/// What of a source's streams a Matroska file made from it will hold, and
/// what it will not (DESIGN §9.7).
pub struct Carried {
    pub kept: Vec<StreamShape>,
    /// One line each, for the person deciding whether the loss is acceptable.
    pub lost: Vec<String>,
}

pub fn carried(src: &Path) -> Carried {
    let (mut kept, mut lost) = (Vec::new(), Vec::new());
    for s in probe_streams(src) {
        let codec = s.codec.clone().unwrap_or_else(|| "no codec".into());
        match s.kind.as_str() {
            "audio" => kept.push(s),
            // Cover art is a video stream to ffprobe and an attachment to
            // Matroska; it is left behind rather than turned into a
            // one-frame video track.
            "video" if s.attached_pic => lost.push(format!("stream {}: cover art", s.index)),
            "video" => kept.push(s),
            // The chapter text track. The chapters themselves are carried,
            // as Matroska chapters.
            "data" if s.tag == "text" => {}
            "data" if s.tag == "tmcd" => lost.push(format!("stream {}: timecode track", s.index)),
            "data" => lost.push(format!("stream {}: timed metadata ({})", s.index, s.tag)),
            // mov_text cannot be copied into Matroska, only converted, and
            // this tool converts nothing.
            "subtitle" => lost.push(format!("stream {}: subtitles ({codec})", s.index)),
            other => lost.push(format!("stream {}: {other} ({codec})", s.index)),
        }
    }
    Carried { kept, lost }
}

/// Make `dest`, a Matroska file holding `src`'s video and audio and the
/// tags in `plan`, with its metadata at the front and room after it.
///
/// `src` is only read. `dest` must not exist, and appears only once it has
/// been verified against the source. ffmpeg moves the streams, with
/// `-c copy`; the tags are written by the Matroska backend, under its own
/// rules, and not by ffmpeg, which would bring the muxer's bookkeeping
/// along and put the title in both places.
pub fn to_matroska(
    src: &Path,
    dest: &Path,
    kept: &[StreamShape],
    atoms: &[(String, String)],
    xmp: &[(String, Vec<String>)],
    on: OnStep<'_>,
) -> Result<(), WriteError> {
    step(on, "preparing", 0.0);
    if dest.exists() {
        return Err(WriteError::Failed(anyhow!(
            "{} already exists",
            dest.display()
        )));
    }
    let dir = dest.parent().unwrap_or(Path::new("."));
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    // Two copies exist for a moment: what ffmpeg made, and the seated one.
    let need = 2 * size + HEADROOM;
    if let Some(avail) = atoms::free_bytes(dir) {
        if avail < need {
            return Err(WriteError::NoSpace { need, avail });
        }
    }

    let seated = fresh_temp(dest).map_err(WriteError::Failed)?;
    let muxed = seated.with_extension("mux.mkv");
    let _muxed = TempGuard(muxed.clone());
    let _seated = TempGuard(seated.clone());

    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"]
        .map(String::from)
        .to_vec();
    args.push(src.to_string_lossy().into_owned());
    for s in kept {
        args.push("-map".into());
        args.push(format!("0:{}", s.index));
    }
    // Global tags are left behind for the backend to write. What describes
    // a stream -- its language -- stays with the stream.
    args.extend(
        [
            "-c",
            "copy",
            "-map_metadata:g",
            "-1",
            "-map_chapters",
            "0",
            "-f",
            "matroska",
            "--",
        ]
        .map(String::from),
    );
    args.push(muxed.to_string_lossy().into_owned());
    let total = duration(src);
    run_ffmpeg(&args, |secs| {
        let f = match total {
            Some(d) if d > 0.0 => (secs / d).clamp(0.0, 1.0),
            _ => 0.0,
        };
        step(on, "copying the streams", f * 0.6);
    })
    .map_err(WriteError::Failed)?;

    step(on, "writing tags", 0.65);
    mkv::seat(&muxed, &seated, atoms, xmp).map_err(WriteError::Failed)?;

    step(on, "verifying", REMUX_SHARE);
    verify_duration(src, &seated).map_err(WriteError::Failed)?;
    verify_kept(kept, &seated).map_err(WriteError::Failed)?;
    verify_atoms(&seated, atoms).map_err(WriteError::Failed)?;
    if !xmp.is_empty() {
        verify_xmp(&seated, xmp).map_err(WriteError::Failed)?;
    }

    step(on, "finishing", 0.97);
    if let Some(t) = mtime(src) {
        restore_mtime(&seated, t);
    }
    // A hard link fails if `dest` has appeared since it was looked for,
    // where a rename would replace it.
    std::fs::hard_link(&seated, dest)
        .with_context(|| format!("creating {}", dest.display()))
        .map_err(WriteError::Failed)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// matroska
// ---------------------------------------------------------------------------

/// The same sequence as every other writer -- sibling temp, verify, rename
/// -- around a backend that shares nothing with them (DESIGN §9.6).
fn matroska(plan: &FilePlan, on: OnStep<'_>) -> Result<(), WriteError> {
    step(on, "preparing", 0.0);
    let path = &plan.path;
    let dir = path.parent().unwrap_or(Path::new("."));
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let need = size + HEADROOM;
    if let Some(avail) = atoms::free_bytes(dir) {
        if avail < need {
            return Err(WriteError::NoSpace { need, avail });
        }
    }

    let shapes = probe_streams(path);
    let tmp = fresh_temp(path).map_err(WriteError::Failed)?;
    let _guard = TempGuard(tmp.clone());

    step(on, "writing tags", 0.10);
    let done = mkv::write(path, &tmp, &plan.atoms, &plan.xmp, plan.faststart)
        .map_err(WriteError::Failed)?;
    if done.is_none() {
        return Ok(());
    }

    step(on, "verifying", REMUX_SHARE);
    verify_duration(path, &tmp).map_err(WriteError::Failed)?;
    verify_streams(&shapes, &tmp).map_err(WriteError::Failed)?;
    verify_atoms(&tmp, &plan.atoms).map_err(WriteError::Failed)?;
    if !plan.xmp.is_empty() {
        verify_xmp(&tmp, &plan.xmp).map_err(WriteError::Failed)?;
    }

    step(on, "replacing the original", 0.97);
    swap(&tmp, path).map_err(WriteError::Failed)?;
    std::mem::forget(_guard);
    Ok(())
}

// ---------------------------------------------------------------------------
// in place
// ---------------------------------------------------------------------------

fn in_place(plan: &FilePlan, on: OnStep<'_>) -> Result<(), WriteError> {
    step(on, "writing tags in place", 0.0);
    let mut args: Vec<String> = vec![
        "-config".into(),
        config_path().to_string_lossy().into_owned(),
        "-q".into(),
        "-overwrite_original_in_place".into(),
    ];
    for (key, value) in &plan.atoms {
        let name = exiftool_name(key).ok_or_else(|| {
            WriteError::Failed(anyhow!(
                "{key} cannot be written in place; this is a planning bug"
            ))
        })?;
        args.push(format!("-Keys:{name}={value}"));
    }
    args.extend(xmp_args(&plan.xmp));
    args.push("--".into());
    args.push(plan.path.to_string_lossy().into_owned());

    let before = mtime(&plan.path);
    run("exiftool", &args).map_err(WriteError::Failed)?;
    if let Some(t) = before {
        restore_mtime(&plan.path, t);
    }
    step(on, "verifying", 0.7);
    verify_atoms(&plan.path, &plan.atoms).map_err(WriteError::Failed)?;
    // The other writers verify their XMP; this one used to check only the
    // atoms, so an XMP edit exiftool silently declined was reported written.
    if !plan.xmp.is_empty() {
        verify_xmp(&plan.path, &plan.xmp).map_err(WriteError::Failed)?;
    }
    Ok(())
}

/// XMP list tags append on assignment, so a bare set would grow the list every
/// run. Clearing first and then using `=` (never `+=`) is the only correct
/// order -- `+=` is applied against the original list and survives the clear.
/// This is the trap `rename-footage` documents.
fn xmp_args(xmp: &[(String, Vec<String>)]) -> Vec<String> {
    let mut args = Vec::new();
    for (tag, values) in xmp {
        args.push(format!("-{tag}="));
        for v in values {
            if !v.is_empty() {
                args.push(format!("-{tag}={v}"));
            }
        }
    }
    args
}

// ---------------------------------------------------------------------------
// native container rewrite
// ---------------------------------------------------------------------------

/// Rebuild the container with the new tags, keeping every track and the XMP
/// (DESIGN §9.5). Structurally the same shape as the remux -- sibling temp,
/// verify, rename -- and deliberately so: the safety comes from that sequence,
/// not from the writer.
///
/// The XMP snapshot the two-pass path needs has no counterpart here. Nothing
/// destroyed the file's XMP, so only the tags the user actually edited are
/// written back.
fn native_write(plan: &FilePlan, on: OnStep<'_>) -> Result<(), WriteError> {
    step(on, "preparing", 0.0);
    let path = &plan.path;
    let dir = path.parent().unwrap_or(Path::new("."));
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let need = size + HEADROOM;
    if let Some(avail) = atoms::free_bytes(dir) {
        if avail < need {
            return Err(WriteError::NoSpace { need, avail });
        }
    }

    let survey = native::survey(path)
        .map_err(WriteError::Failed)?
        .ok_or_else(|| {
            WriteError::Failed(anyhow!(
                "this file's layout is not one the native writer handles; this is a planning bug"
            ))
        })?;

    let shapes = probe_streams(path);
    let tmp = fresh_temp(path).map_err(WriteError::Failed)?;
    let _guard = TempGuard(tmp.clone());

    // Junk keys are cleared here as they are on a remux: this writer does not
    // create them, but a file that has been through ffmpeg carries them
    // already (docs/CONTAINER.md §1.3).
    let mut writes = junk_clears();
    writes.extend(plan.atoms.iter().cloned());

    step(on, "rewriting the container", 0.10);
    native::rewrite(path, &tmp, &survey, &writes, plan.faststart).map_err(WriteError::Failed)?;

    step(on, "verifying", REMUX_SHARE);
    verify_duration(path, &tmp).map_err(WriteError::Failed)?;
    verify_streams(&shapes, &tmp).map_err(WriteError::Failed)?;
    verify_atoms(&tmp, &plan.atoms).map_err(WriteError::Failed)?;
    if plan.faststart {
        let l = atoms::layout(&tmp);
        if !l.is_faststart() {
            return Err(WriteError::Failed(anyhow!(
                "the rewrite did not come out faststart (got {l:?})"
            )));
        }
    }

    if !plan.xmp.is_empty() {
        step(on, "writing XMP", 0.90);
        let mut a: Vec<String> = vec![
            "-config".into(),
            config_path().to_string_lossy().into_owned(),
            "-q".into(),
            "-overwrite_original_in_place".into(),
        ];
        a.extend(xmp_args(&plan.xmp));
        a.push("--".into());
        a.push(tmp.to_string_lossy().into_owned());
        run("exiftool", &a).map_err(WriteError::Failed)?;
        verify_xmp(&tmp, &plan.xmp).map_err(WriteError::Failed)?;
    }

    step(on, "replacing the original", 0.97);
    swap(&tmp, path).map_err(WriteError::Failed)?;
    std::mem::forget(_guard);
    Ok(())
}

// ---------------------------------------------------------------------------
// remux
// ---------------------------------------------------------------------------

fn remux(
    plan: &FilePlan,
    restore: Option<&BTreeMap<String, Value>>,
    on: OnStep<'_>,
) -> Result<(), WriteError> {
    step(on, "preparing", 0.0);
    let path = &plan.path;
    let dir = path.parent().unwrap_or(Path::new("."));
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);

    // Checked before ffmpeg runs, so a space problem is reported as itself
    // rather than as a mysterious encoder failure ten seconds later.
    let need = size + HEADROOM;
    if let Some(avail) = atoms::free_bytes(dir) {
        if avail < need {
            return Err(WriteError::NoSpace { need, avail });
        }
    }

    let tmp = fresh_temp(path).map_err(WriteError::Failed)?;
    let _guard = TempGuard(tmp.clone());

    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-nostdin".into(),
        "-y".into(),
    ];
    args.push("-i".into());
    args.push(path.to_string_lossy().into_owned());
    // Map every stream by index except the ones ffmpeg rebuilds itself. A bare
    // `-map 0` copies the chapter track *and* re-emits it, so a file gained a
    // data stream on every write, and it fails outright on a timecode track.
    let shapes = probe_streams(path);
    for s in shapes.iter().filter(|s| !s.is_synthesised()) {
        args.push("-map".into());
        args.push(format!("0:{}", s.index));
    }
    args.extend(["-c", "copy", "-map_metadata", "0"].map(String::from));
    if let Some(tc) = timecode(path) {
        args.push("-timecode".into());
        args.push(tc);
    }
    let flags = if plan.faststart {
        "+faststart+use_metadata_tags"
    } else {
        "+use_metadata_tags"
    };
    args.push("-movflags".into());
    args.push(flags.into());
    for (k, v) in junk_clears().iter().chain(plan.atoms.iter()) {
        args.push("-metadata".into());
        args.push(format!("{k}={v}"));
    }
    args.push("-f".into());
    args.push(muxer_for(path).into());
    args.push("--".into());
    args.push(tmp.to_string_lossy().into_owned());

    // The one long step: report ffmpeg's own position rather than a spinner.
    let total = duration(path);
    run_ffmpeg(&args, |secs| {
        let f = match total {
            Some(d) if d > 0.0 => (secs / d).clamp(0.0, 1.0),
            _ => 0.0,
        };
        step(on, "remuxing", f * REMUX_SHARE);
    })
    .map_err(WriteError::Failed)?;

    // ffmpeg was told to forget `creation_time` (plan::junk_clears), which
    // zeroes the capture time in every header. Put the source's back before
    // the result is judged, so the original is only ever replaced by a file
    // that still knows when it was shot.
    if let Some(t) = atoms::times(path).filter(|t| t.creation != 0) {
        atoms::restore_times(&tmp, t).map_err(WriteError::Failed)?;
    }

    step(on, "verifying", REMUX_SHARE);
    verify_duration(path, &tmp).map_err(WriteError::Failed)?;
    verify_streams(&shapes, &tmp).map_err(WriteError::Failed)?;
    verify_atoms(&tmp, &plan.atoms).map_err(WriteError::Failed)?;
    if plan.faststart {
        let l = atoms::layout(&tmp);
        if !l.is_faststart() {
            return Err(WriteError::Failed(anyhow!(
                "remux did not come out faststart (got {l:?})"
            )));
        }
    }

    // The remux has destroyed whatever XMP the source carried; put it back
    // before the swap, so the original is only replaced by a file that is
    // strictly no poorer than it was.
    if let Some(snapshot) = restore {
        step(on, "restoring XMP", 0.90);
        let merged = merge_xmp(snapshot, &plan.xmp);
        if !merged.is_empty() {
            let mut a: Vec<String> = vec![
                "-config".into(),
                config_path().to_string_lossy().into_owned(),
                "-q".into(),
                "-overwrite_original_in_place".into(),
            ];
            a.extend(xmp_args(&merged));
            a.push("--".into());
            a.push(tmp.to_string_lossy().into_owned());
            run("exiftool", &a).map_err(WriteError::Failed)?;
            verify_xmp(&tmp, &merged).map_err(WriteError::Failed)?;
        }
    }

    step(on, "replacing the original", 0.97);
    swap(&tmp, path).map_err(WriteError::Failed)?;
    std::mem::forget(_guard);
    Ok(())
}

/// The muxer named outright, because letting ffmpeg infer one from the
/// extension is wrong for the whole `.m4*` family: those select `ipod`, whose
/// codec whitelist predates HEVC, so a perfectly ordinary HEVC `.m4v` fails
/// the remux with "could not find tag for codec hevc". They are mp4 files and
/// the mp4 muxer takes them. `.mov` keeps the mov muxer, which is a real
/// difference in what gets written, not a naming one (docs/CONTAINER.md §1.2).
pub(crate) fn muxer_for(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mov" | "qt" => "mov",
        _ => "mp4",
    }
}

/// Same directory, so the swap is a rename rather than a copy; same extension,
/// so the file the user gets back is named as it was. The muxer is chosen by
/// `muxer_for`, not by this name.
///
/// The decoration costs ~20 bytes, so a file already named near the limit
/// had a temp the filesystem refused ("File name too long") and could not be
/// written at all. The stem is cropped to make room instead: only the temp is
/// cropped, and the swap renames it back to the original's full name.
fn temp_beside(path: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new("."));
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mp4".into());
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tail = format!(".tagform.{}.{ext}", token());
    let room = NAME_MAX.saturating_sub(1 + tail.len());
    dir.join(format!(".{}{tail}", crop(&stem, room)))
}

/// A name no other process is about to pick. The PID alone was predictable
/// and repeated across a crash-and-rerun, so a stale temp from the last run
/// could be opened by this one and the tools then wrote into it.
fn token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    // FNV-1a over the three, so the name is short and carries no clock.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in [std::process::id() as u64, nanos, n] {
        h ^= b;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// A sibling temp path that does not exist. Every writer below opens it
/// itself -- ffmpeg, the native rewrite, fastmkv's `create_new` -- so the
/// name is checked rather than reserved, and the odds are what `token`
/// makes them.
fn fresh_temp(path: &Path) -> Result<PathBuf> {
    for _ in 0..8 {
        let tmp = temp_beside(path);
        if !tmp.exists() {
            return Ok(tmp);
        }
    }
    bail!("could not find a free temp name beside {}", path.display())
}

/// The longest prefix of `s` that fits in `max` bytes without splitting a
/// character.
fn crop(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The last step of every write path: the original is replaced only by a file
/// that has already been verified.
fn swap(tmp: &Path, path: &Path) -> Result<()> {
    if let Some(t) = mtime(path) {
        restore_mtime(tmp, t);
    }
    // The rename is atomic against a crash; the bytes behind it are not
    // until they are synced. A power cut between the two would leave the
    // original's name on a file whose tail was never written.
    std::fs::File::open(tmp)
        .and_then(|f| f.sync_all())
        .with_context(|| format!("syncing {}", tmp.display()))?;
    std::fs::rename(tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    // Then the directory entry. Best effort: not every filesystem lets a
    // directory be synced, and the data above is already safe.
    if let Some(dir) = path.parent() {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// The staged edits win over the snapshot; everything else is restored as it was.
fn merge_xmp(
    snapshot: &BTreeMap<String, Value>,
    changed: &[(String, Vec<String>)],
) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = snapshot
        .iter()
        .map(|(tag, v)| {
            let values = match v {
                Value::Text(s) => vec![s.clone()],
                Value::List(l) => l.clone(),
            };
            (tag.clone(), values)
        })
        .collect();
    for (tag, values) in changed {
        match out.iter_mut().find(|(t, _)| t == tag) {
            Some(slot) => slot.1 = values.clone(),
            None => out.push((tag.clone(), values.clone())),
        }
    }
    out.retain(|(_, v)| !v.is_empty());
    out
}

/// Removes the temp unless the caller forgets it, so an error path never
/// leaves a half-written sibling behind.
struct TempGuard(PathBuf);
impl Drop for TempGuard {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

// ---------------------------------------------------------------------------
// verification
// ---------------------------------------------------------------------------

/// Keep an independent check of written tags even when the application
/// can now read them without ffprobe.
fn verify_with_ffprobe(path: &Path, wanted: &[(String, String)]) -> Result<()> {
    let got = probe::probe_atoms(path).context("reading the result with ffprobe")?;
    for (key, value) in wanted {
        let actual = got.get(&key.to_ascii_lowercase()).map(|v| match v {
            Value::Text(s) => s.clone(),
            Value::List(l) => l.join(", "),
        });
        let agrees = match value.is_empty() {
            true => actual.as_deref().is_none_or(str::is_empty),
            false => actual.as_deref() == Some(value.as_str()),
        };
        if !agrees {
            bail!("ffprobe reads {key} as {actual:?}, not {value:?}");
        }
    }
    Ok(())
}

/// Read the result back and confirm it says what was asked for. This is what
/// catches a key the writer silently dropped, and it is what turns the mapping
/// table from an assumption into something checked on every single run.
fn verify_atoms(path: &Path, wanted: &[(String, String)]) -> Result<()> {
    let got = probe::probe(path).context("re-probing after write")?;
    if let Some(reason) = got.read_only() {
        bail!("incomplete metadata after write: {reason}");
    }
    for (key, value) in wanted {
        // ffprobe's names are lower-cased on read; a reverse-DNS key such as
        // `com.apple.quicktime.location.ISO6709` is written in its own case.
        let actual = got.atoms.get(&key.to_ascii_lowercase()).map(|v| match v {
            Value::Text(s) => s.clone(),
            Value::List(l) => l.join(", "),
        });
        if value.is_empty() {
            if actual.as_deref().is_some_and(|a| !a.is_empty()) {
                bail!(
                    "{key} should have been removed but still reads {:?}",
                    actual.unwrap()
                );
            }
        } else if actual.as_deref() != Some(value.as_str()) {
            bail!("{key} did not round-trip: wrote {value:?}, read back {actual:?}");
        }
    }
    verify_with_ffprobe(path, wanted)
}

fn verify_xmp(path: &Path, wanted: &[(String, Vec<String>)]) -> Result<()> {
    let got = probe::probe(path).context("re-probing XMP after write")?;
    for (tag, values) in wanted {
        let actual = got.xmp.get(tag);
        // Nothing wanted is a deletion, and it has landed when the tag is
        // gone -- the same reading `verify_atoms` gives an empty value.
        if values.iter().all(|v| v.is_empty()) {
            if actual.is_some_and(|a| !a.is_empty()) {
                bail!("XMP {tag} should have been removed but still reads {actual:?}");
            }
            continue;
        }
        let ok = match actual {
            Some(Value::List(l)) => l == values,
            Some(Value::Text(s)) => values.len() == 1 && &values[0] == s,
            None => false,
        };
        if !ok {
            bail!("XMP {tag} did not survive: wanted {values:?}, read back {actual:?}");
        }
    }
    Ok(())
}

/// The result must carry the same streams as the source. This is what catches
/// a track silently gained or dropped -- the duplicate-chapter-track bug lived
/// for several milestones precisely because nothing compared the two.
fn verify_streams(before: &[StreamShape], after: &Path) -> Result<()> {
    let got = probe_streams(after);
    let (a, b) = (tally(before), tally(&got));
    if a != b {
        bail!(
            "the remux did not reproduce this file's tracks\n{}",
            diff_lines(&a, &b).join("\n")
        );
    }
    Ok(())
}

/// `kind/tag` -> how many tracks carry it. Counted rather than listed, because
/// what a mismatch needs to say is *which* track went missing, not the whole
/// roster twice over.
/// Across containers a stream keeps its kind and its codec and nothing
/// else: the four-character tag an MP4 gives it has no Matroska meaning.
fn verify_kept(kept: &[StreamShape], after: &Path) -> Result<()> {
    let by_codec = |v: &[StreamShape]| {
        let mut m: BTreeMap<String, usize> = BTreeMap::new();
        for s in v {
            let codec = s.codec.as_deref().unwrap_or("none");
            *m.entry(format!("{}/{codec}", s.kind)).or_insert(0) += 1;
        }
        m
    };
    let (a, b) = (by_codec(kept), by_codec(&probe_streams(after)));
    if a != b {
        bail!(
            "the new file does not hold the streams it was given\n{}",
            diff_lines(&a, &b).join("\n")
        );
    }
    Ok(())
}

fn tally(v: &[StreamShape]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for s in v {
        *m.entry(format!("{}/{}", s.kind, s.tag)).or_insert(0) += 1;
    }
    m
}

/// One short line per track that differs, in the order a reader wants them:
/// what is gone, then what appeared in its place. A file with five tracks and
/// one problem should print one line about the problem, not two arrays of
/// five to be compared by eye.
fn diff_lines(before: &BTreeMap<String, usize>, after: &BTreeMap<String, usize>) -> Vec<String> {
    let count = |n: usize| {
        if n == 1 {
            String::new()
        } else {
            format!(" x{n}")
        }
    };
    let mut out = Vec::new();
    for (k, n) in before {
        let had = after.get(k).copied().unwrap_or(0);
        if *n > had {
            out.push(format!("lost:    {k}{}", count(n - had)));
        }
    }
    for (k, n) in after {
        let had = before.get(k).copied().unwrap_or(0);
        if *n > had {
            out.push(format!("gained:  {k}{}", count(n - had)));
        }
    }
    out
}

fn verify_duration(before: &Path, after: &Path) -> Result<()> {
    let (a, b) = (duration(before), duration(after));
    match (a, b) {
        (Some(a), Some(b)) if (a - b).abs() <= DURATION_TOLERANCE => Ok(()),
        (Some(a), Some(b)) => bail!("duration changed: {a:.2}s -> {b:.2}s"),
        _ => bail!("could not read duration back; refusing to replace the original"),
    }
}

fn duration(path: &Path) -> Option<f64> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
            "--",
        ])
        .arg(path)
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

fn mtime(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Best effort: a write that lands but leaves a fresh mtime is still a
/// good write, so this never fails the write. It used to shell out to
/// `touch -r path path`, which sets a file's mtime from itself and so did
/// nothing at all; every write bumped the mtime for as long as that stood.
fn restore_mtime(path: &Path, t: std::time::SystemTime) {
    let _ = std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(t));
}

/// Run ffmpeg with `-progress` on stdout, calling `tick` with the position in
/// seconds as it advances.
///
/// The output is parsed rather than the stderr banner because `-progress` is
/// the one machine-readable channel ffmpeg offers, and it is line-oriented
/// key=value. stderr is drained on its own thread: with a pipe attached and
/// nobody reading it, a chatty failure would fill the buffer and deadlock the
/// write.
fn run_ffmpeg(args: &[String], mut tick: impl FnMut(f64)) -> Result<()> {
    use std::io::{BufRead, BufReader};

    let mut child = Command::new("ffmpeg")
        .args(["-progress", "pipe:1", "-nostats"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running ffmpeg")?;

    let stderr = child.stderr.take();
    let drain = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut e) = stderr {
            use std::io::Read;
            e.read_to_string(&mut buf).ok();
        }
        buf
    });

    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            // `out_time_us` is microseconds of output written so far; ffmpeg
            // emits `N/A` before the first frame lands.
            if let Some(v) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = v.trim().parse::<i64>() {
                    tick(us as f64 / 1_000_000.0);
                }
            }
        }
    }

    let status = child.wait().context("waiting for ffmpeg")?;
    let err = drain.join().unwrap_or_default();
    if !status.success() {
        bail!(
            "ffmpeg failed: {}",
            err.trim().lines().next().unwrap_or("(no output)")
        );
    }
    Ok(())
}

fn run(program: &str, args: &[String]) -> Result<()> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {program}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!(
            "{program} failed: {}",
            err.trim().lines().next().unwrap_or("(no output)")
        );
    }
    // exiftool reports refusals on stdout with a zero exit status, so a
    // successful exit is not by itself proof that anything was written.
    let sout = String::from_utf8_lossy(&out.stdout);
    if sout.contains("Sorry,") || sout.contains("Nothing to do") {
        bail!(
            "{program}: {}",
            sout.trim().lines().next().unwrap_or("refused")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_for_a_name_at_the_limit_still_fits() {
        // 249 characters, 259 bytes: the stars are three bytes each.
        let name = format!("{} ★★★★★.mp4", "x".repeat(238));
        let tmp = temp_beside(&Path::new("/v").join(&name));
        let n = tmp.file_name().unwrap().to_str().unwrap();
        assert!(n.len() <= NAME_MAX, "{} bytes", n.len());
        assert!(n.starts_with(".xxxx") && n.ends_with(".mp4"));
    }

    #[test]
    fn short_names_are_not_cropped() {
        let tmp = temp_beside(Path::new("/v/clip ★.mov"));
        let n = tmp.file_name().unwrap().to_str().unwrap();
        assert!(
            n.starts_with(".clip ★.tagform.") && n.ends_with(".mov"),
            "{n}"
        );
    }

    #[test]
    fn two_temps_for_one_file_differ() {
        let a = temp_beside(Path::new("/v/clip.mov"));
        let b = temp_beside(Path::new("/v/clip.mov"));
        assert_ne!(a, b);
    }

    #[test]
    fn crop_never_splits_a_character() {
        assert_eq!(crop("ab★", 4), "ab");
        assert_eq!(crop("ab★", 5), "ab★");
        assert_eq!(crop("ab", 9), "ab");
    }
}
