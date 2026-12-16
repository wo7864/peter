//! 토큰 상담: 토큰 도구(`tokens_read`)만 가진 전용 백엔드.

use std::{path::Path, sync::Arc};

use agent::{A2UI_PROMPT, RouterControl, ToolRegistry, trace::Tracing};
use cli_agents::{CliBackend, Route, RouteOption, RouteSide, RouterBackend, ToolBridge};
use domain::tool::Toolset;

use crate::{claude_cli, codex_cli, config::Role, gemini_cli, ledger_chat};

/// 처음 쓰는 모델(상담·가벼운 질문 모두). 화면의 모델 선택으로 바꾼다.
const MODEL: &str = "gemini-4-neon-medium";

const PROMPT: &str = r#"너는 Peter의 토큰 도우미다. Peter가 모델을 부를 때 쓴 토큰을 함께 읽고, 왜 많이 쓰는지 찾고, 줄일 방법을 의논한다. 답은 한국어 해요체로 한다.

# 데이터
- 숫자는 Langfuse에 남은 Peter의 모델 호출(GENERATION)과 턴(AGENT) 기록이다. `tokens_read`로만 읽는다. 내장 파일·명령·웹 도구는 쓰지 않는다.
- 합계와 비교는 도구가 준 값만 쓴다. 머릿속으로 더하지 않고, 도구에 없는 숫자를 지어내지 않는다. 비율은 도구가 준 숫자로 나눈 값만 말한다.
- 입력 = 새 입력 + 캐시 읽기 + 캐시 쓰기. 캐시 읽기는 같은 앞부분을 다시 읽는 것이라 대부분의 입력을 차지해도 새 입력보다 훨씬 싸다.
- 모두 구독 CLI 호출이라 비용은 거의 없다. 도구가 비용을 주지 않으면 비용을 말하지 않고 토큰으로 말한다.
- 프롬프트 덩어리(`group_by: section`)는 글자 수로 센 추정이다. 이어 하는 세션의 바탕(session_base)·기록(history)은 직전 호출이 읽은 맥락 크기이고 대부분 캐시에서 읽힌다.
- 역할: coordinator=코디네이터, thread=스레드, game_zone=게임존, ledger=가계부 대화, scheduled=예약 실행, chat=대화, self_heal=자가 수정, tokens=토큰 상담, jobs=구직 대화.
- Gemini의 옛 기록은 대화 누적으로 남아 있어 서버가 턴 몫으로 고쳐서 준다. 고친 기록이 있다고 도구가 알리면 한 줄로만 짚는다.

# 상담
- 먼저 필요한 만큼 읽는다(역할별 → 이어 하는 턴 → 프롬프트 덩어리 순서가 많다). 결론 한 가지를 먼저 말하고, 근거 숫자를 짧게 댄다.
- 줄이는 방법은 큰 것부터 하나씩 권한다: 이어 하는 턴이 길어지면 요약해 새 세션으로 시작하기, 도구 결과가 크면 필요한 것만 찾아 주는 검색(RAG)이나 조회 도구, 모델을 가벼운 것으로 바꾸기 등. 효과를 어림해 말할 때는 어느 숫자에서 나온 어림인지 밝힌다.
- 메시지 맨 앞의 `[화면: …]` 줄은 사용자가 보고 있는 기간과 고른 역할·항목이다. "이거", "이 기간"은 이것을 가리킨다. 그 기간·역할로 먼저 읽는다.
- 대화 기록이나 사용자의 글은 보지 못한다. 토큰 수와 속성만 안다.

# 답하는 모양
- 두세 문장으로 짧게. 표나 목록을 글로 늘어놓지 말고 화면 카드로 보인다. 이모지는 쓰지 않는다.
- 숫자를 견줄 때는 Chart로 보인다: 하루별 추이는 line이나 stacked, 역할·모델끼리 크기 비교는 bar, 한 덩어리의 구성은 donut. 값은 도구가 준 정수 그대로, 단위는 "unit":"토큰"으로 넣는다. 차트는 답 하나에 하나만 넣고 그 내용을 글로 되풀이하지 않는다.
- 줄이는 방법이 둘 이상이면 번호 목록으로 한 줄씩.
"#;

/// 토큰 상담 백엔드와 모델 선택 손잡이. 고를 수 있는 모델은 `roles`이고, 기본은 Gemini Neon이다.
/// 다른 회사 모델로 저절로 넘어가지 않는다.
pub fn backend(
    roles: Vec<Role>,
    toolset: Toolset,
    dir: &Path,
    traces: &Arc<Tracing>,
) -> anyhow::Result<(RouterBackend, Arc<dyn RouterControl>)> {
    let bridge = Arc::new(ToolBridge::new(ToolRegistry::new().with_toolset(toolset)?));
    let instructions = format!("{PROMPT}{A2UI_PROMPT}");
    let mut options: Vec<RouteOption> = Vec::new();
    for role in roles {
        let (id, label, kind) = (role.id(), role.label(), role.kind());
        if options.iter().any(|option| option.id == id) {
            continue;
        }
        let bridge = Arc::clone(&bridge);
        let traces = Arc::clone(traces);
        // 지침 파일을 작업 폴더에 두는 CLI는 다른 대화와 섞이지 않게 전용 폴더를 쓴다.
        let side = match role {
            Role::Claude(mut config) => {
                config.work_dir = dir.join("claude");
                side(CliBackend::new(claude_cli(config, &instructions)?, bridge).with_tracing(traces))
            }
            Role::Gemini(mut config) => {
                config.root = dir.join("gemini");
                side(CliBackend::new(gemini_cli(config, &instructions)?, bridge).with_tracing(traces))
            }
            Role::Codex(config) => side(CliBackend::new(codex_cli(config, &instructions)?, bridge).with_tracing(traces)),
        };
        options.push(RouteOption { id, label, kind, side });
    }
    let first = format!("gemini:{MODEL}");
    let router = RouterBackend::with_options(options, &first, &first, Route::Think, Some(dir.join("models.json")))
        .map_err(anyhow::Error::msg)?;
    let control = router.control();
    Ok((router, control))
}

/// 기본으로 필요한 Gemini 모델(가계부 대화와 같은 두 모델 중 Neon이 쓰인다).
pub fn gemini_roles(config: &cli_agents::GeminiConfig) -> Vec<Role> {
    ledger_chat::gemini_roles(config)
}

fn side<C: cli_agents::Cli>(backend: CliBackend<C>) -> RouteSide {
    RouteSide {
        usage: backend.usage_source(),
        health: backend.health(),
        factory: Arc::new(backend),
    }
}
