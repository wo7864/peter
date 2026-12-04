"""관찰 비용 측정 드라이버.

측정용 서버(다른 포트·다른 DB)에 새 세션을 만들고 고정 시나리오 메시지 하나를 보낸 뒤,
세션 DB에서 `turn_finished`가 나올 때까지 기다린다. 실행마다 시작 상태를 되돌리고,
끝난 뒤 성공 여부를 기기 상태로 판정해 `raw/<label>-<scenario>-<n>.meta.json`에 남긴다.

예:
  python drive.py --port 7891 --token T --db C:/tmp/measure.db --label before --scenario android-dark --runs 10
"""

import argparse
import json
import os
import sqlite3
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
ADB = Path(os.environ.get("LOCALAPPDATA", "")) / "Android/Sdk/platform-tools/adb.exe"
TURN_TIMEOUT_S = 300

SCENARIOS = {
    "android-dark": {
        "prompt": "에뮬레이터 설정 앱에서 다크 모드를 켜줘.",
    },
    "browser-wiki": {
        "prompt": "브라우저로 한국어 위키백과에서 '대한민국'을 검색하고, 문서 첫 문단을 세 문장으로 요약해줘.",
    },
}


def adb(*args: str) -> str:
    out = subprocess.run([str(ADB), "-s", "emulator-5554", *args], capture_output=True, text=True, timeout=30)
    return out.stdout.strip()


class Api:
    def __init__(self, port: int, token: str):
        self.base = f"http://127.0.0.1:{port}"
        self.token = token

    def call(self, method: str, path: str, body=None):
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(self.base + path, data=data, method=method)
        request.add_header("Authorization", f"Bearer {self.token}")
        if data is not None:
            request.add_header("Content-Type", "application/json")
        with urllib.request.urlopen(request, timeout=60) as response:
            raw = response.read()
            return json.loads(raw) if raw else None


def reset(api: Api, scenario: str) -> None:
    if scenario == "android-dark":
        adb("shell", "cmd", "uimode", "night", "no")
        adb("shell", "am", "force-stop", "com.android.settings")
        adb("shell", "input", "keyevent", "HOME")
    else:
        api.call("POST", "/api/browser/start")
        api.call("POST", "/api/browser/navigate", {"type": "url", "url": "about:blank"})
    time.sleep(2)


def final_text(events: list[dict]) -> str:
    """마지막 턴의 응답 텍스트."""
    text = []
    for event in events:
        if event["type"] == "turn_started":
            text = []
        elif event["type"] == "text_delta":
            text.append(event["text"])
    return "".join(text)


def judge(scenario: str, events: list[dict]) -> tuple[bool, str]:
    if scenario == "android-dark":
        state = adb("shell", "cmd", "uimode", "night")
        return state.endswith("yes"), state
    text = final_text(events)
    # 첫 문단(동아시아·한반도에 있는 공화국)을 읽었는지 본다.
    ok = "동아시아" in text and "한반도" in text
    return ok, text[:200]


def load_events(db: str, session: str) -> list[dict]:
    connection = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        rows = connection.execute(
            "SELECT seq, at, event FROM events WHERE session_id = ? ORDER BY seq", (session,)
        ).fetchall()
    finally:
        connection.close()
    return [dict(json.loads(event), seq=seq, at=at) for seq, at, event in rows]


def run_once(api: Api, db: str, scenario: str) -> dict:
    reset(api, scenario)
    session = api.call("POST", "/api/sessions")["id"]
    started = time.time()
    api.call("POST", f"/api/sessions/{session}/messages", {"text": SCENARIOS[scenario]["prompt"]})
    events: list[dict] = []
    while time.time() - started < TURN_TIMEOUT_S:
        time.sleep(1)
        events = load_events(db, session)
        if any(event["type"] == "turn_finished" for event in events):
            break
    else:
        api.call("POST", f"/api/sessions/{session}/cancel")
        time.sleep(3)
        events = load_events(db, session)
    time.sleep(1)
    ok, evidence = judge(scenario, events)
    return {
        "session": session,
        "scenario": scenario,
        "started": time.strftime("%H:%M:%S", time.localtime(started)),
        "success": ok,
        "evidence": evidence,
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--token", required=True)
    parser.add_argument("--db", required=True)
    parser.add_argument("--label", required=True)
    parser.add_argument("--scenario", choices=SCENARIOS, required=True)
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument("--start", type=int, default=1, help="첫 실행 번호")
    args = parser.parse_args()

    api = Api(args.port, args.token)
    raw = HERE / "raw"
    raw.mkdir(exist_ok=True)
    for n in range(args.start, args.start + args.runs):
        meta = run_once(api, args.db, args.scenario)
        meta.update(label=args.label, n=n)
        name = f"{args.label}-{args.scenario}-{n}"
        (raw / f"{name}.meta.json").write_text(json.dumps(meta, ensure_ascii=False, indent=2), encoding="utf-8")
        events = load_events(args.db, meta["session"])
        with (raw / f"{name}.jsonl").open("w", encoding="utf-8") as file:
            for event in events:
                file.write(json.dumps(event, ensure_ascii=False) + "\n")
        print(f"{name}: success={meta['success']} session={meta['session']}", flush=True)
        if args.scenario == "android-dark":
            adb("shell", "cmd", "uimode", "night", "no")


if __name__ == "__main__":
    sys.exit(main())
