"""Compare Tagform with the recorded M1 CLI contract on Frontload's generated files."""

import argparse
import difflib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def run(directory, *args, code=0, env=None):
    result = subprocess.run(args, cwd=directory, capture_output=True, text=True, env=env)
    if result.returncode != code:
        raise RuntimeError(f"{args} exited {result.returncode}, expected {code}\n"
                           f"{result.stdout}{result.stderr}")
    return result.stderr if code else result.stdout


def compare(name, actual, output):
    expected = json.loads((HERE / name).read_text())
    if actual != expected:
        def lines(data):
            return json.dumps(data, sort_keys=True, indent=2).splitlines(True)
        sys.stderr.writelines(difflib.unified_diff(lines(expected), lines(actual),
                                                   name, str(output / name)))
        raise RuntimeError(f"{name} differs from M1")


def screenshots(binary, work):
    scripts = ROOT / "docs/screenshots"
    env = dict(os.environ, HOME=str(work), COLS="106", ROWS="36")
    pair = ["ocean.mp4", "segment.mkv"]
    merge = ["j" * 10, "m", "w"]
    # Work only on generated copies. The success case proves the new name
    # came from the committed merge. The stale case changes one revision
    # between the confirmation screen and Enter.
    for src, title, dst in [("ocean.mp4", "Sea", "queued.mp4"), ("segment.mkv", "Bay", "queued.mkv")]:
        flags = ["-movflags", "use_metadata_tags"] if dst.endswith(".mp4") else []
        run(work, "ffmpeg", "-v", "error", "-nostdin", "-i", src, "-map", "0", "-c", "copy",
            "-metadata", "category=Adult", "-metadata", "title=" + title, *flags, "--", dst)
        (work / ("stale" + Path(src).suffix)).write_bytes((work / src).read_bytes())
    for name, files, keys, expected in [
        ("form", ["ocean.mp4"], [], "XMP title"),
        ("partial", ["damaged.mkv"], [], "Read only · damaged.mkv"),
        ("ambiguous", ["duplicate.mp4"], [], "Read only · duplicate.mp4 · ambiguous"),
        ("mixed", pair, [], "multiple values (2 files)"),
        ("plan", pair, merge, "sea, surf, sand"),
        ("plan-off", pair, ["F", *merge], "faststart/pad off"),
        ("cloned", ["transfers/target." + ext for ext in ("mp4", "mov", "mkv")], [], "Composer"),
        ("converted", ["transfers/chapters.mkv"], [], "Lisbon"),
        ("queued", ["queued.mp4", "queued.mkv"], ["j" * 9, "m", "r", "w", "\r", "", ""], "wrote 2 of 2"),
        ("stale", ["stale.mp4", "stale.mkv"], [*merge, "\r", "", ""], "the file changed since it was opened"),
    ]:
        driver = HERE / "stale.py" if name == "stale" else scripts / "shot.py"
        run(work, sys.executable, "-B", driver, name + ".json", json.dumps(keys),
            binary, "--no-thumbnail", *files, env=env)
        grid = json.loads((work / (name + ".json")).read_text())
        screen = "\n".join("".join(cell[0] for cell in row) for row in grid)
        if expected not in screen or (name.startswith("plan") and "Write 2 files" not in screen):
            raise RuntimeError(f"{name} did not reach expected state\n{screen}")
        if name == "queued":
            for title, ext in [("Sea", "mp4"), ("Bay", "mkv")]:
                if (work / ("queued." + ext)).exists() or not list(work.glob(title + " #sea #surf #sand*." + ext)):
                    raise RuntimeError("Rename did not use the committed tags")
        if name == "stale" and ("Wrote 1 of 2" not in screen or
                                (work / "stale.mkv").read_bytes() != (work / "segment.mkv").read_bytes()):
            raise RuntimeError("A stale job should fail independently")
        run(work, sys.executable, scripts / "render.py", name + ".json", name + ".svg")
        run(work, "rsvg-convert", name + ".svg", "-o", name + ".png")


def transfers(binary, root):
    """M6 uses a fresh batch so every source and preserved target is observable."""
    work = root / "transfers"
    work.mkdir()

    def cli(*args, **kwargs):
        return run(work, binary, *args, **kwargs)

    def probe(path):
        return json.loads(run(work, "ffprobe", "-v", "error", "-of", "json",
                              "-show_entries", "stream=codec_name,codec_type:format_tags:chapter=start_time,end_time:chapter_tags=title",
                              "--", path))

    def tags(path):
        return {k.lower(): v for k, v in probe(path)["format"]["tags"].items()}

    def fixture(path, *settings):
        flags = [] if path.endswith(".mkv") else ["-movflags", "use_metadata_tags"]
        run(work, "ffmpeg", "-v", "error", "-nostdin", "-i", "../ocean.mp4", "-map_metadata", "-1",
            "-c", "copy", *flags, *(arg for item in settings for arg in ("-metadata", item)), "--", path)

    def snapshot(paths):
        return {name: ((work / name).stat().st_ino, (work / name).read_bytes()) for name in paths}

    src = "source.mp4"
    fixture(src, "actors=Ada, Bea", "artist=Composer", "project=blue", "com.example.device=source")
    targets = ["target.mp4", "target.mov", "target.mkv"]
    for path in targets:
        fixture(path, "artist=Local", "origin=Keep", "actors=Old", "com.example.device=local")
    run(work, "exiftool", "-overwrite_original", "-XMP-iptcExt:PersonInImage=Old", "--", targets[0])
    batch = [src, *targets]
    before = snapshot(batch)
    selection = ["--only=People,custom:PROJECT,Genre", *batch]
    preview = cli("clone", "--dry-run", *selection)
    if preview.count("would write via") != 3 or "artist =" in preview or snapshot(batch) != before:
        raise RuntimeError(f"Selective dry run changed a file or targeted Artist: {preview}")
    cli("clone", *selection)
    for path in targets:
        actual = tags(path)
        expected = {"artist": "Local", "origin": "Keep", "actors": "Ada, Bea", "project": "blue",
                    "com.example.device": "local"}
        if any(actual.get(k) != v for k, v in expected.items()):
            raise RuntimeError(f"Selective clone changed another key on {path}: {actual}")
    report = json.loads(cli("--print-json", *targets))
    if report["fields"]["actors"].get("value") != ["Ada", "Bea"]:
        raise RuntimeError(f"Existing XMP still hides the new cast: {report['fields']['actors']}")
    for args in [selection, batch]:
        cli("clone", *args)
        saved = snapshot(batch)
        if cli("clone", *args).count("already matches") != 3 or saved != snapshot(batch):
            raise RuntimeError(f"Repeat clone wrote a target: {args}")
    for path in targets:
        actual = tags(path)
        if (actual["artist"], actual["origin"], actual["com.example.device"]) != ("Composer", "Keep", "local"):
            raise RuntimeError(f"Full clone lost a target-only key or copied a device ID: {actual}")
    if before[src] != snapshot([src])[src]:
        raise RuntimeError("Clone modified the source")
    cli("clone", "--only=custom:com.example.device", src, targets[0], code=2)
    cli("clone", src, src, code=2)

    # Namespace-qualified XMP values belong to the movie provider. An MKV
    # with no equivalent mapping must refuse the same request unchanged.
    run(work, "exiftool", "-overwrite_original", "-XMP-dc:Rights=Archive", "--", src)
    custom = ["clone", "--only=xmp:XMP-dc:Rights", src]
    cli(*custom, targets[0])
    if run(work, "exiftool", "-s3", "-XMP-dc:Rights", "--", targets[0]).strip() != "Archive":
        raise RuntimeError("Custom XMP property was not written")
    if "already matches" not in cli(*custom, targets[0]):
        raise RuntimeError("Custom XMP clone was not idempotent")
    saved = snapshot([targets[2]])
    if "no mapping" not in cli(*custom, targets[2], code=1) or saved != snapshot(saved):
        raise RuntimeError("Unmapped XMP changed a Matroska target")

    # Feed only these child processes a deterministic low-space df response.
    fake = work / "bin"
    fake.mkdir()
    df = fake / "df"
    df.write_text("#!/bin/sh\nprintf 'fixture 1 1 0 100%% .\\n'\n")
    df.chmod(0o700)
    low = dict(os.environ, PATH=str(fake) + os.pathsep + os.environ["PATH"])
    fixture("full.mkv", "title=Keep")
    saved = snapshot(["full.mkv", src])
    for args, code in [(("clone", "--only=actors", src, "full.mkv"), 3),
                       (("clone", "--only=actors", src, "missing.mp4", "full.mkv"), 1),
                       (("convert", "--lossy", src), 3)]:
        if "not enough space" not in cli(*args, env=low, code=code):
            raise RuntimeError(f"Missing space diagnostic: {args}")
    if saved != snapshot(saved) or (work / "source.mkv").exists():
        raise RuntimeError("Low-space refusal wrote media")

    # A chapter text track is represented by Matroska chapters. The subtitle
    # and timecode are independent losses requiring consent.
    (work / "chapters.txt").write_text(
        ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=500\ntitle=First\n"
        "[CHAPTER]\nTIMEBASE=1/1000\nSTART=500\nEND=1000\ntitle=Last\n")
    (work / "caption.srt").write_text("1\n00:00:00,000 --> 00:00:00,500\nCaption\n")
    movie, dest = "chapters.mov", "chapters.mkv"
    run(work, "ffmpeg", "-v", "error", "-nostdin", "-i", src, "-i", "caption.srt", "-i", "chapters.txt",
        "-map", "0:v", "-map", "1:s", "-map_chapters", "2", "-c:v", "copy", "-c:s", "mov_text",
        "-movflags", "use_metadata_tags", "-timecode", "01:00:00:00", "-metadata", "title=Old", "--", movie)
    run(work, "exiftool", "-overwrite_original", "-XMP-dc:Title=Authored", "-XMP-dc:Rights=Reserved",
        "-XMP-iptcExt:LocationCreatedCity=Lisbon", "--", movie)
    original = snapshot([movie])
    refusal = cli("convert", movie, code=1)
    dry = cli("convert", "--dry-run", "--lossy", movie)
    losses = ["subtitles (mov_text)", "timecode track", "key com.example.device", "XMP tag XMP-dc:Rights"]
    if (work / dest).exists() or any(item not in refusal or item not in dry for item in losses):
        raise RuntimeError(f"Conversion did not report all losses: {refusal} {dry}")
    result = cli("convert", "--lossy", movie)
    if dry.replace("would make", "made") != result or original != snapshot([movie]):
        raise RuntimeError("Conversion changed the source or disagreed with the preview")
    source, output = probe(movie), probe(dest)
    if len(source["chapters"]) != 2 or source["chapters"] != output["chapters"]:
        raise RuntimeError(f"Chapter change: {source['chapters']} -> {output['chapters']}")
    if [s for s in source["streams"] if s["codec_type"] in ("video", "audio")] != output["streams"]:
        raise RuntimeError(f"Unexpected converted streams: {output['streams']}")
    actual = tags(dest)
    expected = {"title": "Authored", "artist": "Composer", "actors": "Ada, Bea", "location_city": "Lisbon", "project": "blue"}
    if any(actual.get(k) != v for k, v in expected.items()) or "com.example.device" in actual:
        raise RuntimeError(f"Unexpected converted metadata: {actual}")
    saved = snapshot([movie, dest])
    if "already exists" not in cli("convert", "--lossy", movie, code=1) or saved != snapshot(saved):
        raise RuntimeError("Conversion overwrote a destination")


def check(binary, work, capture):
    def cli(*args, code=0):
        return run(work, binary, *args, code=code)

    def report(*files):
        return json.loads(cli("--print-json", *files))

    def originals():
        return {p.name: p.read_bytes() for p in work.glob("*") if p.suffix in (".mp4", ".mkv")}

    # A second entry named quality with a different value. Leave the item
    # payloads and offsets alone so this stays a readable movie.
    movie = (work / "ocean.mp4").read_bytes()
    if movie.count(b"mdtaencoder") != 1 or movie.count(b"mdtaquality") != 1:
        raise RuntimeError("Expected one encoder and one quality key")
    (work / "duplicate.mp4").write_bytes(movie.replace(b"mdtaencoder", b"mdtaquality"))
    before = originals()
    schema = json.loads(cli("--print-schema"))
    cases = {
        "single": report("ocean.mp4"),
        "mixed": report("ocean.mp4", "segment.mkv"),
        "clone": cli("clone", "--dry-run", "ocean.mp4", "segment.mkv").splitlines(),
        "restore": cli("clone", "--dry-run", "damaged.mkv", "salvaged.mkv").splitlines(),
        "refusal": cli("convert", "ocean.mp4", code=1).splitlines(),
    }
    for name, data in [("schema.json", schema), ("cases.json", cases)]:
        (work / name).write_text(json.dumps(data, indent=2) + "\n")
        compare(name, data, work)

    unpadded = cli("clone", "--dry-run", "--no-faststart", "damaged.mkv", "salvaged.mkv").splitlines()
    if ("tags fit" not in unpadded[0] or "copies the file" not in cases["restore"][0]
            or unpadded[1:] != cases["restore"][1:]):
        raise RuntimeError("Changing padding should change placement and keep all proposed tags")
    if not cli("diff", "ocean.mp4", "ocean.mp4").startswith("Metadata bytes match"):
        raise RuntimeError("The same movie should compare equal")
    if cli("diff", "segment.mkv", "salvaged.mkv", code=1):
        raise RuntimeError("An ordinary difference should not produce a read error")
    if "incomplete metadata" not in cli("diff", "damaged.mkv", "damaged.mkv", code=2):
        raise RuntimeError("Partial coverage was mistaken for a complete match")
    for flags in [("--dry-run",), ()]:
        if "read-only metadata" not in cli("clone", *flags, "ocean.mp4", "damaged.mkv", code=1):
            raise RuntimeError("Incomplete target was offered for editing")
        if "ambiguous" not in cli("clone", *flags, "segment.mkv", "duplicate.mp4", code=1):
            raise RuntimeError("Ambiguous target was offered for editing")
    for name in ("segment.mkv", "ocean.mp4"):
        journal = work / ("." + name + ".frontload-journal")
        journal.write_bytes(b"pending")
        source = "segment.mkv" if name == "ocean.mp4" else "ocean.mp4"
        error = cli("clone", "--dry-run", "--no-faststart", source, name, code=1)
        if "Recover" not in error or journal.read_bytes() != b"pending":
            raise RuntimeError("Dry run did not leave pending recovery alone")
        journal.unlink()
    if before != originals():
        raise RuntimeError("Read, dry run, preview or refused conversion changed media")

    # A successful field clone cannot certify preservation of raw tags.
    clone = work / "clone.mkv"
    clone.write_bytes(before["salvaged.mkv"])
    cli("clone", "damaged.mkv", clone.name)
    src, dst = report("damaged.mkv"), report(clone.name)
    if src["fields"] != dst["fields"] or src["custom"] != dst["custom"]:
        raise RuntimeError("Cloned field or custom values differ")
    if not cli("clone", "--dry-run", "damaged.mkv", clone.name).endswith(": already matches\n"):
        raise RuntimeError("Repeated clone proposed another edit")

    def stream_tags(name):
        result = run(work, "ffprobe", "-v", "error", "-show_entries", "stream_tags",
                     "-of", "json", "--", name)
        return json.loads(result)["streams"][0].get("tags", {})

    if "DURATION" not in stream_tags("damaged.mkv") or "DURATION" in stream_tags(clone.name):
        raise RuntimeError("Expected M1 track duration difference after field cloning")
    restored = clone.read_bytes()
    diff = subprocess.run([binary, "diff", "damaged.mkv", clone.name], cwd=work,
                          capture_output=True, text=True)
    if (diff.returncode != 2 or "incomplete metadata" not in diff.stderr
            or not all(key in diff.stdout for key in ["SimpleTag:ENCODER", "SimpleTag:DURATION"])):
        raise RuntimeError(f"Missing salvage evidence\n{diff.stdout}{diff.stderr}")
    if clone.read_bytes() != restored or (work / "damaged.mkv").read_bytes() != before["damaged.mkv"]:
        raise RuntimeError("Diff wrote to a file")
    copy = work / "recovered.mkv"
    copy.write_bytes(restored)
    partial = cli("restore", "--group", "Segment/Tags[0]/Tag[0]", "damaged.mkv", copy.name, code=2)
    if "incomplete metadata" not in partial or "DURATION" in stream_tags(copy.name):
        raise RuntimeError("Unexpected coverage or an unselected track edit")
    if "incomplete metadata" not in cli("restore", "damaged.mkv", copy.name, code=2):
        raise RuntimeError("Restore lost the incomplete source warning")
    cli("diff", "complete.mkv", copy.name)
    revision = copy.stat()
    if not cli("restore", "complete.mkv", copy.name).startswith("No edits needed"):
        raise RuntimeError("Repeated restoration rewrote the file")
    if copy.stat().st_ino != revision.st_ino or before != {name: (work / name).read_bytes() for name in before}:
        raise RuntimeError("Repeated restore or source mutation")
    transfers(binary, work)
    if capture:
        screenshots(binary, work)
    if list(work.glob(".frontload-*")):
        raise RuntimeError("A transaction leaked a staging directory")
    print(f"{len(schema['fields'])} fields, CLI snapshots, read-only checks, mixed clones, conversion, low space and raw restoration passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frontload", type=Path, default=ROOT.parent / "frontload")
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/tagform")
    parser.add_argument("--capture", type=Path, help="new directory for fixtures, CLI results and offscreen PNGs")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        work = (args.capture or Path(tmp) / "fixtures").absolute()
        run(args.frontload, "cargo", "test", "--locked", "-p", "frontload", "--test", "tagform",
            env=dict(os.environ, TAGFORM_M1_DIR=str(work)))
        check(args.binary.resolve(strict=True), work, bool(args.capture))


if __name__ == "__main__":
    main()
