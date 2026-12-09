//! Antigravity CLI(`agy --output-format stream-json`) 흉내. 게임존 세션(감독관 대화·플레이)을 실제 Gemini 없이 돌린다.
//! 표준 입력의 첫 사용자 메시지를 보고 정해진 답을 낸다. 도구는 부르지 않는다.
//!
//! - 감독관 대화 첫 지시(`[게임존 감독관 대화]`): 지금 방향을 말하고 생각을 묻는다.
//! - `DEF`가 들어간 말: ```direction 변경안을 낸다.
//! - 판 버리기 지시(`[사용자 지시: 지금 판을 버리고`): 새 판을 시작했다고 답한다.
//! - 그 밖: `알겠어요.`
//!
//! `--version`·`--help`·`usage`는 진짜 CLI처럼 짧게 답한다.

use std::{
    io::{Read, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--version") => return println!("1.5.0 (Fake agy)"),
        Some("--help") => {
            return println!(
                "Usage: agy [options]\n  --output-format <stream-json>\n  --input-format <stream-json>\n  --model <id>\n  --settings <json>\n  --conversation <id>\n  -p <prompt>"
            );
        }
        Some("usage") => return println!("no quota"),
        _ => {}
    }
    let conversation = args
        .iter()
        .position(|arg| arg == "--conversation")
        .and_then(|at| args.get(at + 1))
        .cloned()
        .unwrap_or_else(|| {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            format!("fake-agy-{}", now.as_nanos())
        });

    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let prompt: String = input
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|line| line["message"]["content"].as_str().map(str::to_owned))
        .collect::<Vec<_>>()
        .join("\n");

    emit(&json!({"event":"init","conversation_id":conversation}));
    std::thread::sleep(Duration::from_millis(800));
    let answer = if prompt.contains("[게임존 감독관 대화]") {
        "지금은 **보스 3 전에 ATK를 최대로 올려 빨리 잡는** 방향이에요. 최근 세 판 평균 Lv 9,412에서 보스 3에 두 번 졌어요. 어떻게 바꾸면 좋을까요?".to_owned()
    } else if prompt.contains("[사용자 지시: 지금 판을 버리고") {
        "지금 판을 버리고 새 판을 시작했어요.".to_owned()
    } else if prompt.contains("DEF") {
        "맞아요. 보스 3의 1타가 내 HP의 40%라 DEF가 더 급해요. 이렇게 바꿀게요.\n\n```direction\n보스 3 전에 DEF 장비부터 맞추고, 2,222 지역에서 골드를 모은다.\n최근 세 판이 Lv 9,800 근처에서 막혔고 보스 3의 1타가 아프다.\n- 능력치 ATK 2 : DEF 2 : HP 1\n- 2판에 1번은 LUC 섞은 돈벌이 판\n- 보스 3은 버틸 턴이 1.5배 넘을 때만\n```\n\n확정하면 다음 판부터 이대로 할게요.".to_owned()
    } else {
        "알겠어요.".to_owned()
    };
    for (index, chunk) in answer.split_inclusive('\n').enumerate() {
        emit(&json!({"event":"step_update","step_update":{"step_index":1,"step_type":"agent_response","text_delta":chunk}}));
        if index % 3 == 0 {
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    emit(&json!({"event":"result","result":{"status":"SUCCESS","conversation_id":conversation,"usage":{"input_tokens":10,"output_tokens":10}}}));
}

fn emit(line: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}
