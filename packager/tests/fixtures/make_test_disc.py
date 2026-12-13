#!/usr/bin/env python3
"""Makes test-disc.chd: a tiny fake MSU-MD disc (NOT a real game) for the packager tests.

Track 1: data, 40 sectors of MODE1/2048 with a recognisable pattern.
Track 2: 1.0 s of 440 Hz, after a 2 s silent PREGAP (not stored in the image).
Track 3: 0.6 s of 660 Hz, with a 0.5 s pregap stored in the image (INDEX 00), filled with
         a distinct 110 Hz tone so a test can tell if it leaks into the track.
Track 4: 1.3 s of a two-tone chord, no pregap.

Also makes test-disc-audio.chd, laid out like real MSU-MD discs, which are
often audio only: track 1 is 0.4 s of 220 Hz, track 2 is 0.8 s of 880 Hz.

Also makes test-segacd.chd, a fake Sega CD disc: track 1 is 300 raw (2352-byte) Mode 1
sectors whose user data starts with "SEGADISCSYSTEM", then two audio tracks after 2 s
pregaps, like real Sega CD discs. test-segacd-mode2.chd is the same with sector 7 marked
Mode 2, so a packer must keep that track raw.

Also makes test-pcecd.chd, a fake PC Engine CD (see pcecd() below).

Needs chdman (MAME tools). Usage: make_test_disc.py OUTDIR
"""
import math, os, struct, subprocess, sys

RATE = 44100
SECTOR = 2352            # one CD audio sector = 588 stereo frames

def tone(seconds, freqs, amp=0.3):
    frames = int(round(seconds * 75)) * 588   # whole sectors
    out = bytearray()
    for n in range(frames):
        t = n / RATE
        v = sum(math.sin(2 * math.pi * f * t) for f in freqs) / len(freqs)
        l = int(v * amp * 32767)
        r = int(v * amp * 0.8 * 32767)
        out += struct.pack("<hh", l, r)
    return bytes(out)

out = sys.argv[1]
os.makedirs(out, exist_ok=True)

data = bytearray()
for s in range(40):
    sector = bytearray((s * 7 + i) & 0xFF for i in range(2048))
    sector[:16] = b"SEGADISCSYSTEM  " if s == 0 else sector[:16]
    data += sector
open(os.path.join(out, "data.iso"), "wb").write(data)

t2 = tone(1.0, [440.0])
pre3 = tone(0.5, [110.0])
t3 = tone(0.6, [660.0])
t4 = tone(1.3, [261.6, 329.6, 392.0])
open(os.path.join(out, "t2.bin"), "wb").write(t2)
open(os.path.join(out, "t3.bin"), "wb").write(pre3 + t3)
open(os.path.join(out, "t4.bin"), "wb").write(t4)

def msf(sectors):
    return "%02d:%02d:%02d" % (sectors // 4500, sectors // 75 % 60, sectors % 75)

cue = f'''FILE "data.iso" BINARY
  TRACK 01 MODE1/2048
    INDEX 01 00:00:00
FILE "t2.bin" BINARY
  TRACK 02 AUDIO
    PREGAP 00:02:00
    INDEX 01 00:00:00
FILE "t3.bin" BINARY
  TRACK 03 AUDIO
    INDEX 00 00:00:00
    INDEX 01 {msf(len(pre3) // SECTOR)}
FILE "t4.bin" BINARY
  TRACK 04 AUDIO
    INDEX 01 00:00:00
'''
open(os.path.join(out, "test-disc.cue"), "w").write(cue)
subprocess.run(["chdman", "createcd", "-f", "-i", os.path.join(out, "test-disc.cue"),
                "-o", os.path.join(out, "test-disc.chd")], check=True, stdout=subprocess.DEVNULL)
print(os.path.join(out, "test-disc.chd"))

# Audio only, like most real MSU-MD discs.
a1 = tone(0.4, [220.0])
a2 = tone(0.8, [880.0])
open(os.path.join(out, "a1.bin"), "wb").write(a1)
open(os.path.join(out, "a2.bin"), "wb").write(a2)
open(os.path.join(out, "test-disc-audio.cue"), "w").write('''FILE "a1.bin" BINARY
  TRACK 01 AUDIO
    INDEX 01 00:00:00
FILE "a2.bin" BINARY
  TRACK 02 AUDIO
    INDEX 01 00:00:00
''')
subprocess.run(["chdman", "createcd", "-f", "-i", os.path.join(out, "test-disc-audio.cue"),
                "-o", os.path.join(out, "test-disc-audio.chd")], check=True, stdout=subprocess.DEVNULL)
print(os.path.join(out, "test-disc-audio.chd"))

# A fake Sega CD disc: raw Mode 1 data track, then audio.
def raw_sector(lba, user, mode=1):
    m = lba + 150
    header = bytes([0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0,
                    int(str(m // 4500), 16), int(str(m // 75 % 60), 16), int(str(m % 75), 16), mode])
    return header + user + bytes(288)   # EDC/ECC left zero: emulators never read them

def segacd(name, mode2_sector=None):
    data = bytearray()
    for s in range(300):
        user = bytearray(((s * 13 + i * 7) ^ (i >> 3)) & 0xFF for i in range(2048))
        if s == 0:
            user[:16] = b"SEGADISCSYSTEM  "
        data += raw_sector(s, bytes(user), 2 if s == mode2_sector else 1)
    open(os.path.join(out, name + "-data.bin"), "wb").write(data)
    open(os.path.join(out, name + "-t2.bin"), "wb").write(tone(0.7, [330.0]))
    open(os.path.join(out, name + "-t3.bin"), "wb").write(tone(0.5, [550.0]))
    open(os.path.join(out, name + ".cue"), "w").write(f'''FILE "{name}-data.bin" BINARY
  TRACK 01 MODE1/2352
    INDEX 01 00:00:00
FILE "{name}-t2.bin" BINARY
  TRACK 02 AUDIO
    PREGAP 00:02:00
    INDEX 01 00:00:00
FILE "{name}-t3.bin" BINARY
  TRACK 03 AUDIO
    PREGAP 00:02:00
    INDEX 01 00:00:00
''')
    subprocess.run(["chdman", "createcd", "-f", "-i", os.path.join(out, name + ".cue"),
                    "-o", os.path.join(out, name + ".chd")], check=True, stdout=subprocess.DEVNULL)
    print(os.path.join(out, name + ".chd"))

segacd("test-segacd")
segacd("test-segacd-mode2", mode2_sector=7)

# A fake PC Engine CD, laid out like real ones: track 1 audio, then a raw Mode 1 data
# track whose 225-sector pregap is stored in the image (75 silent sectors, then empty
# Mode 1 sectors, which a player generates the same way, so a packer can leave them out),
# an audio track whose stored pregap holds a tone (which must be kept), a second data
# track ending in an all-zero sector (which can't be rebuilt from its user data), and a
# last audio track after an unstored pregap. Sectors carry real EDC/ECC.
def edc_ecc_tables():
    f, b, edc = [0] * 256, [0] * 256, [0] * 256
    for i in range(256):
        j = (i << 1) ^ (0x11D if i & 0x80 else 0)
        f[i] = j & 0xFF
        b[i ^ (j & 0xFF)] = i
        e = i
        for _ in range(8):
            e = (e >> 1) ^ (0xD8018001 if e & 1 else 0)
        edc[i] = e
    return f, b, edc
ECC_F, ECC_B, EDC = edc_ecc_tables()

def mode1_sector(lba, user):
    m = lba + 150
    bcd = lambda v: (v // 10) << 4 | v % 10
    s = bytearray([0] + [0xFF] * 10 + [0, bcd(m // 4500), bcd(m // 75 % 60), bcd(m % 75), 1]) + bytearray(user) + bytearray(288)
    e = 0
    for byte in s[:2064]:
        e = (e >> 8) ^ EDC[(e ^ byte) & 0xFF]
    s[2064:2068] = struct.pack("<I", e)
    for majors, minors, mult, inc, dest in ((86, 24, 2, 86, 0x81C), (52, 43, 86, 88, 0x8C8)):
        size = majors * minors
        for major in range(majors):
            index = (major >> 1) * mult + (major & 1)
            a = b = 0
            for _ in range(minors):
                v = s[12 + index]
                index += inc
                if index >= size:
                    index -= size
                a ^= v
                b ^= v
                a = ECC_F[a]
            a = ECC_B[ECC_F[a] ^ b]
            s[dest + major] = a
            s[dest + major + majors] = a ^ b
    return bytes(s)

def pcecd(name):
    t1 = tone(1.0, [440.0])
    lba = len(t1) // SECTOR
    def data_track(start, count, seed, zero_last=False):
        out = bytearray()
        for i in range(225):   # stored pregap: 75 silent, then 150 empty Mode 1
            out += bytes(SECTOR) if i < 75 else mode1_sector(start + i, bytes(2048))
        for j in range(count):
            user = bytearray(((j * 17 + k * 5 + seed) ^ (k >> 2)) & 0xFF for k in range(2048))
            if seed == 1 and j == 1:
                user[32:32 + 23] = b"PC Engine CD-ROM SYSTEM"
            out += bytes(SECTOR) if zero_last and j == count - 1 else mode1_sector(start + 225 + j, bytes(user))
        return bytes(out)
    d2 = data_track(lba, 40, 1)
    lba += len(d2) // SECTOR
    pre3, t3 = tone(2.0, [110.0]), tone(0.6, [660.0])
    lba += (len(pre3) + len(t3)) // SECTOR
    d4 = data_track(lba, 30, 2, zero_last=True)
    t5 = tone(0.5, [550.0])
    files = {"t1": t1, "d2": d2, "t3": pre3 + t3, "d4": d4, "t5": t5}
    for k, v in files.items():
        open(os.path.join(out, f"{name}-{k}.bin"), "wb").write(v)
    open(os.path.join(out, name + ".cue"), "w").write(f'''FILE "{name}-t1.bin" BINARY
  TRACK 01 AUDIO
    INDEX 01 00:00:00
FILE "{name}-d2.bin" BINARY
  TRACK 02 MODE1/2352
    INDEX 00 00:00:00
    INDEX 01 00:03:00
FILE "{name}-t3.bin" BINARY
  TRACK 03 AUDIO
    INDEX 00 00:00:00
    INDEX 01 {msf(len(pre3) // SECTOR)}
FILE "{name}-d4.bin" BINARY
  TRACK 04 MODE1/2352
    INDEX 00 00:00:00
    INDEX 01 00:03:00
FILE "{name}-t5.bin" BINARY
  TRACK 05 AUDIO
    PREGAP 00:02:00
    INDEX 01 00:00:00
''')
    subprocess.run(["chdman", "createcd", "-f", "-i", os.path.join(out, name + ".cue"),
                    "-o", os.path.join(out, name + ".chd")], check=True, stdout=subprocess.DEVNULL)
    print(os.path.join(out, name + ".chd"))

pcecd("test-pcecd")
