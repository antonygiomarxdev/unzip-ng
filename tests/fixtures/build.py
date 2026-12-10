"""Build the zip fixtures for the differential tests.

Run `python tests/fixtures/build.py`.  The archives are written next to this
file, so the working directory does not matter.  Standard library only: no
`zip` tool is needed.

Every member is written with `ZipFile.writestr` from an explicit `ZipInfo`
with a fixed timestamp, a Unix `create_system` and a fixed mode, never from a
file on disk.  The bytes therefore do not depend on the machine, and running
the script twice produces byte-identical archives.
"""

from __future__ import annotations

import io
import struct
import zipfile
from collections.abc import Iterable
from pathlib import Path

HERE = Path(__file__).resolve().parent

# Fixed timestamp for every member: 2020-01-02 03:04:05.  The DOS timestamp
# stores seconds in 2-second units, so a reader sees 03:04:04 back.
DATE_TIME = (2020, 1, 2, 3, 4, 5)

# create_system 3 is Unix.  On Windows `ZipInfo` defaults to 0 (MS-DOS), and
# unzip then ignores the Unix mode bits.
UNIX = 3

REGULAR_FILE = 0o100644
EXECUTABLE_FILE = 0o100755
DIRECTORY = 0o040755
SYMLINK = 0o120777
MSDOS_DIRECTORY_FLAG = 0x10

# Local file header, 30 bytes:
#   signature, version needed, flags, method, time, date,
#   crc32, compressed size, uncompressed size, name length, extra length.
LOCAL_HEADER = struct.Struct("<4s5H3L2H")
LOCAL_HEADER_SIGNATURE = b"PK\x03\x04"


def _info(
    name: str,
    mode: int,
    *,
    compress_type: int = zipfile.ZIP_DEFLATED,
    directory: bool = False,
) -> zipfile.ZipInfo:
    info = zipfile.ZipInfo(name, date_time=DATE_TIME)
    info.create_system = UNIX
    info.compress_type = compress_type
    info.external_attr = mode << 16
    if directory:
        info.external_attr |= MSDOS_DIRECTORY_FLAG
    return info


def _file(name: str, data: bytes, mode: int = REGULAR_FILE):
    return _info(name, mode), data


def _directory(name: str):
    assert name.endswith("/")
    return _info(name, DIRECTORY, compress_type=zipfile.ZIP_STORED, directory=True), b""


def _symlink(name: str, target: str):
    return _info(name, SYMLINK, compress_type=zipfile.ZIP_STORED), target.encode()


def _write_zip(
    path: Path,
    members: Iterable[tuple[zipfile.ZipInfo, bytes]],
    comment: bytes = b"",
) -> None:
    path.unlink(missing_ok=True)
    with zipfile.ZipFile(path, "w") as archive:
        for info, data in members:
            archive.writestr(info, data)
        archive.comment = comment


def basic_members():
    return [
        _file("a.txt", b"alpha\n"),
        _file("b.txt", b"bravo\n"),
        _directory("sub/"),
        _file("sub/c.txt", b"charlie\n"),
    ]


def _corrupt_one_byte(archive: bytes, member: str) -> bytes:
    """Flip one bit inside the compressed data of `member`, nothing else."""
    with zipfile.ZipFile(io.BytesIO(archive)) as zf:
        header_offset = zf.getinfo(member).header_offset

    (
        signature,
        _version,
        _flags,
        _method,
        _time,
        _date,
        _crc,
        compressed_size,
        _uncompressed_size,
        name_length,
        extra_length,
    ) = LOCAL_HEADER.unpack_from(archive, header_offset)
    if signature != LOCAL_HEADER_SIGNATURE:
        raise ValueError(f"no local file header for {member} at {header_offset}")

    data_start = header_offset + LOCAL_HEADER.size + name_length + extra_length
    if data_start + compressed_size > len(archive):
        raise ValueError(f"compressed data of {member} runs past the archive")

    # The middle byte of the deflate stream: headers and CRC stay untouched.
    position = data_start + compressed_size // 2
    corrupted = bytearray(archive)
    corrupted[position] ^= 0x01
    return bytes(corrupted)


def main() -> None:
    _write_zip(
        HERE / "basic.zip",
        basic_members(),
    )
    _write_zip(
        HERE / "nested.zip",
        [
            _directory("l1/"),
            _file("l1/top.txt", b"top\n"),
            _directory("l1/l2/"),
            _directory("l1/l2/l3/"),
            _file("l1/l2/l3/deep.txt", b"deep\n"),
        ],
    )
    _write_zip(
        HERE / "with-symlink.zip",
        [
            _file("target.txt", b"target\n"),
            _symlink("link.txt", "target.txt"),
        ],
    )
    _write_zip(
        HERE / "exec.zip",
        [
            _file("run.sh", b"#!/bin/sh\necho hi\n", EXECUTABLE_FILE),
        ],
    )
    _write_zip(
        HERE / "empty-dir.zip",
        [
            _directory("empty/"),
            _file("keep.txt", b"keep\n"),
        ],
    )
    _write_zip(
        HERE / "comment.zip",
        [
            _file("a.txt", b"alpha\n"),
        ],
        comment=b"fixture comment",
    )

    corrupt_path = HERE / "corrupt.zip"
    corrupt_path.unlink(missing_ok=True)
    corrupt_path.write_bytes(_corrupt_one_byte((HERE / "basic.zip").read_bytes(), "a.txt"))

    not_a_zip_path = HERE / "not-a-zip.zip"
    not_a_zip_path.unlink(missing_ok=True)
    not_a_zip_path.write_bytes(b"this is not a zip file\n")


if __name__ == "__main__":
    main()
