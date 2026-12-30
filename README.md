<h1 align="center">tagform</h1>

<p align="center">
  A form-based metadata tagger for MP4, MOV and Matroska, in the terminal.<br>
  Labelled fields, typed editors, star ratings and tag chips — not a list of key/value strings.
</p>

<p align="center">
  <a href="https://www.rust-lang.org"><img alt="Rust" src="https://img.shields.io/badge/rust-2021-orange?logo=rust"></a>
  <img alt="MIT" src="https://img.shields.io/badge/license-MIT-blue">
  <img alt="Platform" src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey">
  <img alt="Status" src="https://img.shields.io/badge/status-milestone%206%20of%208-yellowgreen">
</p>

<p align="center">
  <img src="docs/screenshots/form.png" alt="tagform editing a single file" width="860">
</p>

`tagform` opens one file or a whole batch, shows every tag as a proper form
control, and writes the result back **without destroying anything it did not
touch**. It reads atoms and XMP together, picks a safe write backend from the
file's own contents, and never replaces an original until the new file has
been read back and verified. `.mkv` files go through a backend of their own.

## Why

Tagging video is harder than tagging music, and most tools quietly get it
wrong:

- **ffmpeg's default path drops half your keys.** It writes iTunes `ilst`
  atoms, which have no slot for `actors`, `channel`, `rating` or the source
  URL. `tagform` writes `mdta` keys, which hold anything.
- **An ffmpeg remux destroys XMP.** Silently, with no flag to stop it. If a
  camera or `exiftool` put people, places and ratings in XMP, a remux throws
  them away. `tagform` detects XMP and chooses a writer that keeps it.
- **iPhone clips carry timed-metadata tracks** for orientation and Live
  Photos. A remux cannot carry them. `tagform`'s native container rewrite can.
- **An `.mkv` is not an MP4 with another name.** Its tags are named elements,
  its title is not a tag at all, and readers disagree about duplicates.
  `tagform` edits them through Frontload's Matroska writer, which
  preserves the media packets when moving tags.
- **Batch tagging is what you actually do.** Open twenty clips from one show
  and `tagform` behaves like an mp3 tagger: agreed values show once, differing
  values say so, and one key fills, merges or overwrites a field across the lot.

## Install

You need `ffmpeg`, `ffprobe` and `exiftool` on your `PATH`, and a Rust
toolchain. The [M10–M15 roadmap](https://github.com/monomadic/frontload/blob/main/TAGFORM-MIGRATION.md#roadmap-for-m10-through-m15)
tracks which metadata operations still need external tools and which
already run natively.

Cargo fetches the pinned [Frontload](https://github.com/monomadic/frontload)
revision, including its MP4 and Matroska writers. A single checkout suffices.

```bash
git clone https://github.com/monomadic/tagform
cd tagform
cargo build --release --locked
mkdir -p ~/.local/bin/assets
cp target/release/tagform ~/.local/bin/
cp assets/tagform.exiftool.cfg ~/.local/bin/assets/
```

Keep **`assets/tagform.exiftool.cfg`** under the directory containing the
installed binary for compatibility with custom ExifTool writes. A build
run from the checkout can use the source copy. Cargo alone installs only
the executable.

Optional: `yt-dlp` backs the `i u` import, and `rename-video` backs the `r`
rename. Nothing else needs them. With MKVToolNix installed, the integration suite also
checks the output with `mkvmerge` and exercises edits by `mkvpropedit`.
Tagform itself never calls them.

## Quick start

```bash
tagform clip.mp4                 # open one file
tagform show/*.mp4               # open a batch — bulk edit mode
tagform --print-json clip.mp4    # what tagform sees, as JSON
tagform --print-schema           # every field and the keys it reads/writes
tagform diff orig.mp4 copy.mp4   # compare stored metadata bytes
tagform recover clip.mp4          # resolve an interrupted in-place edit
tagform restore orig.mp4 copy.mp4 # restore original metadata groups
tagform clone orig.mp4 copy.mp4  # copy one file's tags onto others, headless
tagform clone --only="title, tags" orig.mp4 *.interp.mp4
tagform convert clip.mp4         # a Matroska copy beside it, tags and all
```

`diff` compares the stored metadata records without writing either file.
Each difference shows the record path, byte offset and length, with a name
and decoded value when available. Moving intact metadata during faststart is
fine. Changing its encoding, order within a tag list, target or XMP packet
shows up even when the form displays the same value. The command checks
tags and Matroska segment titles. It does not verify media packets.

Exit 0 means a complete match, 1 means differences, and 2 means incomplete
coverage or an error. On a damaged MKV, the index may still point to readable
tags. The command shows those differences and exits 2 if the full scan failed.

Use `restore` on an **existing copy of the same format**. Repeat `--group`
to select several groups, or omit it to request every differing source group.
Tagform verifies the staged copy's media packets and unrelated metadata before
replacing the copy. A refusal leaves the copy untouched.

**MP4 and MOV.** If the diff shows a change under
`/moov[0]/udta[0]/meta[0]/ilst[0]`, select the parent `meta` box. The handler,
key table and values travel together. Keep any track prefix from the diff.

```sh
tagform diff original.mp4 repaired.mp4
tagform restore --group '/moov[0]/udta[0]/meta[0]' original.mp4 repaired.mp4
tagform restore --group '/uuid[0]' original.mp4 repaired.mp4
```

The last example assumes the diff identifies `/uuid[0]` as XMP. Restore
replaces the **entire packet**, including custom properties. MOV often
stores XMP at `/moov[0]/udta[0]/XMP_[0]`. QuickTime text boxes such as
`/moov[0]/udta[0]/%A9nam[0]` can also be selected individually.

Tagform refuses incomplete movie scans, fragmented destinations, ambiguous
groups, incompatible tracks and tables that would lose destination keys.
Other UUIDs and unsupported boxes stay visible in the diff. Select supported
groups explicitly if restoring all would include one of those boxes.

**Matroska.** If the diff
lists `Segment/Tags[0]/Tag[0]/SimpleTag:ENCODER[0]`, select its parent group.

```sh
tagform diff damaged.mkv repaired.mkv
tagform restore --group 'Segment/Tags[0]/Tag[0]' damaged.mkv repaired.mkv
```

The segment title uses `Segment/Info[0]/Title[0]`.
A group replaces the same slot in the copy or appends at
the next slot. Targets and nested tags travel together. A destination-only
record inside a selected group, a missing track UID, an unverifiable
duration or an unsupported target stops the entire write. Chapter,
edition and attachment references currently require separate review.

After a successful write, the command prints the remaining diff and uses
its exit codes. **Exit 2 can follow a successful restore** when the original
could only be read in part. Even an empty list of differences then covers
only the records the reader could reach. Repeat restores skip unchanged
copies.

`clone` copies field values onto existing targets through the same verified
write as the form. `--only` accepts field IDs, labels and custom keys. Try
`tagform clone --dry-run --only=actors original.mp4 edit.mov edit.mkv`
to see the changes for each file. The clone keeps an independent Artist and
updates any existing XMP cast. Missing source values leave target fields
alone. Unclaimed reverse-DNS keys such as camera and pairing identifiers
stay on their original files. A repeat skips targets that already match.

Inside the form: `j`/`k` move, `enter` edits, `h`/`l` step a set or nudge a
rating, `w` writes, `?` shows every key. That is enough to start.

## A tour

### Typed controls, not strings

Text, multi-line text, lists drawn as chips, `#hashtags`, validated URLs,
dates, a 0–5 star row, and fixed sets that draw all their options on the
field's own line with the current one lit. A value's colour says where it
stands, the same on every row, chips included: the plain value colour for what
is on the file, green for what the next write will put there, red for what the
write will refuse, and a subdued tone where the files in a selection disagree.

<p align="center">
  <img src="docs/screenshots/edit.png" alt="editing the Title field" width="860">
</p>

The form is **modal**, like vim: Select mode moves and commands, Edit mode
types. That frees the single-letter keys — `w` can mean *write* because in
Select mode nothing is listening for the letter w. Text fields take the
emacs/macOS editing keys (`ctrl-a`, `ctrl-e`, `ctrl-w`, `ctrl-k`, …).

### Bulk edit across a whole selection

Open more than one file and the form becomes the aggregate. A field the files
agree on shows once with the count beside it; one they disagree on reads
`multiple values (3 files)` and is left alone unless you set it.

<p align="center">
  <img src="docs/screenshots/merge.png" alt="three files open, Tags merged" width="860">
</p>

- `m` **merges** a list field: the union of every file's values, first-seen
  order, case-folded. Here Tags became the union of three files' hashtags.
- `O` **overwrites** the focused field on every open file.
- `b` **backfills** it into only the files where it is still empty — the
  one-key way to give a batch a Channel without clobbering the ones that
  already have their own.
- `[` / `]` walk the selection file by file. Edits belong to the files they
  were made on, and `w` writes all of them at once.

### Nothing is written blind

`w` shows a plan first: which fields change, which files they land on, which
backend writes each one and why, and what a `multiple values` field is about
to flatten.

<p align="center">
  <img src="docs/screenshots/plan.png" alt="the write plan" width="860">
</p>

The original is **never modified until a verified replacement exists**. The
writer checks a private copy first. Rewrites replace the original by rename.
In-place movie edits use a journal to keep the original inode and extended
attributes. Keys no field claims are carried through unchanged.

The write runs in the background, as a queue. The form stays live while it
drains. The batch's bar sits bottom right, under the mode bar, weighted by
file size rather than by file count — a 4 GB file and three 16 MB ones are
not four equal quarters. The panel at the top carries the detail — a wide bar
under the file's facts when that file is the one being written, or, in bulk
view, the queue itself with the running file on top. In single-file view the
rule under Category also says where that file stands —
`􀈏 queued for write - 2 files left`.
An edit to a file still waiting takes it back off the queue rather than
folding into what was already confirmed: a queued job is a plan you have
seen, and `w` is what asks you to look at it again. The edit itself stays
staged either way — on a file still waiting or on the one under the writer —
so nothing is lost, only unqueued. A clean run reports in the status line; a
run with a failure raises the results dialog.

### Import from the web or the filename

`i` opens the import band, a two-line selector: `j`/`k` move between the
sources with each one's preview under the cursor, `⏎` runs the one selected,
`esc` closes. `u` fetches the page behind the URL field with `yt-dlp`
(metadata only, nothing is downloaded, and a video this account cannot play
still yields its tags) and stages Title, Actors, Channel, Description, Tags
and Date. `f` parses the filename instead: `#tags`, `★` stars, and
`Actor, Actor (Channel) - Title`, filling only the fields that are still
empty. It also runs by itself when files are opened, on any name with that
structure (a bare `IMG_0412` is not taken as a title): the fields it fills
are staged, green until written, and `u` takes them back in one step. `l` opens the same place lookup the Place row runs (below), with an
empty line on a file with coordinates running it the other way: naming the
place the camera recorded. The three letters still work without moving the
cursor first.

### Location: type a place, get the block

The Place row is always in the form, and `⏎` on it opens the lookup
prompt rather than an inline edit. Type `Coro Hotel Makati` and press `⏎`
again: MapKit -- the service behind Finder's "Created in Makati" line --
answers, the row becomes "Coro Hotel", and Location, State, Country and
Coordinates appear beneath it, filled from the hit, all as one undoable
step. Several matches are offered to choose from. A lookup that finds nothing
says so and leaves what you typed. A typed lookup never touches Coordinates
the camera filled: its fix is a measurement, and the geocoder's would only
coarsen it. `⏎` on a Coordinates row the camera filled
runs it the other way, naming the place those numbers are at, and the
nearest venue too when Place is still empty. In the
filename, `rename-video` names a clip by its Location, and by its Place when
no city was written.

Over a batch of clips — every file in view agreeing its Variant is `Clip` —
`f` reads one more field that no single name can give: the Track number.
Where the names carry exactly one number that climbs through the batch
(`birds 2019 avary in the wind 01`, `birds 2019 cherry big 02`,
`birds 2019 03` — the year never moves, the tail does), that number is staged
as each file's Track. A name that already has a Track keeps it, and a batch
whose names spell out two climbing numbers, or none, is left alone.

A page is asked once. Forty cuts of one work that share a URL cost one
extraction, and so does pressing `i u` again after undoing it; only successes
are remembered, so a fetch that failed on a dropped network can be retried.

### Help is one key away

`?` opens the full key map, which is rendered from the same table as `--help`.

<p align="center">
  <img src="docs/screenshots/help.png" alt="the key map" width="860">
</p>

### Seven colour schemes

`synthwave` (default), `c64`, `midnight`, `gruvbox`, `nord`, `rose-pine` and
`amber`. Cycle with `t` or pick with `--theme=NAME`. Every scheme is held to a
WCAG 3:1 contrast floor by a test, including the focused-row fill.

<p align="center">
  <img src="docs/screenshots/themes.png" alt="gruvbox, nord, amber and c64" width="860">
</p>

## Keys

**Select** (default)

| key | |
|---|---|
| `j` / `k`, arrows, `tab` | move between fields (`g` / `G` first / last) |
| `h` / `l` | step a fixed set, or nudge a rating — both are edited only this way |
| `0`–`5` | on a rating or a quality: jump straight to that many stars or ticks |
| `0`–`9` | on Track: start typing that number straight away, no `enter` first |
| `enter` | edit the focused field — on an empty date, fill it with now first; a set and a rating never open |
| `w` | write staged edits (shows a plan first) |
| `ctrl-s` / `cmd-s` | the same, from either mode — commits the open field first (`cmd` needs a terminal with the kitty keyboard protocol) |
| `r` | rename the file — or every file in the selection — from its tags, by running `rename-video`. With edits pending, the rename is queued onto the write and runs after it; `r` again unqueues it. A name another file already holds is never taken: the file's page says so in red, and the file is listed in red |
| `i` | import — `j`/`k` pick a source and `⏎` runs it, or name one outright: `u` fetches the page behind the URL field with `yt-dlp`, `f` reads the filename, `l` looks a place up with MapKit and fills the location block. A fetch or a lookup takes the source's word; a filename fills only the fields that are still empty, and over a batch of clips also numbers the Track from the sequence in the names. `u` takes any of them back in one step |
| `m` | merge a list field across every file in the selection |
| `I` | inspector — per-file values for the focused field |
| `]` / `[` (or `ctrl-n` / `ctrl-p`) / `a` | next file / previous file / all files |
| `o` | open menu: `j`/`k` and `⏎` to open the file in whatever the desktop plays it with, open its folder, open its URL in the browser, reveal it in Finder, or drop its coordinates as a pin in Apple Maps or Google Maps |
| `O` / `b` | overwrite the focused field on every file / backfill it into only the files where it is empty |
| `u` / `ctrl-r` | undo / redo — `cmd-z` and `cmd-shift-z` do the same |
| `cmd-u` | load every video next to the open file as a fresh batch — refused while edits are staged (`cmd` needs a terminal with the kitty keyboard protocol) |
| `backspace` | clear the focused field |
| `y` (or `c`) / `p` | yank the focused field / paste into it |
| `f` | format menu — then `c` capitalize, `t` title (the little words stay lowered), `l` lower, `u` upper |
| `~` | step those same four cases in place, without the menu |
| `t` | cycle the colour scheme |
| `?` | the key map — every binding in the form, on a screen of its own |
| `M` | make a Matroska copy beside the file, in the background; the source is kept |
| `F` | toggle faststart (MP4/MOV) and padding (MKV) on the write (on by default) |
| `q` / `esc` | quit (asks if edits are staged) |

**Edit**

| key | |
|---|---|
| (type) | edit the field |
| `enter` | save and stop editing |
| `tab` / `shift-tab` | save and move to the next / previous field |
| `j` / `k`, `↑` / `↓` | save and move a row — on a control with no text to type |
| `esc` | cancel this field's edit |
| `ctrl-s` / `cmd-s` | save the field and write |
| `ctrl-c` | quit, from either mode |

Text fields also take `ctrl-a` / `ctrl-e` (start / end), `ctrl-b` / `ctrl-f`
(back / forward), `ctrl-d` / `ctrl-h` (delete right / left), `ctrl-w` (delete
word), `ctrl-k` (delete to end) and `ctrl-u` (clear line). They bind only
while a field is open, so Select mode's single letters are untouched.

## The fields

Twenty-two fields in one flat list. Place is always shown; the five other
footage fields (Location, State, Country, Coordinates, Original name) appear
only when a file in the selection carries them, or once an edit or a place
lookup fills one. Anything on disk that no field claims gets a row of its own at
the bottom, atoms and XMP alike.

`--print-schema` is where the vocabulary is documented: every field with the
keys it **writes** (`mdta`), the aliases it **understands** on read, its XMP
tag and its iTunes atom. [Tagform's form definitions](src/model/schema.rs)
attach labels and controls to the
[shared storage profile](https://github.com/monomadic/frontload/blob/main/crates/frontload/src/metadata/tagform.rs).

**Read is deliberately wider than write.** A URL may arrive as `comment`,
`purl`, `source_url`, `webpage_url` or `original_url`; a write emits only the
canonical set. That asymmetry is what makes `tagform` idempotent.

**Category `Footage` reshapes the form.** Artist, URL, Channel and Synopsis go
(a camera file was not published anywhere), Actors is labelled **People**, and
the order becomes Category, Variant, Date, People, Rating, Tags, Title,
Description. Hiding is display only: those keys are still read and written
back untouched.

**Quality is a second five-point score**, under Rating, drawn as ticks:
how good the file is as a file -- the encode, the source, the artefacts --
where Rating is how good the work is. Same keys (`h`/`l`, `0`-`5`), its own
`quality` key, and `rename-video` carries it in the name's spec block as
`q1`..`q5` (`[720p 24fps h264 9min H q5]`), where `i f` reads it back.

**Kind is hidden under Adult, Footage, Tutorial, Meme, Texture and Live
Visual.** It is the iTunes media kind, and a file in one of those Categories
has no honest answer to it. Display only, like the footage hiding above; an
edit to it brings the row back.

**Category and Variant are not hardcoded.** They are parsed out of
`~/.config/yt-dlp/config`'s `--alias` lines, so adding an alias there adds a
value here. A value already on a file that the list does not know joins the
set for that field rather than being lost. Older spellings (`Camera Footage`,
`Media`, `Master`, `VJ Clip`) read as their current names and are rewritten
only when the field is edited.

**Category is what used to be called Genre**: what kind of thing the file is.
Genre is still there, on `genre`/`©gen`, as an ordinary text field holding the
style that Plex, Jellyfin and Music.app read.

## The three things to know

These were measured, not assumed — the numbers are in
[docs/CONTAINER.md](docs/CONTAINER.md) and reproducible with
`tests/container-experiment.sh`.

**1. This library is `mdta`, not iTunes.** Tags live in `moov/udta/meta` under
the `mdta` handler with arbitrary key names. The default ffmpeg path writes
iTunes `ilst` atoms instead and **silently drops** `actors`, `variant`,
`channel`, `rating`, `origin`, `source_url`, `webpage_url`, `purl` and
`yt_dlp_id` — 9 of 20 keys. The two layouts are mutually exclusive.

**2. XMP is invisible to ffprobe.** People, tags, channel, location and rating
written by exiftool live in XMP, and a reader using ffprobe alone concludes
the file has no metadata at all. [Frontload](https://github.com/monomadic/frontload)
reads the container tags and common XMP fields directly. Tagform uses
ExifTool for unfamiliar XMP properties and ffprobe for movie header dates
and uncommon or ambiguous values. Every movie write still gets an
independent ffprobe check.

If duplicate boxes or conflicting keys make the write destination ambiguous,
the movie opens read only. The preview also checks whether an in-place edit
has a single writable text item. The confirmed plan records which XMP
properties must survive alongside the requested changes and deletions.

If a journaled movie edit was interrupted,
run **`tagform recover FILE`** at the original path before reopening it.
Recovery checks the file identity and changed bytes. It keeps a complete,
valid edit or rolls back a partial one. It refuses unrelated or damaged
journals. Opening the form and running `clone --dry-run` leave journals alone.

**3. An ffmpeg remux destroys XMP** — totally, silently, with no flag to
prevent it — **and cannot carry an iPhone clip's timed-metadata tracks**. That
is why the writer chooses its backend from the file's *contents*, never from a
preference. Frontload updates supported existing keys in place and can
rewrite the container to add new ones. ffmpeg remains the fallback
for the layouts the native writer declines. There is deliberately **no flag
to override the choice** — every such flag is a flag that lets you destroy XMP.

Frontload locks each original and stages native rewrites and remuxes in a
private sibling directory. After a remux, Frontload restores the movie's
creation and modification dates in every movie, track and media header.
It checks them again before replacement. It also restores the original XMP
packet and edits supported fields on that copy. It keeps unrelated XML
and translations intact. Custom properties outside the native set still
use ExifTool. An unsafe or ambiguous packet edit stops the write.
Publication checks the final values, untouched records, packet contents,
timing and source identity, then preserves the original mode and modification
time. A failed check stops that job without switching writers.

For an in-place edit, Frontload clones or copies the movie, verifies the
result and saves the old and new byte ranges beside the original. A copy
can need space for the entire movie. Frontload refuses edits that would
move movie fragments or exceed 64 MiB of journaled changes. ExifTool only
writes to the private copy for custom XMP outside the native set.

## Matroska

`.mkv` files are recognised by their contents, not their extension, and are
read and written through [Frontload’s fastmkv](https://github.com/monomadic/frontload/tree/main/crates/fastmkv).
The form is the same; four things differ underneath. Each was measured
against ffprobe, mpv, mediainfo and VLC ([DESIGN.md](DESIGN.md) §9.6).

If a full scan fails but the index still points to readable tags, Tagform
marks the file read only. You can use it as a clone source. A missing field
on that file may simply be out of reach. Use `tagform diff` to inspect the
stored records and check the coverage warning.

**One title.** It is written to the file's `Info` element, and any `TITLE`
tag is removed. With both present, mpv shows the title twice.

**One spelling per key.** `Artist`, `ARTIST` and `artist` are one key. The
last in the file is shown, as ffprobe shows it, and a write leaves one. A key
keeps the spelling the file already uses; a new key is written in upper case.

**What the form does not show, it keeps.** Tags aimed at a single track or
chapter, tags in a named language, nested tags, binary values and
attachments are not editable here and come through a write unchanged.

**`F` means padding.** A muxer leaves no room after the tags, so the first
edit that grows them would have to put them at the end of the file, where a
reader on a slow link needs a second request to find them. With `F` on, the
first write to such a file re-seats it instead: a copy with the metadata at
the front and a few kilobytes of room after it. Every cluster is copied byte
for byte. With enough room the edit changes only a small part of the
staged copy. Verification still reads the media packets. The table describes
placement within that copy.

| `F` | File | A write |
|---|---|---|
| on | tags at the front, with room | updates in place |
| on | anything else | re-seats |
| off | room where the tags are | updates in place |
| off | no room | puts the tags at the end |

**Making one.** `tagform convert clip.mp4` writes `clip.mkv` beside the
original and keeps the source. FFmpeg copies video, audio and chapters.
Frontload maps fields to Matroska, including one segment title and
dedicated location tags for IPTC properties such as city and country.
Tagform checks the chapter titles and times, streams and tags before
publishing. A changed source or an existing destination stops the job.

Use `tagform convert --dry-run --lossy clip.mp4` to review what would be
left out. Subtitles, timecode, timed metadata, cover art, unmapped XMP,
unclaimed reverse-DNS keys and custom keys that collide with a reserved
Matroska field require explicit `--lossy` consent.

A file fastmkv will not edit — a stream capture with no sizes recorded, say —
is still shown. A write to it fails with the reason and leaves it untouched;
`ffmpeg -i in.mkv -c copy out.mkv` makes it editable.

## Status

**Milestones 0–5 done; 6 mostly done.** Probe → model → aggregate → typed
controls → verified write, across a whole selection, with XMP read, written
and preserved.

Matroska is read and written, and has been tested on files from ffmpeg,
mkvmerge and mkvpropedit. It is the newest part of the write path and has
seen the least real use.

Not built yet: composing the two filename grammars in-process (parsing them is
`i f`), the rest of seeding, headless `--set`/`--apply`, and a config file.
[DESIGN.md](DESIGN.md) §16 says what is next and why.

Use `--help` for the form options and the headless `diff`, `restore`, `recover`, `clone`
and `convert` commands.

## Development

```bash
cargo test                        # no external programs needed by the tests
cargo test --features integration # also exercise real media tools
cargo run -- FILE...              # the form
cargo run -- --print-json FILE... # the model as JSON — the fastest way to inspect a file
```

The default suite includes form tests and native checks on disposable
copies of [stored media](tests/fixtures/README.md). The integration suite
and [CLI replay](tests/metadata/README.md) require `ffmpeg`, `ffprobe` and
`exiftool` on `PATH` for actual remuxes, conversion, XMP and verification.
The feature only controls test selection. CI runs the default suite on
every push and adds the integration suite on pull requests and tags.


The screenshots above are regenerated with
[docs/screenshots/capture.sh](docs/screenshots/capture.sh), which drives the
binary through a pseudo-terminal.

- **[DESIGN.md](DESIGN.md)** — the design, written ahead of the code. It marks
  what is not built (`⟨designed⟩`) and what shipped differently
  (`⟨built, differs⟩`).
- **[docs/CONTAINER.md](docs/CONTAINER.md)** — what ffmpeg and exiftool
  *actually* write, measured. Read before changing the write path.
- **[AGENTS.md](AGENTS.md)** — orientation for coding agents.

## License

MIT. See [LICENSE](LICENSE).
