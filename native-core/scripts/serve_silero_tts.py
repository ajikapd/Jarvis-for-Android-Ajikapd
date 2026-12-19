#!/usr/bin/env python3
"""Serve a trusted Silero v5.6 Russian model on CPU via POST /v1/audio/speech.

Download v5_6_ru.pt from https://models.silero.ai/models/tts/ru/v5_6_ru.pt.
Install PyTorch in the Python environment where the server runs.
Bind to loopback by default. For remote use, put a TLS reverse proxy in front
and set JARVIS_TTS_TOKEN in the server environment and the PRO app.
"""
import argparse
import hmac
import io
import json
import os
import threading
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

VOICES = ("aidar", "baya", "kseniya", "xenia", "eugene")
SAMPLE_RATE = 24000


def handler(model, torch, token):
    inference = threading.Lock()

    class TtsHandler(BaseHTTPRequestHandler):
        def authorized(self):
            if not token:
                return True
            return hmac.compare_digest(
                self.headers.get("Authorization", "").encode(), f"Bearer {token}".encode()
            )

        def respond(self, code, payload, kind="application/json"):
            self.send_response(code)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def json_response(self, code, payload):
            self.respond(code, json.dumps(payload, ensure_ascii=False).encode())

        def do_GET(self):
            if not self.authorized():
                return self.json_response(401, {"error": "authorization required"})
            if self.path != "/v1/audio/voices":
                return self.json_response(404, {"error": "route not found"})
            self.json_response(200, {"model": "silero", "voices": list(VOICES)})

        def do_POST(self):
            if not self.authorized():
                return self.json_response(401, {"error": "authorization required"})
            if self.path != "/v1/audio/speech":
                return self.json_response(404, {"error": "route not found"})
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if not 0 < length <= 24000:
                    return self.json_response(413, {"error": "invalid request size"})
                request = json.loads(self.rfile.read(length))
                if not isinstance(request, dict):
                    raise ValueError("invalid request")
                text = request.get("input")
                voice = request.get("voice", "xenia")
                if not isinstance(text, str) or not text.strip() or len(text) > 1200:
                    raise ValueError("input must contain 1–1200 characters")
                if voice not in VOICES or request.get("model", "silero") != "silero":
                    raise ValueError("unknown voice or model")
                if request.get("response_format", "wav") != "wav":
                    raise ValueError("only wav is supported")
            except (ValueError, UnicodeError) as error:
                return self.json_response(400, {"error": str(error)})

            try:
                with inference, torch.inference_mode():
                    audio = model.apply_tts(text=text, speaker=voice, sample_rate=SAMPLE_RATE)
                    pcm = audio.detach().cpu().clamp(-1, 1).mul(32767).to(torch.int16).numpy().astype("<i2").tobytes()
                buffer = io.BytesIO()
                with wave.open(buffer, "wb") as out:
                    out.setparams((1, 2, SAMPLE_RATE, 0, "NONE", "not compressed"))
                    out.writeframes(pcm)
            except Exception:
                return self.json_response(500, {"error": "speech synthesis failed"})
            self.respond(200, buffer.getvalue(), "audio/wav")

    return TtsHandler


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model", required=True, help="Local path to trusted v5_6_ru.pt")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8787)
    args = parser.parse_args()
    token = os.environ.get("JARVIS_TTS_TOKEN", "")
    if args.host not in ("127.0.0.1", "localhost") and not token:
        parser.error("non-loopback binding requires JARVIS_TTS_TOKEN")
    import torch

    torch.set_num_threads(2)
    model = torch.package.PackageImporter(args.model).load_pickle("tts_models", "model")
    model.to(torch.device("cpu"))
    with ThreadingHTTPServer((args.host, args.port), handler(model, torch, token)) as server:
        print(f"Silero TTS listening on {args.host}:{args.port}", flush=True)
        server.serve_forever()


if __name__ == "__main__":
    main()
