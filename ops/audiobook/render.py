#!/usr/bin/env python3
"""Render a prepared text-and-cast script into resumable, timed chapter audio.

Speech is generated one utterance at a time. Complete utterances are cached, so
an interrupted render resumes without repeating finished work. Nothing is
published by this script.
"""

from __future__ import annotations

import argparse
from array import array
import base64
import hashlib
import http.client
import json
import math
import os
from pathlib import Path
import re
import struct
import stat
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import wave

SAMPLE_RATE = 24_000
MAX_UTTERANCE = 1_500
MAX_PCM_BYTES = 4_000_000
MAX_TIMED_RESPONSE_BYTES = 4_100_000
MAX_CONFIG_BYTES = 16 * 1024 * 1024
MAX_WORDS = 2_000
TERMINAL = object()
VOICE_ID = re.compile(r"^[a-z][a-z0-9_]{0,63}$")


class RenderError(Exception):
    """An input, synthesis, or audio-encoding failure."""


def _json_bytes(value: object) -> bytes:
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def _load_json(path: Path) -> object:
    if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_CONFIG_BYTES:
        raise RenderError(f"invalid or oversized JSON file: {path}")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise RenderError(f"cannot read JSON file: {path}") from error


def validate_script(value: object) -> dict:
    if not isinstance(value, dict) or not isinstance(value.get("title"), str) or not value["title"].strip():
        raise RenderError("input needs a title")
    credits = value.get("credits", "")
    if not isinstance(credits, str) or len(credits) > 8192 or "\0" in credits:
        raise RenderError("invalid voice credits")
    chapters = value.get("chapters")
    if not isinstance(chapters, list) or not chapters or len(chapters) > 500:
        raise RenderError("input needs 1 to 500 chapters")
    for chapter_index, chapter in enumerate(chapters):
        if (not isinstance(chapter, dict) or not isinstance(chapter.get("label"), str)
                or not chapter["label"].strip() or not isinstance(chapter.get("fingerprint"), str)
                or not chapter["fingerprint"] or len(chapter["fingerprint"]) > 200
                or not isinstance(chapter.get("entries"), list) or not chapter["entries"]):
            raise RenderError(f"invalid chapter {chapter_index}")
        for entry_index, entry in enumerate(chapter["entries"]):
            if (not isinstance(entry, dict) or not isinstance(entry.get("ordinal"), int)
                    or isinstance(entry.get("ordinal"), bool) or entry["ordinal"] < 0
                    or not isinstance(entry.get("chunk", 0), int) or isinstance(entry.get("chunk", 0), bool)
                    or entry.get("chunk", 0) < 0
                    or not isinstance(entry.get("text"), str) or not entry["text"].strip()
                    or len(entry["text"]) > MAX_UTTERANCE
                    or not isinstance(entry.get("voice"), str) or not VOICE_ID.fullmatch(entry["voice"])):
                raise RenderError(f"invalid chapter {chapter_index} entry {entry_index}")
            gain = entry.get("gainDb", 0)
            pause = entry.get("pauseMs", 0)
            if (not isinstance(gain, (int, float)) or isinstance(gain, bool) or not math.isfinite(gain)
                    or not -24 <= gain <= 24 or not isinstance(pause, int) or isinstance(pause, bool)
                    or not 0 <= pause <= 10_000):
                raise RenderError(f"invalid audio settings in chapter {chapter_index} entry {entry_index}")
    return value


def _read_token(path: str) -> str:
    token_path = Path(path)
    if token_path.is_symlink() or not token_path.is_file():
        raise RenderError("speech worker token file is unavailable")
    if stat.S_IMODE(token_path.stat().st_mode) & 0o077:
        raise RenderError("speech worker token file must not be group or world accessible")
    token = token_path.read_text(encoding="utf-8").strip()
    if len(token) < 32:
        raise RenderError("speech worker token is too short")
    return token


def timed_records(payload: bytes):
    """Yield validated (kind, bytes) audio and (kind, dict) word records."""
    offset = 0
    while offset < len(payload):
        if offset + 4 > len(payload):
            raise RenderError("speech worker returned truncated timed audio")
        length = struct.unpack_from(">I", payload, offset)[0]
        offset += 4
        if length == 0:
            if offset != len(payload):
                raise RenderError("speech worker returned data after its terminator")
            yield (0, TERMINAL)
            return
        if length < 2 or length > MAX_TIMED_RESPONSE_BYTES or offset + length > len(payload):
            raise RenderError("speech worker returned an invalid timed record")
        kind, body = payload[offset], payload[offset + 1:offset + length]
        offset += length
        if kind == 1:
            if not body or len(body) % 2 or len(body) > 9600:
                raise RenderError("speech worker returned an invalid PCM frame")
            yield kind, body
        elif kind == 2:
            try:
                event = json.loads(body)
            except (UnicodeDecodeError, json.JSONDecodeError) as error:
                raise RenderError("speech worker returned an invalid word event") from error
            if (not isinstance(event, dict) or not isinstance(event.get("word"), str)
                    or not event["word"] or len(event["word"]) > 1500
                    or not isinstance(event.get("index"), int) or isinstance(event.get("index"), bool)
                    or not 0 <= event["index"] < MAX_WORDS
                    or not isinstance(event.get("start"), (int, float))
                    or not math.isfinite(event["start"]) or not 0 <= event["start"] <= 90
                    or ("end" in event and (not isinstance(event["end"], (int, float))
                       or not math.isfinite(event["end"]) or not event["start"] <= event["end"] <= 90))):
                raise RenderError("speech worker returned an invalid word event")
            yield kind, event
        else:
            raise RenderError("speech worker returned an unknown timed record")
    raise RenderError("speech worker ended without a completion marker")


def _parse_timed(payload: bytes) -> tuple[bytes, list[dict]]:
    audio, events, complete = bytearray(), {}, False
    for kind, record in timed_records(payload):
        if kind == 0:
            complete = True
        elif kind == 1:
            audio.extend(record)
            if len(audio) > MAX_PCM_BYTES:
                raise RenderError("speech worker audio exceeds its size limit")
        else:
            events[record["index"]] = record
    if not complete or not audio:
        raise RenderError("speech worker returned no complete audio")
    return bytes(audio), [events[index] for index in sorted(events)]


def _cache_key(engine: str, text: str, voice: str, identity: str) -> str:
    return hashlib.sha256(_json_bytes([1, engine, identity, voice, text])).hexdigest()


def _pocket_cache_path(cache: Path, voice: str, text: str) -> Path:
    digest = hashlib.sha256((voice + "\n" + text).encode("utf-8")).hexdigest()
    return cache / (digest + ".timed")


def _pocket_cache_read(path: Path) -> tuple[bytes, list[dict]] | None:
    try:
        if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_TIMED_RESPONSE_BYTES:
            return None
        return _parse_timed(path.read_bytes())
    except (OSError, RenderError):
        return None


def _atomic_bytes(path: Path, payload: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(prefix=".utterance-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as output:
            output.write(payload)
            output.flush()
            os.fsync(output.fileno())
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def _pocket_response(text: str, voice: str, url: str, token: str) -> bytes:
    endpoint = url.rstrip("/") + "/speech/stream-timed"
    request = urllib.request.Request(
        endpoint, data=_json_bytes({"text": text, "voice": voice}),
        headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"},
        method="POST",
    )
    opener = urllib.request.build_opener(_NoRedirect)
    for attempt in range(4):
        try:
            with opener.open(request, timeout=120) as response:
                if response.status != 200:
                    raise RenderError(f"speech worker returned HTTP {response.status}")
                if response.headers.get_content_type() != "application/vnd.artifact.pcm-timed":
                    raise RenderError("speech worker returned an unexpected audio format")
                payload = response.read(MAX_TIMED_RESPONSE_BYTES + 1)
            break
        except (OSError, http.client.IncompleteRead) as error:
            if isinstance(error, urllib.error.HTTPError) and error.code not in (429, 502, 503, 504):
                raise RenderError(f"speech worker returned HTTP {error.code}") from error
            if attempt == 3:
                raise RenderError("speech worker request failed after four attempts") from error
            time.sleep(3 * (attempt + 1))
    if len(payload) > MAX_TIMED_RESPONSE_BYTES:
        raise RenderError("speech worker response exceeds its size limit")
    _parse_timed(payload)
    return payload


def _qwen_references(path: str | None) -> dict[str, dict]:
    if not path:
        return {}
    value = _load_json(Path(path))
    rows = value.get("voices") if isinstance(value, dict) else None
    if not isinstance(rows, list) or len(rows) > 100:
        raise RenderError("Qwen references file needs a voices list")
    result = {}
    for row in rows:
        if (not isinstance(row, dict) or not isinstance(row.get("voice"), str)
                or not VOICE_ID.fullmatch(row["voice"]) or row["voice"] in result
                or not isinstance(row.get("ref_audio"), str) or not isinstance(row.get("ref_text"), str)
                or not row["ref_text"].strip() or len(row["ref_text"]) > MAX_UTTERANCE
                or not isinstance(row.get("model", "Qwen/Qwen3-TTS-12Hz-1.7B-Base"), str)):
            raise RenderError("invalid Qwen voice reference")
        ref = Path(row["ref_audio"])
        if ref.is_symlink() or not ref.is_file() or ref.stat().st_size > 50_000_000:
            raise RenderError(f"Qwen reference audio is unavailable for {row['voice']}")
        result[row["voice"]] = {
            "path": ref.resolve(), "sha256": hashlib.sha256(ref.read_bytes()).hexdigest(),
            "ref_text": row["ref_text"], "model": row.get("model", "Qwen/Qwen3-TTS-12Hz-1.7B-Base"),
        }
    return result


def _decode_wav(payload: bytes) -> bytes:
    with tempfile.TemporaryDirectory(prefix="artifact-audiobook-") as temporary:
        source, target = Path(temporary) / "source.wav", Path(temporary) / "pcm.wav"
        source.write_bytes(payload)
        command = ["ffmpeg", "-nostdin", "-v", "error", "-protocol_whitelist", "file", "-f", "wav", "-i", str(source), "-f", "wav",
                   "-acodec", "pcm_s16le", "-ac", "1", "-ar", str(SAMPLE_RATE), str(target)]
        try:
            subprocess.run(command, check=True, timeout=120, capture_output=True)
        except (OSError, subprocess.SubprocessError) as error:
            raise RenderError("could not decode Qwen WAV audio") from error
        with wave.open(str(target), "rb") as reader:
            if reader.getnchannels() != 1 or reader.getsampwidth() != 2 or reader.getframerate() != SAMPLE_RATE:
                raise RenderError("Qwen audio conversion produced an invalid format")
            audio = reader.readframes(reader.getnframes())
        if not audio or len(audio) > MAX_PCM_BYTES:
            raise RenderError("Qwen audio is empty or too large")
        return audio


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, response, code, message, headers, new_url):
        return None


def _qwen_synthesize(text: str, voice: str, endpoint: str, reference: dict,
                     token: str) -> tuple[bytes, list[dict]]:
    try:
        clip = reference["path"].read_bytes()
        if hashlib.sha256(clip).hexdigest() != reference["sha256"]:
            raise RenderError("Qwen reference changed during rendering")
        body = {
            "model": reference["model"], "input": text, "task_type": "Base",
            "response_format": "wav", "language": "English",
            "ref_audio": "data:audio/wav;base64," + base64.b64encode(clip).decode("ascii"), "ref_text": reference["ref_text"],
            "x_vector_only_mode": False,
        }
        request = urllib.request.Request(endpoint.rstrip("/") + "/v1/audio/speech",
            data=_json_bytes(body), headers={"Authorization": "Bearer " + token,
                                               "Content-Type": "application/json"}, method="POST")
        opener = urllib.request.build_opener(_NoRedirect)
        with opener.open(request, timeout=180) as response:
            if response.status != 200:
                raise RenderError(f"Qwen worker returned HTTP {response.status}")
            payload = response.read(MAX_PCM_BYTES * 8 + 1)
    except (OSError, http.client.IncompleteRead) as error:
        raise RenderError(f"Qwen synthesis request failed for voice {voice}") from error
    if len(payload) > MAX_PCM_BYTES * 8:
        raise RenderError("Qwen response exceeds its size limit")
    # Voice-clone endpoints return a WAV file, which ffmpeg converts to PCM16.
    # This endpoint does not return word timing, so block-level cues remain exact.
    return _decode_wav(payload), []


def _utf16_offset(text: str, offset: int) -> int:
    return len(text[:offset].encode("utf-16-le")) // 2


def _map_words(text: str, events: list[dict]) -> list[list[int]]:
    words, cursor = [], 0
    for event in events:
        spelling = event["word"]
        match = re.search(re.escape(spelling), text[cursor:], flags=re.IGNORECASE)
        if not match:
            continue
        start = cursor + match.start()
        end = cursor + match.end()
        cursor = end
        words.append([
            max(0, round(float(event["start"]) * 1000)),
            _utf16_offset(text, start), _utf16_offset(text, end),
        ])
    return words


def _cache_read(path: Path) -> tuple[bytes, list[dict]] | None:
    audio_path, metadata_path = path.with_suffix(".pcm"), path.with_suffix(".json")
    try:
        if (path.is_symlink() or audio_path.is_symlink() or metadata_path.is_symlink()
                or not audio_path.is_file() or not metadata_path.is_file()
                or audio_path.stat().st_size > MAX_PCM_BYTES):
            return None
        audio, metadata = audio_path.read_bytes(), json.loads(metadata_path.read_text(encoding="utf-8"))
        if (metadata.get("version") != 1 or not audio or len(audio) % 2
                or hashlib.sha256(audio).hexdigest() != metadata.get("pcm_sha256")
                or not isinstance(metadata.get("words"), list)):
            return None
        return audio, metadata["words"]
    except (OSError, UnicodeError, json.JSONDecodeError, AttributeError):
        return None


def _cache_write(path: Path, audio: bytes, events: list[dict]) -> None:
    metadata = {"version": 1, "pcm_sha256": hashlib.sha256(audio).hexdigest(), "words": events}
    _atomic_bytes(path.with_suffix(".pcm"), audio)
    _atomic_bytes(path.with_suffix(".json"), _json_bytes(metadata))


def _utterance(entry: dict, cache: Path, engine: str, identity: str,
               pocket: tuple[str, str] | None, qwen: tuple[str, dict, str] | None,
               offline: bool = False) -> tuple[bytes, list[dict]]:
    voice = entry["voice"]
    if voice.startswith("pocket_"):
        engine_key = "pocket-timed-v1"
    elif voice in (qwen[1] if qwen else {}):
        engine_key = "qwen-base"
    else:
        raise RenderError(f"no configured speech worker can render voice {voice}")
    if engine and engine != engine_key and not offline:
        raise RenderError("mixed speech engines cannot share one render")
    if engine_key == "qwen-base":
        reference = qwen[1][voice]
        cache_identity = _json_bytes([identity, reference["sha256"], reference["model"],
                                      reference["ref_text"]]).decode()
    else:
        reference = None
        raw_cache = _pocket_cache_path(cache, voice, entry["text"])
        cached = _pocket_cache_read(raw_cache)
        if cached:
            return cached
        if offline or not pocket:
            raise RenderError(f"offline audio cache is missing for {voice}")
        payload = _pocket_response(entry["text"], voice, *pocket)
        _atomic_bytes(raw_cache, payload)
        return _parse_timed(payload)
    key = _cache_key(engine_key, entry["text"], voice, cache_identity)
    cached = _cache_read(cache / key)
    if cached:
        return cached
    if offline:
        raise RenderError(f"offline audio cache is missing for {voice}")
    pcm, events = _qwen_synthesize(entry["text"], voice, qwen[0], reference, qwen[2])
    _cache_write(cache / key, pcm, events)
    return pcm, events


def _silence(samples: int) -> bytes:
    return bytes(max(0, samples) * 2)


def _apply_gain_and_guard(pcm: bytes, gain_db: float) -> bytes:
    if not pcm or len(pcm) % 2:
        raise RenderError("invalid PCM utterance")
    samples = array("h")
    samples.frombytes(pcm)
    if sys.byteorder != "little":
        samples.byteswap()
    peak = max(abs(min(samples)), max(samples))
    if not peak:
        raise RenderError("speech worker returned silent audio")
    # Limit each utterance to -1 dBFS, leaving headroom for the encoder.
    gain = min(10 ** (gain_db / 20), 29_204 / peak)
    adjusted = array("h", (round(sample * gain) for sample in samples))
    if sys.byteorder != "little":
        adjusted.byteswap()
    return adjusted.tobytes()


def _encode_mp3(pcm: bytes, output: Path, credits: str) -> int:
    output.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary_name = tempfile.mkstemp(prefix=".chapter-", suffix=".wav", dir=output.parent)
    os.close(fd)
    temporary = Path(temporary_name)
    try:
        with wave.open(str(temporary), "wb") as writer:
            writer.setnchannels(1)
            writer.setsampwidth(2)
            writer.setframerate(SAMPLE_RATE)
            writer.writeframes(pcm)
        encoded = output.with_name(output.stem + ".partial" + output.suffix)
        command = ["ffmpeg", "-nostdin", "-v", "error", "-y", "-i", str(temporary),
                   "-codec:a", "libmp3lame", "-b:a", "64k", "-ac", "1", "-ar", str(SAMPLE_RATE),
                   "-write_xing", "1", "-metadata", "comment=" + credits, str(encoded)]
        try:
            subprocess.run(command, check=True, timeout=900, capture_output=True)
        except (OSError, subprocess.SubprocessError) as error:
            encoded.unlink(missing_ok=True)
            raise RenderError(f"could not encode chapter {output.name}") from error
        if not encoded.is_file() or encoded.stat().st_size == 0:
            raise RenderError(f"ffmpeg produced no audio for {output.name}")
        os.replace(encoded, output)
        return output.stat().st_size
    finally:
        temporary.unlink(missing_ok=True)


def render(script: dict, output: Path, cache: Path, *,
           pocket: tuple[str, str] | None, qwen: tuple[str, dict, str] | None,
           make_m4b: bool = False, offline: bool = False) -> dict:
    validate_script(script)
    cache.mkdir(parents=True, exist_ok=True)
    if cache.is_symlink():
        raise RenderError("cache directory cannot be a symlink")
    output.mkdir(parents=True, exist_ok=True)
    if output.is_symlink():
        raise RenderError("output directory cannot be a symlink")

    engine, identity = "", ""
    if pocket:
        engine, identity = "pocket-timed-v1", pocket[0].rstrip("/")
    elif qwen:
        engine, identity = "qwen-base", qwen[0].rstrip("/")
    credits = script.get("credits", "")
    chapters_out, total_bytes = [], 0
    for chapter_index, chapter in enumerate(script["chapters"]):
        pcm, cues = bytearray(), []
        samples = 0
        for entry in chapter["entries"]:
            pause_samples = entry.get("pauseMs", 0) * SAMPLE_RATE // 1000
            if pause_samples:
                pcm.extend(_silence(pause_samples))
                samples += pause_samples
            if not re.search(r"[^\W_]", entry["text"], flags=re.UNICODE):
                audio, word_events = _silence(SAMPLE_RATE * 300 // 1000), []
            else:
                audio, word_events = _utterance(entry, cache, engine, identity, pocket, qwen, offline)
                audio = _apply_gain_and_guard(audio, float(entry.get("gainDb", 0)))
            start = samples
            pcm.extend(audio)
            samples += len(audio) // 2
            cue = {
                "ordinal": entry["ordinal"], "chunk": entry.get("chunk", 0),
                "startMs": round(start * 1000 / SAMPLE_RATE),
                "endMs": round(samples * 1000 / SAMPLE_RATE),
            }
            words = _map_words(entry["text"], word_events)
            if words:
                cue["words"] = words
            cues.append(cue)
        if not pcm:
            raise RenderError(f"chapter {chapter_index} has no audio")
        target = output / f"{chapter_index}.mp3"
        total_bytes += _encode_mp3(bytes(pcm), target, credits)
        chapters_out.append({
            "label": chapter["label"], "fingerprint": chapter["fingerprint"],
            "file": target.name, "durationMs": round(samples * 1000 / SAMPLE_RATE), "cues": cues,
        })
    manifest = {"version": 1, "title": script["title"], "chapters": chapters_out}
    if credits:
        manifest["credits"] = credits
    manifest_path = output / "manifest.json"
    encoded_manifest = _json_bytes(manifest)
    if len(encoded_manifest) > MAX_CONFIG_BYTES:
        raise RenderError("timings exceed the server manifest limit")
    _atomic_bytes(manifest_path, encoded_manifest)
    total_bytes += manifest_path.stat().st_size
    if make_m4b:
        _make_m4b(chapters_out, output, script["title"], credits)
    return {"chapters": len(chapters_out), "bytes": total_bytes, "manifest": manifest_path}


def _make_m4b(chapters: list[dict], output: Path, book_title: str, credits: str) -> None:
    with tempfile.TemporaryDirectory(prefix="artifact-m4b-", dir=output) as temporary:
        concat, metadata = Path(temporary) / "concat.txt", Path(temporary) / "chapters.ffmeta"
        concat.write_text("".join(f"file '../{row['file']}'\n" for row in chapters),
                          encoding="utf-8")
        lines = [";FFMETADATA1"]
        offset = 0
        for chapter in chapters:
            start, end = offset, offset + int(chapter["durationMs"])
            title = chapter["label"].replace("\\", "\\\\").replace("=", "\\=").replace(";", "\\;").replace("#", "\\#").replace("\n", " ")
            lines.extend(["[CHAPTER]", "TIMEBASE=1/1000", f"START={start}",
                          f"END={end}", f"title={title}"])
            offset = end
        metadata.write_text("\n".join(lines) + "\n", encoding="utf-8")
        target, partial = output / "audiobook.m4b", output / "audiobook.partial.m4b"
        command = ["ffmpeg", "-nostdin", "-v", "error", "-y", "-f", "concat", "-safe", "0",
                   "-i", str(concat), "-i", str(metadata), "-map", "0:a:0", "-map_metadata", "1",
                   "-metadata", "title=" + book_title, "-metadata", "comment=" + credits,
                   "-c:a", "aac", "-b:a", "64k", "-movflags", "+faststart", str(partial)]
        try:
            subprocess.run(command, check=True, timeout=1800, capture_output=True)
        except (OSError, subprocess.SubprocessError) as error:
            partial.unlink(missing_ok=True)
            raise RenderError("could not assemble M4B audiobook") from error
        if not partial.is_file() or not partial.stat().st_size:
            raise RenderError("ffmpeg produced an empty M4B")
        os.replace(partial, target)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--cache", required=True, type=Path)
    parser.add_argument("--m4b", action="store_true", help="also assemble audiobook.m4b")
    parser.add_argument("--offline", action="store_true", help="use only cached utterances; do not contact workers")
    args = parser.parse_args(argv)
    try:
        script = validate_script(_load_json(args.input))
        pocket_url = os.environ.get("POCKET_TTS_WORKER_URL", "").strip()
        pocket_token_file = os.environ.get("POCKET_TTS_WORKER_TOKEN_FILE", "").strip()
        pocket = None
        if not args.offline and (pocket_url or pocket_token_file):
            if not pocket_url or not pocket_token_file:
                raise RenderError("set both Pocket worker URL and token-file path")
            pocket = (pocket_url, _read_token(pocket_token_file))
        references_file = os.environ.get("AUDIOBOOK_QWEN_REFERENCES_FILE")
        qwen_references = _qwen_references(references_file) if references_file else {}
        qwen_url = os.environ.get("AUDIOBOOK_QWEN_BASE_URL", "").strip()
        qwen_token_file = os.environ.get("AUDIOBOOK_QWEN_TOKEN_FILE", "").strip()
        qwen = None
        if qwen_url and qwen_references:
            if not args.offline and not qwen_token_file:
                raise RenderError("Qwen requires AUDIOBOOK_QWEN_TOKEN_FILE")
            qwen_token = _read_token(qwen_token_file) if qwen_token_file and not args.offline else ""
            qwen = (qwen_url, qwen_references, qwen_token)
        elif qwen_url or references_file:
            raise RenderError("Qwen needs both AUDIOBOOK_QWEN_BASE_URL and AUDIOBOOK_QWEN_REFERENCES_FILE")
        result = render(script, args.output, args.cache, pocket=pocket, qwen=qwen,
                        make_m4b=args.m4b, offline=args.offline)
        print(json.dumps({"chapters": result["chapters"], "bytes": result["bytes"],
                          "manifest": str(result["manifest"])}))
        return 0
    except RenderError as error:
        print(f"audiobook render failed: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
