#!/usr/bin/env python3
"""Build a tiny, synthetic ISO 9660 demo disc and its raw BIN/CUE wrapper.

This exists only to produce a neutral test image for screenshots and manual
checks. It does not read or modify any game image. Run with:

    python -I scripts/make_demo_disc.py <output-directory>
"""

from __future__ import annotations

import os
import struct
import sys

SECTOR = 2048
PVD_SECTOR = 16
TERMINATOR_SECTOR = 17
PATH_L_SECTOR = 18
PATH_M_SECTOR = 19
ROOT_SECTOR = 20
README_SECTOR = 21
DATA_DIR_SECTOR = 22
LICENSE_SECTOR = 23
MEDIA_DIR_SECTOR = 24
DEMO_SECTOR = 25

DATE7 = bytes([126, 12, 14, 10, 0, 0, 0])
DATE17 = b"2026121410000000\x00"


def both16(value: int) -> bytes:
    return struct.pack("<H", value) + struct.pack(">H", value)


def both32(value: int) -> bytes:
    return struct.pack("<I", value) + struct.pack(">I", value)


def dir_record(name: bytes, extent: int, size: int, is_dir: bool) -> bytes:
    length = 33 + len(name)
    if length % 2:
        length += 1
    rec = bytearray(length)
    rec[0] = length
    rec[2:10] = both32(extent)
    rec[10:18] = both32(size)
    rec[18:25] = DATE7
    rec[25] = 0x02 if is_dir else 0x00
    rec[28:32] = both16(1)
    rec[32] = len(name)
    rec[33 : 33 + len(name)] = name
    return bytes(rec)


def directory_data(entries: list[bytes]) -> bytes:
    data = b"".join(entries)
    if len(data) > SECTOR:
        raise ValueError("directory does not fit in one sector")
    return data.ljust(SECTOR, b"\x00")


def text_file(name: bytes, content: bytes) -> tuple[bytes, bytes]:
    return dir_record(name, 0, len(content), False), content


def build_iso() -> bytes:
    # The file records need their sector locations, so build the content first.
    readme = b"TRAY DEMO DISC\n\nThis is a synthetic disc image used for documentation and manual testing.\n"
    license_text = b"Demo content only. Not a real license.\n"
    demo = (b"TRAY DEMO DATA\n" * 16)
    data_note = b"Synthetic demos live here.\n"
    media_note = b"Media files would live here.\n"

    # One more sector for a file inside DATA, so the root listing has a file
    # behind the directory as well.
    data_file_sector = 26
    media_file_sector = 27
    total = 28

    root_entries = [
        dir_record(b"\x00", ROOT_SECTOR, SECTOR, True),
        dir_record(b"\x01", ROOT_SECTOR, SECTOR, True),
        dir_record(b"README.TXT;1", README_SECTOR, len(readme), False),
        dir_record(b"LICENSE.TXT;1", LICENSE_SECTOR, len(license_text), False),
        dir_record(b"DATA", DATA_DIR_SECTOR, SECTOR, True),
        dir_record(b"MEDIA", MEDIA_DIR_SECTOR, SECTOR, True),
        dir_record(b"DEMO.DAT;1", DEMO_SECTOR, len(demo), False),
    ]
    root = directory_data(root_entries)

    data_dir = directory_data(
        [
            dir_record(b"\x00", DATA_DIR_SECTOR, SECTOR, True),
            dir_record(b"\x01", ROOT_SECTOR, SECTOR, True),
            dir_record(b"NOTE.TXT;1", data_file_sector, len(data_note), False),
        ]
    )
    media_dir = directory_data(
        [
            dir_record(b"\x00", MEDIA_DIR_SECTOR, SECTOR, True),
            dir_record(b"\x01", ROOT_SECTOR, SECTOR, True),
            dir_record(b"MEDIA.TXT;1", media_file_sector, len(media_note), False),
        ]
    )

    path_l = bytearray(10)
    path_l[0] = 1
    path_l[2:6] = struct.pack("<I", ROOT_SECTOR)
    path_l[6:8] = struct.pack("<H", 1)
    path_l[8] = 0
    path_m = bytearray(10)
    path_m[0] = 1
    path_m[2:6] = struct.pack(">I", ROOT_SECTOR)
    path_m[6:8] = struct.pack(">H", 1)
    path_m[8] = 0

    pvd = bytearray(SECTOR)
    pvd[0] = 1
    pvd[1:6] = b"CD001"
    pvd[6] = 1
    pvd[8:40] = b" " * 32
    pvd[40:72] = b"DEMO_DISC".ljust(32, b" ")
    pvd[80:88] = both32(total)
    pvd[120:124] = both16(1)
    pvd[124:128] = both16(1)
    pvd[128:132] = both16(SECTOR)
    pvd[132:140] = both32(10)
    pvd[140:144] = struct.pack("<I", PATH_L_SECTOR)
    pvd[148:152] = struct.pack(">I", PATH_M_SECTOR)
    pvd[156:190] = dir_record(b"\x00", ROOT_SECTOR, SECTOR, True)
    pvd[190:318] = b" " * 128
    pvd[318:446] = b" " * 128
    pvd[446:574] = b" " * 128
    pvd[574:702] = b" " * 128
    pvd[702:739] = b" " * 37
    pvd[739:776] = b" " * 37
    pvd[776:813] = b" " * 37
    pvd[813:830] = DATE17
    pvd[830:847] = DATE17
    pvd[847:864] = b"0" * 16 + b"\x00"
    pvd[864:881] = b"0" * 16 + b"\x00"
    pvd[881] = 1

    terminator = bytearray(SECTOR)
    terminator[0] = 255
    terminator[1:6] = b"CD001"
    terminator[6] = 1

    image = bytearray(total * SECTOR)

    def put(sector: int, data: bytes) -> None:
        image[sector * SECTOR : sector * SECTOR + len(data)] = data

    put(PVD_SECTOR, bytes(pvd))
    put(TERMINATOR_SECTOR, bytes(terminator))
    put(PATH_L_SECTOR, bytes(path_l).ljust(SECTOR, b"\x00"))
    put(PATH_M_SECTOR, bytes(path_m).ljust(SECTOR, b"\x00"))
    put(ROOT_SECTOR, root)
    put(README_SECTOR, readme.ljust(SECTOR, b"\x00"))
    put(DATA_DIR_SECTOR, data_dir)
    put(LICENSE_SECTOR, license_text.ljust(SECTOR, b"\x00"))
    put(MEDIA_DIR_SECTOR, media_dir)
    put(DEMO_SECTOR, demo.ljust(SECTOR, b"\x00"))
    put(data_file_sector, data_note.ljust(SECTOR, b"\x00"))
    put(media_file_sector, media_note.ljust(SECTOR, b"\x00"))
    return bytes(image)


def msf(lba: int) -> bytes:
    frames = lba + 150
    return bytes([frames // 4500, (frames % 4500) // 75, frames % 75])


def wrap_raw(image: bytes) -> bytes:
    sync = b"\x00" + b"\xff" * 10 + b"\x00"
    out = bytearray()
    for lba in range(len(image) // SECTOR):
        data = image[lba * SECTOR : (lba + 1) * SECTOR]
        out += sync + msf(lba) + b"\x01" + data + b"\x00" * 288
    return bytes(out)


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: make_demo_disc.py <output-directory>", file=sys.stderr)
        return 2
    out_dir = sys.argv[1]
    os.makedirs(out_dir, exist_ok=True)
    image = build_iso()
    raw = wrap_raw(image)
    with open(os.path.join(out_dir, "Demo Disc.iso"), "wb") as f:
        f.write(image)
    with open(os.path.join(out_dir, "Demo Disc.bin"), "wb") as f:
        f.write(raw)
    with open(os.path.join(out_dir, "Demo Disc.cue"), "w", encoding="ascii", newline="\n") as f:
        f.write('FILE "Demo Disc.bin" BINARY\n')
        f.write("  TRACK 01 MODE1/2352\n")
        f.write("    INDEX 01 00:00:00\n")
    print(f"wrote Demo Disc.iso ({len(image)} bytes), Demo Disc.bin ({len(raw)} bytes), Demo Disc.cue")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
