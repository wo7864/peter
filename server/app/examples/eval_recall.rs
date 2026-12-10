use std::{path::PathBuf, sync::Arc, time::Instant};

use agent::memory::{MemoryRetriever, RetrievalConfig};
use domain::ids::ProjectId;
use embed_local::LocalEmbedder;
use serde::{Deserialize, Serialize};
use store_sqlite::SqliteStore;

#[derive(Deserialize)]
struct Question {
    id: String,
    question: String,
    evidence: String,
}

#[derive(Serialize)]
struct ModeSummary {
    mode: String,
    questions: usize,
    total_chunks: usize,
    recall_at_1: f64,
    recall_at_3: f64,
    recall_at_5: f64,
    cold_index_ms: f64,
    warm_query_ms_mean: f64,
    warm_query_ms_p50: f64,
    warm_query_ms_p95: f64,
}

fn percentile(vals: &[f64], p: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let k = (s.len() - 1) as f64 * (p / 100.0);
    let f = k.floor() as usize;
    let c = (f + 1).min(s.len() - 1);
    if f == c {
        s[f]
    } else {
        s[f] + (s[c] - s[f]) * (k - f as f64)
    }
}

fn eval_retriever(
    name: &str,
    retriever: &MemoryRetriever,
    memory: &str,
    questions: &[Question],
) -> ModeSummary {
    let project = ProjectId::new("eval");
    let mut r1 = 0usize;
    let mut r3 = 0usize;
    let mut r5 = 0usize;
    let mut cold_ms = 0.0;
    let mut warm_ms = Vec::new();
    let mut total_chunks = 0;

    for (i, q) in questions.iter().enumerate() {
        let t0 = Instant::now();
        let search = retriever.search(&project, memory, &q.question);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        total_chunks = search.total_chunks;
        if i == 0 {
            cold_ms = ms;
        } else {
            warm_ms.push(ms);
        }
        let ev = q.evidence.to_lowercase();
        let hit_pos = search
            .hits
            .iter()
            .position(|h| h.text.to_lowercase().contains(&ev));
        if let Some(pos) = hit_pos {
            if pos < 1 {
                r1 += 1;
            }
            if pos < 3 {
                r3 += 1;
            }
            if pos < 5 {
                r5 += 1;
            }
        }
    }

    let n = questions.len() as f64;
    let warm_mean = if warm_ms.is_empty() {
        0.0
    } else {
        warm_ms.iter().sum::<f64>() / warm_ms.len() as f64
    };
    ModeSummary {
        mode: name.to_string(),
        questions: questions.len(),
        total_chunks,
        recall_at_1: (r1 as f64 / n * 1000.0).round() / 10.0,
        recall_at_3: (r3 as f64 / n * 1000.0).round() / 10.0,
        recall_at_5: (r5 as f64 / n * 1000.0).round() / 10.0,
        cold_index_ms: (cold_ms * 100.0).round() / 100.0,
        warm_query_ms_mean: (warm_mean * 100.0).round() / 100.0,
        warm_query_ms_p50: (percentile(&warm_ms, 50.0) * 100.0).round() / 100.0,
        warm_query_ms_p95: (percentile(&warm_ms, 95.0) * 100.0).round() / 100.0,
    }
}

fn main() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let eval_dir = repo_root.join("eval/memory_rag");
    let memory = std::fs::read_to_string(eval_dir.join("memory.md")).expect("read memory.md");
    let questions: Vec<Question> = serde_json::from_str(
        &std::fs::read_to_string(eval_dir.join("questions.json")).expect("read questions.json"),
    )
    .expect("parse questions.json");

    let cfg = RetrievalConfig::default();
    let bm25_only = MemoryRetriever::keyword_only(cfg);
    let bm25_res = eval_retriever("bm25_only", &bm25_only, &memory, &questions);

    let cache_dir = PathBuf::from(std::env::var("USERPROFILE").unwrap()).join(".agent/models");
    let embedder = Arc::new(LocalEmbedder::new(&cache_dir));
    let store = Arc::new(SqliteStore::open_in_memory().expect("sqlite"));
    let hybrid = MemoryRetriever::hybrid(embedder, store, cfg);
    let hybrid_res = eval_retriever("hybrid_bm25_e5", &hybrid, &memory, &questions);

    let out = serde_json::json!({
        "bm25_only": bm25_res,
        "hybrid": hybrid_res,
    });
    let pretty = serde_json::to_string_pretty(&out).unwrap();
    std::fs::write(eval_dir.join("recall_results.json"), &pretty).unwrap();
    println!("{pretty}");
}
