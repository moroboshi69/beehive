# Beehive

Beehive packs an SNES MSU-1 game (the ROM, the `.msu` data file and all its `.pcm` audio
tracks) into a single compressed **`.hive`** file, for an emulation-only fork of the snes9x
libretro core.

MSU-1 packs are often 1–2 GB of uncompressed PCM audio. With lossy audio (Ogg Vorbis) a
`.hive` is usually ~100 MB per game; with lossless audio (FLAC) it's about half the
original size. The game itself is unchanged: it still talks to the MSU-1 chip exactly as on
real hardware, and only the emulator's storage backend is different.

## Status

Early design. Nothing is usable yet.

- [x] Container format spec, draft: [SPEC.md](SPEC.md)
- [ ] `beehive` packager (command-line tool, written in Rust)
- [ ] snes9x libretro core fork that reads `.hive` files
- [ ] Desktop GUI for the packager

## Planned usage

```sh
beehive pack ./MyGame --preset handheld     # writes MyGame.hive
beehive verify MyGame.hive
```

Presets: `handheld` (Vorbis q4), `balanced` (Vorbis q6), `archival` (FLAC).

## Scope

Beehive is for emulators only. Real SNES hardware and FPGA flash carts keep using the
original uncompressed MSU-1 packs.
