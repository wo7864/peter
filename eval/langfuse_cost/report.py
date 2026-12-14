#!/usr/bin/env python3
"""Langfuse API로 Peter의 LLM 토큰·비용 지표를 뽑아 표로 출력한다.

사용 예:
    python eval/langfuse_cost/report.py 7d                      # 최근 7일
    python eval/langfuse_cost/report.py 2026-12-15..2026-12-22  # 날짜 범위(UTC, 끝 날짜 포함)
    python eval/langfuse_cost/report.py 7d --dump base.json     # 받은 원자료를 저장(전후 비교용)
    python eval/langfuse_cost/report.py --load base.json        # 저장한 원자료로 다시 집계(네트워크 없음)
    python eval/langfuse_cost/report.py 7d --role thread        # 한 역할만

키는 환경변수 LANGFUSE_PUBLIC_KEY·LANGFUSE_SECRET_KEY, 주소는 LANGFUSE_BASE_URL(기본 https://cloud.langfuse.com).
키는 출력하지 않는다. 표준 라이브러리만 쓴다.

데이터는 Peter가 보낸 모델 호출(GENERATION)과 턴(AGENT) 관찰이다. 본문은 없고 속성·토큰·비용만 쓴다.
"""

from __future__ import annotations

import argparse
import base64
import json
import math
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from collections import defaultdict
from datetime import datetime, timedelta, timezone

PAGE = 100
SECTION_ORDER = [
    "instructions",
    "memory",
    "search",
    "recap",
    "message",
    "tool_results",
    "session_base",
    "history",
]
SECTION_LABEL = {
    "instructions": "시스템 지침",
    "memory": "메모리",
    "search": "검색 결과",
    "recap": "요약(최근 대화 머리말)",
    "message": "이번 메시지·기타",
    "tool_results": "도구 결과",
    "session_base": "이어 하는 세션의 바탕",
    "history": "이어 하는 세션의 대화 기록",
}


# ---------------------------------------------------------------- 기간·가져오기


def parse_period(text: str, now: datetime | None = None) -> tuple[datetime, datetime]:
    """`7d`·`24h`·`90m` 또는 `YYYY-MM-DD..YYYY-MM-DD`(끝 날짜 포함)를 UTC 구간으로."""
    now = now or datetime.now(timezone.utc)
    match = re.fullmatch(r"(\d+)([dhm])", text.strip())
    if match:
        unit = {"d": "days", "h": "hours", "m": "minutes"}[match.group(2)]
        return now - timedelta(**{unit: int(match.group(1))}), now
    match = re.fullmatch(r"(\d{4}-\d{2}-\d{2})\.\.(\d{4}-\d{2}-\d{2})", text.strip())
    if match:
        start = datetime.fromisoformat(match.group(1)).replace(tzinfo=timezone.utc)
        end = datetime.fromisoformat(match.group(2)).replace(tzinfo=timezone.utc)
        return start, end + timedelta(days=1)
    raise ValueError(f"기간 형식을 알 수 없다: {text!r} (예: 7d, 24h, 2026-12-15..2026-12-22)")


def iso(at: datetime) -> str:
    return at.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")


FIELDS = "core,basic,time,metadata,model,usage,metrics"
V2_LIMIT = 1000


def _get(url, token, what):
    request = urllib.request.Request(url, headers={"Authorization": f"Basic {token}"})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        raise SystemExit(f"Langfuse API 오류 {error.code} ({what})") from None
    except urllib.error.URLError as error:
        raise SystemExit(f"Langfuse에 연결하지 못했다: {error.reason}") from None


def fetch_observations(base_url, public_key, secret_key, kind, start, end):
    """v2 관찰 API(`/api/public/v2/observations`)를 커서로 끝까지 넘겨 가며 받는다.

    Langfuse Cloud·v4는 v1(`/api/public/observations`)을 없앴다(410). v2가 없는 옛 자체 호스팅(404)만 v1로 받는다.
    """
    token = base64.b64encode(f"{public_key}:{secret_key}".encode()).decode()
    base = base_url.rstrip("/")
    out, cursor = [], None
    while True:
        params = {
            "type": kind,
            "fromStartTime": iso(start),
            "toStartTime": iso(end),
            "limit": V2_LIMIT,
            "fields": FIELDS,
        }
        if cursor:
            params["cursor"] = cursor
        url = f"{base}/api/public/v2/observations?{urllib.parse.urlencode(params)}"
        try:
            body = _get(url, token, f"v2 {kind}")
        except SystemExit as stop:
            if "404" in str(stop) and not out:
                return fetch_observations_v1(base, token, kind, start, end)
            raise
        out.extend(body.get("data", []))
        cursor = (body.get("meta") or {}).get("cursor")
        if not cursor:
            return out


def fetch_observations_v1(base, token, kind, start, end):
    """옛 자체 호스팅(v3)용 `GET /api/public/observations`(쪽 번호)."""
    out, page = [], 1
    while True:
        query = urllib.parse.urlencode(
            {"type": kind, "fromStartTime": iso(start), "toStartTime": iso(end), "page": page, "limit": PAGE}
        )
        body = _get(f"{base}/api/public/observations?{query}", token, f"v1 {kind}, page {page}")
        out.extend(body.get("data", []))
        if page >= (body.get("meta") or {}).get("totalPages", 1):
            return out
        page += 1


# ---------------------------------------------------------------- 정규화


def number(value, default=0.0) -> float:
    try:
        return float(value)
    except (TypeError, ValueError):
        return default


def meta_of(observation: dict) -> dict:
    """메타데이터를 평평한 dict로. 값은 문자열일 수 있다."""
    raw = observation.get("metadata")
    if isinstance(raw, str):
        try:
            raw = json.loads(raw)
        except ValueError:
            raw = {}
    return raw if isinstance(raw, dict) else {}


def usage_of(observation: dict) -> dict:
    details = observation.get("usageDetails") or observation.get("usage_details") or {}
    if not details and isinstance(observation.get("usage"), dict):
        details = observation["usage"]
    fresh = number(details.get("input"))
    out = number(details.get("output"))
    read = number(details.get("cache_read_input_tokens"))
    write = number(details.get("cache_creation_input_tokens"))
    return {
        "fresh": fresh,
        "output": out,
        "cache_read": read,
        "cache_write": write,
        "prompt": fresh + read + write,
    }


def cost_of(observation: dict):
    details = observation.get("costDetails") or observation.get("cost_details") or {}
    if "total" in details:
        return number(details["total"])
    for key in ("totalCost", "calculatedTotalCost"):
        if observation.get(key) is not None:
            return number(observation[key])
    return None


def latency_s(observation: dict):
    if observation.get("latency") is not None:
        return number(observation["latency"])
    start, end = observation.get("startTime"), observation.get("endTime")
    if start and end:
        try:
            a = datetime.fromisoformat(start.replace("Z", "+00:00"))
            b = datetime.fromisoformat(end.replace("Z", "+00:00"))
            return (b - a).total_seconds()
        except ValueError:
            return None
    return None


def flag(value) -> bool:
    return str(value or "false").lower() not in ("false", "", "none")


def normalize_call(observation: dict) -> dict:
    meta = meta_of(observation)
    sections = {
        key[len("est_tokens_") :]: number(value)
        for key, value in meta.items()
        if key.startswith("est_tokens_")
    }
    return {
        "trace": observation.get("traceId") or "",
        "model": observation.get("model") or meta.get("model") or "unknown",
        "role": str(meta.get("role") or "unknown"),
        "cli": str(meta.get("provider") or "unknown"),
        "turn_kind": str(meta.get("turn_kind") or "unknown"),
        "retry": str(meta.get("retry")).lower() == "true",
        "failover": flag(meta.get("failover")),
        "error": observation.get("level") == "ERROR",
        "latency": latency_s(observation),
        "usage": usage_of(observation),
        "cost": cost_of(observation),
        "sections": sections,
    }


def normalize_turn(observation: dict) -> dict:
    meta = meta_of(observation)
    return {
        "trace": observation.get("traceId") or "",
        "role": str(meta.get("role") or "unknown"),
        "turn_kind": str(meta.get("turn_kind") or "unknown"),
        # 속성이 없는 옛 턴(재시작 전)은 None으로 두고 모델 호출 합으로 채운다.
        "prompt": number(meta["prompt_tokens"]) if "prompt_tokens" in meta else None,
        "output": number(meta["output_tokens"]) if "output_tokens" in meta else None,
        "calls": number(meta.get("model_calls"), 1),
        "retry": str(meta.get("retry")).lower() == "true",
        "failover": flag(meta.get("failover")),
        "latency": latency_s(observation),
    }


# ---------------------------------------------------------------- 누적값 보정


def _usage_fields(observation: dict, kind: str):
    """보정할 숫자가 든 dict와 (입력, 캐시읽기, 출력) 키. 호출은 usageDetails, 턴은 metadata."""
    if kind == "call":
        target = observation.get("usageDetails") or observation.get("usage_details")
        keys = ("input", "cache_read_input_tokens", "output")
    else:
        target = observation.get("metadata")
        keys = ("input_tokens", "cache_read_tokens", "output_tokens")
    return (target, keys) if isinstance(target, dict) else (None, keys)


def decumulate(observations: list, kind: str) -> list:
    """agy(Gemini)가 대화 누적으로 기록한 옛 사용량을 턴 몫으로 바꾼 사본을 돌려준다.

    메타데이터에 `usage_mode: delta`가 있는 것(수정 뒤 기록)과 다른 제공자는 그대로 둔다. 나머지 Gemini 기록은
    Langfuse 세션 id별로 시작 시각 순으로 늘어놓고 직전 누적을 뺀다. 새 CLI 대화로 시작한 턴(`fresh`)이나 값이
    줄어든 턴은 누적이 초기화된 것이라 그대로 쓴다. `kind`는 `call`(GENERATION)이나 `turn`(AGENT)."""
    out = [json.loads(json.dumps(o)) for o in observations]
    old = [
        o for o in out
        if meta_of(o).get("provider") == "gemini"
        and str(meta_of(o).get("usage_mode")) != "delta"
        and (o.get("sessionId") or meta_of(o).get("attributes.langfuse.session.id"))
        and _usage_fields(o, kind)[0] is not None
    ]
    sessions = defaultdict(list)
    for o in old:
        sessions[o.get("sessionId") or meta_of(o).get("attributes.langfuse.session.id")].append(o)
    for items in sessions.values():
        items.sort(key=lambda o: o.get("startTime") or "")
        prev = None
        for o in items:
            target, keys = _usage_fields(o, kind)
            now = [number(target.get(k)) for k in keys]
            fresh = str(meta_of(o).get("turn_kind")) == "fresh"
            if prev is not None and not fresh and all(a >= b for a, b in zip(now, prev)):
                delta = [a - b for a, b in zip(now, prev)]
                for key, value in zip(keys, delta):
                    target[key] = value
                if "total" in target:
                    target["total"] = delta[0] + delta[1] + delta[2]
                meta = o.get("metadata")
                if kind == "turn" and isinstance(meta, dict):
                    meta["prompt_tokens"] = delta[0] + delta[1] + number(meta.get("cache_write_tokens"))
                if kind == "call" and isinstance(o.get("metadata"), dict) and "prompt_tokens" in o["metadata"]:
                    o["metadata"]["prompt_tokens"] = delta[0] + delta[1]
            prev = now
    return out


# ---------------------------------------------------------------- 집계


def percentile(values, fraction):
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    rank = (len(ordered) - 1) * fraction
    low, high = math.floor(rank), math.ceil(rank)
    return ordered[low] + (ordered[high] - ordered[low]) * (rank - low)


def group(items, key):
    groups = defaultdict(list)
    for item in items:
        groups[key(item)].append(item)
    return groups


def totals(calls):
    known = [c for c in calls if c["cost"] is not None]
    return {
        "calls": len(calls),
        "turns": len({c["trace"] for c in calls}),
        "prompt": sum(c["usage"]["prompt"] for c in calls),
        "fresh": sum(c["usage"]["fresh"] for c in calls),
        "output": sum(c["usage"]["output"] for c in calls),
        "cache_read": sum(c["usage"]["cache_read"] for c in calls),
        "cache_write": sum(c["usage"]["cache_write"] for c in calls),
        "cost": sum(c["cost"] for c in known),
        "cost_missing": len(calls) - len(known),
    }


def summarize(generations, turns, role=None) -> dict:
    """정규화한 호출·턴으로 모든 표의 값을 계산한다."""
    if role:
        generations = [g for g in generations if g["role"] == role]
        turns = [t for t in turns if t["role"] == role]

    by_role = {name: totals(calls) for name, calls in group(generations, lambda c: c["role"]).items()}
    by_model = {name: totals(calls) for name, calls in group(generations, lambda c: c["model"]).items()}

    # 턴당 평균 입력: 턴(AGENT) 요약이 있으면 그것을, 없으면 호출을 추적 id로 묶어 쓴다.
    by_trace = group(generations, lambda c: c["trace"])
    for turn in turns:
        calls = by_trace.get(turn["trace"], [])
        if turn["prompt"] is None:
            turn["prompt"] = sum(c["usage"]["prompt"] for c in calls)
        if turn["output"] is None:
            turn["output"] = sum(c["usage"]["output"] for c in calls)
        if turn["role"] == "unknown" and calls:
            turn["role"], turn["turn_kind"] = calls[0]["role"], calls[0]["turn_kind"]
    per_turn_source = turns or [
        {
            "role": calls[0]["role"],
            "turn_kind": calls[0]["turn_kind"],
            "prompt": sum(c["usage"]["prompt"] for c in calls),
            "output": sum(c["usage"]["output"] for c in calls),
            "calls": len(calls),
        }
        for calls in group(generations, lambda c: c["trace"]).values()
    ]
    per_turn = {}
    for key, items in group(per_turn_source, lambda t: (t["role"], t["turn_kind"])).items():
        per_turn[key] = {
            "turns": len(items),
            "avg_prompt": sum(t["prompt"] for t in items) / len(items),
            "avg_output": sum(t["output"] for t in items) / len(items),
            "avg_calls": sum(t["calls"] for t in items) / len(items),
        }

    sections = {}
    for name, calls in group(generations, lambda c: c["role"]).items():
        sums = defaultdict(float)
        for call in calls:
            for section, tokens in call["sections"].items():
                sums[section] += tokens
        if sums:
            sections[name] = dict(sums)

    latency = {}
    for label, key in (("role", lambda c: c["role"]), ("model", lambda c: c["model"])):
        for name, calls in group(generations, key).items():
            values = [c["latency"] for c in calls if c["latency"] is not None]
            latency[(label, name)] = {
                "n": len(values),
                "p50": percentile(values, 0.5),
                "p95": percentile(values, 0.95),
            }

    reliability = {}
    for name, calls in group(generations, lambda c: c["role"]).items():
        n = len(calls)
        reliability[name] = {
            "calls": n,
            "retry": sum(c["retry"] for c in calls) / n,
            "failover": sum(c["failover"] for c in calls) / n,
            "error": sum(c["error"] for c in calls) / n,
        }

    return {
        "overall": totals(generations),
        "by_role": by_role,
        "by_model": by_model,
        "per_turn": per_turn,
        "sections": sections,
        "latency": latency,
        "reliability": reliability,
        "turn_count": len(per_turn_source),
    }


# ---------------------------------------------------------------- 출력


def num(value, digits=0) -> str:
    return "-" if value is None else f"{value:,.{digits}f}"


def pct(value) -> str:
    return "-" if value is None else f"{value * 100:.1f}%"


def secs(value) -> str:
    return "-" if value is None else f"{value:.1f}s"


def table(title, header, rows) -> str:
    lines = [f"\n## {title}"]
    if not rows:
        return "\n".join(lines + ["(데이터 없음)"])
    widths = [max(len(str(x)) for x in col) for col in zip(header, *rows)]

    def fmt(row):
        cells = [
            str(cell).rjust(width) if i else str(cell).ljust(width)
            for i, (cell, width) in enumerate(zip(row, widths))
        ]
        return "| " + " | ".join(cells) + " |"

    lines.append(fmt(header))
    lines.append("|" + "|".join("-" * (w + 2) for w in widths) + "|")
    lines.extend(fmt(row) for row in rows)
    return "\n".join(lines)


def render(result: dict, label: str) -> str:
    out = [f"# Peter LLM 토큰·비용 요약 — {label}"]
    overall = result["overall"]
    if overall["calls"] == 0:
        return "\n".join(out + ["\n모델 호출 데이터가 없다. 기간·키·LANGFUSE_BASE_URL을 확인한다."])
    cache_share = overall["cache_read"] / overall["prompt"] if overall["prompt"] else None
    note = f" (비용 없는 호출 {overall['cost_missing']}회 제외)" if overall["cost_missing"] else ""
    out.append(
        f"\n모델 호출 {num(overall['calls'])}회 · 턴 {num(result['turn_count'])}개 · "
        f"입력 {num(overall['prompt'])} 토큰(캐시 읽기 {pct(cache_share)}) · "
        f"출력 {num(overall['output'])} 토큰 · 비용 ${overall['cost']:.2f}{note}"
    )

    rows = []
    for name, v in sorted(result["by_role"].items(), key=lambda kv: -kv[1]["prompt"] - kv[1]["output"]):
        rows.append([
            name, num(v["turns"]), num(v["calls"]), num(v["prompt"]), num(v["output"]),
            pct(v["cache_read"] / v["prompt"] if v["prompt"] else None), f"${v['cost']:.2f}",
            num(v["prompt"] / v["calls"] if v["calls"] else None),
        ])
    out.append(table("역할별 토큰·비용", ["역할", "턴", "호출", "입력", "출력", "캐시읽기", "비용", "호출당 입력"], rows))

    rows = [
        [name, num(v["calls"]), num(v["prompt"]), num(v["output"]), f"${v['cost']:.2f}", num(v["cost_missing"])]
        for name, v in sorted(result["by_model"].items(), key=lambda kv: -kv[1]["cost"])
    ]
    out.append(table("모델별 비용", ["모델", "호출", "입력", "출력", "비용", "비용없음"], rows))

    rows = [
        [role, kind, num(v["turns"]), num(v["avg_prompt"]), num(v["avg_output"]), num(v["avg_calls"], 2)]
        for (role, kind), v in sorted(result["per_turn"].items())
    ]
    out.append(table("턴당 평균 입력 토큰", ["역할", "시작", "턴", "평균 입력", "평균 출력", "호출/턴"], rows))

    for role, sums in sorted(result["sections"].items()):
        total = sum(sums.values())
        rows = [
            [f"{key} ({SECTION_LABEL.get(key, '')})", num(sums[key]), pct(sums[key] / total)]
            for key in SECTION_ORDER + sorted(set(sums) - set(SECTION_ORDER))
            if key in sums
        ]
        out.append(table(f"프롬프트 덩어리별 비중(추정) — {role}", ["덩어리", "추정 토큰", "비중"], rows))

    rows = [
        [f"{label}:{name}", num(v["n"]), secs(v["p50"]), secs(v["p95"])]
        for (label, name), v in sorted(result["latency"].items())
    ]
    out.append(table("지연(모델 호출 한 번)", ["대상", "호출", "p50", "p95"], rows))

    rows = [
        [name, num(v["calls"]), pct(v["retry"]), pct(v["failover"]), pct(v["error"])]
        for name, v in sorted(result["reliability"].items())
    ]
    out.append(table("재시도·페일오버·오류 비율(호출 기준)", ["역할", "호출", "재시도", "페일오버", "오류"], rows))
    if "unknown" in result["by_role"]:
        out.append(
            "\n주: 역할 `unknown`은 속성을 붙이기 전(서버 재시작 전)의 추적이거나 역할이 안 붙은 호출이다."
        )
    out.append(
        "\n주: Gemini·Codex의 사용량은 한 턴 안의 모델 단계를 합한 값이라, 이어 한 턴의 입력은 맥락 크기가 아니라 "
        "단계마다 다시 읽은 양의 합이다. 이 CLI들은 맥락 크기를 알려 주지 않아 session_base·history 덩어리가 없다. "
        "Gemini의 input은 캐시 읽기를 포함하지 않으며 그대로 더해도 이중 계산이 아니다."
    )
    out.append(
        "\n주: 덩어리 비중은 글자 수로 센 추정이다(영문 4자=1토큰, 한글 1자=1토큰). "
        "이어 하는 세션의 바탕·기록은 직전 호출이 읽은 맥락 크기로 센 값이며 대부분 캐시에서 읽힌다."
    )
    return "\n".join(out) + "\n"


# ---------------------------------------------------------------- 실행


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Langfuse에서 Peter의 토큰·비용 지표를 뽑는다.")
    parser.add_argument("period", nargs="?", default="7d", help="7d·24h·90m 또는 YYYY-MM-DD..YYYY-MM-DD")
    parser.add_argument("--role", help="한 역할만(coordinator, thread, game_zone, ledger, scheduled, chat, self_heal)")
    parser.add_argument("--dump", metavar="FILE", help="받은 원자료를 JSON으로 저장")
    parser.add_argument("--load", metavar="FILE", help="저장한 원자료로 집계(네트워크 없음)")
    parser.add_argument("--json", action="store_true", help="표 대신 집계 결과를 JSON으로")
    args = parser.parse_args(argv)

    if args.load:
        with open(args.load, encoding="utf-8") as file:
            raw = json.load(file)
        generations_raw, turns_raw, label = raw["generations"], raw["turns"], raw.get("label", args.load)
    else:
        public, secret = os.environ.get("LANGFUSE_PUBLIC_KEY"), os.environ.get("LANGFUSE_SECRET_KEY")
        if not public or not secret:
            print("LANGFUSE_PUBLIC_KEY·LANGFUSE_SECRET_KEY 환경변수가 필요하다.", file=sys.stderr)
            return 2
        base = os.environ.get("LANGFUSE_BASE_URL", "https://cloud.langfuse.com")
        try:
            start, end = parse_period(args.period)
        except ValueError as error:
            print(error, file=sys.stderr)
            return 2
        generations_raw = fetch_observations(base, public, secret, "GENERATION", start, end)
        turns_raw = fetch_observations(base, public, secret, "AGENT", start, end)
        label = f"{iso(start)} ~ {iso(end)}"
        if args.dump:
            with open(args.dump, "w", encoding="utf-8") as file:
                json.dump(
                    {"label": label, "generations": generations_raw, "turns": turns_raw},
                    file,
                    ensure_ascii=False,
                )

    generations = [normalize_call(o) for o in decumulate(generations_raw, "call")]
    turns = [normalize_turn(o) for o in decumulate(turns_raw, "turn")]
    result = summarize(generations, turns, args.role)
    if args.json:
        printable = dict(result)
        printable["per_turn"] = {"/".join(k): v for k, v in result["per_turn"].items()}
        printable["latency"] = {"/".join(k): v for k, v in result["latency"].items()}
        print(json.dumps(printable, ensure_ascii=False, indent=2))
    else:
        sys.stdout.reconfigure(encoding="utf-8")
        print(render(result, label))
    return 0


if __name__ == "__main__":
    sys.exit(main())
