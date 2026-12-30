# Prepare a recorded audiobook for Listen

Render on a trusted machine with access to the text and speech worker. Listen plays
the completed recording without calling the worker. The [reader bridge](../../assets/reader-bridge.js)
and [shared narration code](../../assets/shell/11-reader-script.js) supply chapter order,
pronunciation, passage boundaries and pauses. The manuscript must already use the
[e-reader adapter and cast markup](../../docs/readable-artifacts.md#voice-roles).
Review the dialogue tags and suggested cast first. This tool does no speaker inference.

## Render

Use Python 3.11+, Playwright for Python, Chrome and FFmpeg with libmp3lame and AAC.
Choose a private work directory outside the repository. Scripts and caches contain book
text or audio. Use the exact HTML for the target revision. Extract only trusted local
manuscripts, since Chrome runs their scripts inside a sandboxed iframe.

```sh
umask 077
mkdir -p "$WORK"
python3 ops/audiobook/extract.py --html "$BOOK_HTML" --title "$TITLE" \
  --chrome "$CHROME" --catalog "$POCKET_TTS_VOICE_CATALOG" --output "$WORK/script.json"
```

The Pocket catalog has a `voices` array of `id` (without the `pocket_` prefix)
and `gainDb`. The first catalog match in each role's `suggest` list wins. The
extractor stops if a role has no matching voice or a chapter is truncated. Review
the output before generation. Add the applicable [source credits](../pocket-tts/README.md#voice-sources-and-credits)
as a top-level `credits` string in the script. They travel in the manifest and
the audio metadata. Use only approved voice sources.

Set `POCKET_TTS_WORKER_URL` to the private timed worker or gateway and
`POCKET_TTS_WORKER_TOKEN_FILE` to a private token file (mode 0400 or 0600).
Use the secret manager. Keep credentials out of scripts and command arguments.

```sh
python3 ops/audiobook/render.py --input "$WORK/script.json" --cache "$WORK/cache" \
  --output "$WORK/staging" --m4b
```

Pocket retries interrupted requests up to three times. Rerun the same command
after an interruption. Valid completed utterances are
reused. Pocket cache keys use voice ID and spoken text. Use a fresh cache if the
voice state or model changes. Use `--offline` for a cache-only rebuild. Missing,
incomplete or silent speech fails the render. Punctuation-only fragments get a
short pause. Natural pauses, catalog gains and a peak guard are baked in. No
loudness target is guaranteed. Review playback before installing.

The output is a private `manifest.json`, numbered mono MP3 chapters and,
with `--m4b`, a single chapterized `audiobook.m4b` for standalone playback.
Keep the M4B outside the server directory. Listen uses the chapter files so
seeking and resuming do not require downloading the whole book.

## Optional Qwen3-TTS Base generation

Use an authorized Base endpoint supporting `POST /v1/audio/speech`, WAV
responses and data-URI reference audio. The existing live CustomVoice adapter
has a separate contract. Unset both Pocket variables. Assign a stable non-Pocket
voice ID to each cast member's script entries and reset their Pocket gains.
Keep the text, chunk order and fingerprints intact. Set `AUDIOBOOK_QWEN_BASE_URL`,
`AUDIOBOOK_QWEN_TOKEN_FILE` and `AUDIOBOOK_QWEN_REFERENCES_FILE`. The last points
to a private file like this, with one approved reference per voice.

```json
{"voices":[{"voice":"narrator","ref_audio":"/private/narrator.wav","ref_text":"The exact spoken transcript."}]}
```

Use short WAV clips with documented permission. The renderer sends the clip and
transcript to the configured endpoint. It keys the cache by endpoint, model,
reference digest, transcript, voice and text. The default English model is
`Qwen/Qwen3-TTS-12Hz-1.7B-Base`. This mode provides passage highlighting.
Pocket supplies word timings as well. No voice design or user uploads are required.

## Install and verify

1. Set `AUDIOBOOK_DIR` on the server to a dedicated absolute directory outside
   public assets, bundles and backups. Restart the service when changing this setting.
2. Confirm the organization, artifact ID, revision and source hash. Copy the
   manifest and only the numbered MP3s into a fresh staging directory next to
   `$AUDIOBOOK_DIR/<org>/<artifact-id>/<revision>`. Use operator-owned directories
   readable by the server (0750 directories and 0640 files). No symlinks.
   Verify file checksums. Rename the directory into place atomically. Never
   render into a served directory. A new revision requires a new recording.
3. With a permitted viewer, check `GET /{id}/speech/voices` for
   `audiobookRevision`. Open Listen and test Play, highlighting, seek, saved
   place and chapter transitions. A byte range on
   `/{id}/speech/audiobook/{revision}/0.mp3` should return 206. Verify that a
   viewer without access cannot fetch the recording. The same artifact access
   checks protect the manifest and the MP3s. The server accepts up to 500 chapters
   and a 16 MiB manifest. The artifact bundle limit stays unchanged.
4. To withdraw a recording, move its revision directory outside the served tree.
   Reload the viewer. Delete retired recordings and private generation caches
   according to the book's retention policy. They are separate from artifact storage.

Run `python3 -B -m unittest discover -s ops/audiobook` for renderer tests.
The browser suite includes `reader-audiobook` and `reader-recording`. Follow
[CONTRIBUTING.md](../../CONTRIBUTING.md) for the pinned browser and release binary.
