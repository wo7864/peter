"""관찰 비용 집계. `raw/*.jsonl`(세션 이벤트, `at`은 기록 시각 ms)을 읽어 실행별·묶음별 표를 낸다.

  python analyze.py                 # 마크다운 표를 출력하고 analysis.json을 쓴다
  python analyze.py --label before  # 한 묶음만

지표 정의:
- 턴 시간: 마지막 `turn_started` → `turn_finished`.
- 도구 시간: 도구마다 `tool_call_running` → `tool_call_finished`. Codex 백엔드는 도구를 하나씩 실행하므로 합이 곧 벽시계 시간이다.
- 모델 대기: 턴 시간 − 도구 시간(Codex 내부 처리·네트워크 포함).
- 토큰: `response_finished.usage` 합. 입력은 캐시 읽기를 포함한다.
- 고정 프롬프트 비중: 첫 요청 입력 토큰 × 요청 수 ÷ 입력 합.
- 결과 크기: `tool_call_finished.size`(텍스트 글자 수, 이미지 수·바이트).
- 관찰 결과: 관찰 도구(get_ui_tree·get_page_tree·screenshot·wait_for 등)의 결과와 조작 도구에 붙은 스크린샷.
"""

import argparse
import json
import statistics
from collections import Counter, defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
OBSERVE = ("get_ui_tree", "get_page_tree", "screenshot", "wait_for", "current_app", "list_apps",
           "list_devices", "list_tabs", "get_text", "read_page")


def is_observe(name: str) -> bool:
    return any(name.endswith(suffix) for suffix in OBSERVE)


def analyze_run(events: list[dict]) -> dict:
    start = max(i for i, e in enumerate(events) if e["type"] == "turn_started")
    turn = events[start:]
    t0 = turn[0]["at"]
    end = next((e for e in turn if e["type"] == "turn_finished"), turn[-1])
    turn_ms = end["at"] - t0

    running: dict[str, dict] = {}
    tools = []
    usage = Counter()
    responses = 0
    first_input = None
    for e in turn:
        kind = e["type"]
        if kind == "tool_call_running":
            running[e["id"]] = e
        elif kind == "tool_call_finished":
            began = running.pop(e["id"], None)
            size = e.get("size") or {}
            name = began["name"] if began else "?"
            tools.append({
                "name": name,
                "ms": e["at"] - began["at"] if began else 0,
                "error": e["is_error"],
                "chars": size.get("text_chars", 0),
                "images": size.get("images", 0),
                "image_bytes": size.get("image_bytes", 0),
                "observe": is_observe(name),
                "screenshot_flag": (began or {}).get("input", {}).get("screenshot"),
            })
        elif kind == "response_finished":
            responses += 1
            usage.update(e["usage"])
            if first_input is None:
                first_input = e["usage"]["input_tokens"]

    tool_ms = sum(t["ms"] for t in tools)
    obs_chars = sum(t["chars"] for t in tools if t["observe"])
    act_images = sum(t["images"] for t in tools if not t["observe"])
    return {
        "reason": end.get("reason"),
        "turn_s": turn_ms / 1000,
        "model_s": (turn_ms - tool_ms) / 1000,
        "tool_s": tool_ms / 1000,
        "responses": responses,
        "tool_calls": len(tools),
        "tool_errors": sum(t["error"] for t in tools),
        "input": usage["input_tokens"],
        "cached": usage["cache_read_input_tokens"],
        "uncached": usage["input_tokens"] - usage["cache_read_input_tokens"],
        "output": usage["output_tokens"],
        # 첫 요청 입력 ≈ 매 요청 다시 보내는 고정 프롬프트(시스템·도구 정의·사용자 메시지).
        "fixed_share": (first_input or 0) * responses / max(usage["input_tokens"], 1),
        "chars": sum(t["chars"] for t in tools),
        "observe_chars": obs_chars,
        "images": sum(t["images"] for t in tools),
        "action_images": act_images,
        "image_kb": sum(t["image_bytes"] for t in tools) / 1024,
        "observe_calls": sum(t["observe"] for t in tools),
        "sequence": " > ".join(t["name"] for t in tools),
        "tools": tools,
    }


def stats(values: list[float]) -> dict:
    return {
        "mean": statistics.mean(values),
        "stdev": statistics.stdev(values) if len(values) > 1 else 0.0,
        "min": min(values),
        "max": max(values),
    }


METRICS = ["turn_s", "model_s", "tool_s", "responses", "tool_calls", "observe_calls", "input", "cached",
           "uncached", "output", "fixed_share", "chars", "observe_chars", "images", "action_images", "image_kb"]


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--label")
    args = parser.parse_args()

    groups: dict[str, list[dict]] = defaultdict(list)
    for meta_path in sorted((HERE / "raw").glob("*.meta.json")):
        meta = json.loads(meta_path.read_text(encoding="utf-8"))
        if args.label and meta["label"] != args.label:
            continue
        events_path = meta_path.with_name(meta_path.name.replace(".meta.json", ".jsonl"))
        events = [json.loads(line) for line in events_path.read_text(encoding="utf-8").splitlines()]
        run = analyze_run(events)
        run.update(n=meta["n"], started=meta["started"], success=meta["success"])
        groups[f"{meta['label']}/{meta['scenario']}"].append(run)

    summary = {}
    for group, runs in sorted(groups.items()):
        runs.sort(key=lambda run: run["n"])
        print(f"\n### {group} ({len(runs)}회, 성공 {sum(r['success'] for r in runs)}/{len(runs)})\n")
        print("| # | 시작 | 요청 | 입력 | 캐시 읽기 | 출력 | 도구 | 관찰 | 이미지 | 결과 글자 | 턴(초) | 모델(초) | 도구(초) | 성공 |")
        print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
        for r in runs:
            print(f"| {r['n']} | {r['started']} | {r['responses']} | {r['input']:,} | {r['cached']:,} | {r['output']:,} "
                  f"| {r['tool_calls']} | {r['observe_calls']} | {r['images']} | {r['chars']:,} | {r['turn_s']:.1f} "
                  f"| {r['model_s']:.1f} | {r['tool_s']:.1f} | {'O' if r['success'] else 'X'} |")
        agg = {metric: stats([r[metric] for r in runs]) for metric in METRICS}
        agg["success"] = sum(r["success"] for r in runs)
        agg["runs"] = len(runs)
        per_tool: dict[str, list[dict]] = defaultdict(list)
        for r in runs:
            for t in r["tools"]:
                per_tool[t["name"]].append(t)
        agg["per_tool"] = {
            name: {
                "calls_per_run": len(ts) / len(runs),
                "mean_ms": statistics.mean(t["ms"] for t in ts),
                "total_s_per_run": sum(t["ms"] for t in ts) / 1000 / len(runs),
                "mean_chars": statistics.mean(t["chars"] for t in ts),
                "images_per_run": sum(t["images"] for t in ts) / len(runs),
                "screenshot_flag": dict(Counter(str(t["screenshot_flag"]) for t in ts)),
            }
            for name, ts in sorted(per_tool.items())
        }
        print("\n| 항목 | 평균 / 표준편차 / 최소 / 최대 |\n|---|---|")
        for metric in METRICS:
            s = agg[metric]
            print(f"| {metric} | {s['mean']:,.1f} / {s['stdev']:,.1f} / {s['min']:,.1f} / {s['max']:,.1f} |")
        print("\n| 도구 | 실행당 호출 | 평균 ms | 실행당 합(초) | 평균 글자 | 실행당 이미지 | screenshot 인자 |\n|---|---|---|---|---|---|---|")
        for name, t in agg["per_tool"].items():
            print(f"| {name} | {t['calls_per_run']:.1f} | {t['mean_ms']:,.0f} | {t['total_s_per_run']:.1f} "
                  f"| {t['mean_chars']:,.0f} | {t['images_per_run']:.1f} | {t['screenshot_flag']} |")
        sequences = Counter(r["sequence"] for r in runs)
        print("\n도구 순서:")
        for sequence, count in sequences.most_common():
            print(f"- {count}회: {sequence}")
        summary[group] = {"aggregate": agg, "runs": [{k: v for k, v in r.items() if k != "tools"} for r in runs]}

    (HERE / "analysis.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
