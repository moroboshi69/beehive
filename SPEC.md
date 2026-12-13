# Beehive — `.hive` Container Format Spec (draft v0.1)

Status: **draft**. Beehive packs MSU-1 games (ROM + data file + audio tracks) into a single `.hive` file.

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
