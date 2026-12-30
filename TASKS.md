# Tagform tasks

## Frontload metadata migration

Follow the [migration plan](https://github.com/monomadic/frontload/blob/main/TAGFORM-MIGRATION.md)
and [Frontload checklist](https://github.com/monomadic/frontload/blob/main/TASKS.md#tagform-metadata-migration).
The [M10–M15 roadmap](https://github.com/monomadic/frontload/blob/main/TAGFORM-MIGRATION.md#roadmap-for-m10-through-m15)
lists priorities and acceptance checks. M12–M14 are planned. M15 shipped
independently with the [tested revision pair](https://github.com/monomadic/frontload/blob/main/TAGFORM-MIGRATION.md#m15-results).

- [x] **M1.** [Baseline and replay](tests/metadata/README.md) with Frontload `71c82a6`. Capture all 25 schema entries, single and mixed JSON, clone dry
  runs, conversion refusals and offscreen form and plan screenshots. Include
  conflicting MKV and XMP titles on generated files.
- [x] **M2.** Bind labels, controls and profile visibility to shared field IDs.
  Replace local field mappings and pure value rules. Compare schema, lookup,
  disputes and conflict results using the current readers. Frontload
  `6c93340` matched the [M1 contract](tests/metadata/README.md).
- [x] **M3.** Use Frontload `6d5282b` snapshots for `FileTags`. The ExifTool
  provider, five reader comparisons and [M1 replay](tests/metadata/README.md)
  cover custom rows, disagreements and read-only recovery of partial MKV tags.
- [x] **M3.** Expose Frontload's byte comparison as `tagform diff SOURCE COPY`.
  Frontload `87ae9ff` detects the missing file and track tags after a field
  clone and flags the damaged source as incomplete.
- [x] **M4.** Use Frontload `67787f1` for Matroska confirmation and clone dry
  runs. Compare both padding choices with the original writer. Guard pending
  journals, incomplete transfers and edits with no MKV mapping.
- [x] **M4.** Frontload `17a4429` selects the MP4/MOV route. Checked both
  `F` states, XMP and ISO 6709 edits, ambiguous targets and the existing
  compatibility writers on [generated fixtures](tests/metadata/README.md).
- [x] **M5.** Frontload `7c48ae3` stages MKV, native movie and remux writes
  through final XMP and packet verification. The single ExifTool command
  stays in place. [Replay](tests/metadata/README.md) covers the queue,
  stale-file failure, rename-after-success and raw Matroska restoration.
- [x] **M6.** Use Frontload `6f67148` for clone selection, target comparison
  and Matroska metadata conversion. [Replay](tests/metadata/README.md)
  checks mixed batches, repeat writes, dry runs, exit codes, chapters,
  destination protection and explicit `--lossy` consent.
- [x] **M7.** Retired duplicate readers, placement logic and the native
  writer after comparison. The locked build and Rust tests pass without
  sibling checkouts. CI uses Frontload `6f67148` through Cargo. The
  [replay](tests/metadata/README.md) matched all ten offscreen captures.
  [Install instructions](README.md#install) cover the runtime assets.
- [x] **M8.** Use Frontload `05789bc` to read supported movie XMP and edit
  packets on private stages. Check native reads without tools, compare with
  ExifTool, and verify byte preservation after a remux.
- [x] **M9.** Frontload `a41ba6f` verifies mixed atom and XMP edits
  before journaled publication through the original inode. Test hard links,
  xattrs, mtime, interrupted resizes and custom XMP on a private stage.
  `tagform recover FILE` explicitly resolves pending movie edits.
- [x] **M10.** Frontload `43914a8` handles MP4/MOV layout and restores
  header times on staged remuxes. Removed the local atom parser. Checked
  both faststart settings, repeated remuxes and rejection of a changed
  track date before publication. [Results](https://github.com/monomadic/frontload/blob/main/TAGFORM-MIGRATION.md#m10-results).
- [x] **M11.** Frontload `dc9ac4b` supplies one write plan for preview,
  queued edits and verification. Checked ambiguous keys, rewrite cleanup,
  explicit clears and retained XMP properties.
  [Results](https://github.com/monomadic/frontload/blob/main/TAGFORM-MIGRATION.md#m11-results).
- [ ] **M12.** Replace ffprobe calls in [probe.rs](src/tags/probe.rs) and
  [write.rs](src/tags/write.rs) with native metadata, stream, duration and
  timecode reads. Compare reports and verification with ffprobe absent.
- [ ] **M13.** Switch supported remuxes and [Matroska conversions](src/convert.rs)
  to Frontload. Preserve dry runs, loss reporting, explicit `--lossy`
  consent and destination protection. Document any remaining FFmpeg routes.
- [ ] **M14.** Use Frontload for custom XMP reads and writes. Verify custom
  properties survive mixed edits and remuxes without ExifTool, then retire
  the runtime dependency and configuration asset. Keep integration checks.
- [x] **M15.** Route `tagform restore` through Frontload `e5b0610` for MP4,
  MOV and Matroska. [Tool-free CLI tests](tests/movie_restore.rs) cover
  selected tables, QuickTime text, whole XMP packets, repeat restores,
  remaining differences and refusals that leave the copy untouched.

## Write-path safety audit

Derived from `AUDIT_HANDOFF.md` (2026-09-03), re-checked against the tree on
2026-09-25. Every code-level finding in the audit still reproduces; the write
path (`src/tags/write.rs`, `native.rs`, `probe.rs`, `plan.rs`) has had only
feature work since. The `clone` subcommand (2026-09-19) is a second, headless
entry into that path with no confirmation dialog, which raises the cost of
every fail-open below.

Items are in execution order. 1–6 together are roughly a day and close every
genuine fail-open. Tick a box, cite the commit.

### Do

- [x] **1. Fail closed in `probe_xmp`.** `src/tags/probe.rs` returns an empty
  map whenever exiftool prints nothing, without checking the exit status. A
  failing exiftool (missing config, unreadable file, wrong binary) reads as
  "no XMP" and the planner may pick the remux that destroys XMP — invariant 2
  in spirit. Accept only the known no-XMP outcome; surface everything else.
  Fixture: point at a broken exiftool path and assert an error, not an empty
  map. Ten lines. Do this first.

- [x] **2. Fix `restore_mtime`, verify XMP on the in-place path.**
  `restore_mtime` in `write.rs` runs `touch -r path path` and discards the
  captured time, so every write bumps mtime. Use the `filetime` crate.
  `in_place` calls only `verify_atoms`; add `verify_xmp` when `plan.xmp` is
  non-empty. Fixtures: mtime survives a native write; an XMP-only in-place
  write is verified.

- [x] **3. Fingerprint files at probe time.** The form now stays open after a
  write and `rename-video`, yt-dlp, `clone` and the user's shell can all touch
  a file between probe and write. A stale XMP snapshot in the two-pass path can
  overwrite newer XMP. Record `(dev, ino, size, mtime)` on `FileTags`, check
  in every writer entry point, refuse with "file changed since it was opened;
  re-probe". Fixture: probe, alter externally, execute the old plan, assert
  refusal and an untouched file. No content hashing — overkill here.

- [x] **4. Narrow `native::fold` to refuse conflicting keys.** `fold` merges
  every mdta `meta` box into the first by name and drops the rest. Keep that
  for the measured exiftool split-key debris (docs/CONTAINER.md §8). Decline
  native writing when the same key carries *different payloads* across boxes,
  and let the planner fall back. While there, make `Entry` retain the `keys`
  namespace and refuse non-`mdta` or duplicate entries rather than
  normalising them (audit item 5, folded in). Fixture: synthetic two-box
  file with conflicting values declines and is untouched; the debris fixture
  still repairs.

- [x] **5. Plan-time Actors/Artist conflict error.** Both fields write the
  `artist` key (`schema.rs`). A staged Actors and a staged Artist with
  different values currently fail late in verification after a writer has
  run. Detect by destination key in `plan.rs` before the confirmation dialog
  and show a direct error. Product rule is settled — DESIGN §17.4 rejected
  auto-mirroring; the fields stay independent.

- [x] **6. Unpredictable temp name, fsync before rename.** `temp_beside` uses
  the PID; use a random suffix and create with `create_new`. `sync_all` the
  verified temp, then fsync the directory, before `rename`. Closes the last
  gap in invariant 3 for the native and ffmpeg paths.

- [x] **7. Clippy, fmt, CI.** `cargo clippy --all-targets -- -D warnings`
  reported 5 errors at audit time and 14 today; `cargo fmt --check` fails.
  Fix, then add a workflow running `fmt --check`, clippy and `cargo test`
  with ffmpeg and exiftool installed (the fixture suite needs both). This
  item is cheap and stops the count compounding.

- [x] **8. Document in-place recovery.** M9 superseded the ExifTool
  copy-back risk with verified journaled publication. See DESIGN §9.3.3.

### Deliberately not doing

Recorded so the next audit does not re-raise them.

- **Audit item 3 beyond mtime and mode bits.** ACL, xattr, quarantine and
  creation-time restoration for the native/ffmpeg paths is second-tier.
  Revisit only if the native writer cannot later be made in-place itself.
- **Audit item 6, before/after manifests.** The native writer copies untouched
  boxes byte-for-byte. Defer until a real regression motivates it.
- **Audit item 11, real-media matrix in CI.** `mebx`, `gpmd` and >4 GiB cases
  stay in the documented local harness (`tests/write-paths.sh`), which needs
  real media and must not run unasked.
- **Replacing ffmpeg/exiftool with FFI.** Agreed with the audit's non-goal.
