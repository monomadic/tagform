"""Build Tagform's synthetic inputs in a new directory. Never called by the tests."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
CONFIG = ROOT / "assets/tagform.exiftool.cfg"
MDTA = ["-movflags", "+use_metadata_tags"]


def metadata(*tags):
    return [arg for tag in tags for arg in ("-metadata", tag)]


def ffmpeg(path, *args):
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", *args, "--", path], check=True)


def annotate(path, *args):
    subprocess.run(["exiftool", "-config", CONFIG, "-q", "-overwrite_original_in_place",
                    *args, "--", path], check=True)


def containers(out, tmp):
    out.mkdir()

    def clip(name, *args):
        ffmpeg(out / name, "-f", "lavfi", "-i", "testsrc=d=1:s=160x120",
               "-f", "lavfi", "-i", "sine=d=1", "-c:v", "libx264", "-c:a", "aac", *args)

    def variant(name, *tags):
        shutil.copyfile(out / "tagged.mp4", out / name)
        annotate(out / name, *tags)

    title = metadata("title=Original")
    clip("tagged.mp4", *MDTA, *title, *metadata("category=Footage", "keywords=a, b"))
    variant("xmp.mp4", "-XMP-dc:Subject=tag1", "-XMP-dc:Subject=tag2",
            "-XMP-iptcExt:PersonInImage=Person One", "-xmp:Rating=4",
            "-XMP-xmpMM:PreservedFileName=IMG_0001.MOV")
    variant("rating.mp4", "-xmp:Rating=4")
    variant("subject.mp4", "-XMP-dc:Subject=old")
    variant("changed.mp4", "-Keys:Title=From elsewhere")
    variant("delete.mp4", "-XMP-dc:Title=Original", "-XMP-dc:Subject=a", "-xmp:Rating=4")
    variant("rights.mp4", "-XMP-dc:Rights=All of them")
    variant("unrelated.mp4", "-XMP-dc:Rights=Unrelated")
    variant("fields.mp4", "-XMP-dc:Title=Other", "-XMP-dc:Subject=Sea",
            "-XMP-dc:Subject+=Surf", "-XMP-dc:Creator=Camera")
    variant("conflict.mp4", "-XMP-dc:Title=Other")
    clip("conflict.mov", *title)
    annotate(out / "conflict.mov", "-XMP-dc:Title=Other")

    clip("plain.mp4", *metadata("title=Plain"))
    clip("custom.mp4", *MDTA, *title, *metadata("sound_designer=Someone"))
    clip("duplicate.mp4", *MDTA, *metadata("title=First", "other=Second"))
    clip("date.mp4", *metadata("creation_time=2024-02-04T03:18:59Z"))
    for suffix in ["mp4", "mov"]:
        clip("common." + suffix, *metadata("title=Shared", "artist=Someone",
                                          "comment=Custom", "keywords=a,b"))
    clip("timecode.mov", *MDTA, *metadata("title=Clip"), "-timecode", "01:00:00:00")
    clip("cover.mp4", *metadata("title=Clip"))
    ffmpeg(tmp / "art.png", "-f", "lavfi", "-i", "color=black:s=8x8", "-frames:v", "1")
    annotate(out / "cover.mp4", f"-ItemList:CoverArt<={tmp / 'art.png'}")
    ffmpeg(out / "tracks.mp4", "-f", "lavfi", "-i", "testsrc=d=1:s=160x120",
           "-f", "lavfi", "-i", "sine=d=1", "-f", "lavfi", "-i", "sine=frequency=800:d=1",
           "-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "libx264", "-c:a", "aac",
           "-timecode", "01:00:00:00", *MDTA, *title)
    fragment = "+use_metadata_tags+frag_keyframe+empty_moov"
    clip("fragment.mp4", "-movflags", "frag_keyframe+empty_moov", *title)
    clip("fragment-mdta.mp4", "-movflags", fragment, *title)
    clip("hevc.mp4", "-c:v", "libx265", "-x265-params", "log-level=none",
         "-movflags", fragment, *title)

    shared = metadata("title=Original", "category=Footage", "purl=https://example.com/a",
                      "yt_dlp_id=12345")
    clip("convert.mp4", *MDTA, *shared)
    annotate(out / "convert.mp4", "-XMP-iptcExt:PersonInImage=Person One",
             "-XMP-iptcExt:PersonInImage=Person Two", "-xmp:Rating=4",
             "-XMP-iptcExt:LocationCreatedCity=Lisbon")
    attachment = tmp / "attachment.json"
    attachment.write_text('{"id": "fixture"}')
    clip("attachment.mkv", "-attach", attachment, "-metadata:s:t", "mimetype=application/json",
         *shared)
    ffmpeg(out / "live.mkv", "-i", out / "attachment.mkv", "-map", "0:v", "-map", "0:a",
           "-c", "copy", "-live", "1", "-f", "matroska")
    subprocess.run(["mkvmerge", "-q", "-o", out / "merged.mkv", "--title", "Original",
                    out / "tagged.mp4"], check=True)

    # Static colour keeps the 70-second portrait sample small.
    def video(name, *tags, portrait=False):
        source = "color=black:s=1080x1920:r=25:d=70" if portrait else "testsrc=s=320x180:r=25:d=1"
        flags = MDTA if name.endswith(".mp4") else []
        ffmpeg(out / name, "-f", "lavfi", "-i", source, "-c:v", "libx264", *flags, *metadata(*tags))

    actor = ["title=Some Title", "category=Adult", "actors=Alice, Bob", "channel=Studio",
             "keywords=one,two", "rating=4"]
    video("rename.mkv", *actor)
    video("rename.mp4", *actor, "orientation=Gay")
    video("portrait.mp4", "category=Footage", "title=Beach", "actors=Sam",
          "date=2025-02-02T12:23:44Z", portrait=True)
    video("loud.mp4", "title=Loud", "actors=Sam", "category=Adult")
    video("bare.mp4")
    clip("one.mp4", *metadata("title=One"))
    clip("two.mov", *metadata("title=Two"))


def replay(out, tmp, frontload):
    out.mkdir()
    subprocess.run(["cargo", "test", "--locked", "-p", "frontload", "--test", "tagform"],
                   cwd=frontload, env=dict(os.environ, TAGFORM_M1_DIR=str(out / "m1")), check=True)
    ocean = out / "m1/ocean.mp4"
    for name, title in [("ocean.mp4", "Sea"), ("segment.mkv", "Bay")]:
        suffix = Path(name).suffix
        flags = MDTA if suffix == ".mp4" else []
        ffmpeg(out / ("queued" + suffix), "-i", out / "m1" / name, "-map", "0", "-c", "copy",
               *metadata("category=Adult", "title=" + title), *flags)

    def transfer(name, *tags):
        flags = [] if name.endswith(".mkv") else MDTA
        ffmpeg(out / name, "-i", ocean, "-map_metadata", "-1", "-c", "copy", *flags,
               *metadata(*tags))

    transfer("source.mp4", "actors=Ada, Bea", "artist=Composer", "project=blue",
             "com.example.device=source")
    for ext in ["mp4", "mov", "mkv"]:
        transfer("target." + ext, "artist=Local", "origin=Keep", "actors=Old",
                 "com.example.device=local")
    annotate(out / "target.mp4", "-XMP-iptcExt:PersonInImage=Old")
    transfer("full.mkv", "title=Keep")
    shutil.copyfile(out / "source.mp4", out / "rights.mp4")
    annotate(out / "rights.mp4", "-XMP-dc:Rights=Archive")
    (tmp / "chapters.txt").write_text(
        ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=500\ntitle=First\n"
        "[CHAPTER]\nTIMEBASE=1/1000\nSTART=500\nEND=1000\ntitle=Last\n")
    (tmp / "caption.srt").write_text("1\n00:00:00,000 --> 00:00:00,500\nCaption\n")
    movie = out / "chapters.mov"
    ffmpeg(movie, "-i", out / "rights.mp4", "-i", tmp / "caption.srt", "-i", tmp / "chapters.txt",
           "-map", "0:v", "-map", "1:s", "-map_chapters", "2", "-c:v", "copy", "-c:s", "mov_text",
           *MDTA, "-timecode", "01:00:00:00", *metadata("title=Old"))
    annotate(movie, "-XMP-dc:Title=Authored", "-XMP-dc:Rights=Reserved",
             "-XMP-iptcExt:LocationCreatedCity=Lisbon")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for the two fixture sets")
    parser.add_argument("--frontload", type=Path, default=ROOT.parent / "frontload")
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir()
    with tempfile.TemporaryDirectory() as temp:
        containers(output / "media", Path(temp))
        replay(output / "replay", Path(temp), args.frontload)
