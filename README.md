# Beehive

Beehive packs an SNES MSU-1 game (the ROM, the `.msu` data file and all its `.pcm` audio
tracks) into a single compressed **`.hive`** file, for an emulation-only fork of the snes9x
libretro core.

MSU-1 packs are often 1–2 GB of uncompressed PCM audio. With lossy audio (Ogg Vorbis) a
`.hive` is usually ~100 MB per game; with lossless audio (FLAC) it's about half the
original size. The game itself is unchanged: it still talks to the MSU-1 chip exactly as on
real hardware, and only the emulator's storage backend is different.

## Status

The packager works, and the emulator core plays `.hive` packs (zstd data, FLAC and Vorbis tracks). Builds for macOS, Windows, ARM64 Linux handhelds and Android come from the fork's CI.

- [x] Container format spec, draft: [SPEC.md](SPEC.md)
- [x] `beehive` packager, command-line tool (in [packager/](packager/))
  - todo: write LOOPSTART tags into FLAC files (Vorbis already has them)
  - todo: spill encoded tracks to disk instead of RAM for huge archival packs
- [ ] snes9x libretro core fork that reads `.hive` files (milestones 1–4 done; 5, hardening, done except the on-device frame-time check): [plan](docs/CORE_PLAN.md), fork at [moroboshi69/snes9x-beehive](https://github.com/moroboshi69/snes9x-beehive) (branch `beehive`)
- [ ] Desktop GUI for the packager

## Building and using the packager

```sh
cd packager
cargo build --release
./target/release/beehive make-test-pack /tmp/fake-game   # fake game for testing
./target/release/beehive pack /tmp/fake-game -p handheld  # writes /tmp/beehive-test.hive
./target/release/beehive info /tmp/beehive-test.hive
./target/release/beehive verify /tmp/beehive-test.hive
```

`pack` always verifies the new file before keeping it.

Presets: `handheld` (Vorbis q4), `balanced` (Vorbis q6), `archival` (FLAC).

## Scope

Beehive is for emulators only. Real SNES hardware and FPGA flash carts keep using the
original uncompressed MSU-1 packs.
