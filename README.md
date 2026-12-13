# Beehive

Beehive packs a game with streamed audio into a single compressed **`.hive`** file, for
emulation-only forks of two libretro cores:

- **SNES MSU-1** games (the ROM, the `.msu` data file and all its `.pcm` audio tracks), played
  by [Snes9x Beehive](https://github.com/moroboshi69/snes9x-beehive).
- **Mega Drive MSU-MD** games (the `.md` ROM and its `.chd` CD image of music) and
  **Sega CD** games (a `.chd` alone), played by
  [Genesis Plus GX Beehive](https://github.com/moroboshi69/genesis-plus-gx-beehive).

MSU-1 packs are often 1–2 GB of uncompressed PCM audio. With lossy audio (Ogg Vorbis) a
`.hive` is usually ~100 MB per game; with lossless audio (FLAC) it's about half the
original size. The game itself is unchanged: it still talks to the MSU-1 chip exactly as on
real hardware, and only the emulator's storage backend is different.

## Status

The packager works, and the emulator core plays `.hive` packs (zstd data, FLAC and Vorbis tracks). Builds for macOS, Windows, ARM64 Linux handhelds and Android come from the fork's CI.

- [x] Container format spec, draft: [SPEC.md](SPEC.md)
- [x] `beehive` packager, command-line tool (in [packager/](packager/))
- [x] snes9x libretro core fork that reads `.hive` files (all 5 milestones done; 60 fps on an RK3326 handheld): [plan](docs/CORE_PLAN.md), fork at [moroboshi69/snes9x-beehive](https://github.com/moroboshi69/snes9x-beehive) (branch `beehive`)
- [x] Desktop app for the packager, for many games at once (in [gui/](gui/))
- [x] MSU-MD packs (`.md` + `.chd`): packager, spec ([SPEC.md §9](SPEC.md)), and a Genesis Plus GX fork that plays them, at [moroboshi69/genesis-plus-gx-beehive](https://github.com/moroboshi69/genesis-plus-gx-beehive) (branch `beehive`)
- [x] Desktop app: MSU-MD games
- [x] Sega CD packs (`.chd`): packager, spec ([SPEC.md §10](SPEC.md)), the desktop app, and the same Genesis Plus GX fork

## Building and using the packager

```sh
cargo build --release -p beehive
./target/release/beehive make-test-pack /tmp/fake-game   # fake game for testing
./target/release/beehive pack /tmp/fake-game -p handheld  # writes /tmp/beehive-test.hive
./target/release/beehive info /tmp/beehive-test.hive
./target/release/beehive verify /tmp/beehive-test.hive
```

`pack` always verifies the new file before keeping it.

While packing, encoded tracks wait on disk in a `Game.hive.tracks` folder next to the output,
so memory use no longer grows with the size of the pack (an archival F-Zero pack went from
3.2 GB to 0.6 GB). The folder is removed when packing ends, whether it worked, failed or was cancelled.

Presets: `handheld` (Vorbis q4), `balanced` (Vorbis q6), `archival` (FLAC).

`pack` takes a game's folder, its `.msu` file, or for MSU-MD its `.md` or `.chd` file.

## MSU-MD (Mega Drive)

```sh
./target/release/beehive pack "Sonic The Hedgehog (USA, Europe) (MSU-MD).md"
```

The `.md` and the `.chd` with the same name become one `.hive`: the ROM goes in as-is and
every CD audio track becomes Ogg Vorbis (`handheld` or `balanced`; Genesis Plus GX has no FLAC
decoder, so `archival` is refused). The disc's table of contents goes in the manifest, so the
core presents exactly the same disc. Most MSU-MD discs are audio only; a data track, if
there is one, is kept as-is.

To play a pack, load it with the Genesis Plus GX Beehive core. Like any MSU-MD game it needs
a Sega CD BIOS (`bios_CD_U.bin`, `bios_CD_E.bin` or `bios_CD_J.bin`) in RetroArch's system
folder.

## Sega CD

```sh
./target/release/beehive pack "Sonic CD (Europe).chd"
```

A `.chd` with no Mega Drive ROM of the same name next to it is packed as a Sega CD game if
its first track is a Sega CD data track (other discs are skipped when you pack a folder).
The data track is compressed with seekable zstd (`--zstd-level`, 19 by default), after
dropping each sector's 304 bytes of sync, header and error correction when every sector is
plain Mode 1, as on every Sega CD disc so far; the CD audio tracks become Ogg Vorbis as for
MSU-MD. A pack is usually a quarter of the `.chd`: Sonic CD goes from 333 MB to 81 MB.

The Genesis Plus GX Beehive core boots a Sega CD pack like the `.chd`, with the BIOS for the
game's region (`bios_CD_U.bin`, `bios_CD_E.bin` or `bios_CD_J.bin`). For a game on several
discs, pack each disc and list the packs in an `.m3u` file, as you would the `.chd` files.

## The desktop app

The Beehive app packs many games in one go. Choose (or drop onto the window) a folder or an
`.msu` file. Every `.msu` it finds is one game: that game's ROM (same name, `.sfc` or `.smc`)
and its `-N.pcm` tracks become one `.hive` in the destination folder you pick. "Include
subfolders" also searches the folders inside. Each game shows its track count, music length
and an estimate of the pack size for the chosen preset; untick any you don't want. Files
that can't be used (an `.msu` with no ROM next to it, say) are listed with the reason.

Dropping a `.hive` on the window checks it, like `beehive verify`.

Build it (needs Rust and the Tauri CLI: `cargo install tauri-cli --version "^2"`):

```sh
cargo run -p beehive-gui      # run it from source
gui/make_dmg.sh               # target/release/bundle/macos/Beehive.app and a .dmg
```

The app isn't signed with an Apple Developer ID, so on another Mac the first launch needs
right-click → Open.

## Scope

Beehive is for emulators only. Real SNES hardware and FPGA flash carts keep using the
original uncompressed MSU-1 packs.
