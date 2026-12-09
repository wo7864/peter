#!/usr/bin/env python3
"""Peter Project Memory RAG vs Full-Injection Evaluation Runner.

Runs against an isolated test server on port 7979 (never touches port 7878).
"""

import argparse
import asyncio
import base64
import csv
import json
import os
import re
import shutil
import statistics
import subprocess
import time
import urllib.request
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
EVAL_DIR = Path(__file__).resolve().parent
DEFAULT_EXE = REPO_ROOT / "server" / "target" / "release" / "agent-server.exe"
QUESTIONS_PATH = EVAL_DIR / "questions.json"
MEMORY_PATH = EVAL_DIR / "memory.md"


def http_json(method: str, url: str, token: str, body=None, timeout: float = 30.0):
    data = None if body is None else json.dumps(body).encode("utf-8")
    headers = {
        "Authorization": f"Bearer {token}",
        "Content-Type": "application/json",
    }
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read().decode("utf-8")
        return json.loads(raw) if raw else None


async def ws_collect_turn(host: str, port: int, token: str, session_id: str, timeout_s: float = 180.0):
    """Minimal RFC 6455 WebSocket client using stdlib asyncio."""
    reader, writer = await asyncio.open_connection(host, port)
    try:
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        path = f"/ws/events?session={session_id}&last_seq=0"
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n"
            f"Sec-WebSocket-Protocol: agent.v1, bearer.{token}\r\n\r\n"
        )
        writer.write(req.encode("ascii"))
        await writer.drain()

        header_bytes = b""
        while b"\r\n\r\n" not in header_bytes:
            chunk = await asyncio.wait_for(reader.read(4096), timeout=15.0)
            if not chunk:
                raise RuntimeError("WebSocket closed during handshake")
            header_bytes += chunk
        head, leftover = header_bytes.split(b"\r\n\r\n", 1)
        status_line = head.split(b"\r\n", 1)[0].decode("ascii", errors="replace")
        if "101" not in status_line:
            raise RuntimeError(f"WebSocket handshake failed: {status_line}")

        buf = bytearray(leftover)

        async def read_exact(n: int) -> bytes:
            while len(buf) < n:
                chunk = await asyncio.wait_for(reader.read(65536), timeout=timeout_s)
                if not chunk:
                    raise EOFError("WebSocket EOF")
                buf.extend(chunk)
            out = bytes(buf[:n])
            del buf[:n]
            return out

        async def read_frame():
            while True:
                b1, b2 = await read_exact(2)
                fin = (b1 & 0x80) != 0
                opcode = b1 & 0x0F
                masked = (b2 & 0x80) != 0
                length = b2 & 0x7F
                if length == 126:
                    length = int.from_bytes(await read_exact(2), "big")
                elif length == 127:
                    length = int.from_bytes(await read_exact(8), "big")
                mask = await read_exact(4) if masked else None
                payload = bytearray(await read_exact(length))
                if mask:
                    for i in range(length):
                        payload[i] ^= mask[i % 4]
                if opcode == 0x8:
                    return None
                if opcode == 0x9:
                    pong = bytearray([0x8A, 0x80 | len(payload)])
                    pong.extend(b"\x00\x00\x00\x00")
                    pong.extend(payload)
                    writer.write(bytes(pong))
                    await writer.drain()
                    continue
                if opcode == 0xA:
                    continue
                if not fin:
                    full = bytearray(payload)
                    while True:
                        cb1, cb2 = await read_exact(2)
                        cfin = (cb1 & 0x80) != 0
                        clen = cb2 & 0x7F
                        if clen == 126:
                            clen = int.from_bytes(await read_exact(2), "big")
                        elif clen == 127:
                            clen = int.from_bytes(await read_exact(8), "big")
                        full.extend(await read_exact(clen))
                        if cfin:
                            break
                    return bytes(full)
                return bytes(payload)

        text_parts = []
        input_tokens = 0
        output_tokens = 0
        cache_read_tokens = 0
        cache_creation_tokens = 0
        tool_calls = 0
        end_reason = None
        error_msg = None

        deadline = time.monotonic() + timeout_s
        while time.monotonic() < deadline:
            raw = await read_frame()
            if raw is None:
                break
            msg = json.loads(raw.decode("utf-8"))
            if msg.get("type") != "event":
                continue
            ev = msg.get("event", {})
            etype = ev.get("type")
            if etype == "text_delta":
                text_parts.append(ev.get("text", ""))
            elif etype == "tool_call_started":
                tool_calls += 1
            elif etype == "response_finished":
                u = ev.get("usage", {})
                input_tokens += int(u.get("input_tokens", 0))
                output_tokens += int(u.get("output_tokens", 0))
                cache_read_tokens += int(u.get("cache_read_input_tokens", 0))
                cache_creation_tokens += int(u.get("cache_creation_input_tokens", 0))
            elif etype == "turn_finished":
                end_reason = ev.get("reason")
                break
            elif etype == "error":
                error_msg = ev.get("message")
                end_reason = "error"
                break

        return {
            "answer": "".join(text_parts).strip(),
            "input_tokens": input_tokens,
            "output_tokens": output_tokens,
            "cache_read_input_tokens": cache_read_tokens,
            "cache_creation_input_tokens": cache_creation_tokens,
            "tool_calls": tool_calls,
            "end_reason": end_reason,
            "error": error_msg,
        }
    finally:
        writer.close()
        try:
            await writer.wait_closed()
        except Exception:
            pass


def normalize(text: str) -> str:
    return re.sub(r"\s+", "", text).lower()


def grade_answer(answer: str, must_groups: list[list[str]]) -> bool:
    norm = normalize(answer)
    for group in must_groups:
        if not any(normalize(kw) in norm for kw in group):
            return False
    return True


def percentile(values: list[float], p: float) -> float:
    if not values:
        return 0.0
    s = sorted(values)
    k = (len(s) - 1) * (p / 100.0)
    f = int(k)
    c = min(f + 1, len(s) - 1)
    if f == c:
        return float(s[f])
    return float(s[f] + (s[c] - s[f]) * (k - f))


def wait_server_ready(base_url: str, token: str, timeout_s: float = 60.0):
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        try:
            http_json("GET", f"{base_url}/api/projects", token, timeout=2.0)
            return
        except Exception:
            time.sleep(0.5)
    raise RuntimeError(f"Test server at {base_url} did not become ready within {timeout_s}s")


def parse_search_logs(log_path: Path) -> dict[str, dict]:
    """Extract memory search latency & mode per session from server logs."""
    ansi_re = re.compile(r"\x1b\[[0-9;]*m")
    out = {}
    if not log_path.exists():
        return out
    for line in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
        clean = ansi_re.sub("", line)
        if "memory search" not in clean:
            continue
        m_sess = re.search(r"session=([^\s]+)", clean)
        m_mode = re.search(r"mode=([^\s]+)", clean)
        m_us = re.search(r"search_us=(\d+)", clean)
        m_hits = re.search(r"hits=(\d+)", clean)
        m_tot = re.search(r"total_chunks=(\d+)", clean)
        if m_sess and m_us:
            sid = m_sess.group(1)
            out[sid] = {
                "search_mode": m_mode.group(1).strip('"') if m_mode else "",
                "search_ms": round(int(m_us.group(1)) / 1000.0, 3),
                "hits": int(m_hits.group(1)) if m_hits else 0,
                "total_chunks": int(m_tot.group(1)) if m_tot else 0,
            }
    return out


def run_mode(mode: str, args) -> dict:
    tmp_dir = EVAL_DIR / ".tmp" / mode
    if tmp_dir.exists():
        shutil.rmtree(tmp_dir)
    tmp_dir.mkdir(parents=True, exist_ok=True)
    work_dir = tmp_dir / "workspace"
    work_dir.mkdir()
    claude_dir = tmp_dir / "claude-cli"
    claude_dir.mkdir()
    empty_env = tmp_dir / "empty.env"
    empty_env.write_text("", encoding="utf-8")

    token = "eval-token-7979"
    base_url = f"http://127.0.0.1:{args.port}"
    log_path = tmp_dir / "server.log"

    env = os.environ.copy()
    env.update({
        "AGENT_ENV_FILE": str(args.env_file or empty_env),
        "AGENT_PORT": str(args.port),
        "AGENT_TOKEN": token,
        "AGENT_DB": str(tmp_dir / "eval.db"),
        "AGENT_TOOLS_DIR": str(tmp_dir / "tools"),
        "AGENT_SELF_HEAL": "false",
        "AGENT_BACKEND": args.backend,
        "AGENT_GEMINI_MODEL": args.model,
        "AGENT_CLAUDE_WORK_DIR": str(claude_dir),
        "AGENT_MEMORY_MODE": mode,
        "AGENT_MEMORY_TOP_K": str(args.top_k),
        "AGENT_EMBED": "local",
        "AGENT_EMBED_CACHE": str(Path.home() / ".agent" / "models"),
        "RUST_LOG": "info,langfuse=debug",
    })

    print(f"\n=== Starting test server mode={mode} port={args.port} backend={args.backend}:{args.model} ===")
    log_file = open(log_path, "w", encoding="utf-8")
    proc = subprocess.Popen(
        [str(args.exe)],
        cwd=str(tmp_dir),
        env=env,
        stdout=log_file,
        stderr=subprocess.STDOUT,
    )

    results = []
    try:
        wait_server_ready(base_url, token, timeout_s=90.0)
        print("Server ready. Creating project...")
        memory_text = MEMORY_PATH.read_text(encoding="utf-8")
        instructions = (
            "프로젝트 메모리(<peter-memory>)에 있는 사실만을 근거로 질문에 1~2문장으로 간결하게 답하라. "
            "불필요한 파일 탐색이나 명령 실행 도구는 호출하지 마라."
        )
        proj = http_json(
            "POST",
            f"{base_url}/api/projects",
            token,
            {"name": f"eval-{mode}", "folders": [str(work_dir)], "instructions": instructions},
        )
        proj_id = proj["id"]
        http_json("PATCH", f"{base_url}/api/projects/{proj_id}", token, {"memory": memory_text})

        questions = json.loads(QUESTIONS_PATH.read_text(encoding="utf-8"))
        if args.limit > 0:
            questions = questions[: args.limit]

        for idx, q in enumerate(questions, 1):
            t0 = time.monotonic()
            started = http_json(
                "POST",
                f"{base_url}/api/projects/{proj_id}/threads",
                token,
                {"title": q["id"], "brief": q["question"], "folder": str(work_dir)},
            )
            sid = started["id"]
            turn = asyncio.run(ws_collect_turn("127.0.0.1", args.port, token, sid, timeout_s=180.0))
            elapsed_s = time.monotonic() - t0
            passed = grade_answer(turn["answer"], q["must"])
            row = {
                "id": q["id"],
                "session_id": sid,
                "question": q["question"],
                "expected": q["answer"],
                "actual": turn["answer"],
                "passed": passed,
                "latency_s": round(elapsed_s, 3),
                "input_tokens": turn["input_tokens"],
                "output_tokens": turn["output_tokens"],
                "cache_read_input_tokens": turn["cache_read_input_tokens"],
                "tool_calls": turn["tool_calls"],
                "end_reason": turn["end_reason"],
                "error": turn["error"],
            }
            results.append(row)
            status = "PASS" if passed else "FAIL"
            ans_preview = turn["answer"][:60].replace("\n", " ")
            print(
                f"[{idx}/{len(questions)}] {q['id']} {status} | {elapsed_s:.2f}s | "
                f"in={turn['input_tokens']} cache={turn['cache_read_input_tokens']} out={turn['output_tokens']} | "
                f"{ans_preview}"
            )

    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
        log_file.close()

    search_logs = parse_search_logs(log_path)
    for r in results:
        meta = search_logs.get(r["session_id"], {})
        r["search_mode"] = meta.get("search_mode", "")
        r["search_ms"] = meta.get("search_ms", None)
        r["hits"] = meta.get("hits", None)
        r["total_chunks"] = meta.get("total_chunks", None)

    out_json = EVAL_DIR / f"results_{mode}.json"
    out_csv = EVAL_DIR / f"results_{mode}.csv"
    out_json.write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
    if results:
        with open(out_csv, "w", newline="", encoding="utf-8-sig") as f:
            writer = csv.DictWriter(f, fieldnames=list(results[0].keys()))
            writer.writeheader()
            writer.writerows(results)

    n = len(results)
    passed_n = sum(1 for r in results if r["passed"])
    in_toks = [r["input_tokens"] for r in results]
    out_toks = [r["output_tokens"] for r in results]
    lats = [r["latency_s"] for r in results]
    s_ms = [r["search_ms"] for r in results if r["search_ms"] is not None]

    return {
        "mode": mode,
        "questions": n,
        "passed": passed_n,
        "accuracy_pct": round(100.0 * passed_n / n, 2) if n else 0.0,
        "input_tokens_mean": round(statistics.mean(in_toks), 1) if in_toks else 0.0,
        "input_tokens_median": round(statistics.median(in_toks), 1) if in_toks else 0.0,
        "output_tokens_mean": round(statistics.mean(out_toks), 1) if out_toks else 0.0,
        "latency_s_mean": round(statistics.mean(lats), 3) if lats else 0.0,
        "latency_s_p50": round(percentile(lats, 50), 3),
        "latency_s_p95": round(percentile(lats, 95), 3),
        "search_ms_mean": round(statistics.mean(s_ms), 3) if s_ms else None,
        "search_ms_p50": round(percentile(s_ms, 50), 3) if s_ms else None,
        "search_ms_p95": round(percentile(s_ms, 95), 3) if s_ms else None,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", type=Path, default=DEFAULT_EXE)
    ap.add_argument("--port", type=int, default=7979)
    ap.add_argument("--backend", default="gemini")
    ap.add_argument("--model", default="gemini-4-hydrogen-medium")
    ap.add_argument("--top-k", type=int, default=5)
    ap.add_argument("--modes", nargs="+", default=["full", "rag"])
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--env-file", type=Path, default=None, help="Langfuse 키 등이 든 env 파일(서버가 직접 읽는다)")
    args = ap.parse_args()

    summaries = {}
    for mode in args.modes:
        summaries[mode] = run_mode(mode, args)

    (EVAL_DIR / "summary.json").write_text(
        json.dumps(summaries, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    print("\n=== SUMMARY ===")
    print(json.dumps(summaries, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
