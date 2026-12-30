# Metadata migration baseline

These are captured CLI results from Tagform `9f32f9c` with fastmkv `8998661`.
The replay copies [stored inputs](../fixtures/README.md) to a fresh
directory. See the [M1 findings](https://github.com/monomadic/frontload/blob/main/TAGFORM-MIGRATION.md#m1-results)
for the tag conflicts, salvage case and tool versions.

Run from the Tagform checkout with FFmpeg, ffprobe and ExifTool on PATH.
Use `--binary PATH` for another build. Optional `--frontload DIR` runs
[Frontload's fixture test](https://github.com/monomadic/frontload/blob/6f67148/crates/frontload/tests/tagform.rs)
to regenerate the M1 inputs for this run only. The transfer and queue
inputs still come from this checkout.

```sh
cargo build --locked
python3 tests/metadata/check.py
```

For an offscreen replay, install pyte in a disposable environment and have
`rsvg-convert` on PATH. Supply a **new** directory. The working copies,
terminal grids, SVGs, PNGs and actual JSON remain there for inspection.

```sh
run=$(mktemp -d)
uv run --with pyte python tests/metadata/check.py --capture "$run/results"
```

The check compares the entire 25-field schema, single and mixed JSON reports,
clone dry runs and conversion refusal. It checks the media bytes after the
read-only operations. The damaged MKV must show a read-only warning and
refuse both a clone and a dry run targeting it. Only a disposable copy
receives the successful clone. Even when
a repeat reports a match, the original track duration tag is missing.

The M1 offscreen replay showed the XMP title, four stars, five quality ticks
and Lisbon in the single form. The mixed selection showed different values.
Merging Tags previewed `sea, surf, sand` across both files, in place for MP4
and via the Matroska writer for MKV. Terminal icons depend on installed fonts.
Keep the JSON fixtures independent of the implementation under test. Review
and explain any changes before replacing them.

The original M3 reader comparisons passed before M7 removed the duplicate
readers. Run `cargo test --locked --features integration snapshots_preserve_movie_and_matroska_inputs`
for independent ffprobe checks of mdta, iTunes MP4, MOV and a header date,
plus explicit assertions on XMP lists, title conflicts and Matroska aliases.
The replay checks the resolved reports. Inspect `partial.png` for the
read-only warning.

The M4 replay also checks both Matroska padding preferences. On the salvaged
target, padding requires a copy while `--no-faststart` fits the same tags
in place. Temporary pending journals on each container must survive a
refused dry run byte for byte.

The movie preview test checks 32 recorded choices across four files, four edits
and both faststart settings. The replay also creates a movie with two
`quality` keys on a disposable copy. It must open read only and refuse
edits. Inspect `ambiguous.png` and `plan-off.png` alongside the M1 captures.

The M5 replay uses the intact pre-damage `complete.mkv` as an independent
reference. After the field clone, restoring just the file group must leave the
track duration absent. Restoring the remainder must still warn about the
damaged input. The complete reference must then match byte for byte and a
repeat must retain the inode. With `--capture`, inspect `queued.png` for both
filenames with the merged tags and `stale.png` for a single failed job after
one input changed at confirmation. All writes use temporary generated media.

The fixture suite also exercises XMP failure, packet and opaque-record
corruption, artwork loss, stale publication, mode and modification time.
It checks the in-place inode and extended attributes on macOS. The synthetic
MOV uses an opaque timed track with a `mebx` sample entry and a vendor UUID.
The low-space test injects the available capacity at the preflight check.

The M6 replay copies a separate MP4, MOV and MKV batch under
`transfers/`. It checks selective and complete clones, an existing XMP cast,
target-only values, custom atoms and XMP, device exclusions and unchanged
inodes on repeat. A private `df` stub simulates a full volume only for the
tested child processes. Clone and convert must return 3 for space alone.
A missing target in the same clone batch changes the result to 1.

The MOV conversion fixture includes chapters, subtitles, timecode and
unmapped metadata. The loss report must match the preview, and ffprobe
independently checks the resulting streams, chapter times, names and tags.
The offscreen replay adds `cloned.png` and `converted.png`. Inspect the
cast and separate Artist across three targets, then the authored title and
Lisbon location on the converted MKV.
