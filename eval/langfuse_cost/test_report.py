"""report.py 단위 시험. 아래 자료는 집계 식을 확인하려고 만든 가짜 값이며 실제 측정이 아니다."""

import http.server
import json
import pathlib
import threading
import unittest
from datetime import datetime, timezone

import report


def call(trace, role, model, fresh, read, write, out, cost, latency, **meta):
    base = {"role": role, "provider": "claude", "turn_kind": "fresh", "retry": "false", "failover": "false"}
    base.update(meta)
    return {
        "traceId": trace,
        "model": model,
        "latency": latency,
        "usageDetails": {
            "input": fresh,
            "output": out,
            "cache_read_input_tokens": read,
            "cache_creation_input_tokens": write,
        },
        "costDetails": {"total": cost} if cost is not None else {},
        "metadata": base,
    }


class ReportTest(unittest.TestCase):
    def setUp(self):
        self.generations = [
            call("t1", "thread", "opus", 100, 700, 200, 50, 0.5, 4.0, est_tokens_memory="40", est_tokens_message="60"),
            call("t1", "thread", "opus", 10, 990, 0, 20, 0.1, 2.0, retry="true", attempt="2"),
            call("t2", "coordinator", "opus", 300, 0, 0, 80, None, 8.0, failover="quota"),
        ]
        self.turns = [
            {"traceId": "t1", "metadata": {"role": "thread", "turn_kind": "fresh", "prompt_tokens": "2000",
                                           "output_tokens": "70", "model_calls": "2"}},
            {"traceId": "t2", "metadata": {"role": "coordinator", "turn_kind": "fresh", "prompt_tokens": "300",
                                           "output_tokens": "80", "model_calls": "1"}},
        ]

    def summary(self, role=None):
        generations = [report.normalize_call(o) for o in self.generations]
        turns = [report.normalize_turn(o) for o in self.turns]
        return report.summarize(generations, turns, role)

    def test_prompt_tokens_add_cache_read_and_write_to_input(self):
        self.assertEqual(report.usage_of(self.generations[0])["prompt"], 1000)

    def test_a_turn_without_attributes_takes_the_sum_of_its_calls(self):
        old_call = call("t9", "unknown", "gemini", 100, 50, 0, 10, None, 1.0)
        old_call["metadata"] = {}
        calls = [report.normalize_call(old_call)]
        turns = [report.normalize_turn({"traceId": "t9", "metadata": {}})]
        result = report.summarize(calls, turns)
        self.assertEqual(result["per_turn"][("unknown", "unknown")]["avg_prompt"], 150)

    def test_totals_by_role_and_missing_cost(self):
        result = self.summary()
        thread = result["by_role"]["thread"]
        self.assertEqual(thread["calls"], 2)
        self.assertEqual(thread["turns"], 1)
        self.assertEqual(thread["prompt"], 2000)
        self.assertAlmostEqual(thread["cost"], 0.6)
        self.assertEqual(result["by_role"]["coordinator"]["cost_missing"], 1)

    def test_average_input_per_turn_uses_turn_summaries(self):
        result = self.summary()
        self.assertEqual(result["per_turn"][("thread", "fresh")]["avg_prompt"], 2000)

    def test_sections_and_rates(self):
        result = self.summary()
        self.assertEqual(result["sections"]["thread"], {"memory": 40, "message": 60})
        self.assertEqual(result["reliability"]["thread"]["retry"], 0.5)
        self.assertEqual(result["reliability"]["coordinator"]["failover"], 1.0)

    def test_percentiles(self):
        self.assertEqual(report.percentile([1, 2, 3, 4, 5], 0.5), 3)
        self.assertAlmostEqual(report.percentile([1, 2, 3, 4], 0.95), 3.85)
        self.assertIsNone(report.percentile([], 0.5))

    def test_role_filter_and_render(self):
        text = report.render(self.summary("thread"), "시험")
        self.assertIn("thread", text)
        self.assertNotIn("coordinator", text)
        self.assertIn("프롬프트 덩어리별 비중", text)

    def test_empty_period_says_so(self):
        self.assertIn("데이터가 없다", report.render(report.summarize([], []), "x"))

    def test_period_parsing(self):
        now = datetime(2026, 12, 20, tzinfo=timezone.utc)
        start, end = report.parse_period("7d", now)
        self.assertEqual((end - start).days, 7)
        start, end = report.parse_period("2026-12-15..2026-12-16", now)
        self.assertEqual((end - start).days, 2)
        with self.assertRaises(ValueError):
            report.parse_period("last week", now)

    def test_old_gemini_cumulative_usage_is_diffed_per_session(self):
        def gem(trace, at, kind, fresh, read, out, session="s1", **meta):
            o = call(trace, "ledger", "g", fresh, read, 0, out, None, 1.0, provider="gemini", turn_kind=kind, **meta)
            o.update({"sessionId": session, "startTime": at})
            return o

        calls = [
            gem("t3", "2026-12-14T03:00:00Z", "resumed", 300, 900, 30),  # 일부러 순서를 섞는다
            gem("t1", "2026-12-14T01:00:00Z", "fresh", 100, 200, 10),
            gem("t2", "2026-12-14T02:00:00Z", "resumed", 180, 500, 20),
            gem("t4", "2026-12-14T04:00:00Z", "resumed", 50, 0, 5, session="s2"),
            gem("t5", "2026-12-14T05:00:00Z", "resumed", 40, 60, 4, usage_mode="delta"),
        ]
        by_trace = {o["traceId"]: o["usageDetails"] for o in report.decumulate(calls, "call")}
        self.assertEqual((by_trace["t1"]["input"], by_trace["t1"]["cache_read_input_tokens"]), (100, 200))
        self.assertEqual((by_trace["t2"]["input"], by_trace["t2"]["cache_read_input_tokens"], by_trace["t2"]["output"]), (80, 300, 10))
        self.assertEqual((by_trace["t3"]["input"], by_trace["t3"]["cache_read_input_tokens"], by_trace["t3"]["output"]), (120, 400, 10))
        self.assertEqual(by_trace["t4"]["input"], 50)  # 다른 세션의 첫 기록
        self.assertEqual(by_trace["t5"]["input"], 40)  # 이미 턴 몫
        # 원자료는 건드리지 않는다.
        self.assertEqual(calls[0]["usageDetails"]["input"], 300)

    def test_other_providers_are_not_diffed(self):
        calls = [call("a", "thread", "opus", 100, 0, 0, 10, 1.0, 1.0), call("b", "thread", "opus", 200, 0, 0, 20, 1.0, 1.0)]
        self.assertEqual([o["usageDetails"]["input"] for o in report.decumulate(calls, "call")], [100, 200])

    def test_turns_are_diffed_too(self):
        def turn(trace, at, kind, prompt, read, fresh, out):
            return {"traceId": trace, "sessionId": "s1", "startTime": at, "metadata": {
                "role": "ledger", "provider": "gemini", "turn_kind": kind, "input_tokens": fresh,
                "cache_read_tokens": read, "output_tokens": out, "prompt_tokens": prompt, "cache_write_tokens": 0}}

        turns = report.decumulate([
            turn("a", "2026-12-14T01:00:00Z", "fresh", 300, 200, 100, 10),
            turn("b", "2026-12-14T02:00:00Z", "resumed", 680, 500, 180, 25),
        ], "turn")
        self.assertEqual((turns[1]["metadata"]["prompt_tokens"], turns[1]["metadata"]["output_tokens"]), (380, 15))


class FetchTest(unittest.TestCase):
    """로컬 가짜 서버로 v2 커서 넘김과 v1 대체를 확인한다."""

    def serve(self, handler):
        server = http.server.HTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.shutdown)
        return f"http://127.0.0.1:{server.server_port}"

    def run_fetch(self, base):
        start = datetime(2026, 12, 14, tzinfo=timezone.utc)
        return report.fetch_observations(base, "pk", "sk", "GENERATION", start, start.replace(day=15))

    def test_v2_follows_the_cursor_and_sends_auth(self):
        seen = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                seen.append((self.path, self.headers.get("Authorization")))
                first = "cursor=" not in self.path
                body = {"data": [{"traceId": "a" if first else "b"}], "meta": {"cursor": "c1"} if first else {}}
                payload = json.dumps(body).encode()
                self.send_response(200)
                self.end_headers()
                self.wfile.write(payload)

            def log_message(self, *args):
                pass

        rows = self.run_fetch(self.serve(Handler))
        self.assertEqual([r["traceId"] for r in rows], ["a", "b"])
        self.assertTrue(all(path.startswith("/api/public/v2/observations?") for path, _ in seen))
        self.assertIn("fields=", seen[0][0])
        self.assertIn("cursor=c1", seen[1][0])
        self.assertEqual(seen[0][1], "Basic cGs6c2s=")

    def test_falls_back_to_v1_only_when_v2_is_missing(self):
        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                if "/v2/" in self.path:
                    self.send_response(404)
                    self.end_headers()
                    return
                payload = json.dumps({"data": [{"traceId": "v1"}], "meta": {"totalPages": 1}}).encode()
                self.send_response(200)
                self.end_headers()
                self.wfile.write(payload)

            def log_message(self, *args):
                pass

        self.assertEqual(self.run_fetch(self.serve(Handler))[0]["traceId"], "v1")

    def test_total_cost_field_of_v2_counts(self):
        self.assertEqual(report.cost_of({"totalCost": 1.5}), 1.5)


class SharedFixtureTest(unittest.TestCase):
    """Rust `langfuse` 크레이트(server/langfuse/src/service.rs 시험)와 같은 자료·같은 기대값을 읽는다. 어긋나면 둘 중 하나가 낡은 것이다."""

    def test_reads_the_v2_page_like_the_rust_crate(self):
        page = json.loads((pathlib.Path(__file__).parent / "fixtures" / "v2_page.json").read_text(encoding="utf-8"))
        calls = [report.normalize_call(o) for o in page["data"]]
        got = report.totals(calls)
        for key, want in page["expect"].items():
            self.assertAlmostEqual(got[key], want, msg=key)

if __name__ == "__main__":
    unittest.main()
