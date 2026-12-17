# Beehive

Beehive packs a game with streamed audio into a single compressed **`.hive`** file, for
emulation-only forks of four libretro cores:

- **SNES MSU-1** games (the ROM, the `.msu` data file and all its `.pcm` audio tracks), played
  by [Snes9x Beehive](https://github.com/moroboshi69/snes9x-beehive).
- **Mega Drive MSU-MD** games (the `.md` ROM and its CD image of music) and
  **Sega CD** games (a CD image alone), played by
  [Genesis Plus GX Beehive](https://github.com/moroboshi69/genesis-plus-gx-beehive).
- **PC Engine CD** games (a CD image alone), played by
  [Beetle PCE Fast Beehive](https://github.com/moroboshi69/beetle-pce-fast-beehive) or
  [Beetle SuperGrafx Beehive](https://github.com/moroboshi69/beetle-supergrafx-beehive).
- **Saturn** games (a CD image alone), played by
  [YabaSanshiro Beehive](https://github.com/moroboshi69/yabasanshiro-beehive).

MSU-1 packs are often 1–2 GB of uncompressed PCM audio. With lossy audio (Ogg Vorbis) a
`.hive` is usually ~100 MB per game; with lossless audio (FLAC) it's about half the
original size. The game itself is unchanged: it still talks to the MSU-1 chip exactly as on
real hardware, and only the emulator's storage backend is different.

## What MSU-1 is

MSU-1 is an add-on chip for the Super Nintendo that never existed as real hardware in the
1990s. It was designed in the 2010s by byuu, the author of the bsnes emulator. It gives an
SNES game two things the console never had: a data file of up to 4 GB that the game can read
from, and CD-quality streamed music (44.1 kHz, 16-bit stereo). That music can loop and can be
switched track by track while the game plays.

Fans use it to make enhanced versions of SNES games. Most replace the original music with
orchestral, arranged or CD soundtracks, and some add video or voice. An MSU-1 game is a
folder holding:

- the game ROM (`.sfc`), patched to use the chip;
- an `.msu` data file, which may be empty;
- one `.pcm` file per music track (`game-1.pcm`, `game-2.pcm`, …). Each is raw,
  uncompressed audio with a small header that marks its loop point.

Emulators such as bsnes and Snes9x play these games, and so do flash carts on a real SNES
(the FXPak Pro, formerly SD2SNES). Because the audio is uncompressed, a single game is often
1–2 GB, which is what Beehive shrinks.

MSU-MD does the same for the Mega Drive / Genesis. The game ROM (`.md`) plays its music
from a CD image beside it (a `.chd`) through the Mega CD's audio, and Beehive packs those
games too.

## Status

The packager and the desktop app work, and the four emulator forks play `.hive` packs (zstd data, FLAC and Vorbis tracks). Builds for macOS, Windows, ARM64 Linux handhelds and Android come from each fork's CI.

- [x] Container format spec, draft: [SPEC.md](SPEC.md)
- [x] `beehive` packager, command-line tool (in [packager/](packager/))
- [x] snes9x libretro core fork that reads `.hive` files (60 fps on an RK3326 handheld), at [moroboshi69/snes9x-beehive](https://github.com/moroboshi69/snes9x-beehive) (branch `beehive`)
- [x] Desktop app for the packager, for many games at once (in [gui/](gui/))
- [x] MSU-MD packs (`.md` + `.chd`): packager, spec ([SPEC.md §9](SPEC.md)), and a Genesis Plus GX fork that plays them, at [moroboshi69/genesis-plus-gx-beehive](https://github.com/moroboshi69/genesis-plus-gx-beehive) (branch `beehive`)
- [x] Desktop app: MSU-MD games
- [x] Desktop app: a Music Player for `.hive` files (playlists, a Library of systems and games, extract), and updates from GitHub
- [x] Sega CD packs (`.chd`): packager, spec ([SPEC.md §10](SPEC.md)), the desktop app, and the same Genesis Plus GX fork
- [x] PC Engine CD packs (`.chd`): packager, spec ([SPEC.md §11](SPEC.md)), the desktop app, and a Beetle PCE Fast fork that plays them, at [moroboshi69/beetle-pce-fast-beehive](https://github.com/moroboshi69/beetle-pce-fast-beehive) (branch `beehive`)
- [x] Built-in CHD writer: any disc game (also PlayStation, Saturn and Dreamcast `.gdi`) can become a `.chd`, the same as chdman makes, with no chdman needed
- [x] Saturn packs (`.cue`, `.iso` or `.chd`): packager, spec ([SPEC.md §13](SPEC.md)), the desktop app, and a YabaSanshiro fork that plays them, at [moroboshi69/yabasanshiro-beehive](https://github.com/moroboshi69/yabasanshiro-beehive) (branch `beehive`)
- [x] PSP discs (`.iso`) become a DVD `.chd`, the same as `chdman createdvd` makes, which PPSSPP plays
- [x] Pictures in packs: box art, title screen and screenshot from libretro-thumbnails, stored inside the `.hive` ([SPEC.md §12](SPEC.md))
- [x] Desktop app: opens and plays `.chd` files as well as `.hive`, and an Info panel for every game
- [x] `beehive verify` and `beehive info` work on `.chd` files too
- [ ] ZyperOS: the SNES, Mega Drive / Sega CD and PC Engine CD cores and the `beehive` tool, offered in [tarikbc/ZyperOS#860](https://github.com/tarikbc/ZyperOS/pull/860)

## Building and using the packager

```sh
cargo build --release -p beehive
./target/release/beehive make-test-pack /tmp/fake-game   # fake game for testing
./target/release/beehive pack /tmp/fake-game -p handheld  # writes /tmp/beehive-test.hive
./target/release/beehive info /tmp/beehive-test.hive
./target/release/beehive verify /tmp/beehive-test.hive
```

`pack` always verifies the new file before keeping it. `-o` names the output: a file, or a
folder to write `<game name>.hive` into (`chd` takes `-o` the same way). `info` and `verify`
also take a `.chd`: `info` lists its tracks and compression, and `verify` reads every block
and checks the disc's SHA-1.

While packing, encoded tracks wait on disk in a `Game.hive.tracks` folder next to the output,
so memory use no longer grows with the size of the pack (an archival F-Zero pack went from
3.2 GB to 0.6 GB). The folder is removed when packing ends, whether it worked, failed or was cancelled.

Audio quality (`-p`), smallest packs first. Sizes are per hour of CD music, measured on Sonic CD:

| `-p` | Audio | About per hour |
|---|---|---|
| `smallest` | Vorbis q−1 | 20 MB |
| `tiny` | Vorbis q1 | 34 MB |
| `small` | Vorbis q2 | 41 MB |
| `handheld` (default) | Vorbis q4 | 55 MB |
| `balanced` | Vorbis q6 | 80 MB |
| `high` | Vorbis q8 | 107 MB |
| `archival` (or `lossless`) | FLAC | 300–380 MB |

The lowest steps are for saving the most space; music gets duller and fuzzier below `handheld`.

`pack` takes a game's folder, its `.msu` file, its `.md` (MSU-MD), or a disc game's CD
image (see [CD images](#cd-images-chd-cue-iso)).

## MSU-MD (Mega Drive)

```sh
./target/release/beehive pack "Sonic The Hedgehog (USA, Europe) (MSU-MD).md"
```

The `.md` and the `.chd` with the same name become one `.hive`: the ROM goes in as-is and
every CD audio track becomes Ogg Vorbis (any step but `archival`: Genesis Plus GX has no FLAC
decoder). The disc's table of contents goes in the manifest, so the
core presents exactly the same disc. Most MSU-MD discs are audio only; a data track, if
there is one, is kept as-is.

To play a pack, load it with the Genesis Plus GX Beehive core. Like any MSU-MD game it needs
a Sega CD BIOS (`bios_CD_U.bin`, `bios_CD_E.bin` or `bios_CD_J.bin`) in RetroArch's system
folder.

## Sega CD

```sh
./target/release/beehive pack "Sonic CD (Europe).chd"
```

A CD image (`.chd`, `.cue` or `.iso`) with no Mega Drive ROM of the same name next to it is packed as a Sega CD game if
its first track is a Sega CD data track (other discs are skipped when you pack a folder).
The data track is compressed with seekable zstd (`--zstd-level`, 19 by default), after
dropping each sector's 304 bytes of sync, header and error correction when every sector is
plain Mode 1, as on every Sega CD disc so far; the CD audio tracks become Ogg Vorbis as for
MSU-MD. A pack is usually a quarter of the `.chd`: Sonic CD goes from 333 MB to 81 MB.

The Genesis Plus GX Beehive core boots a Sega CD pack like the `.chd`, with the BIOS for the
game's region (`bios_CD_U.bin`, `bios_CD_E.bin` or `bios_CD_J.bin`). For a game on several
discs, pack each disc and list the packs in an `.m3u` file, as you would the `.chd` files.

## PC Engine CD

```sh
./target/release/beehive pack "Gate of Thunder (Japan).chd"
```

A CD image alone (`.chd`, `.cue` or `.iso`) is packed as a PC Engine CD game if its first data track is a PC Engine
CD's. All of its data tracks (a disc can have several, anywhere) go into one seekable-zstd
stream, stored as 2048-byte user data whenever a sector's sync, header and error correction
can be rebuilt from it; the few sectors that can't (some discs have blank ones) are kept
whole beside it. The CD audio becomes Ogg Vorbis, as for Sega CD games (no Lossless: Beetle
PCE Fast has no FLAC decoder). A pack is usually a fifth of the `.chd`: Gate of Thunder goes
from 320 MB to 50 MB.

The Beetle PCE Fast Beehive and Beetle SuperGrafx Beehive cores play a pack like the
`.chd`, with the same BIOS (`syscard3.pce`) in RetroArch's system folder: they rebuild every
sector, pregap and sub-channel exactly as they read them from the `.chd`. Multi-disc games work with an `.m3u`
list of packs.

## Saturn

```sh
./target/release/beehive pack "Sonic R (USA, Brazil).cue"
```

A CD image alone (`.chd`, `.cue` or `.iso`) is packed as a Saturn game if its first data
sector starts with the Saturn's boot header. It is laid out like a PC Engine CD pack: the
data track as seekable-zstd 2048-byte user data (with any sector that can't be rebuilt kept
whole), the CD audio as Ogg Vorbis, and the two seconds of silence before each audio track
left out (the core gives them back). Sonic R goes from 652 MB of `.bin` files (441 MB as a
`.chd`) to 68 MB; Panzer Dragoon from 647 MB to 211 MB. The YabaSanshiro Beehive core boots
a pack like the `.chd`, with the same Saturn BIOS, and `.m3u` lists of packs change discs.

## PSP

```sh
./target/release/beehive chd "Game (USA).iso"     # writes "Game (USA).chd"
```

A PSP disc image (an `.iso` whose volume descriptor names the system "PSP GAME") becomes
a DVD `.chd`, as `chdman createdvd` makes one, which PPSSPP plays. Like every `.chd` it is
read back and checked before it takes its name.

## CD images (.chd, .cue, .iso)

Sega CD, PC Engine CD and Saturn games can come as any of these, and pack the same way;
`.cue` + `.bin` (as Redump makes them) and `.chd` are by far the most common. MSU-MD games
come as `.md` + `.chd`. PlayStation and Dreamcast games can't become a `.hive`, but can
become a `.chd` (see below):

- **`.chd`**, as made by chdman.
- **`.cue`** with the files it names: one `.bin` for the whole disc, a `.bin` per track,
  or "ISO + WAV" (data tracks as `.iso`, audio as `.wav`, 16-bit stereo 44.1 kHz). Pick
  or drop the `.cue`; the `.bin`/`.iso`/`.wav` files beside it are found from it.
- **`.iso`** alone: a single data track, so a Sega CD game without its CD audio.

A disc is laid out exactly as in the `.chd` chdman would make from the same files, so a
`.cue` packs to the very same `.hive` as its `.chd` (checked on Sega CD and PC Engine CD
discs, converted with `chdman extractcd`). The one exception is ISO + WAV: an `.iso` holds
only each sector's 2048 bytes of data, so the rare sectors that aren't plain data (some
PC Engine CDs have a few blank ones) can't come back exactly. When a folder holds the same
game as both `.chd` and `.cue`, the `.chd` is used.

Other audio files in a `.cue` (MP3, FLAC, Ogg) aren't supported yet; Beehive says so.

### Making a .chd

```sh
./target/release/beehive chd "Game (USA).cue"     # writes "Game (USA).chd"
```

`beehive chd` turns a `.cue`, `.iso` or Dreamcast `.gdi` into a `.chd` without chdman, and
the result is the same as `chdman createcd` (or `creategd`) makes: the same data SHA-1 and
track list, checked on Saturn and synthetic discs. The new file is read back and checked
before it is kept. In the app, choose `.chd` instead of `.hive` for a game in the Compress
queue; PlayStation, Dreamcast and PSP games can only become a `.chd`.

## The desktop app

The Beehive app makes `.hive` and `.chd` files, keeps them in a library, plays their music
and copies them to a handheld's card. Its four pages are **Music Player**, **Files**,
**Compress** and **Settings** (⌘1–⌘4), with the same habits on all of them: a click chooses
something, ⌘-click adds or removes one, Shift-click takes a run, ⌘A takes everything shown
and Esc lets go; a right-click opens the same menu as the row's ⋯ button, where you clicked;
and what can be undone (removing tracks, deleting a playlist, clearing the Compress list, a
library folder) is done at once, with Undo in the message that follows. Settings › Keyboard
shortcuts lists every key, and a tour shows the three things Beehive does the first time it
opens.

### Music Player

- **The sidebar** works like the Music app's. Its **Library** section has Recently opened,
  Systems and Games; below it are your **playlists**, each with a picture, and New playlist.
  A click shows what's clicked and nothing plays. Both groups fold up with a click on their
  heading.
- **Views.** Recently opened, Systems and Games each show as a **grid** of box art, a
  **list**, or **columns**: systems, then that system's games, then the chosen game's own
  page on the right. Columns are made wider or narrower by dragging their edge (a
  double-click puts one back) and fold up to a thin strip with the ‹ in their heading. Each
  view keeps its own layout and order (name, system, most tracks, longest music, newest,
  recently played); in a grid or list "By system" puts a heading over each system's games,
  and a slider sets the size of the box art.
- **A game's page** (from a click on a game, Open Hive…, a `.hive` or `.chd` dropped on the
  window or double-clicked in Finder) shows its box art (a click opens Info), Play,
  Shuffle, Playlist, Extract, Finder and Info, and two panes: This game (size, space saved,
  music, audio, and a full check of the file like `beehive verify`) and Now playing. Below
  are its tracks; a `.chd`'s CD audio tracks play like a pack's. **Extract…** writes the
  game's files into a folder: the ROM, the data uncompressed (a Sega CD's data track as an
  `.iso`) and the music as `.ogg`/`.flac`, or for an SNES game a playable MSU-1 folder.
- **Tracks.** A click chooses a track and a double-click plays it. Tracks, games and whole
  systems dragged onto a playlist in the sidebar are added to it; the right-click menu adds
  them too, and "New playlist “Lunar”" makes a playlist under a game's name in one click.
- **Playlists** show as a list of tracks or as a grid of their games (a click on a game
  shows its tracks). A click on a playlist's picture picks a game's box art or a picture
  file; a playlist of one game shows that game's box art by itself. In a playlist, chosen
  tracks are dragged to a new place or removed with Delete, and playlists are dragged up or
  down in the sidebar to reorder them. Tracks of a `.hive` opened from Finder join the Main
  Playlist.
- **Search** finds games by name and tracks by name. **Compact lists** in Settings makes
  the rows smaller.
- **The playback bar** on every page shows the playing game's box art (a click opens the
  game), play/pause, previous/next, ±10 seconds, a scrub bar, shuffle, repeat (off, all,
  one track), a sleep timer and the volume; the Mac's media keys work too. A track that
  loops plays its loop twice and fades out (Settings changes this).
- **The dancing bee.** While music plays, the bee in the top-left corner dances to its
  beat. He listens for the tempo and how loud the music is, and picks from 20 moves to
  match: a gentle bob, sway or moonwalk for slow tunes; bounce, the robot, disco or a conga
  line for steady beats; glitches, air guitar and going wild for fast, loud music. Now and
  then, at the loudest moments, he goes all out: a headspin (and a dizzy wobble after it),
  a helicopter take-off, a melt, a beat drop, or he dances so hard he explodes and snaps
  back together. When the music has been paused a while, he dozes off. Settings can turn
  him off, and he keeps still when the Mac's Reduce motion setting is on.

### Files

- **The list** shows every `.hive` and `.chd` in the folders you add, with columns for name,
  system, tracks, music, size, space saved, date added and whether the file checks out; a
  click on a column's heading sorts by it, another turns the order round. It can also show
  as a grid of box art. The box above the rows' arrows chooses every game shown.
- **The pane** beside the list shows the chosen game (box art, details, its tracks to play
  from) or a summary of the chosen games or the whole library. The play button on a game's
  box art starts its music; the arrow shows its tracks.
- **A game's ⋯ menu** has Play, Open in the Music Player, Info…, Add to playlist…, Change box
  art…, Check this file, Extract…, Send to Device… and Show in Finder. The bar under several
  chosen games (or a right-click on one of them) adds them to a playlist, sends, checks or
  moves them to the Trash.
- **Send to Device…** copies games to a handheld's card, in each firmware's folder for its
  system, with or without box art. It asks about games already on the card, checks there's
  room, and runs in the background with a progress bar (if the card is pulled out, Send the
  rest finishes later). Games can also be dragged out to Finder.
- **The ⋯ menu at the top** checks every file, finds duplicates, shows the library's health,
  gets box art for every game, exports a list, and works with cards: Sync with a card…,
  Check a card… and its BIOS files, and backing up and putting back a card's saves.
- **Info** (from a game's box art or its ⋯ menu) shows the game's box art, title screen and
  screenshot, the name it was matched as, and everything about the file: its system, ROM
  and data with their SHA-1, the disc's tracks, the music, every file inside and the last
  check. A `.hive`'s pictures can be fetched again, replaced with a file of your own, or
  removed; they are changed inside the `.hive` without repacking it.

### Compress

- **Adding games.** Click the **+** (or New Hive…, ⌘N) and choose any file of a game, or a
  folder to add every game in it (with "Include subfolders", its folders too); dropping
  files and folders works as well. The empty page lists what each system takes:

  | System | Becomes | Add |
  |---|---|---|
  | SNES MSU-1 | `.hive` | `.msu` + `.sfc` + `.pcm` (the game's folder) |
  | Mega Drive MSU-MD | `.hive` | `.md` + `.chd` |
  | Sega CD, PC Engine CD, Saturn | `.hive` or `.chd` | `.cue` + `.bin`, or a `.chd` (only to `.hive`) |
  | PlayStation | `.chd` | `.cue` + `.bin` |
  | Dreamcast | `.chd` | `.gdi` |
  | PSP | `.chd` (DVD) | `.iso` |

  Older sets (a `.cue` with `.iso` and `.wav` tracks, a lone `.iso`) are taken too; see
  [CD images](#cd-images-chd-cue-iso).
- **Make** chooses `.hive` or `.chd` for the games that can be either, and each game can
  have its own format and audio quality. Each game has a tick box (untick it to leave it out
  of the next run) and details showing its files and how big each part should get.
- **Compress** works through the ticked games, a few at a time (Settings), while bees build
  a hive at the bottom of the window. Discs named (Disc 1), (Disc 2)… become one game: the
  discs go in a hidden folder named after it, with an `.m3u` beside it. Finished games move
  below the waiting ones, and a summary lists each game's size before and after.
- Each new `.hive` gets its box art, title screen and screenshot from
  [libretro-thumbnails](https://github.com/libretro-thumbnails), stored inside it (the
  emulator cores ignore them). Settings can also watch a folder and compress the games put
  in it.

### Settings

- **General**: appearance, the page to open on, keyboard shortcuts and the tour.
- **Library**: the folders Files and the Music Player list games from, and watching them
  for changes.
- **Folders**: where new files go, for every system, and what to do when a game is already
  on the device.
- **Compressing**: games at once, what to do when a file already exists, pictures in new
  `.hive` files, grouping multi-disc games, moving originals to the Trash, a notification
  when compressing finishes, and a folder to watch.
- **Music Player**: box art, looping tracks, fade-out, compact lists, the dancing bee,
  resuming where you left off, and what happens when a game's music ends.
- **Updates** and **About**.

The app checks GitHub for a newer release when it starts (Settings can turn this off) and
offers to install it. Releases are built by `.github/workflows/release.yml` when a version
tag is pushed; it needs the updater key as the `TAURI_SIGNING_PRIVATE_KEY` secret.

Build it (needs Rust and the Tauri CLI: `cargo install tauri-cli --version "^2"`):

```sh
cargo run -p beehive-gui      # run it from source
gui/make_dmg.sh               # target/release/bundle/macos/Beehive.app and bundle/dmg/Beehive_<version>_<arch>.dmg
```

The app isn't signed with an Apple Developer ID, so on another Mac the first launch says
the developer can't be verified: open it from System Settings › Privacy & Security › Open
Anyway.

## Scope

Beehive is for emulators only. Real SNES hardware and FPGA flash carts keep using the
original uncompressed MSU-1 packs.

## Licence

Beehive (the packager, the desktop app and the `.hive` format in [SPEC.md](SPEC.md)) is
copyright (c) 2026 Sean B. Moore and released under the [MIT licence](LICENSE): anyone may
use, change and share it, including in other projects, as long as the copyright notice
stays with it.

The emulator cores that play `.hive` files are versions of existing emulators, and each
keeps its original licence, which also covers the Beehive changes in it:

| Core | Based on | Licence |
|---|---|---|
| [snes9x-beehive](https://github.com/moroboshi69/snes9x-beehive) | Snes9x | Snes9x licence: free for non-commercial use |
| [genesis-plus-gx-beehive](https://github.com/moroboshi69/genesis-plus-gx-beehive) | Genesis Plus GX | Genesis Plus GX licence: free for non-commercial use |
| [beetle-pce-fast-beehive](https://github.com/moroboshi69/beetle-pce-fast-beehive) | Beetle PCE Fast (Mednafen) | GNU GPL version 2 |
| [beetle-supergrafx-beehive](https://github.com/moroboshi69/beetle-supergrafx-beehive) | Beetle SuperGrafx (Mednafen) | GNU GPL version 2 |
| [yabasanshiro-beehive](https://github.com/moroboshi69/yabasanshiro-beehive) | YabaSanshiro (libretro/yabause) | GNU GPL version 2 or later |
