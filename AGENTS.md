# AGENTS.md

Guidance for coding agents working on `tagform`. `CLAUDE.md` is a symlink to
this file.

`tagform` is a Rust TUI for MP4/MOV and Matroska. Cargo fetches the pinned
Frontload revision, including both container writers. The storage profile
lives in `frontload::metadata::tagform`. Tagform supplies the form, CLI,
ExifTool and FFmpeg commands. Only optional fixture regeneration
needs a separate Frontload checkout (see `tests/fixtures/README.md`).

## Read this before reading anything else

The docs in this repo are large and mostly *reference*. Reading them end to end
is the main way to waste a context window here. Budget them like this:

| File | | How to use it |
|---|---|---|
| `README.md` | ~300 lines | **Read in full, once.** Tour, keymap, and the three container facts the design rests on. Skip the screenshots. |
| `DESIGN.md` | ~1500 lines | **Never read whole.** One section at a time — see below. |
| `CHANGELOG.md` | short | User-facing changes. **Update it** with any change a user could notice — see Changelog below. |
| `docs/CONTAINER.md` | ~250 lines | Read §1 only, and only when touching the write path. Measured ffmpeg/exiftool behaviour. |

Pull one section without reading the file, by its heading — no line numbers,
nothing to keep in sync:

```bash
awk '/^## 9\./{f=1} f&&/^## 10\./{exit} f' DESIGN.md
```

For the last section, or when you would rather not name the next number:
`awk '/^## 17\./{f=1;print;next} f&&/^## /{exit} f'`. Sub-sections work the
same way with `^#+ 9\.2\.1`. (`^## 1\.` does not match `## 10.` — the escaped
dot is what keeps that honest.)

| § | |
|---|---|
| 1 | what this is, and the non-goals |
| 2 | **the container problem** — mdta vs ilst vs udta vs XMP, measured |
| 3 | the field schema — `FIELDS`, the footage profile, junk keys |
| 4 | reading and writing keys; multi-file aggregation |
| 5 | the controls, one subsection each |
| 6 | why ratatui and a hand-written control layer |
| 7 | layout · 8 thumbnails |
| 9 | **the write path** — plan, backend choice, the remux, filename sync |
| 10 | CLI · 11 keys · 12 config · 13 crate layout |
| 14 | testing · 15 integration |
| 16 | **milestones and current direction** |
| 17 | open questions |

**DESIGN.md marks what is real.** It is a design document written ahead of the
code, so it carries two markers: **`⟨designed⟩`** means not built — intent, not
behaviour — and **`⟨built, differs⟩`** means built, but not the way that
section first described it, with a note on how. Unmarked text describes the
code. Do not implement against a `⟨designed⟩` block without checking whether
the reason it is unbuilt is written next to it; several are deliberate
rejections rather than a backlog. §16 has the current direction.

Use the map below instead of searching the tree.

## Where things are

```
src/main.rs         CLI, --print-json / --print-schema, exit codes
src/diff.rs         raw metadata comparison and Matroska group restoration
src/clone.rs        `tagform clone SRC DST...`: headless, stages the source's
                    values on each target and runs the ordinary plan/write
src/convert.rs      `tagform convert FILE...`: headless, an MP4 or MOV as a
                    Matroska file; refuses what it cannot carry
src/config.rs       the yt-dlp --alias parse (Category/Variant sets)
src/fetch.rs        `i u`: yt-dlp -J on the URL field → field values (no download)
src/geocode.rs      MapKit place lookup via assets/geocode.swift: committing
                    the Place row (or `i l`) fills Location/State/Country/
                    Coordinates from the hit
src/thumb.rs        thumbnail extraction, cache, ratatui-image
src/model/
  schema.rs         FIELDS pairs Frontload storage definitions with controls.
                    `--print-schema` emits it as JSON; no document copies it.
  value.rs          Value, Agg (the Same/Mixed aggregation across files)
src/tags/
  probe.rs          Frontload snapshot and ffprobe/ExifTool providers → FileTags
  atoms.rs          atom-chain parse, faststart/Layout detection
  plan.rs           what to write and which backend writes it.
  mkv.rs            EBML detection and Matroska placement messages
  test_media.rs     shared disposable copies and native fixture tests (§14)
  fixtures.rs       integration tests using real external media tools (§14)
  write.rs          executes a plan. The remux, the verify, the rename.
src/ui/
  app.rs            event loop, modal state, focus ring, undo/redo, the
                    write queue. Children in app/: `import.rs` (the `i` band:
                    URL fetch, filename parse, place lookup, the seed on open)
                    and `open.rs` (the `o` menu). Both reach App's private
                    state; their tests still live in app.rs.
  edit.rs           per-control edit behaviour
  render.rs         painting
  theme.rs          four schemes + the WCAG contrast test
```

Field behaviour is nearly always a `schema.rs` question first. A field is one
label and one control, but fans out to *many* container keys — the URL field
writes five. That fan-out is the reason the tool exists.

## Commands

```bash
cargo test                        # tests with no external tools
cargo test --features integration # include tests requiring real media tools
cargo run -- FILE...            # the form
cargo run -- --print-json FILE... # model as JSON — the fastest way to inspect a real file
cargo run -- --print-schema       # the field schema as JSON — what we write vs what we read
cargo build --release
```

Both suites work on temporary copies under the system temp directory.
Inputs live in `tests/fixtures/media/`. Only the integration suite needs
`ffmpeg`, `ffprobe` and `exiftool` on PATH. MKVToolNix enables extra checks.

CI (`.github/workflows/ci.yml`) runs `cargo fmt --check`, strict all-feature
Clippy and the default suite on every push and PR. Pull requests and tags
also run the integration suite. Keep both suites green locally before
pushing. `tests/` holds two shell
scripts that mutate real files — `container-experiment.sh` regenerates
`docs/CONTAINER.md`'s numbers, `write-paths.sh` exercises the write path.
**Do not run them without asking**; they need real media and rewrite it.

`--print-json` is the cheap oracle. Prefer it over launching the TUI, which you
cannot drive from a non-interactive shell anyway.

## Invariants — do not rediscover these by breaking them

These were established by measurement (`docs/CONTAINER.md`) and cost real
debugging. Changing code that violates one is a regression, not a refactor.

1. **This library is `mdta`, not iTunes.** Tags live in `moov/udta/meta` under
   the `mdta` handler. The default ffmpeg path writes `ilst` atoms and silently
   drops 9 of 20 keys. The two layouts are mutually exclusive.
2. **An ffmpeg remux destroys XMP, silently, with no flag to prevent it.** The
   writer therefore picks its backend from *file contents*, not user
   preference — never from a flag. (DESIGN's `--writer ffmpeg` / `--force`
   escape hatch is designed but not implemented; `main.rs` accepts only
   `--print-json`, `--print-schema`, `--theme`, `--no-thumbnail`, `--help`,
   and `diff`, `restore`, `clone` and `convert`, which have no backend flag
   either.)
3. **The original is never modified until a verified replacement exists.**
   `write.rs` remuxes to a sibling temp, proves duration, tags and layout, and
   only then renames over the original. Any failure leaves the original
   untouched. The one exception is the exiftool in-place path, chosen
   precisely because it keeps the inode and xattrs a rename would lose; its
   accepted exposure is written down in DESIGN §9.3.3. Do not add another.
4. **Unrecognised keys are never dropped.** Keys no field claims are carried in
   `Report::custom` and preserved through a write.
5. **Read is deliberately wider than write.** A URL may arrive as `comment`,
   `purl`, `source_url`, `webpage_url` or `original_url`; write emits only the
   canonical set. That asymmetry is what makes `tagform` idempotent — keep it.
6. **`assets/tagform.exiftool.cfg` is a required runtime asset.** Without it
   exiftool refuses to write the custom `Keys:` tags. A key missing from
   `EXIFTOOL_KEY_NAMES` in `plan.rs` cannot be updated in place and forces a
   container rewrite.
7. **Colours are guarded by a test.** `theme.rs` fails below 3:1 WCAG contrast
   and requires custom-key labels to differ in *hue*, not brightness. Both
   guards exist because both mistakes were already made.
8. **A Matroska file is never given to an MP4 writer.** It is recognised by
   its EBML magic and goes to `Writer::Matroska`. Its title is `Info\Title`
   and nothing else; its key spellings are collapsed to one on write. Both
   rules were measured against four readers (DESIGN §9.6) — do not "restore"
   a `TITLE` tag.

## Conventions

- Module-level `//!` docs carry the *why* and cite the DESIGN section. Match
  that when adding a module; comments here explain decisions, not mechanics.
  `tests/citations.rs` fails if a `§N` citation does not resolve to a heading,
  so renumbering a section is a safe mechanical edit — `cargo test` tells you
  what you broke.
- Everything outside `ui/` is testable without a terminal. Keep that split —
  it is the reason the test suite exists at all.
- `anyhow` throughout; errors print as `tagform: {e:#}` and exit 2.
- External tools are invoked via `std::process::Command` with `--` before
  paths. No shell interpolation anywhere.

## Changelog

`CHANGELOG.md` records what changed for someone *using* the tool. Update it in
the same commit as the change, under `## [Unreleased]`, newest entry first
within its group (`Added`, `Changed`, `Fixed`, `Removed`).

- **Log it** if a user could notice: a new field, key, subcommand or flag; a
  changed keybinding or layout; a container or format newly read or written; a
  fix to something that wrote or showed the wrong thing.
- **Don't log** refactors, tests, doc edits, dependency bumps, or a fix to
  something that never shipped in a commit of its own.
- One line per entry, written as what the user can now do, not what the code
  does — "`⌘U` loads every video beside the current file", not "add
  `load_siblings` to `app.rs`". No commit hashes.
- A change that alters what gets written to a file says so plainly; that is
  the entry someone will come looking for.
- On a release, rename `[Unreleased]` to `[x.y.z] - YYYY-MM-DD` and open a
  fresh `[Unreleased]` above it.

## Working economically here

- **Don't re-derive container behaviour.** If a question is "what does ffmpeg
  actually do to X", it is answered in `docs/CONTAINER.md`. Ask the doc, not a
  test file.
- **Don't grep the repo for a field.** `FIELDS` in `schema.rs` is the index, and
  `--print-schema | jq` answers questions about it without opening the file.
- **Don't read `DESIGN.md` to learn the current state** — it describes the
  intended design across all 8 milestones; the README's Status section says
  where the code actually is (milestone 5 of 8: multi-file).
- **Don't spawn a subagent to explore this tree.** It is 16 files and mapped
  above; the round trip costs more than reading the file you need.
- Prefer `--print-json` over reasoning about what a file contains.
