#!/usr/bin/env python3
"""Generate redistributable test patterns for the two reported legacy workloads."""
import argparse
from pathlib import Path
import struct
import subprocess


def chunk(tag, data):
    return tag + struct.pack("<I", len(data)) + data + bytes(len(data) & 1)


def chunks(data, start, end):
    while start + 8 <= end:
        tag, size = struct.unpack_from("<4sI", data, start)
        stop = start + 8 + size
        assert stop <= end
        yield tag, start, stop
        start = stop + (size & 1)


def opendml(source):
    layout = list(chunks(source, 12, len(source)))
    movi = next(at for kind, at, _ in layout if kind == b"LIST" and source[at+8:at+12] == b"movi")
    _, idx, end = next(part for part in layout if part[0] == b"idx1")
    records = list(struct.iter_unpack("<4sIII", source[idx+8:end]))
    split = next(i for i, (tag, flags, _, _) in enumerate(records)
                 if i >= len(records)//2 and tag == b"00dc" and flags & 16)
    prefixes = bytearray(source[:movi])
    stream_tags = (b"00dc", b"01wb")

    def section(records, movi_list, first):
        body = bytearray(b"movi")
        leaves = {tag: [] for tag in stream_tags}
        idx1 = bytearray()
        for tag, flags, position, size in records:
            original = movi+8+position
            assert source[original:original+4] == tag
            idx1 += struct.pack("<4sIII", tag, flags, len(body), size)
            leaves[tag].append((len(body)+8, size if flags & 16 else size | (1 << 31)))
            body += source[original:original+8+size+(size&1)]
        metadata = {}
        for lane, (tag, entries) in enumerate(leaves.items()):
            index = struct.pack("<HBBI4sQI", 2, 0, 1, len(entries), tag, movi_list, 0)
            index += b"".join(struct.pack("<II", *entry) for entry in entries)
            leaf = chunk(f"ix{lane:02d}".encode(), index)
            metadata[tag] = (movi_list+len(body), len(leaf), len(entries))
            body += leaf
        return chunk(b"LIST", body) + (chunk(b"idx1", idx1) if first else b""), metadata

    first, a = section(records[:split], movi+8, True)
    second, b = section(records[split:], movi+len(first)+20, False)
    struct.pack_into("<I", prefixes, 4, len(prefixes)+len(first)-8)
    for tag in stream_tags:
        start = prefixes.index(struct.pack("<HBBI4s", 4, 0, 0, 0, tag))
        assert prefixes[start-8:start-4] == b"JUNK"
        prefixes[start-8:start-4] = b"indx"
        struct.pack_into("<I", prefixes, start+4, 2)
        struct.pack_into("<QIIQII", prefixes, start+24, *a[tag], *b[tag])
    odml = prefixes.index(b"odmldmlh")
    prefixes[odml-8:odml-4] = b"LIST"
    struct.pack_into("<I", prefixes, odml+12, sum(r[0] == b"00dc" for r in records))
    return bytes(prefixes) + first + chunk(b"RIFF", b"AVIX" + second)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    parser.add_argument("--seconds", type=int, default=30)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    for kind, size, codec, tag, audio in (
        ("xvid", "240x320", "mpeg4", "XVID", "libmp3lame"),
        ("mjpeg", "320x240", "mjpeg", "MJPG", "pcm_s16le"),
    ):
        dest = args.output / f"legacy-{kind}.avi"
        subprocess.run(["ffmpeg", "-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi",
                        "-i", f"testsrc2=size={size}:rate=15", "-f", "lavfi", "-i",
                        "sine=frequency=660:sample_rate=44100", "-t", str(args.seconds),
                        "-c:v", codec, "-vtag", tag, "-threads:v", "1", "-q:v", "9", "-g", "15",
                        "-c:a", audio, "-ac", "1", "-reserve_index_space", "4096", str(dest)], check=True)
        if kind == "xvid":
            (args.output / "legacy-extended.avi").write_bytes(opendml(dest.read_bytes()))
    subprocess.run(["ffmpeg", "-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i",
                    "testsrc2=size=320x240:rate=15", "-f", "lavfi", "-i",
                    "sine=frequency=660:sample_rate=8000", "-t", str(args.seconds),
                    "-c:v", "mjpeg", "-threads:v", "1", "-vtag", "MJPG", "-q:v", "12",
                    "-af", "asetnsamples=n=4096:p=0", "-c:a", "pcm_u8", "-ac", "1",
                    str(args.output / "legacy-mjpeg-u8.avi")], check=True)
    subprocess.run(["ffmpeg", "-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi",
                    "-i", "testsrc2=size=320x240:rate=15", "-f", "lavfi", "-i",
                    "sine=frequency=660:sample_rate=11024", "-t", str(args.seconds),
                    "-c:v", "mjpeg", "-threads:v", "1", "-vtag", "MJPG", "-pix_fmt", "yuvj422p",
                    "-q:v", "12", "-c:a", "pcm_u8", "-ac", "1",
                    str(args.output / "legacy-mjpeg-11024.avi")], check=True)


if __name__ == "__main__":
    main()
