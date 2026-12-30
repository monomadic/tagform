# Synthetic test media

The tests copy these files to temporary directories before editing them.
No test downloads media or invokes a fixture generator by default.

* `media/` supplies the Rust write, rename and sibling-loading tests.
  It includes two kinds of fragmented MP4, HEVC, a timecode track, iTunes
  artwork, conflicting XMP, a live Matroska stream and an MKVToolNix file.
  The portrait sample uses a static frame to keep 70 seconds small.
* `replay/m1/` holds Frontload's title and salvage examples, including the
  undamaged reference. Keep the complete, damaged and salvaged files from
  the same run. The remaining `replay/` files cover transfers and UI checks.

Plain `cargo test` checks native reads, placement previews and refusals
without invoking any external program. `cargo test --features integration`
also exercises Tagform's real FFmpeg remux and conversion paths,
ExifTool property reads and writes, and ffprobe verification. MKVToolNix
adds optional interoperability checks. The stored `merged.mkv` exercises
that layout even on machines without MKVToolNix.

## Regeneration

Run this only to change inputs. The initial set used FFmpeg 9.0.2
(with libx264, libx265 and AAC), ExifTool 13.55, mkvmerge 102.0 and the
Frontload checkout at Tagform's Cargo pin. From the Tagform root, choose a
new output directory. Cargo needs to be able to build the Frontload test.

```sh
out=$(mktemp -d)
python3 tests/fixtures/generate.py "$out/fixtures" --frontload ../frontload
```

The script uses synthetic sources and refuses an existing output directory.
Container identifiers, timestamps and encoder versions can vary. Review and
copy only the intended samples into the matching directories here, then run
`cargo test --locked --features integration` and the [CLI replay](../metadata/README.md). Review
any changed expectations separately. The generator never updates expected
JSON or screenshots.
