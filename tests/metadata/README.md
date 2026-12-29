# Metadata migration baseline

These are captured CLI results from Tagform `9f32f9c` with fastmkv `8998661`.
[Frontload's fixture test](https://github.com/monomadic/frontload/blob/71c82a6/crates/frontload/tests/tagform.rs)
makes the four inputs in a fresh temporary directory. See the
[M1 findings](https://github.com/monomadic/frontload/blob/main/TAGFORM-MIGRATION.md#m1-results)
for the tag conflicts, salvage case and tool versions.

Run from Tagform with Frontload beside it, FFmpeg, ffprobe and ExifTool on PATH.
Use `--frontload DIR` for another checkout or `--binary PATH` for another build.

```sh
cargo build --locked
python3 tests/metadata/check.py
```

For an offscreen replay, install pyte in a disposable environment and have
`rsvg-convert` on PATH. Supply a **new** directory. The generated files,
terminal grids, SVGs, PNGs and actual JSON remain there for inspection.

```sh
run=$(mktemp -d)
uv run --with pyte python tests/metadata/check.py --capture "$run/results"
```

The check compares the entire 25-field schema, single and mixed JSON reports,
clone dry runs and conversion refusal. It checks the media bytes after the
read-only operations. Only a disposable copy receives the clone. Even when
a repeat reports a match, the original track duration tag is missing.

The M1 offscreen replay showed the XMP title, four stars, five quality ticks
and Lisbon in the single form. The mixed selection showed different values.
Merging Tags previewed `sea, surf, sand` across both files, in place for MP4
and via the Matroska writer for MKV. Terminal icons depend on installed fonts.
Keep the JSON fixtures independent of the implementation under test. Review
and explain any changes before replacing them.
