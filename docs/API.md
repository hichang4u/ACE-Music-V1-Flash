# HTTP API

English · [简体中文](i18n/zh/docs/API.md) · [日本語](i18n/ja/docs/API.md) · [한국어](i18n/ko/docs/API.md)

The service that holds the models answers HTTP on this computer. The page, the desktop app and the `acemusic` command all use the API described here, so anything they do, a program of yours can do too.

- [Basics](#basics)
- [A complete example](#a-complete-example)
- [Service state](#service-state)
- [Make a song](#make-a-song)
- [Follow a song](#follow-a-song)
- [Get the audio](#get-the-audio)
- [Control a song](#control-a-song)
- [Scores and covers](#scores-and-covers)
- [Stems](#stems)
- [Library](#library)
- [Prompts](#prompts)
- [Settings](#settings)
- [Performance profile](#performance-profile)
- [Errors](#errors)

## Basics

| | |
| --- | --- |
| Address | `http://127.0.0.1:23765`. When another program holds that port the service takes the next free one up to 23784; `acemusic ps` prints the address in use. |
| Reach | The service listens on this computer only. There is no login; a key is optional (see API token). To use it from another machine, forward the port yourself, for example with an SSH tunnel. The page streams audio through an AudioWorklet, which browsers offer only on `https` or `localhost` pages: an SSH tunnel opened on `localhost` keeps live playback, while plain `http` on another address plays only from a buffer. |
| Host and Origin | To keep web pages in your browser away from the API, the service answers only requests whose `Host` is `localhost`, `127.0.0.1` or `[::1]` (any port), and refuses a `POST` whose `Origin` is a different site. Command line tools such as `curl` and an SSH tunnel (`ssh -L`) need nothing extra. A reverse proxy must send a loopback `Host`, or list its own names in `ACEMUSIC_ALLOWED_HOSTS` (comma-separated) when the service starts. |
| API token | Optional. When `ACEMUSIC_API_TOKEN` (at least 16 characters of `A-Z a-z 0-9 - . _ ~`) is set as the service starts, every `/api/` request except `/api/identity` needs `Authorization: Bearer <token>` or the `acemusic_token` cookie, and is refused with 401 otherwise. The `acemusic` command sends the header when the same variable is set. Open the page once as `http://HOST:PORT/?token=<token>`: the service answers with a redirect that removes the token from the address and sets the cookie (`HttpOnly`, `SameSite=Strict`). The page files themselves need no token. Set a token whenever the service is reached through `ACEMUSIC_ALLOWED_HOSTS`; the service warns when it is not. The desktop app does not pass the variable to the service it starts. |
| Headers | Every reply carries `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer` and `Content-Security-Policy: frame-ancestors 'none'; object-src 'none'; base-uri 'self'`. |
| Methods | `GET` reads, `POST` changes. No other method is used. |
| Bodies | Requests and replies are JSON in UTF-8, except audio, images and uploads. A `POST` with no fields takes `{}` or an empty body. A JSON request is limited to 64 kB. |
| Start | The API does not start the service. Start it with `acemusic service start` or by opening the desktop app. |

The examples below use `curl` and [`jq`](https://jqlang.github.io/jq/), with the address in a variable:

```sh
ACE=http://127.0.0.1:23765
```

## A complete example

Start a song, wait until it is finished, and download it.

```sh
ID=$(curl -s -X POST $ACE/api/sessions \
  -d '{"caption": "Warm jazz piano, brushed drums", "duration": 30, "seed": 7}' | jq -r .id)

until [ "$(curl -s $ACE/api/sessions/$ID | jq -r .status)" = complete ]; do sleep 2; done

curl -s $ACE/api/sessions/$ID/flac -o piano.flac
```

The same in Python, with the progress printed as it arrives:

```python
import json, time, urllib.request

ACE = "http://127.0.0.1:23765"

def call(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    with urllib.request.urlopen(urllib.request.Request(ACE + path, data=data)) as reply:
        return json.load(reply)

song = call("/api/sessions", {"caption": "Warm jazz piano, brushed drums", "duration": 30})
seen = 0
while True:
    page = call(f"/api/sessions/{song['id']}/events?since={seen}")
    for event in page["events"]:
        seen = event["seq"]
        if event["event"] == "audio":
            print(f"{event['end'] / 48000:.1f} s of audio")
    if page["status"] in ("complete", "stopped", "failed", "paused"):
        break
    time.sleep(1)

with urllib.request.urlopen(f"{ACE}/api/sessions/{song['id']}/flac") as audio:
    open("piano.flac", "wb").write(audio.read())
```

## Service state

### `GET /api/identity`

Tells this service from another program on the same port.

```json
{"service": "acemusic", "version": "0.1.0"}
```

### `GET /api/info`

What the service has loaded and what it is doing.

```json
{
  "readiness": "ready",
  "busy": false,
  "current": null,
  "running": [],
  "queued": [],
  "lm_backend": "mlx",
  "flash_precision": "4-bit",
  "audio_backend": "mlx",
  "audio_device": "gpu",
  "can_initialize": true,
  "warmup_seconds": 8.9,
  "sampling_defaults": {
    "plan":  {"temperature": 1.0, "top_k": 30,  "top_p": 0.9,  "penalty": 1.0,   "window": 0},
    "abc":   {"temperature": 0.7, "top_k": 30,  "top_p": 0.9,  "penalty": 1.005, "window": 100},
    "music": {"temperature": 1.0, "top_k": 100, "top_p": 0.95, "penalty": 1.2,   "window": 50}
  }
}
```

| Field | Meaning |
| --- | --- |
| `readiness` | `warming` while the models load, `ready`, `failed`, or `cold` when the service was started for a profile and has not loaded the models yet |
| `busy` | A song is being generated |
| `current`, `running` | ID of the first song being generated, and the IDs of all of them |
| `queued` | IDs of the songs waiting |
| `lm_backend`, `flash_precision` | Language-model runtime and precision |
| `audio_backend`, `audio_device` | Runtime and device of the DiT and the audio decoder |
| `can_initialize` | Whether [`/api/model/initialize`](#post-apimodelinitialize) works on this service |
| `sampling_defaults` | Language-model sampling per stage, used when a request gives none |

A request that needs the models while `readiness` is not `ready` is answered with status 503.

### `GET /api/startup`

How loading went: one entry per model with `name`, `path`, `backend`, `status` (`loading`, `loaded`, `failed`), the measured `seconds`, and `error` on failure; `warmup` seconds per component; `hardware` (device, GPUs, total and available memory); `models_root`; `readiness`; and `seconds`, the total so far.

### `GET /api/launch`

The hardware that was found, the configuration recommended for it and what this launch applied.

After a failed model switch, the restored service includes `model_restored: true` in this response. The optional `log` field gives the service log path. An adapter failure reports `lora_error` separately.

```json
{
  "hardware": {"os": "macos", "arch": "aarch64", "ram_bytes": 51539607552, "unified_memory": true,
               "gpus": [{"index": 0, "vendor": "apple", "name": "Apple M5 Max", "total_bytes": 51539607552}]},
  "recommended": {"runtime": "mlx", "tier": "Apple Max and Ultra", "precision": "int4", "staged": false},
  "mode": "auto",
  "applied": {"staged": false},
  "notes": []
}
```

### `GET /api/service/config`

The options this service was started with, as strings (`models`, `out`, `staged`, `bits`, `backend`, `lm-backend`, …). `acemusic service start` reads it to check that a running service matches the options it was given.

### `POST /api/model/wake`

Starts loading the models when `readiness` is `cold`. Replies `{"accepted": true}`.

### `POST /api/model/initialize`

`{"weight_bits": 4}` reloads the language model at 4, 8 or 16 bits. It works on the MLX backend, when no song is running or queued. The reply has status 202 and the body of `/api/info`; read `/api/info` until `readiness` is `ready` again. The precision that loads is saved as `mlx_bits` in the settings file, and the next start loads it again unless `--bits` is given.

### `POST /api/shutdown`

Stops the service and frees the models' memory. The reply, status 202, is `{"shutting_down": true}`. The service then stops taking new songs, lets the running one save its state, and ends its model processes. The request being accepted does not mean the service has ended yet: it has ended when the port refuses connections.

```sh
curl -s -X POST $ACE/api/shutdown
```

## Make a song

### `POST /api/sessions`

Starts a song. Only `caption` is required.

```sh
curl -s -X POST $ACE/api/sessions -d '{
  "caption": "Synth pop, bright female vocal, 118 BPM",
  "lyrics": "[Verse]\nNeon on the water\n\n[Chorus]\nStay a little longer",
  "duration": 150,
  "seed": 42,
  "abc": true
}'
```

```json
{
  "id": "71e7e6b03f0445e683e8959004475084",
  "status": "running",
  "options": {"caption": "Synth pop, bright female vocal, 118 BPM", "duration": 150, "seed": 42, "abc": true},
  "song": {"title": "Synth pop, bright female vocal, 118 BPM", "rating": 0, "workspace": "default",
           "cover": "/api/sessions/71e7e6b03f0445e683e8959004475084/cover?v=draft"},
  "batch": ["71e7e6b03f0445e683e8959004475084"]
}
```

`options` returns the request with every default filled in. `status` is `queued` when another song is being generated. `batch` lists the IDs of all songs this request started.

| Field | Type | Meaning |
| --- | --- | --- |
| `caption` | text | What the song should sound like: style, instruments, mood, voice, tempo |
| `lyrics` | text | Lyrics with section tags such as `[Verse]`; empty for an instrumental |
| `duration` | seconds | Omit for automatic length. ACE-Step and YuE2 also accept `-1`. Flash accepts 0.08–600 seconds, YuE2 accepts 1–360 whole seconds, ACE-Step 1.5 accepts 10–600 and 1.0 accepts 10–240. |
| `yue2_cot` | text | Native YuE2 only. `full` plans melody and chords, `melody` plans just the melody, and `off` skips ABC. Defaults to `full` for new songs and `melody` with a supplied score. A score requires `full` or `melody`. |
| `max_duration` | seconds | Upper limit; a smaller `max_duration` also limits `duration` |
| `seed` | integer | Sampling seed. Missing or negative: the service draws one and reports it in `options.seed`. |
| `abc` | boolean | `true`: write a score before the music |
| `music` | boolean | `false`: write the score only, no audio |
| `score` | text | An ABC score to follow instead of writing one. Its tempo, key and metre go into the plan. |
| `score_octaves` | -2 to 2 | Move the vocal line of `score` by whole octaves before following it, for a cover sung by another voice: `1` lets a woman sing a man's song, `-1` the reverse. The moved score is what the song keeps. |
| `score_semitones` | -12 to 12 | Move the whole of `score` to another key by semitones before following it: the key, every note and the chord names. A man's song is often sung by a woman a fourth or fifth higher (5 or 7). |
| `bpm`, `keyscale`, `timesignature` | number, text, number | Replace the plan's tempo, key (`"B♭ major"`) and beats per bar |
| `language` | text | The vocal language as one code such as `en` or `ko`, written into the plan |
| `plan_caption` | text | A description that replaces the one the model writes in its plan, up to 2048 characters. The music tokens and the DiT follow it; `metadata.condition.caption_source` is then `given`. Placeholders such as `N/A` and model markers such as `</think>` are refused. |
| `plan_caption_prompt` | boolean | `true`: after the plan, the score and music stages also read `plan_caption` in place of `caption`. Needs `plan_caption`; the description, lyrics and their headings must fit 4096 characters. Default `false`. |
| `streaming` | boolean | Flash defaults to `true`. For ACE-Step 1.5, set `true` to stream. YuE2 and ACE-Step 1.0 always render the whole song. |
| `batch` | integer | Number of songs to start, with seeds `seed`, `seed + 1`, … |
| `concurrency` | 1 to 4 | How many queued new songs may be generated together. Default 1. |
| `workspace` | text | ID of the library workspace the song goes to |
| `sampling` | object | Language-model sampling per stage (`plan`, `abc`, `music`), for example `{"music": {"temperature": 0.9, "top_k": 80}}`. Fields: `temperature`, `top_k`, `top_p`, `penalty`, `window`. |
| `sampler`, `steps`, `cfg_scale`, `redo`, `score_batch` | | DiT solver (`ab3`, `euler16`), steps, guidance, frames recomputed at a window seam, and bars per score update. The defaults are the evaluated recipe. |

A song's `status` is one of:

| Status | Meaning |
| --- | --- |
| `created`, `queued` | Accepted and waiting |
| `running` | Being generated |
| `pausing`, `paused` | Pause requested, and paused; `resume` continues it |
| `stopped` | Ended early; what was generated is kept |
| `complete` | Finished |
| `failed` | An error ended it; the last `error` event says why |

### Preview and edit a Flash plan

Send a description with `"abc": false` and `"music": false`, without a score.
This creates a library entry with no audio. Read the final `metadata` event.
For the song, send a new request with the original `caption`, lyrics and resolved seed.
Copy the plan's description to `plan_caption` and set any of `language`, `bpm`,
`duration`, `keyscale` and `timesignature`. Omit a field to let Flash choose it.
Set `music` to true and select `abc` independently.

The web page exports a UTF-8 JSON file with `format` set to
`acemusic-generation-inputs`, `version` set to 1, and two objects.

- `options` holds the direct Flash inputs for one song, including edited plan fields and a numeric seed. Exporting a draft resolves a random seed and displays it in the form.
- `runtime` records `model` (`flash`) and available precision, loop depth and window settings. These settings stay local on import. An active LoRA adds `lora` with `name`, `sha256` and `scale`. A missing or null `lora` means no adapter.

Import checks the file (up to 64 KiB) and the current adapter's digest and strength before replacing the form. The adapter can have a different local filename. Import never starts generation or switches adapters. Uploads, covers and requests with a supplied score cannot be exported in this format.

### `GET /api/sessions/{id}`

The same object without `batch`: `id`, `status`, `options` and `song` (`title`, `rating`, `workspace`, `cover`).

## Follow a song

### `GET /api/sessions/{id}/events?since=N`

Add `&progress=1` to read the latest `progress` alongside the events. It is `null` between stages and after completion. The `stage` is `first_window` (streaming music tokens), `music` (full-song tokens) or `dit` (steps in the current pass). Divide `current` by `total` for the stage fraction. Automatic YuE2 songs have no known full length until the model stops, so `total` can be `null`. The snapshot does not advance the event cursor.

Returns the events after number N, at most 256 at a time, and the song's status.

```json
{
  "events": [
    {"seq": 1, "event": "status", "status": "running", "seed": 42, "elapsed": 0.0},
    {"seq": 10, "event": "metadata", "elapsed": 1.5,
     "metadata": {"bpm": 118, "keyscale": "A major", "timesignature": 4, "duration": 150,
                  "language": "en", "caption": "…"}},
    {"seq": 23, "event": "audio", "start": 0, "end": 215040, "sample_rate": 48000, "elapsed": 9.7}
  ],
  "status": "running"
}
```

Poll with `since` set to the `seq` of the last event you have. Every event carries `seq`, `event`, `id` and, for a generated song, `elapsed`, the seconds since the song started.

| `event` | Fields | Meaning |
| --- | --- | --- |
| `status` | `status` | The song changed state. The first one carries `seed`; the last carries `samples`. |
| `metadata` | `metadata` | The plan: `bpm`, `keyscale`, `timesignature`, `duration`, `language`, `caption` |
| `abc` | `text` | The score so far |
| `abc_final` | `text` | The finished score |
| `lm_progress` | `stage`, `tokens`, `seconds` | Tokens written so far in the current stage (`plan`, `abc` or `music`). Each one replaces the one before; do not add them up. |
| `stage_end` | `stage`, `reason`, `seconds`, `tokens` | A stage is finished |
| `dit`, `decoder` | `start`, `end`, `seconds` | One window is through the DiT or the audio decoder. `start` and `end` are frames, 25 per second. |
| `audio` | `start`, `end`, `sample_rate` | Samples `start` to `end` can now be fetched |
| `first_pcm` | `samples` | The first audio is ready |
| `fork` | `source`, `seed` | This song is a retake of `source` |
| `warning`, `error` | `message` | |

Other events may appear; ignore the ones you do not know. The length of the audio so far is the `end` of the last `audio` event divided by 48000.

## Get the audio

### `GET /api/sessions/{id}/flac`, `/mp3`, `/wav`

The song as a file: 48 kHz stereo, loudness-matched to −16 LUFS. It works for a finished song and for a paused or stopped one, which gives what was generated. A song with no audio yet answers 400.

```sh
curl -s $ACE/api/sessions/$ID/mp3 -o song.mp3
```

### `GET /api/sessions/{id}/pcm?start=S&end=E`

Raw samples S to E, for playing a song while it is generated. The body is 32-bit float, little-endian, stereo interleaved, at 48 kHz: 8 bytes per sample frame. A request covers at most 32 seconds (1 536 000 frames) and cannot go past the `end` of the last `audio` event.

```sh
curl -s "$ACE/api/sessions/$ID/pcm?start=0&end=480000" -o first-10s.f32
ffplay -f f32le -ar 48000 -ch_layout stereo first-10s.f32
```

`mix=preview` (the default while a song is generated) returns the audio as it arrives; `mix=track` (the default once it is complete or stopped) returns it with the final loudness.

### `GET /api/sessions/{id}/cover`

The song's cover image. `POST` the bytes of a PNG, JPEG or WebP image, with the matching `Content-Type`, to replace it.

## Control a song

Each of these takes `{}` and replies with the song's object.

| Request | Effect |
| --- | --- |
| `POST /api/sessions/{id}/pause` | Pause at the next safe point. The status goes to `pausing`, then `paused`. |
| `POST /api/sessions/{id}/resume` | Continue a paused song |
| `POST /api/sessions/{id}/stop` | End the song and keep what was generated |

### `POST /api/sessions/{id}/retake`

Starts a new song that keeps the beginning of this one and writes the rest again. The original stays. Pause or stop a running song first.

| Body | Keeps |
| --- | --- |
| `{"seconds": 30, "seed": 43}` | The first 30 seconds of audio. The cut is rounded down to a whole music token, 80 ms. |
| `{"abc_prefix": "X:1\n…", "seed": 43}` | The given opening bars of the score |

The reply is the new song's object. Its `fork` event names the source and the real cut.

## Scores and covers

### `POST /api/sessions/{id}/score`

Returns the song's score.

```json
{"abc": "X:1\nM:4/4\nL:1/8\nK:C\nCDEF GABc|", "source": "song", "seconds": 30.0}
```

`source` is `song` when the song was generated with a score. Otherwise SheetSage2 transcribes the audio, the reply has `source: "sheetsage2"`, and the score is kept with the song. The song must be finished. Without SheetSage2 the reply is status 409 with `{"error": "Install SheetSage2 first", "install": true}`.

### Make a cover

A cover is a new song that follows another song's score:

```sh
ABC=$(curl -s -X POST $ACE/api/sessions/$ID/score | jq -r .abc)
curl -s -X POST $ACE/api/sessions -d "$(jq -n --arg abc "$ABC" \
  '{caption: "Jazz trio, brushed drums, gentle vocal", score: $abc, duration: 30}')"
```

Give the original's length as `duration`, and its lyrics as `lyrics` to keep them.

### `GET /api/cover` and `POST /api/cover/setup`

`GET /api/cover` says whether SheetSage2 is set up: `ready`, `folder`, `device`, `error`. `POST /api/cover/setup` with `{"folder": "/path/to/folder"}` checks a folder that holds `SheetSage2/`, `MERT-v2-FullSong/` and `.venv/`, and remembers it when it works. [COVER.md](COVER.md) describes the installation.

## Stems

### `GET /api/sessions/{id}/stems`

The song's tracks, the task running on them, and the audio.cpp models installed for each kind of work:

```json
{"status": "complete", "model": "htdemucs", "family": "htdemucs", "license": "MIT (Meta Demucs)", "scale": 0.904, "seconds": 8.11,
 "stems": [{"name": "vocals", "file": "vocals.opus", "url": "/api/sessions/ID/stems/vocals.opus", "export": "/api/sessions/ID/stems/vocals/audio", "peak": 0.73, "rms": 0.09, "score": false, "notes": true},
           {"name": "vocals-sung", "url": "/api/sessions/ID/stems/vocals-sung.opus", "export": "/api/sessions/ID/stems/vocals-sung/audio", "peak": 0.56, "rms": 0.08, "score": false, "notes": false,
            "derived": {"from": "vocals", "kind": "svs", "model": "soulx-svs", "family": "soulx_singer", "license": "Apache-2.0", "reference": {"song": "ID2", "track": "vocals"}}}],
 "sections": [{"start": 0.0, "label": "A"}, {"start": 16.8, "label": "B"}],
 "job": {"kind": "svs", "track": "vocals", "status": "complete", "model": "soulx-svs", "output": "vocals-sung", "seconds": 169.06},
 "models": {"htdemucs": {"family": "htdemucs", "backend": "metal", "license": "MIT (Meta Demucs)", "available": true}},
 "tools": {"midi": {"rosvot": {"family": "rosvot", "backend": "metal", "license": "Apache-2.0 (checkpoints), MIT (code)", "available": true}},
           "svc": {"soulx-svc": {"family": "soulx_singer", "backend": "metal", "license": "Apache-2.0", "available": true}},
           "svs": {"soulx-svs": {"family": "soulx_singer", "backend": "metal", "license": "Apache-2.0", "available": true}}},
 "transcription": true}
```

`status` is `none`, `running`, `complete`, `failed` or `cancelled`. Stems are stored as Opus at `scale` so that none clips; multiplied by `1 / scale` they add up to the song. Sections with the same `label` sound alike. When a later separation failed or was cancelled, the earlier stems stay and `last_attempt` says what happened. `transcription` says whether SheetSage2 is set up. `engine` says whether an audio.cpp engine is installed. Each model in `models` and `tools` has `available`, and when it is false, `reason`: `engine` (no audio.cpp engine is installed) or `build` (the installed engines do not include its family or device). A model whose weights are missing is not listed. A slow separation model has `slow: true` and `pace`, the seconds of work per second of audio where it was measured (DeFormer on Apple Metal), or `null`.

A track with `derived` was made in the Studio from the track `from`: `kind` `svc` is a voice conversion, `svs` singing synthesis. `notes` says whether the track has an audio.cpp transcription. `job` is the last track task on this song (`kind` `midi`, `svc` or `svs`); while its `status` is `running`, separation and other tasks wait. `tools` lists the installed models per kind of task with their licenses; each license applies to what the model makes.

### `POST /api/sessions/{id}/stems`

`{"model": "htdemucs"}` starts a separation of a finished song and returns the running state; poll the GET until `status` changes. While a separation runs, the state has `progress`, and while a track task runs, `job.progress`: `{"kind", "steps", "step", "step_index", "stage", "done", "total", "piece", "pieces", "fraction", "started", "step_started", "unit", "advanced", "updated"}`. `done` of `total` are the chunks, windows or segments the model has finished in the current step, as the audio.cpp engine counts them; `fraction` is the share of the whole task done, or `null` while the current step cannot count its work. `piece` of `pieces` is set when a long track is sent to the model in pieces. `unit` is `chunk` when `done` counts pieces of the audio, which take about the same time each, or `phase` when it counts a model's fixed stages (ROSVOT), from which no time left should be estimated; `advanced` is when the count last moved. Times are Unix seconds. `model` may be left out when one model is installed. `POST /api/sessions/{id}/stems/cancel` stops a separation or a track task.

### Tracks

| Request | What it does |
| --- | --- |
| `GET …/stems/{name}.opus` | The stored track, Opus at `scale` |
| `GET …/stems/{name}/audio.{format}` | The track at the song's level in a download format: `flac`, `mp3`, `wav`, `m4a` (AAC) or `opus` |
| `POST …/stems/{name}/notes` `{"model": "rosvot"}` | Transcribes the track to MIDI with an audio.cpp model from `tools.midi`. `{name}` `mix` transcribes the whole song. Returns the running state; poll the GET until `job.status` changes |
| `GET …/stems/{name}/notes` | The kept transcription: `model`, `family`, `license`, `seconds`, `parts` (`name`, `program`, `drums`, `notes` as `[start, end, MIDI pitch, velocity]` in seconds) |
| `GET …/stems/{name}/notes.mid` | The same transcription as a standard MIDI file |
| `POST …/stems/{name}/lyrics` `{"model": "qwen3-asr"}` | Transcribes the lyrics of a vocal track with an audio.cpp model from `tools.asr`; an optional `language` (for example `"Chinese"`) skips language detection. Returns the running state; poll the GET until `job.status` changes |
| `GET …/stems/{name}/lyrics` | The kept lyrics: `model`, `family`, `license`, `seconds`, `language`, `text`, `lines` (`start`, `end` in seconds, `text`) and `words` (`word`, `start`, `end`) |
| `POST …/stems/{name}/convert` | Gives a vocal track another voice and keeps the melody, words and timing; see below. The result is a new track `{name}-{model}` |
| `POST …/stems/{name}/sing` | Sings the lyrics again on the vocal's melody in another voice; see below. The result is a new track `{name}-sung` |
| `POST …/stems/references` | The body is an audio file (at most 50 MB, shorter than 10 minutes). Returns `{"upload": "ref-…"}` to use as a voice reference |
| `POST …/stems/{name}/delete` `{}` | Removes a track made in the Studio; separated stems are replaced by separating again |
| `POST …/stems/save` `{"tracks": [{"name": "drums", "volume": 1.0}, …]}` | Mixes the tracks at their volumes (0 to 2) into a new song in the library and returns it. `song.studio` names the source song and the tracks |

`convert` takes `{"model": "soulx-svc", "reference": {"song": "ID2", "track": "vocals"}, "pitch_shift": 0}`. The reference is another song's separated track, or `{"upload": "ref-…"}`; `convert` uses its loudest 30 s. `pitch_shift` is in semitones, from −24 to 24.

`sing` takes the same fields and `lyrics`, the words to sing; the song's own lyrics are used when it is left out. `reference.lyrics` gives the words the reference sings; it is required with an uploaded reference, and with a library song it replaces that song's lyrics or their transcription. The vocal's notes and the reference's notes are read with ROSVOT, which must be installed; one sung phrase of 6 to 16 s from the reference sets the voice. Lyrics are Mandarin, plus vocables such as oh, yeah or la; other English words are refused with the list of words to change.

### `POST /api/sessions/{id}/stems/{name}/score`

Transcribes one stem with SheetSage2 and keeps the result. The reply has `abc` and `notes`, a list of `[start, end, MIDI pitch]` with times in seconds. The GET returns the kept result, or `{"abc": null}`.

## Library

### `GET /api/sessions`

Lists the library, 20 songs a page.

```sh
curl -s "$ACE/api/sessions?q=jazz&sort=newest&offset=0"
```

```json
{
  "sessions": [
    {"id": "71e7e6b03f0445e683e8959004475084", "title": "Evening piano", "caption": "Warm jazz piano",
     "status": "complete", "seconds": 30.0, "seed": 7, "rating": 1, "workspace": "default",
     "updated": 1796208991.9, "cover": "/api/sessions/71e7e6b03f0445e683e8959004475084/cover?v=final"}
  ],
  "more": false
}
```

| Parameter | Meaning |
| --- | --- |
| `source` | Add `source=1` to include a `source` object in each row. Uploads return `{"upload": true}` without the filename. Generated songs return `model` and any recorded `step_lm`, `step_dit` and `step_vae` values. |
| `q` | Search text |
| `offset` | Number of songs to skip; add 20 while `more` is `true` |
| `sort` | `newest` (default), `oldest`, `liked` |
| `workspace`, `playlist` | Only songs of that workspace or playlist, by ID |

### `POST /api/sessions/{id}/song`

Changes a song's library entry: any of `title`, `rating` (1 liked, −1 disliked, 0 neither), `workspace` and `comment` (the listener's note, at most 4000 characters; an empty string or `null` removes it); for an uploaded song also `caption` and `lyrics`. Replies with the entry. A song with a comment carries it as `song.comment` in `GET /api/sessions/{id}` and as `comment` in the library rows, and the library search (`q`) also matches it.

```sh
curl -s -X POST $ACE/api/sessions/$ID/song -d '{"title": "Evening piano", "rating": 1}'
```

### `POST /api/library/upload`

Adds an audio file to the library. The body is the file itself, up to 300 MB. `X-Filename` gives its name and `X-Workspace` the workspace, both URL-encoded. Title, description and lyrics come from the file's tags.

```sh
curl -s -X POST $ACE/api/library/upload -H 'X-Filename: original.flac' --data-binary @original.flac
```

### `GET /api/library` and `POST /api/library`

Workspaces separate projects; playlists collect songs.

```json
{"workspaces": [{"id": "default", "name": ""}],
 "playlists": [{"id": "534613cd7703", "name": "Favourites", "songs": []}]}
```

`POST` takes an `action` and replies with the same object after the change.

| `action` | Other fields |
| --- | --- |
| `create_workspace`, `create_playlist` | `name` |
| `rename_workspace`, `rename_playlist` | `id`, `name` |
| `delete_workspace`, `delete_playlist` | `id` |
| `add_song`, `remove_song` | `id` (the playlist), `song` |
| `delete_song` | `id` — Permanently deletes the song, its library files and all playlist entries. Wait until generation has finished or paused. |

## Prompts

### `GET /examples.json`

The 200 built-in examples: `id`, `language`, `family`, `style`, `caption`, `lyrics`.

### `GET /api/prompts` and `POST /api/prompts`

`GET` returns `{"prompts": [...]}`, the prompts you saved, newest first.

```json
{"id": "m66160a", "created": 1796208994.1, "name": "Evening", "caption": "Warm jazz piano",
 "lyrics": "", "language": "", "style": ""}
```

| `action` | Other fields | Reply |
| --- | --- | --- |
| `save` | `caption`, `lyrics`, `name`, `language`, `style` | The saved prompt. Saving the same description and lyrics again returns the one already there. |
| `update` | `id` and the fields to change | The prompt |
| `delete` | `id` | |

## Settings

### `GET /api/models/installed`

Checks the active models directory locally. Returns availability flags for `flash`, `step10`, and `yue2`. Each `step15` entry is an installed `[LM, DiT, VAE]` combination.

### `GET /api/settings` and `POST /api/settings`

`GET` returns the folders in use: `{"models": DIR, "audio": DIR}`.

`POST` with `{"models": DIR, "audio": DIR}` saves the folders and restarts the service on them; the reply is status 202 with `{"restarting": true}`. The service checks the files required by the selected model. It is refused while a song is being generated.

To switch models, keep the current folders and saved tuning. Set `launch.model` to `flash`, `yue2`, `ace-step-1.5` or `ace-step-1.0`. For 1.5 copy one installed combination into `step_lm`, `step_dit` and `step_vae` in that order.

An optional `launch` object in the same request saves how the models run: `{"mode": "auto"}` for the configuration chosen for the GPU, or `{"mode": "manual", …}` with any of `precision`, `staged`, `low_vram`, `split_vocab`, `decoder_half`.

Set `launch.loop_depth` to 1, 2 or 3 in either mode to choose the number of passes through the recurrent block. The default is 2. For example, `{"mode":"auto","loop_depth":1}` keeps the recommended hardware settings. Saving restarts the workers to allocate each pass its own cache. `GET /api/launch` reports the effective `loop_depth` and its source. A tunnel reports the running worker’s depth in `GET /api/info`. Launch settings are managed locally on its upstream service. A service started with `--loop-depth` takes that value first, followed by `ACEMUSIC_LOOP_DEPTH`, the saved setting and the default.

### `GET /api/desktop` and `POST /api/desktop`

`{"close_to_tray": true}`: whether closing the desktop window hides it in the tray. Saving it does not restart the service.

### `GET /api/update` and `POST /api/update`

Whether a newer release of ACE Music is published. `GET` reports what is known without reaching the network:

```json
{"current": "0.1.0", "auto": true, "auto_download": false, "skipped": null, "checked": true,
 "latest": "0.2.0", "available": true, "notes": null,
 "url": "https://github.com/ACE-Music/ACE-Music-V1-Flash/releases/tag/v0.2.0", "error": null}
```

`checked` is false until this service has asked; `latest`, `available`, `notes`, `url` and `error` come with the answer. `POST` saves `auto` (check at start; `check_updates` in `settings.json`), `auto_download` (the desktop client downloads a release it finds by itself; `auto_download_updates`, off unless turned on) and `skip` (a version not to offer again, or `null`; `skipped_update`), and with `"check": true` asks now: the release's `latest.json`, or GitHub's latest-release API for a release without one. The request carries no information about the computer. `ACEMUSIC_UPDATE_URL` names another manifest, for tests or a mirror.

## Performance profile

The service runs one benchmark at a time, when no song is running or queued.

| Request | Result |
| --- | --- |
| `GET /api/profile/options` | Devices, backends, installed precisions, concurrency levels and the ten selectable songs; `defaults` names the four preselected. `unavailable` maps each backend that cannot start to the reason it gave, such as a missing weight file or package |
| `POST /api/profile` `{}` | Starts the four-song run. `{"full": true}` runs the configuration matrix; `{"selection": {...}}` runs chosen `samples`, `bits`, `modes` and `concurrency` on one device. Status 202 with the report ID. |
| `GET /api/profile` | The latest report, or `null` |
| `GET /api/profile?id=ID` | One report with its per-song timings. `compact=1` for polling; `compare=ID` adds the changes against another report; `id=reference` is the bundled M5 Max measurement. |
| `GET /api/profile/history` | Saved reports, newest first |
| `GET /api/profile/report.md?id=ID` | The report as Markdown |
| `POST /api/profile/stop` `{"id": ID}` | Stops the run at a safe point and keeps its measurements |

[PROFILE.md](PROFILE.md) explains the numbers.

## Errors

An error reply is JSON with one field, and `install` in the SheetSage2 case:

```json
{"error": "caption is required"}
```

| Status | When |
| --- | --- |
| 400 | The request is wrong, or the song named in a `POST` does not exist |
| 403 | The `Host` is not a loopback name, or a `POST` came from another site's page (see [Basics](#basics)) |
| 404 | The song named in a `GET` does not exist (`{"error": "unknown session or range"}`), or the path is not part of the API (an HTML page) |
| 409 | SheetSage2 is needed and not installed |
| 502 | A model process failed while handling the request |
| 503 | The models are still loading, or their process is gone |

Song IDs are 32 hexadecimal characters. The API takes full IDs; the short forms the command accepts are resolved by the command.
