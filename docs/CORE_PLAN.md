# Beehive core: implementation plan (snes9x libretro fork)

Fork: <https://github.com/moroboshi69/snes9x-beehive>, branch `beehive`, cloned at
`~/Documents/projects/snes9x-beehive`. Upstream remote: `libretro/snes9x`.

The fork's `AGENTS.md` sets the house rules this plan follows: new code in **C89**, **nothing
allocated during play**, **zero-copy** reads, **every dependency vendored** in the tree,
**every change ships with a test**, and builds for both Linux and Windows (mingw-w64).

## 1. What the existing code gives us

`msu1.c` (a C rewrite matched against ares and the MiSTer RTL) already routes every companion
file through three functions:

```c
msu1_src_open(src, loose_path, pack_path, suffix)   /* loose file, else .msu1 zip entry */
msu1_src_read(src, offset, out, len)                /* offset-addressed */
msu1_src_close(src)
```

Everything above that layer (registers, loop, resume, resampler, save states) works on **byte
offsets into a `.pcm` file**: `AudioPlayOffset = 8 + frame * 4`, `AudioLoopOffset = 8 + loop * 4`.

**Key idea:** a `.hive` track is presented to that layer as a *virtual `.pcm` file* of size
`8 + samples * 4`:

- bytes 0–7: the `MSU1` magic plus the manifest's loop point, synthesised;
- byte offset `8 + 4n`: decoded sample frame `n`.

So the register logic, looping, resume, the Catmull-Rom resampler and the save-state format all
stay untouched. Save states stay compatible between the `.pcm` and `.hive` versions of the same
game, because the offsets are identical.

## 2. New source kind: `MSU1_SRC_HIVE`

`struct msu1_src` gains a third backend next to `loose` and `pack`:

| Source | Read path |
|---|---|
| data, codec `raw` | stored zip entry → direct byte range |
| data, codec `zstd-seekable` | locate frame in seek table → decode that frame into a cached frame buffer → copy bytes out |
| track, codec `pcm` | stored zip entry → direct byte range (already a real `.pcm`) |
| track, codec `flac` | dr_flac, sample-exact seek when the offset isn't the next one |
| track, codec `vorbis` | stb_vorbis, sample-exact seek when the offset isn't the next one |

Decoders keep a "next frame" cursor. Normal playback reads sequentially, so it never seeks; a
seek happens only on the loop jump, resume, or loading a save state.

The open order stays **loose file → `.msu1` pack → `.hive`**. A loose file still overrides, so
someone can swap one track without rebuilding the pack, which matches the existing behaviour.

## 3. Memory rules (no allocation during play)

Track changes happen mid-game, so all buffers are sized **at load time** from the manifest:

- **Map the `.hive` file** read-only (`mmap` / `MapViewOfFile`). The decoders read compressed
  bytes in place, so it's zero-copy and a track change doesn't block on a multi-MB read.
  - Fallback for platforms without mapping: one buffer sized to the largest compressed entry,
    filled when a track starts. That costs one read per track change.
- **stb_vorbis**: opened with a caller-supplied `stb_vorbis_alloc` arena. At load, probe each
  Vorbis track's header for its memory need and allocate the maximum once.
- **dr_flac**: custom allocation callbacks backed by a fixed arena, reset on each track open,
  sized at load from the largest `max block size` in the FLAC STREAMINFO blocks.
- **zstd**: one `ZSTD_DCtx` plus one frame buffer (256 KiB, the packager's frame size; the
  actual maximum is read from the seek table at load).
- **Decode buffer**: one fixed block of PCM frames. `msu1_audio_sample()` already streams
  through an 8 KiB buffer, and decoded audio fills that same window.

## 4. Loading a `.hive` (libretro.cpp)

1. Add `hive` to `valid_extensions`.
2. Call `RETRO_ENVIRONMENT_SET_CONTENT_INFO_OVERRIDE` so `hive` alone gets
   `need_fullpath = true`. RetroArch then hands us the path instead of reading 100 MB into RAM.
   Plain ROMs keep loading from memory as before.
3. In `retro_load_game`, if the content is a hive (detected by **content**: a zip whose first
   entry is `manifest.json` with `"format": "beehive"`, not by extension):
   - open the hive, parse the manifest, and validate it (reject an unknown `version`);
   - read the ROM entry and pass it to `Memory.LoadROMMem()` with the hive's basename;
   - call a new `S9xMSU1SetHive(hive)` **before** `LoadROMMem`, so the existing
     `S9xMSU1ROMExists()` check in `memmap.cpp` finds the MSU-1 media and switches MSU-1 on.
4. Saves (SRAM) and states keep using the hive's basename, so `game.hive` saves as
   `game.srm`.

## 5. New and vendored files

| File | What | Licence |
|---|---|---|
| `beehive.c/.h` | hive open, manifest parsing, entry lookup, source backends (new, C89) | snes9x |
| `json_min.c/.h` | small strict JSON reader for `manifest.json` (new, C89). There's no JSON in this core's libretro-common copy, and AGENTS.md forbids editing that copy | snes9x |
| `deps/stb_vorbis/stb_vorbis.c` | Vorbis decoder, single file | public domain / MIT |
| `deps/dr_libs/dr_flac.h` | FLAC decoder, single header | public domain / MIT-0 |
| `deps/zstd/` | zstd **decompressor only** (`lib/common` + `lib/decompress`) | BSD |

All new sources are added to `Makefile.common`, `jni/Android.mk`, and any other build that lists
`msu1.c`.

- **zstd source:** zstd 1.6.0 is already on disk, inside the Rust `zstd-sys` crate that cargo
  checksum-verified, so it needs no new download.
- **stb_vorbis and dr_flac:** these need downloading from their official GitHub repos
  (nothings/stb, mackron/dr_libs).

## 6. Tests (`tests/beehive_test.c`, C89, drives the core via the libretro API)

The test builds its own `.hive` files in C, as AGENTS.md requires:

- **zstd**: written with *raw blocks* (the zstd format allows uncompressed blocks), so the test
  needs no compressor but still exercises the seek table and frame decoding.
- **FLAC**: written with *verbatim subframes* (also uncompressed, plus CRC-8/CRC-16), so the
  test needs no encoder.
- **Vorbis**: can't be produced without an encoder, so we embed a tiny `.ogg` fixture
  (a few KB, made by `beehive make-test-pack` + `pack`) as a C array. This is an *open question*
  against the "content they generate themselves" rule.

Checks:

1. A `.hive` loads, and MSU-1 is detected.
2. A track decodes bit-identically to the PCM it was built from (`pcm`, `flac`).
3. Data-port reads across zstd frame boundaries return the original bytes.
4. Loop jump: playback past the end continues at exactly the loop sample.
5. Save state taken mid-track, then loaded, gives identical audio from that point.
6. Missing track number → MSU-1 status reports audio error, as on hardware.
7. A loose `-N.pcm` beside the hive overrides that track.
8. The existing `overclock_test` still passes.

Also: `tests/Makefile` hard-codes `.so`. Add `.dylib` detection so `make check` works on macOS.

## 7. Toolchains

- **macOS (local):** `make -C libretro`. Works today (12 s build). Baseline tests pass with
  `CORE=../libretro/snes9x_beehive_libretro.dylib`.
- **Windows:** `brew install mingw-w64`, then `make -C libretro platform=win CC=x86_64-w64-mingw32-gcc ...`.
- **Linux / handheld (R36S, aarch64):** build in Docker or on the R36S buildroot toolchain the
  user already has. CI on GitHub Actions can run the Linux and mingw builds on every push.

## 8. Milestones

1. **Plumbing.** `.hive` recognised; ROM boots from inside it; MSU-1 detected. Tracks stored as
   `pcm` only (zero decode work), data `raw`. *Proves the loading path end to end in RetroArch.*
2. **zstd data file.** FMV and data reads come from the compressed data file.
3. **FLAC tracks.** Archival packs play.
4. **Vorbis tracks.** Handheld packs play, which is the main goal.
5. **Hardening.** Memory mapping, arenas sized at load, the mingw/Linux builds, a frame-time
   check on the R36S.

The packager needs one addition to support milestone 1: a `--audio pcm` / `--data raw` option, so
we can build test packs with no compression.

## 9. Known limits (v1)

- The core's zip reader is 32-bit (no ZIP64), so a `.hive` must stay under 4 GiB. That's fine
  for handheld and balanced packs; only huge archival packs could hit it.
- `.hive` is emulation-only by design.

## 10. Hardening (milestone 5): what was done

- **Memory mapping.** The `.hive` is mapped read-only (`mmap`, or `MapViewOfFile` on desktop
  Windows) in `beehive_map.c`; stb_vorbis and zstd decode in place. Where mapping fails the
  buffers sized at load are used. The core option *Beehive: Read Packs In Place* turns it off;
  the tests run both paths.
- **Arenas sized at load.** dr_flac (counting allocator, then a bump arena) and stb_vorbis (its
  `stb_vorbis_alloc` arena, verified by reopening every track in it) never allocate during play.
- **Damaged tracks.** A track that can't be decoded is marked unplayable: the game sees it
  missing and the on-screen notice counts it; the rest of the pack plays.
- **Symbol prefix.** Every global symbol Beehive adds starts with `beehive_`
  (`beehive_prefix.h`, generated by `tools/make_prefix_h.sh`), so statically linked console builds
  can't collide with RetroArch's own stb_vorbis, dr_flac or zstd. `tests/check_symbols.sh`
  enforces it in CI.
- **Fuzzing.** `tests/fuzz_hive.c` (ASan + UBSan) corrupts seed packs and reads them through all
  three decoders. First run: ~400,000 packs, no report, no hang.
- **Builds.** CI builds and tests Linux x86-64 and a portable ARM64 Linux build (glibc 2.17+,
  C++ runtime linked in, `tools/build_aarch64_linux.sh`), builds Windows (mingw) and Android
  arm64, and uploads the handheld builds as downloadable artifacts.
- **On a real handheld:** the CI ARM64 build on an RK3326 device (ZyperOS) plays the F-Zero (BS)
  Vorbis pack at a steady 60 fps, with no stutter on track changes.

