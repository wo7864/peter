"""Peter 음성 인식 사이드카. 서버가 띄우고, 표준 입출력으로 한 줄씩 주고받는다.

요청: {"audio": "<base64>"}  답: {"text": "...", "audio_ms": 0} 또는 {"error": "..."}
서버가 쉬는 사이 프로세스를 끝내 VRAM을 돌려받는다. 소리는 저장하지 않는다.
"""

import base64
import io
import json
import os
import sys

# 라이브러리가 찍는 글이 답에 섞이지 않게 진짜 표준 출력은 따로 잡아 둔다.
OUT = os.fdopen(os.dup(1), "w", encoding="utf-8")
os.dup2(2, 1)

import av  # noqa: E402
import numpy as np  # noqa: E402
import torch  # noqa: E402
from transformers import AutoModelForSpeechSeq2Seq, AutoProcessor  # noqa: E402

MODEL = os.environ.get("AGENT_STT_MODEL", "CohereLabs/cohere-transcribe-2.0")
LANGUAGE = os.environ.get("AGENT_STT_LANGUAGE", "ko")
RATE = 16_000


def decode(data):
    """webm(opus)·mp4(aac) 등을 16kHz 모노 float32로 바꾼다."""
    resampler = av.AudioResampler(format="flt", layout="mono", rate=RATE)
    chunks = []
    with av.open(io.BytesIO(data)) as container:
        for frame in container.decode(audio=0):
            chunks += [out.to_ndarray().reshape(-1) for out in resampler.resample(frame)]
    chunks += [out.to_ndarray().reshape(-1) for out in resampler.resample(None)]
    return np.concatenate(chunks) if chunks else np.zeros(0, dtype=np.float32)


def load():
    device = "cuda" if torch.cuda.is_available() else "cpu"
    dtype = torch.bfloat16 if device == "cuda" else torch.float32
    processor = AutoProcessor.from_pretrained(MODEL)
    model = AutoModelForSpeechSeq2Seq.from_pretrained(MODEL, dtype=dtype).to(device).eval()
    return processor, model


def transcribe(processor, model, audio):
    # 0.3초도 안 되거나 소리가 없으면 모델이 없는 말을 지어낸다.
    if len(audio) < RATE * 3 // 10 or float(np.abs(audio).max()) < 0.005:
        return ""
    inputs = processor.apply_transcription_request(audio, language=LANGUAGE)
    inputs = inputs.to(model.device, dtype=model.dtype)
    chunk_index = inputs.get("audio_chunk_index")
    with torch.inference_mode():
        outputs = model.generate(**inputs, max_new_tokens=440)
    extra = {} if chunk_index is None else {"audio_chunk_index": chunk_index}
    text = processor.decode(outputs, skip_special_tokens=True, **extra)
    if isinstance(text, list):
        text = " ".join(text)
    return text.strip()


def main():
    loaded = None
    for line in sys.stdin:
        try:
            audio = decode(base64.b64decode(json.loads(line)["audio"]))
            if loaded is None:
                loaded = load()
            reply = {"text": transcribe(*loaded, audio), "audio_ms": len(audio) * 1000 // RATE}
        except Exception as error:  # 한 번의 실패로 프로세스를 끝내지 않는다.
            print(f"stt: {error!r}", file=sys.stderr, flush=True)
            reply = {"error": f"{type(error).__name__}: {error}"[:300]}
        OUT.write(json.dumps(reply, ensure_ascii=False) + "\n")
        OUT.flush()


if __name__ == "__main__":
    main()
