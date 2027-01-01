"""Write a deterministic test image for the performance job.

    python packaging/ci/make_fixture.py 8 fixture8.bin

The image looks roughly like a calibration file: runs of erased flash (0xFF),
smooth 16-bit tables, and pseudo-random code. The same size always gives the
same bytes, so runs on different days and operating systems are comparable.
"""

import sys


def make(mib):
    size = mib << 20
    out = bytearray(size)
    state = 0x4C54_4544_0000_0001 ^ mib
    block = 4096
    for start in range(0, size, block):
        # xorshift64* picks what kind of block this is.
        state ^= (state >> 12) & 0xFFFFFFFFFFFFFFFF
        state ^= (state << 25) & 0xFFFFFFFFFFFFFFFF
        state ^= (state >> 27) & 0xFFFFFFFFFFFFFFFF
        r = (state * 0x2545F4914F6CDD1D) & 0xFFFFFFFFFFFFFFFF
        kind = r % 8
        end = min(start + block, size)
        if kind < 2:
            out[start:end] = b"\xFF" * (end - start)
        elif kind < 4:
            base = (r >> 8) & 0x3FFF
            step = 1 + ((r >> 24) & 0x3F)
            for i in range(start, end - 1, 2):
                v = (base + step * ((i - start) // 2)) & 0xFFFF
                out[i] = v >> 8
                out[i + 1] = v & 0xFF
        else:
            x = r | 1
            for i in range(start, end):
                x ^= (x << 13) & 0xFFFFFFFF
                x ^= x >> 17
                x ^= (x << 5) & 0xFFFFFFFF
                out[i] = x & 0xFF
    return bytes(out)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    mib, path = int(sys.argv[1]), sys.argv[2]
    data = make(mib)
    with open(path, "wb") as f:
        f.write(data)
    print("wrote %s: %d bytes" % (path, len(data)))
