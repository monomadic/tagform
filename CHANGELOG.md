# Changelog

What changed for someone *using* `tagform`. Newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); how to maintain it is
in `AGENTS.md`.

## [Unreleased]

### Added

- `tagform restore` can now replace whole metadata tables, XMP packets and QuickTime text boxes in MP4 and MOV copies with their original bytes.
- `tagform recover FILE` finishes or rolls back an interrupted journaled MP4 or MOV edit.
- `tagform restore SOURCE.mkv COPY.mkv` restores exact Matroska tag groups and reports the remaining byte differences. Use `--group` to limit the write.
- `tagform diff SOURCE COPY` compares stored metadata byte for byte, shows decoded values where available and flags incomplete reads.
- A **Quality** row under Rating: a second five-point score, drawn as ticks,
  for how good the file is as a file, coloured by its verdict: red at one
  tick, orange at two or three, green at four or five. `h`/`l` and `0`-`5`
  set it as they do a rating. It is written to a new `quality` key. `rename-video` puts it in
  the filename's spec block as `q1`..`q5`, as in `[720p 24fps h264 9min H q5]`,
  and `i f` reads it back from there.

### Changed

- In-place MP4 and MOV updates now verify the edits on a private copy, then journal the changes while keeping the original inode, extended attributes and modification time.
- MP4 and MOV reads and staged writes now handle common XMP fields natively. Remuxes restore the original packet and preserve unrelated XML when editing supported fields.
- `convert` checks the segment title, chapters and source revision before publishing, and lists custom keys that conflict with reserved Matroska fields under `--lossy`.
- Staged writes now verify packets and untouched metadata before replacement and refuse to overwrite a file that changed during the write.
- Partially readable Matroska files now show a read-only warning. You can copy recovered fields from them, but writes and clone dry runs targeting them are refused.

- The Kind row is hidden on files whose Category is Adult, Footage, Tutorial,
  Meme, Texture or Live Visual. The key is still read and written back; an
  edit to it shows the row again.

### Fixed

- The write preview now flags ambiguous or qualified movie tags that would fail during an in-place update.
- MP4 and MOV remuxes now restore both movie dates to every track and stop before replacement if any header cannot store them exactly.
- The write preview detects fragments after the first media box and reports an incomplete movie layout as unknown.
- `clone --only=actors` updates an existing XMP cast while preserving a separate Artist. Cloning a cast also leaves a target-only Artist intact.
- Rename after writing a file opened by its bare filename now reports the successful move and follows the new name.
- MP4 and MOV files with ambiguous metadata tables or conflicting copies of a key open read only, so a write cannot silently pick one copy.
- Preview and save now stop for pending Frontload recovery, and Matroska previews refuse XMP properties with no tag mapping.

- Opening a file now fails if it changes during the read or if ExifTool returns a malformed result.

- Staging Actors and Artist with different values is refused before the
  write, with a note naming both fields, since both are stored in the
  `artist` key. It used to fail after the writer had run, with a message
  about a value that "did not round-trip".
- A write now refuses a file that changed on disk after it was opened --
  by another tool, a rename, or a shell -- instead of writing the values
  staged against the older file over it. The message says to reopen the
  file and review the edit.
- A write no longer bumps the file's modified time. It was meant to be
  kept and was not, so a tag edit sorted the file to the top of a
  by-date view.

### Changed

- A file carrying two metadata boxes that disagree about a key is no
  longer repaired by the container rewrite, which took the first box's
  value; it goes to the remux instead. A second box that only adds keys,
  the shape exiftool leaves, is still folded in.
- `r` renames a file to a lower-case extension: `Clip.MOV` becomes `….mov`.
- A place lookup typed into the Place row keeps Coordinates the camera
  filled, instead of replacing them with the geocoder's fix.
- `⏎` on a filled Coordinates row now fills an empty Place with the nearest
  venue, as well as Location, State and Country. A Place already written is
  kept.

### Added

- The **Open...** menu can open the file's coordinates as a pin in Apple
  Maps or Google Maps.
- `o` now brings up an **Open...** menu (`j`/`k` or arrows, `⏎`) instead of
  opening the file at once: the default application, the parent directory,
  the URL in the browser, or the file revealed in Finder. `o ⏎` is the old
  `o`.
- **Date Added**, a field for when the file joined the library, beside Date
  (when it was published or shot). `⏎` on the empty row fills in now.
  Written as the `date_added` key.
- `M` makes a Matroska copy of the file in view (or every open file) beside
  it, in the background. The source is kept; a file holding something
  Matroska cannot carry (a timecode track, say) asks before converting
  without it, with the list.
- **Matroska support.** `.mkv` files are read and written through `fastmkv`,
  recognised by their contents rather than their extension.
- `tagform convert FILE...` — rewrite an MP4 or MOV as a Matroska file,
  headless. Refuses what Matroska cannot carry.
- Filename composition from tags for Matroska files.
- The header shows the container type, and colours each fact in its tech line.
- `⌘U` loads every video beside the current file as a fresh batch.
- Track number is inferred from a batch of clip filenames.
- `tagform clone SRC DST...` — copy one file's tags onto others, headless.
- **Place lookup.** Typing into the Place row (or `i l`) looks the place up
  with MapKit and fills Location, State, Country and Coordinates. `⏎` on a
  filled Coordinates row names the place at them.
- **Background write queue.** Writes run in the background while the form
  stays live; the header panel shows the queue, with bars weighted by file
  size.
- Renaming a file from its tags is a field on the write, run after it lands.
- A navigable import menu with source selection.
- Track number can be typed straight from Select mode.
- `d` on the URL field fetches tags from the page with `yt-dlp`, without
  downloading.
- Hashtag grammar for tags, with repair and validation.
- The adult profile, with its Orientation field; the `@G`/`@L`/`@T` mark is
  read back from a filename.
- The Track field, bulk-mode notes, a save hotkey, and exit on write.
- Every enum is drawn as a picker; Footage has its own form.
- Case cycling in text fields.

### Changed

- **Tags** are lowercased, and a tag entered twice is kept once (`Frog, frog`
  is `frog`), so neither capitals nor repeats are written. A `#Tag` read from
  a filename is lowercased the same way.
- The faststart switch is shown at the top right, beside `?  help`, rather than at the end of the mode bar.
- Tags sort alphabetically, ignoring case.
- A mixed set counts its answers instead of only saying "mixed".
- Ratings behave as fixed sets.
- Write status sits bottom right; the write plan is one line.
- Focus is easier to see.
- A missing external tool is named in the error, with where it was looked for.
