import hashlib
import io
import json
from pathlib import Path
import struct
import tempfile
import unittest
import wave
from unittest.mock import patch

import render


def record(kind, value):
    if kind == 1:
        body = bytes([kind]) + value
    else:
        body = bytes([kind]) + json.dumps(value, separators=(",", ":")).encode()
    return struct.pack(">I", len(body)) + body


class TimedProtocolTests(unittest.TestCase):
    def test_retries_interrupted_reads_without_caching_partial_audio(self):
        complete = record(1, bytes([1, 0])) + bytes(4)
        with patch("urllib.request.build_opener") as create, patch("time.sleep") as sleep:
            response = create.return_value.open.return_value.__enter__.return_value
            response.status = 200
            response.headers.get_content_type.return_value = "application/vnd.artifact.pcm-timed"
            response.read.side_effect = [render.http.client.IncompleteRead(b"partial"), complete]
            self.assertEqual(render._pocket_response("Hi", "pocket_alba", "https://worker.test", "test"), complete)
            sleep.assert_called_once_with(3)

    def test_reads_audio_and_completed_word_timing(self):
        payload = (record(1, b"\x01\x00\x02\x00")
                   + record(2, {"word": "Hi", "index": 0, "start": 0.1})
                   + record(2, {"word": "Hi", "index": 0, "start": 0.1, "end": 0.3})
                   + struct.pack(">I", 0))
        pcm, events = render._parse_timed(payload)
        self.assertEqual(pcm, b"\x01\x00\x02\x00")
        self.assertEqual(events, [{"word": "Hi", "index": 0, "start": 0.1, "end": 0.3}])

    def test_rejects_missing_end_marker_and_trailing_data(self):
        with self.assertRaises(render.RenderError):
            render._parse_timed(record(1, b"\x01\x00"))
        with self.assertRaises(render.RenderError):
            render._parse_timed(struct.pack(">I", 0) + record(1, b"\x01\x00"))

    def test_rejects_malformed_word_timing(self):
        payload = record(2, {"word": "Hi", "index": 0, "start": 0.4, "end": 0.2})
        with self.assertRaises(render.RenderError):
            render._parse_timed(payload + struct.pack(">I", 0))

    def test_pocket_cache_uses_shared_voice_text_digest_and_raw_protocol(self):
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory)
            voice, text = "pocket_vz_peter_bishop", "Hello there."
            path = render._pocket_cache_path(cache, voice, text)
            self.assertEqual(path.name, hashlib.sha256((voice + "\n" + text).encode()).hexdigest() + ".timed")
            raw = record(1, b"\x01\x00") + struct.pack(">I", 0)
            render._atomic_bytes(path, raw)
            self.assertEqual(path.read_bytes(), raw)
            self.assertEqual(render._pocket_cache_read(path), (b"\x01\x00", []))
            with patch.object(render, "_pocket_response", side_effect=AssertionError("cache miss")):
                audio, words = render._utterance(
                    {"voice": voice, "text": text}, cache, "pocket-timed-v1",
                    "http://worker", ("http://worker", "a" * 32), None)
            self.assertEqual((audio, words), (b"\x01\x00", []))

    def test_offline_render_uses_prefetched_protocol_without_worker_credentials(self):
        script = {
            "title": "Short story",
            "chapters": [{
                "label": "Chapter 1", "fingerprint": "abc",
                "entries": [{"ordinal": 0, "text": "Hello.", "voice": "pocket_alba"}],
            }],
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cache = root / "cache"
            path = render._pocket_cache_path(cache, "pocket_alba", "Hello.")
            raw = record(1, b"\x01\x00" * 12) + struct.pack(">I", 0)
            render._atomic_bytes(path, raw)
            with patch.object(render, "_encode_mp3", return_value=100):
                result = render.render(script, root / "output", cache,
                                       pocket=None, qwen=None, offline=True)
            self.assertEqual(result["chapters"], 1)
            self.assertTrue((root / "output" / "manifest.json").is_file())


class CueTests(unittest.TestCase):
    def test_silent_audio_never_replaces_a_spoken_passage(self):
        with self.assertRaises(render.RenderError):
            render._apply_gain_and_guard(bytes(480), 0)

    def test_qwen_uses_the_same_reference_and_caches_by_clip_and_transcript(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            wav = io.BytesIO()
            with wave.open(wav, "wb") as writer:
                writer.setnchannels(1)
                writer.setframerate(render.SAMPLE_RATE)
                writer.setsampwidth(2)
                writer.writeframes(struct.pack("<h", 2) * 2400)
            clip = root / "sample.wav"
            clip.write_bytes(wav.getvalue())
            references = root / "voices.json"
            references.write_text(json.dumps({"voices": [
                {"voice": "narrator", "ref_audio": str(clip), "ref_text": "Hello."}
            ]}))
            voices = render._qwen_references(str(references))
            url = "https://worker.test"
            args = ({"voice": "narrator", "text": "Chapter one."}, root / "cache",
                    "qwen-base", url, None, (url, voices, "a" * 32))
            with patch("urllib.request.build_opener") as create:
                opener = create.return_value
                response = opener.open.return_value.__enter__.return_value
                response.status, response.read.return_value = 200, wav.getvalue()
                audio, events = render._utterance(*args)
                self.assertEqual((len(audio), events), (4800, []))
                request = opener.open.call_args.args[0]
                self.assertEqual(request.full_url, url + "/v1/audio/speech")
                body = json.loads(request.data)
                self.assertTrue(body["ref_audio"].startswith("data:audio/wav;base64,"))
                self.assertEqual(body["ref_text"], "Hello.")
                self.assertEqual(render._utterance(*args, offline=True), (audio, events))
                voices["narrator"]["ref_text"] = "Another transcript."
                with self.assertRaises(render.RenderError):
                    render._utterance(*args, offline=True)
                clip.write_bytes(b"changed")
                with self.assertRaises(render.RenderError):
                    render._utterance(*args)
                opener.open.assert_called_once()

    def test_word_offsets_are_utf16_and_relative_to_spoken_text(self):
        text = "Hi 🙂, José."
        events = [
            {"word": "Hi", "index": 0, "start": 0.1},
            {"word": "José", "index": 1, "start": 0.6},
        ]
        self.assertEqual(render._map_words(text, events), [[100, 0, 2], [600, 7, 11]])

    def test_gain_guard_lowers_hot_audio_without_clipping(self):
        pcm = struct.pack("<hhhh", 30_000, -30_000, 8_000, -8_000)
        adjusted = render._apply_gain_and_guard(pcm, 12)
        samples = struct.unpack("<hhhh", adjusted)
        self.assertLessEqual(max(abs(sample) for sample in samples), 29_204)
        self.assertGreater(samples[0], 0)

    def test_punctuation_only_block_is_rendered_as_silence_without_worker(self):
        script = {
            "title": "Short story",
            "chapters": [{
                "label": "Chapter 1", "fingerprint": "abc",
                "entries": [{"ordinal": 4, "chunk": 0, "text": "“…”",
                             "voice": "pocket_vz_peter_bishop", "pauseMs": 0}],
            }],
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch.object(render, "_encode_mp3", return_value=100) as encode:
                result = render.render(script, root / "output", root / "cache",
                                       pocket=None, qwen=None)
            self.assertEqual(result["chapters"], 1)
            wav = encode.call_args.args[0]
            self.assertEqual(len(wav), 14_400)
            manifest = json.loads((root / "output" / "manifest.json").read_text())
            self.assertEqual(manifest["chapters"][0]["cues"][0]["startMs"], 0)
            self.assertEqual(manifest["chapters"][0]["cues"][0]["endMs"], 300)

    def test_missing_audio_worker_fails_closed(self):
        script = {
            "title": "Short story",
            "chapters": [{
                "label": "Chapter 1", "fingerprint": "abc",
                "entries": [{"ordinal": 0, "text": "Hello.", "voice": "pocket_alba"}],
            }],
        }
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaises(render.RenderError):
                render.render(script, Path(directory) / "output", Path(directory) / "cache",
                              pocket=None, qwen=None)


if __name__ == "__main__":
    unittest.main()
