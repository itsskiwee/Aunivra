"""Create a blank Aunivra data volume, never overwrite an existing file."""
from pathlib import Path
import struct
import sys
from zlib import crc32

SECTORS = 256


def create(path: Path):
    image = bytearray(SECTORS * 512)
    for generation in range(2):
        start = generation * 512
        struct.pack_into("<8sI", image, start, b"AUNIFS01", generation)
        struct.pack_into("<I", image, start + 508, crc32(image[start:start + 508]))
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as output:
        output.write(image)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: init-data.py NEW_FILE")
    create(Path(sys.argv[1]))
