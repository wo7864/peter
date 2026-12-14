"""report.py 단위 시험. 아래 자료는 집계 식을 확인하려고 만든 가짜 값이며 실제 측정이 아니다."""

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


if __name__ == "__main__":
    unittest.main()
