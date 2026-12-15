# Beehive — `.hive` Container Format Spec (draft v0.1)

Status: **draft**. Beehive packs MSU-1 games (ROM + data file + audio tracks) into a single `.hive` file.
Sections 1–8 describe those MSU-1 packs; the same container also holds MSU-MD (§9), Sega CD
(§10), PC Engine CD (§11) and Saturn (§13) disc packs, and pictures and game details for any of
them (§12). PlayStation, Dreamcast and PSP games are not packed as `.hive` (they stay `.chd`).

## 1. Goals

- One file per game holding the ROM, the MSU-1 data file, and every audio track.
- Audio may be stored lossless (FLAC) or lossy (Ogg Vorbis) to shrink packs from GBs to ~100 MB.
- Playback must be **bit-identical in behaviour** to the original PCM pack: same track numbers,
  same lengths, same sample-exact loop points, same data-file bytes.
- Simple to inspect and debug with standard tools.
- Emulation-only. Real hardware / FPGA carts keep using the original `.pcm` packs.

## 2. Container

- Extension: **`.hive`**. Deliberately *not* `.msu1`, which stock snes9x already
  uses for plain zip packs of uncompressed files.
- The file is a standard **ZIP archive** using **store** (method 0) for every entry. Zip-level
  compression is never used: every payload is already compressed by its own codec, and stored
  entries can be read with a direct seek to their offset.
- ZIP64 is allowed (needed if an archival FLAC pack exceeds 4 GiB).
- Entry names use `/` separators, are case-sensitive, and contain no `..` components.

### Layout

```
manifest.json          REQUIRED, must be the first entry
rom.sfc                REQUIRED (name given by manifest; .sfc or .smc)
data.msu.zst           OPTIONAL MSU-1 data file (or data.msu if stored raw)
tracks/1.ogg           OPTIONAL audio tracks, any mix of codecs
tracks/2.flac
...
```

Readers must find entries through the manifest, never by guessing file names.

Readers identify a Beehive pack by its contents, not its extension: a ZIP whose first entry is
`manifest.json` with `"format": "beehive"`. A renamed `.hive` file still loads.

## 3. manifest.json

UTF-8 JSON. Unknown fields must be ignored (so the format can grow without breaking readers).

```json
{
  "format": "beehive",
  "version": 1,
  "title": "Example Game (MSU-1)",
  "created_by": "beehive 0.1.0",

  "rom": {
    "path": "rom.sfc",
    "sha1": "…40 hex chars…"
  },

  "data": {
    "path": "data.msu.zst",
    "codec": "zstd-seekable",
    "size": 123456789,
    "sha1": "…sha1 of the ORIGINAL uncompressed .msu…"
  },

  "tracks": [
    {
      "number": 1,
      "path": "tracks/1.ogg",
      "codec": "vorbis",
      "samples": 7938000,
      "loop": 441000,
      "audio_sha1": "…sha1 of the original audio samples…"
    },
    {
      "number": 2,
      "path": "tracks/2.flac",
      "codec": "flac",
      "samples": 2205000,
      "loop": 0
    }
  ]
}
```

### Field rules

| Field | Rule |
|---|---|
| `version` | Integer. Readers reject packs with a major version they don't know. |
| `rom.sha1` | SHA-1 of the ROM file as stored. Lets frontends match databases/patches. |
| `data` | Omit entirely if the game has no `.msu` file. |
| `data.codec` | `"raw"` or `"zstd-seekable"`. |
| `data.size` | Uncompressed size in bytes. Reads past this return `0x00` (matches hardware-pack behaviour of a short file). |
| `tracks[].number` | MSU-1 track number, 0–65535. Must be unique. Gaps are normal. |
| `tracks[].codec` | `"pcm"`, `"flac"` or `"vorbis"`. (`"opus"` reserved for later.) |
| `tracks[].samples` | Length in **sample frames** (one frame = left + right), at 44100 Hz. Authoritative: the decoder output is truncated or zero-padded to exactly this many frames. |
| `tracks[].loop` | Loop start in sample frames, copied from the original PCM header. `0 ≤ loop < samples`. |
| `tracks[].audio_sha1` | Optional. SHA-1 of the original audio as interleaved s16le samples, i.e. the `.pcm` file minus its 8-byte header. For lossless codecs (`pcm`, `flac`) the decoded track must match it exactly; for `vorbis` it identifies the source. |

A track number that isn't listed behaves exactly like a missing `.pcm` file on hardware: the
MSU-1 status register reports "track missing".

## 4. Audio

All tracks decode to **44100 Hz, 2-channel, signed 16-bit** — the same as MSU-1 PCM.

### 4.1 `pcm`
The original MSU-1 file stored as-is (`MSU1` magic + u32 LE loop + raw samples). Lets a pack mix
compressed and untouched tracks.

### 4.2 `flac`
Native FLAC stream (`.flac`), 44100 Hz, stereo, 16-bit. Lossless; ~50–60 % of PCM size.

### 4.3 `vorbis`
Ogg Vorbis (`.ogg`), 44100 Hz, stereo. Packagers must set the final granule position so decoded
length equals `samples` exactly (Vorbis supports end-trimming natively). Recommended quality:
q4 (handheld) to q6 (desktop).

### 4.4 Loop tags (informational)
Packagers also write `LOOPSTART=<loop>` and `LOOPLENGTH=<samples-loop>` as Vorbis comments / FLAC
tags, so the files still loop correctly in ordinary music players. **The manifest is
authoritative**; readers never depend on these tags.

### 4.5 Seeking requirements
A reader must be able to seek to any sample frame exactly. That's needed for:
- the loop jump (end of track → `loop`),
- MSU-1 "resume" playback,
- loading save states mid-track.

FLAC and Vorbis both support sample-exact seeking. MP3 is intentionally not allowed: encoder
delay/padding make sample-exact loops unreliable.

## 5. Data file (`.msu`)

The data file holds FMV frames and other bytes the game reads through `$2000–$2003` (seek) and
`$2001` (read). It must be **lossless** and **randomly seekable**.

- `raw`: the original bytes, stored.
- `zstd-seekable`: the
  [zstd seekable format](https://github.com/facebook/zstd/tree/dev/contrib/seekable_format) —
  independent zstd frames plus a seek table in a trailing skippable frame.
  Recommended frame size: **256 KiB** uncompressed (good ratio; a seek decodes at most one frame).

Readers should keep the most recently decoded frame cached, since FMV reads are mostly sequential.

## 6. Reader behaviour (emulator core)

1. Open the zip, read and validate `manifest.json`.
2. Load the ROM from `rom.path`.
3. When the game selects a track: set the MSU-1 *audio busy* bit, open the decoder, seek to the
   start (or resume point), pre-fill a buffer, then clear *busy*.
4. On reaching `samples`: if repeat is set, seek to `loop`; otherwise stop.
5. Save states store the track number and current sample position (as today); loading one
   re-opens the track and seeks there.
6. Loose `.pcm` / `.msu` files and stock `.msu1` zip packs keep working unchanged.

## 7. Packager behaviour

1. Find `game.sfc`, `game.msu`, `game-N.pcm` in the input folder.
2. Validate each PCM header (`MSU1` magic, loop < length, data length a multiple of 4 bytes).
3. Encode tracks with the chosen preset; write loop tags.
4. Compress the data file as zstd-seekable.
5. Write `manifest.json` first, then the other entries, all stored.
6. **Verify**: decode every track and check frame counts; decompress the data file and compare its
   SHA-1 to the original. Refuse to finish if anything differs.

### Presets (initial)

| Preset | Audio | Typical result for 1 h of music |
|---|---|---|
| `handheld` | Vorbis q4 | ~55 MB |
| `balanced` | Vorbis q6 | ~90 MB |
| `archival` | FLAC -8 | ~300–380 MB |

## 8. Open questions

- Should the ROM be allowed to be absent (pack = media only, ROM supplied separately)? Useful
  where ROM distribution is a concern.
- Add Opus later? It runs internally at 48 kHz, so loop points would need resampling rules.
- Per-track preset overrides (e.g. keep short jingles as PCM)?

## 9. Disc packs: MSU-MD (Sega Mega Drive)

An MSU-MD game is a Mega Drive cartridge ROM that plays CD audio through the Mega-CD's drive.
It ships as `Game.md` plus a CD image, `Game.chd` (or `.cue`/`.bin`). Most such discs are
audio only, track 1 included; some start with a small data track. A disc pack holds the
cartridge ROM, the data track (if any) as-is, and every audio track compressed, plus the disc's
table of contents (TOC) so the emulator can present the same disc.

```json
{
  "format": "beehive",
  "version": 1,
  "system": "megadrive",
  "title": "Example (MSU-MD)",
  "rom": { "path": "rom.md", "sha1": "…" },
  "disc": {
    "data": { "path": "disc/data.bin", "sector_size": 2048, "mode": 1, "sectors": 300, "sha1": "…" },
    "toc": [
      { "number": 1, "type": "data",  "start": 0,     "end": 300 },
      { "number": 2, "type": "audio", "start": 450,   "end": 12345 }
    ],
    "end": 12345
  },
  "tracks": [
    { "number": 2, "path": "tracks/2.ogg", "codec": "vorbis", "samples": 7194060, "loop": 0, "audio_sha1": "…" }
  ]
}
```

| Field | Rule |
|---|---|
| `system` | `"snes"` (the default when absent) or `"megadrive"`. Readers refuse packs for another system with a clear message. |
| `disc` | Present only in disc packs (`megadrive`). |
| `disc.data` | Present only when track 1 is a data track: its sectors back to back, `sectors` × `sector_size` bytes, stored. `sector_size` is 2048 (user data only) or 2352 (raw, with sync and header); `mode` is 1 or 2. `sha1` covers the whole entry. |
| `disc.toc[]` | Every track, in order, numbered from 1: `type` (`"data"` for track 1 when `disc.data` is present, `"audio"` for every other track), `start` and `end` in sectors (1/75 s, LBA). `end` is exclusive. Pauses (pregaps) are the gaps between one track's `end` and the next one's `start`. |
| `disc.end` | Lead-out LBA (end of the last track plus any postgap). |
| `tracks[]` | One entry per audio track, `number` = CD track number. `samples` = (`end` − `start`) × 588. `loop` is always 0: the game controls looping. `audio_sha1` is over the CD audio as s16le. |

The TOC follows Genesis Plus GX's reading of a CHD: track 1 starts at LBA 0; each audio track
starts after the previous track's end, its postgap and its pregap. When the CHD stores the
pregap's audio (`PGTYPE` starting with `V`), those frames are skipped: the track's audio is the
CHD track's frames after the pregap. The pack plays silence in a pause. Disc packs carry Vorbis audio only for now (Genesis Plus GX has a Vorbis decoder but no
FLAC decoder).

An audio-only disc has no `disc.data` and no `disc/data.bin`; its TOC starts with
`{ "number": 1, "type": "audio", "start": 0, … }`.

The reader loads the cartridge ROM from `rom.path`, boots from cartridge with Mega-CD hardware
present (Mode 1), and mounts the pack's disc in place of `Game.chd`.

## 10. Disc packs: Sega CD (Mega-CD)

A Sega CD game is a CD image alone, usually `Game.chd`: track 1 is the data track the
console boots from, and the other tracks are CD audio. Its pack is a disc pack (§9) with no
cartridge ROM and a compressed data track.

```json
{
  "format": "beehive",
  "version": 1,
  "system": "megacd",
  "title": "Example (USA)",
  "disc": {
    "data": { "path": "disc/data.zst", "codec": "zstd-seekable", "sector_size": 2048, "mode": 1,
              "sectors": 56014, "sha1": "…" },
    "toc": [
      { "number": 1, "type": "data",  "start": 0,     "end": 56014 },
      { "number": 2, "type": "audio", "start": 56164, "end": 60012 }
    ],
    "end": 60012
  },
  "tracks": [
    { "number": 2, "path": "tracks/2.ogg", "codec": "vorbis", "samples": 2262624, "loop": 0, "audio_sha1": "…" }
  ]
}
```

| Field | Rule |
|---|---|
| `system` | `"megacd"`. |
| `rom` | Absent: the disc is the whole game. (`snes` and `megadrive` packs must have one.) |
| `disc.data` | Required. Same fields as §9, plus `codec`. |
| `disc.data.codec` | `"raw"` (the default when absent: the entry is the sectors as-is) or `"zstd-seekable"` (the sectors compressed in the seekable format of §5). `sha1` and `sectors` × `sector_size` always describe the uncompressed sectors. |
| `disc.data.sector_size` | As §9. A packer may store a raw (2352-byte) Mode 1 track as 2048-byte sectors, its user data only, when every sector is Mode 1: the sync pattern, header, EDC and ECC are never read by the emulator. A track holding any other sector is stored raw. |
| `disc.toc`, `disc.end`, `tracks` | As §9. |

Beehive writes Sega CD data tracks as `zstd-seekable`, in frames of 256 KiB, and keeps MSU-MD
data tracks `raw`. The reader boots the disc as a Sega CD (the console's BIOS starts it),
just as it would boot the `.chd`; `.m3u` lists of packs work for multi-disc games.

### Source images

A packer may read a disc from a CHD, a CUE sheet (with BINARY or WAVE files) or a lone
ISO (one Mode 1 data track of 2048- or 2352-byte sectors). It lays the disc out as in the
CHD that chdman would make from that image: a CUE track's `INDEX 00`…`INDEX 01` sectors
are its stored pregap (`PGTYPE` V), a `PREGAP` is an unstored pregap, a `POSTGAP` a
postgap. The pack doesn't record which kind of image it came from.

## 11. Disc packs: PC Engine CD

A PC Engine CD (CD-ROM², Super CD-ROM², Arcade CD-ROM²) game is a CD image alone, usually
`Game.chd`. Unlike Sega CD discs, data tracks can be anywhere: most discs start with a short
audio track (a warning for audio CD players), and some have several data tracks between
audio tracks. Its pack is a disc pack (§9, §10) with no cartridge ROM; it is played by
Beetle PCE Fast Beehive, which presents every sector, pregap and sub-channel as Beetle PCE
Fast reads them from the `.chd`.

```json
{
  "format": "beehive",
  "version": 1,
  "system": "pcecd",
  "title": "Example (Japan)",
  "disc": {
    "data": { "path": "disc/data.zst", "codec": "zstd-seekable", "sector_size": 2048, "mode": 1,
              "sectors": 7787, "sha1": "…",
              "exceptions": { "path": "disc/exceptions.bin", "sectors": [7911], "sha1": "…" } },
    "toc": [
      { "number": 1, "type": "audio", "start": 0,     "end": 2675 },
      { "number": 2, "type": "data",  "start": 2900,  "end": 7912 },
      { "number": 3, "type": "audio", "start": 8062,  "end": 21000, "pregap": 150 },
      { "number": 4, "type": "data",  "start": 21225, "end": 24000 }
    ],
    "end": 24000
  },
  "tracks": [
    { "number": 1, "path": "tracks/1.ogg", "codec": "vorbis", "samples": 1572900, "loop": 0, "audio_sha1": "…" },
    { "number": 3, "path": "tracks/3.ogg", "codec": "vorbis", "samples": 7695744, "loop": 0, "audio_sha1": "…" }
  ]
}
```

| Field | Rule |
|---|---|
| `system` | `"pcecd"`. |
| `rom` | Absent. |
| `disc.toc[]` | As §9, except that any track may be `"data"`. Track 1 starts at LBA 0. |
| `disc.toc[].pregap` | Optional, default 0: how many sectors just before `start` the pack stores for this track (the CHD's stored pregap, `PGTYPE` starting with `V`, when it differs from what the reader would generate). At most `start` − the previous track's `end`. Never on track 1. |
| `disc.data` | Required: every data track's stored sectors (`pregap` + `end` − `start` each), back to back in disc order, `sectors` in all. `mode` is 1. `sector_size` 2048 when every stored sector except the exceptions is a Mode 1 sector whose sync, header, EDC and ECC are what an encoder computes from its LBA and user data; otherwise 2352 (raw). `codec` as §10. |
| `disc.data.exceptions` | Optional, only with `sector_size` 2048: the LBAs (ascending) of data sectors that don't rebuild from their user data, at most 4096; `path` holds their raw 2352 bytes each, in the same order. Each keeps its slot in `disc.data`, filled with its bytes 16–2063. `sha1` covers the entry. A track with more is stored raw instead. |
| `tracks[]` | As §9, but `samples` = (`end` − `start` + `pregap`) × 588: an audio track's stored pregap is the start of its audio. |
| `disc.end` | Lead-out LBA: the last track's `end` (PC Engine CDs have no postgaps). |

The layout follows Beetle PCE Fast's reading of a CHD: each track's `start` is the previous
track's end plus its pregap (150 sectors for track 1, so it starts at LBA 0; else the CHD's
`PREGAP`). A pregap's sectors that the pack doesn't store are generated as Beetle generates
them: silence before an audio track; before a data track, silence for its first 75 sectors
if the previous track is audio, then empty Mode 1 sectors (zero user data with their LBA's
header, EDC and ECC). On the discs seen so far the stored data-track pregaps (225 sectors)
are exactly that, so packers leave them out; stored audio pregaps are kept only if they
aren't pure silence. A data track stored as 2048-byte sectors (an ISO's) holds only user
data, so its pregap counts as generated when all of it is zero.

Beehive writes `disc.data` as `zstd-seekable` in frames of 256 KiB. Disc packs carry Vorbis
audio only (Beetle PCE Fast has Tremor, no FLAC decoder). The reader boots the pack like the
`.chd`, with the same PC Engine CD BIOS (`syscard3.pce`); `.m3u` lists of packs work.

A data track is a PC Engine CD's if the user data of its second sector (sector 1) holds
`PC Engine CD-ROM SYSTEM` at byte 32. Beehive packs a lone `.chd` as a PC Engine CD when its
first data track has that text.

## 12. Pictures and game details (`media`)

A pack may carry pictures of its game and what is known about it, for front ends and the
Beehive app. Emulator cores ignore all of it (§3: unknown fields are skipped, and entries
not named by fields they read are never opened).

```json
"media": {
  "boxart":       { "path": "media/boxart.png",       "sha1": "…", "source": "https://…" },
  "title_screen": { "path": "media/title_screen.png", "sha1": "…" },
  "screenshot":   { "path": "media/screenshot.png",   "sha1": "…" },
  "name": "Sonic CD (USA)",
  "tags": ["USA"],
  "source": "libretro-thumbnails",
  "updated": "2026-12-13T10:00:00Z"
}
```

| Field | Rule |
|---|---|
| `media` | Optional; absent when empty. |
| `boxart`, `title_screen`, `screenshot` | Optional, each a picture: `path` names a stored entry under `media/` (`media/<field>.<ext>`, extension `png`, `jpg`, `gif` or `webp` by its contents), `sha1` is the entry's SHA-1, `source` optionally says where it came from (a URL, or `"file"` when a person chose it). |
| `name` | Optional: the name the game was matched as (a libretro/No-Intro/Redump name). |
| `tags` | Optional: the bracketed parts of `name` ("USA", "Rev 1", …). |
| `source`, `updated` | Optional: where the pictures and name came from, and when (ISO 8601 UTC). |

Pictures are stored entries like every other. A tool that changes them rewrites the pack:
`manifest.json` first, every other entry copied byte for byte (still stored), the pictures
last; checks the result (the manifest, each copied entry's CRC and size, each picture's
SHA-1) and only then replaces the old file. `beehive verify` checks every picture's SHA-1.

## 13. Disc packs: Sega Saturn

A Saturn game is a CD image alone, usually `Game.cue` with its `.bin` files or `Game.chd`.
Its pack is laid out exactly as a PC Engine CD's (§11), with `"system": "saturn"`, and is
played by YabaSanshiro Beehive, which presents the disc as the Saturn core reads its `.chd`:
frame address (FAD) = LBA + 150, each track's `start` its INDEX 01, the lead-out at
`disc.end`.

| Field | Rule |
|---|---|
| `system` | `"saturn"`. |
| `rom` | Absent. |
| `disc` | As §11: any track may be `"data"`, `disc.toc[].pregap` as there, `disc.data` every data track's stored sectors back to back, `disc.data.exceptions` as there. |
| `disc.data.mode` | 1, or 2 when any data track is Mode 2; then `sector_size` is 2352. |
| `tracks[]` | As §11. |

A pregap's sectors the pack doesn't store are generated as silence before an audio track and
as empty Mode 1 sectors (zero user data with their LBA's header, EDC and ECC) before a data
track; unlike §11 there is no stretch of silence before a data track that follows audio.
Saturn discs store a pregap of silence (150 sectors) before each audio track; packers leave
those out. Discs with postgaps, or with a stored pregap before track 1, aren't packed.

Beehive writes `disc.data` as `zstd-seekable` in frames of 256 KiB, and Vorbis audio only.
The reader boots the pack like the `.chd`, with the same Saturn BIOS; `.m3u` lists of packs
work, and change discs as the `.chd` files do.

A disc is a Saturn's if the user data of its first data track's first sector starts with
`SEGA SEGASATURN `.
