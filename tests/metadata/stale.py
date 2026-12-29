"""Change a generated queue fixture after the confirmation screen appears."""

import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "docs/screenshots"))
from shot import run


def steps(keys):
    for key in keys:
        if key == "\r":
            Path("stale.mkv").touch()
        yield key


if __name__ == "__main__":
    run(sys.argv[3:], steps(json.loads(sys.argv[2])), sys.argv[1])
