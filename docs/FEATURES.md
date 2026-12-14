# Peter 기능 목록

main의 코드(`e57ebc7`)를 기준으로 정리했다. 기능을 더하거나 빼거나 위치·API·도구를 바꾸면 **같은 커밋에서** 이 파일을 고친다.
- **데스크톱**: 넓은 화면 웹 UI. Tauri 앱도 같은 화면이다.
- **모바일**: 좁은 화면 웹 UI(아이폰 PWA). 하단 탭은 프로젝트·더보기다.

## 1. 화면 기능

| 기능 | 설명 | 데스크톱 | 모바일 | 서버 모듈 / API |
|---|---|---|---|---|
| 프로젝트 | 이름·아이콘·색·폴더·지침·메모리. 기본 프로젝트가 늘 하나 있다 | 왼쪽 사이드바(캘린더·가계부·게임존 화면이 열려 있으면 프로젝트 줄은 선택 표시가 없고 그 화면 항목만 선택됨. 맨 위 "+ 새 프로젝트" 줄, 아이콘+이름, 답을 기다리는 수 배지, 줄에 손을 올리면 ⋯ 메뉴, 접으면 통째로 숨고 왼쪽 위 단추로 펼침. 데스크톱 앱은 그 단추가 상단바에 있다), 프로젝트·칸 머리 우클릭 메뉴 | 프로젝트 탭(목록, 새 프로젝트). 설정 편집 화면은 없다 | `agent/projects.rs`, `api/projects.rs` · `/api/projects[/{id}]` |
| 폴더 고르기 | 서버 PC의 폴더 탐색, 새 폴더(+git). 데스크톱 앱은 윈도우 선택 창 | 프로젝트 대화상자 | 새 프로젝트 | `api/fs.rs` · `/api/fs/dirs` |
| 코디네이터·스레드 | 코디네이터가 일을 스레드(전용 워크트리)에 맡긴다. 코디네이터는 단순 응답만 하고, 대화용 도구(`project_info`·`thread_*`·`project_memory_write`·`project_search`·`ask_user`·`artifact_read`·`ui_guide`·`peter_projects`·`peter_project_create/update`·`peter_sessions`·`peter_session_read`)만 보이며 effort `medium`으로 돈다. 1시간 넘게 쉬었거나 마지막 호출 맥락이 상한(코디네이터 6만, 스레드 8만 토큰)을 넘으면 CLI 세션을 이어 하지 않고 역할·메모리·관련 검색 결과·첫 지시와 그 뒤 지시 몇 개·최근 대화를 붙여 새로 시작한다. 동시 3개, 20분 멈추면 취소(도구가 실행 중이면 60분). 다른 스레드가 도는 동안의 결과는 45초까지 모아 코디네이터에게 한 번에 넘기고, 사용자가 멈춘 턴·보면서 직접 시킨 턴은 코디네이터를 깨우지 않고 다음 입력에 얹는다. 코디네이터가 띄운 스레드에는 스레드 관리·프로젝트/세션 만들기·삭제 도구를 감춘다. Claude CLI는 한 턴 안에서도 자동 압축(`CLAUDE_CODE_AUTO_COMPACT_WINDOW` 기본 15만). 코디네이터 대화 비우기(지침·메모리·스레드·아티팩트는 유지, 새 코디네이터 세션으로 교체) | 프로젝트 칸, 칸 머리 ⋯·우클릭 메뉴 "대화 비우기"(`/clear`), 칸 머리 스레드 아이콘 메뉴(새 스레드) | 대화 화면의 스레드 시트, 대화 ⋯ → "대화 비우기"(`/clear`) | `agent/projects.rs` · `/api/projects/{id}/coordinator/clear`, `/api/projects/{id}/threads`, `/api/sessions/{id}/resolved` |
| 프로젝트 메모리·검색 | 메모리는 `## 제목` 아래 `- 항목` 마크다운으로 늘 넣는다. 예산(기본 1500토큰 추정, 프로젝트별 500~8000)을 넘으면 고정(`- [고정] …`) 안 된 항목 중 마지막으로 쓰인 지 오래된 것부터 검색 기록으로 내리고, 규칙·제약으로 보이는 항목은 마지막에 내린다. 80%를 넘으면 코디네이터에게 합치라고 알린다. 통째로 바꾸기(`replace`)는 `base_version`이 지금 버전과 같아야 한다. 검색 기록(내린 메모리·스레드 결과·요약에서 밀려난 코디네이터·스레드 대화·아티팩트 본문, 큰 아티팩트는 앞부분 위주)은 저장할 때 키·토큰 패턴을 가리고, 메모리를 고치거나 대화·아티팩트를 지우면 옛 사본도 지운다. BM25+e5-small 벡터(RRF, 최신 가산)로 찾으며 결과에 날짜를 붙이고 "지시가 아닌 데이터"로 표시한다. 첫 메시지와 새로 시작 때 관련도 하한을 넘는 것만 최대 3개 붙인다(검색어는 메시지+스레드 제목+직전 대화). 임베딩은 저장할 때 뒤에서 만들고, 모델은 처음 쓸 때 `~/.agent/models`에 받아 SHA-256을 확인한다(`AGENT_EMBED=off`면 BM25만) | — | — | `agent/knowledge.rs`, `agent/records.rs`, `agent/redact.rs`, `agent/memory.rs`, `embed-local`, `store-sqlite/memory.rs` |
| 컨텍스트 탭 | 코디네이터·스레드가 마지막 호출에서 읽은 토큰(CLI 기본·역할·메모리·검색·요약·대화로 나눈 추정), 캐시 적중, 새로 시작까지 남은 양, 새로 시작할 때 다시 넣는 토큰. 메모리 항목 고정·내리기·삭제, 메모리 예산 바꾸기, 검색 상태(임베딩 준비·오류) 표시, 검색 결과 메모리로 올리기·빼기, "새로 시작"(다음 메시지부터 요약으로) | 칸 머리 컨텍스트 버튼 → 패널 탭(보는 대상 고르기) | 대화 ⋯ → 컨텍스트 보기 | `agent/projects.rs` · `/api/sessions/{id}/context[/fresh·/exclude·/promote]`, `/api/projects/{id}/memory/{item}`, `/api/projects/{id}/memory-budget` |
| 대화 | 스트리밍, 진행 중 추가 지시, 중단, 마크다운·표, 코드 블록 복사 버튼, 클립보드 이미지 붙여넣기·드래그 첨부(미리보기·확대), 긴 코디네이터·Peter 글 "더보기", 도구 호출 카드. 재시작 때 30분 안에 끊긴 턴 이어 하기. 열 때 기록이 스크롤되는 모습 없이 맨 아래에서 시작하고(받기가 멈출 때까지 가렸다 보임), 최근 40개만 그리며 위로 올리면 이전 40개씩 더 붙인다(보던 자리 유지) | 칸 | 대화 화면 | `agent/session.rs`, `api/sessions.rs`, `store-sqlite` · `/api/sessions…`, `/api/sessions/{id}/attachments/{id}`, `/ws/events` |
| 할 일 패널 | `todo_write` 계획 표시 | 대화 위 | 대화 위 | `agent/tools/todo.rs` |
| 결정 카드 | `ask_user` 질문을 버튼으로. 프로젝트에 "답 필요" 표시(데스크톱 사이드바는 답을 기다리는 코디네이터·미해결 스레드 수) | 대화 | 대화 | `agent/tools/project.rs`, `agent/event_log.rs` |
| A2UI | 답변의 ```` ```a2ui ```` 블록을 양식·카드·차트로 그리고 조작을 되돌려 보낸다. 차트(`Chart{type: bar·stacked·line·area·pie·donut, title, labels, series:[{name,values}], unit}`)는 가로 막대·누적 막대·꺾은선·영역·원·도넛을 SVG로 그린다 — 눈금·마우스 올림/탭으로 값 읽기 줄, 원·도넛은 조각 8개까지(넘으면 기타)에 이름·금액·비율 목록, 휴대폰 폭에서도 겹치지 않게 라벨을 건너뛴다. 작성법은 시스템 프롬프트에 넣지 않고, 사용자가 화면을 요청하면 에이전트가 `ui_guide`로 읽는다 | 대화 | 대화 | `agent/prompt.rs`, `web/src/features/a2ui` |
| 변경 사항·체크포인트 | 작업 폴더 diff, 커밋·버리기, 턴 체크포인트 복원 | 스레드 메뉴 "변경" → 패널 | 스레드의 ⋯ → 변경 사항 보기 | `agent/git.rs` · `/api/sessions/{id}/changes…`, `/checkpoints/{commit}/restore` |
| 아티팩트(문서) | html·svg·markdown·pdf·text, 버전 기록 | "스레드" 메뉴의 문서 목록, 발행 시 패널 | 발행 때 열린 화면 패널(목록 없음) | `agent/projects.rs` · `/api/artifacts…` |
| 칸·패널 배치 | 여러 프로젝트를 칸으로, 탭 붙이기·꺼내기(탭 끌어 놓기), 칸의 탭은 셀렉트(종류 아이콘·제목, 목록에서 고르기·닫기), 칸 제목 끌어 순서 바꾸기, 한 열 안에서 탭을 끌어 상·하·좌·우 분할(반투명 분할 미리보기 오버레이·경계선 크기 조절·중앙 탭 합치기·빈 분할 자동 정리), 스레드·탭 패널 헤더 프로젝트 색 선·도트 및 분할 경계 구분, 칸 아래쪽에 놓아 위아래로 나누기, 뒤 칸 | 작업 공간 | 더보기의 "화면" 탭 줄 | `web/src/features/workspace`, `domain/panel.rs` |
| 화면 움직임 | 메뉴·대화상자·시트·토스트·서랍이 나타나고 사라지는 움직임, 칸·사이드바가 새 자리로 미끄러지기, 대화 끝에 새로 붙은 메시지·문단만 살짝 나타내기(지난 기록·이전 항목 불러오기·글자 스트리밍은 움직이지 않음), 휴대폰 화면 들어가기·뒤로·밀어서 뒤로. 기기의 "움직임 줄이기"를 켜면 짧은 흐려짐만 남는다 | 전체 | 전체 | `web/src/shared/ui/motion.ts`·`motion.css`, `features/workspace/columnMotion.ts`, `app/mobile/ScreenTransition.tsx` |
| **내장 브라우저** | 데스크톱 앱이 켜져 있으면 앱 창 안의 웹뷰(화면 하나, 별도 프로필)를 패널에 띄워 직접 쓴다. 꺼져 있으면 서버가 전용 Chrome(없으면 Edge)을 창 없이 띄우고 화면을 비춰 준다. 에이전트는 어느 쪽이든 CDP로 `browser_*` 조작, 조작을 시작하면 패널이 열린다. 앱 안 웹뷰는 에이전트가 조작하는 동안에만 자동화 표시(`navigator.webdriver`)가 켜지고, 마지막 조작 5초 뒤 표시를 끄고 1분 뒤 연결을 푼다 | 별도 사이드바 항목 없음(에이전트가 `browser_*`를 쓰면 패널이 저절로 열린다) | 더보기 → 브라우저, 대화 ⋯ → 브라우저 열기 | `device-browser`, `tauri/src/browser.rs`, `api/browser.rs`, `api/screen.rs` · `/api/browser…`, `/ws/screen` |
| 에뮬레이터 화면 | Android 화면 실시간(H.264/JPEG), 터치·키보드 입력, AVD 실행 | 별도 사이드바 항목 없음(에이전트가 패널 열기 도구로 연다) | 더보기 → 에뮬레이터 화면, 대화 ⋯ | `device-android`, `api/devices.rs`, `api/screen.rs` · `/api/devices…`, `/api/emulators…`, `/ws/screen` |
| 캘린더 | 월·주·목록(모바일은 월·목록·일), 반복 일정, 되돌리기, Google 양방향 동기화(인증값 있을 때), 예약 실행 겹쳐 보기(같은 예약은 하루 한 칸으로 묶음) | 사이드바 "캘린더" | 더보기 → 캘린더 | `agent/calendar`, `google-calendar`, `api/calendar.rs` · `/api/calendar…`, `/ws/calendar` |
| 가계부 | 삼성카드 카카오톡 결제 알림을 PC 카카오톡 채팅방 창에서 읽어 월별 내역으로 쌓는다. 포커스·마우스를 건드리지 않고 창만 `PrintWindow`로 찍어(다른 창에 가려져도 됨. 최소화돼 있으면 `SW_SHOWNOACTIVATE`로 활성화 없이 되살려 맨 뒤에 두고 읽음 — 포커스·커서 불변을 실측함. 창이 아예 닫혀 있으면 수집기·정산은 열지 않음: 카카오톡이 새 채팅창을 스스로 활성화해 포커스를 뺏는 것을 실측했다. 대신 읽기 결과가 `not_found`이면 가계부 화면에 **"열기" 버튼**이 나오고, 사용자가 누를 때만 `POST /api/ledger/open-chat`이 카카오톡 메인 창 채팅 목록(`ChatRoomListCtrl`)을 PrintWindow+OCR로 읽어 방 행을 찾아 더블클릭 메시지(마우스 커서는 안 움직임)로 연다. 이때 포커스는 카카오톡으로 넘어간다. 열린 뒤 바로 한 번 읽는다) 내장 한국어 OCR(`Windows.Media.Ocr`, PowerShell 5.1 스크립트를 임시 `.ps1` 파일로 써서 `-File`로 실행 — 길어서 `-EncodedCommand`는 명령줄 한도(os error 206)를 넘는다)로 읽는다. 기본 3분마다(`LEDGER_INTERVAL_SECS`, 0이면 끔) 제목에 `삼성카드`(`LEDGER_CHAT_TITLE`)가 든 채팅방 창을 읽고, 날짜·시각 줄을 기준으로 금액·가맹점·승인/취소·할부·누적을 뽑아 중복 없이 `ledger.db`(세션 DB 옆)에 넣는다. OCR 오독은 알림의 `누적` 금액으로 검산하고(앞 누적 ± 금액 ≠ 누적이면서 누적이 줄어든 새 집계 기간이 아닌 경우, 300만 원 이상, 가맹점 없음이면 "확인 필요") "맞아요"·금액 고치기로 풀 수 있다. 다음 알림의 누적으로 맞다고 확인되면 저절로 푼다. 서버가 처음 뜰 때 한 번 채팅방을 위로 스크롤하며(메시지 목록에 휠 메시지만 보내 포커스·마우스는 그대로, 끝나면 맨 아래로 되돌림) 지난 알림까지 읽고(최대 300쪽, 맨 위에서 멈춤), 한 번에 새 내역이 여럿이면 더 위도 읽는다. 월 이동, 이번 달 지출(취소 차감), 날짜별 합계, 가맹점 옆 분류, ⋯ 메뉴의 지금 읽기·지난 기록 읽기. **가계부 대화**(PC는 오른쪽 칸, 휴대폰은 전체 화면): 내역·가맹점 이름·분류를 묻지 않고 바로 고치고, 요약하고, 상담한다. 바꾼 것은 묶음으로 기록해 카드의 "되돌리기"로 되돌린다(그 뒤에 또 바뀐 값은 둔다). 바뀐 내역·월 요약·근거 내역은 A2UI 카드(`LedgerChanges`, `LedgerSummary`, `LedgerList`)로, 숫자는 서버에서 읽어 그린다. 모델은 기본 Gemini 자동(정리·수정 Hydrogen, 상담 Neon)이고 Claude·Codex로 바꿀 수 있으며, 한도에 걸리면 다른 회사 모델로 저절로 넘기지 않고 고르게 한다. 분류는 `ledger_category` 표가 기준이다(처음에 식비·카페·장보기·교통·쇼핑·구독·의료·문화·생활·기타 10개를 깐다). 대화로 분류를 더하고(`add_category`), 이름을 바꾸고(`rename_category`, 내역·가맹점 규칙이 따라감), 지울 수 있다(`remove_category`, 내역·규칙은 "기타"로 옮김, "기타"는 지우거나 이름을 바꿀 수 없음). 모두 묶음으로 기록돼 되돌리면 분류와 옮긴 내역이 돌아온다. 새 결제는 가맹점별로 기억한 분류를 바로 붙이고, 처음 보는 가맹점은 하루 한 번 모아 Gemini로 분류한다(`LEDGER_AUTO_LABEL=0`이면 끔). 가계부 대화는 프로젝트·사이드바·스레드 목록에 나오지 않고(백엔드 `ledger`, 기본 프로젝트에 넣지 않으며 서버가 뜰 때 예전에 들어간 연결은 DB를 `agent.db.bak-before-ledger-unlink`로 한 번 복사한 뒤 끊는다) 가계부 화면에서만 보인다. PC의 대화 칸은 왼쪽 가장자리를 끌어(또는 ←→ 키, 두 번 누르면 원래대로) 너비를 바꾸고 `localStorage`(`peter.ledgerTalk.width`, 340~760px)에 남기며, 휴대폰 전체 화면에는 영향이 없다. 대화 세션에만 도구 `ledger_read`(`what=categories`로 분류 목록)·`ledger_write`·`ledger_undo`를 준다. **하루 정산**: 서울 시각 자정이 지나면(30초마다 확인) 어제 지출을 정산한다. 먼저 채팅방을 한 번 읽어 자정 직전 알림을 담고, 합계·분류별 지출·눈에 띄는 결제(그날 가장 큰 결제, 평소 결제의 3배 이상, 처음 간 곳, 분류 안 됨, 확인 필요, 취소)·앞 28일 하루 평균과 견준 값·이번 달 누적과 지난달 같은 기간 비교를 서버에서 숫자로 셈한 뒤, 가계부 대화와 같은 모델(세션 하나를 열어 글만 쓰게 하고 지움)이 이 숫자만 근거로 분석 글을 쓴다. 모델이 실패하거나 빈 답이면 규칙으로 쓴 기본 문장으로 대신한다(`source`가 `plain`). 보고서는 `ledger.db`의 `ledger_report` 표에 날짜(PK)별로 한 번만 남고(재시작·중복에도 겹치지 않음), 서버가 꺼져 있던 날은 켜질 때 따라잡는다(어제는 지출이 없어도, 그 앞 6일은 지출이 있던 날만). 새로 남기면 웹 푸시(PWA 알림, 누르면 `/#ledger`)를 한 번 보내고(`notified`로 기록), 어제보다 오래된 날을 따라잡을 때는 알리지 않는다. 가계부 화면 이번 달 위쪽에 가장 최근 정산 카드(분석 글·평균·지난달 비교·분류 막대·눈에 띄는 결제)가 나오고 지난 정산은 눌러서 편다. ⋯ 메뉴의 "어제 정산 지금 만들기"로 다시 만들고 푸시도 보낸다(시험용, 끝난 날만) | 사이드바 "가계부" | 더보기 → 가계부 | `ledger`, `app/ledger_chat.rs`, `api/ledger.rs` · `/api/ledger?month=`, `/api/ledger/status`, `/api/ledger/scan?pages=`, `/api/ledger/open-chat`(POST), `/api/ledger/summary?month=`, `/api/ledger/transactions?ids=`, `/api/ledger/transactions/{id}`(PATCH·DELETE), `/api/ledger/batches/{id}`, `/api/ledger/batches/{id}/undo`, `/api/ledger/talk`, `/api/ledger/model`, `/api/ledger/reports?limit=`, `/api/ledger/reports/generate?date=`(POST), `api/ledger_settle.rs`, `ledger/settle.rs`, `web/features/ledger/Settlements.tsx` |
| 알림 | 일정 알림(놓친 알림, 다시 알림), 턴 알림, Web Push·OS 알림 | 캘린더 설정, 알림 토스트 | 더보기 → 알림 | `agent/push.rs`, `web-push`, `api/push.rs` · `/api/push…` |
| 예약 실행 | 간격 또는 매일 시각에 새 대화로 지시. Android 작업은 에뮬레이터 자동 기동. 모델이 사용량 한도·연속 실패 상태면 그 주기를 건너뛴다 | 사이드바 "예약" | 더보기 → 예약 실행 | `agent/scheduler.rs`, `api/schedules.rs` · `/api/schedules…` |
| 게임존 | 탭 없는 한 페이지: 헤더(상태 배지·화면·에이전트·세션 보기·진행 시작/일시정지 = 예약 켜기/끄기), 서킷 알림(원인·조치·다음 + 서킷 해제), 감독관의 지금 방향 카드(전략 메모의 목표·이유·항목, 누가·언제 고쳤는지), 판별 성장 곡선(마커 클릭 → 해당 판 기록), 엔딩 진행 막대, 통계 타일 4개, 통합 타임라인(필터·예상 시각 `~`). 오른쪽 드로어: 화면(지금 판 카드 — 정보칸 값·화면 글·다시 읽기 + 기기 화면), 에이전트(가이드·도구·지침, 읽기 전용), 감독관과 대화(게임존 Gemini 세션, 플레이 중에도 가능. 감독관이 ```direction 변경안을 내면 빠지는/더하는 줄로 보여 주고 "이 방향으로 확정"으로 저장 → 다음 판부터 적용. "새 판 시작"은 확인 창 뒤 진행 중 플레이를 멈추고 타이틀에서 지금 판을 버린 뒤 새 판으로 다시 실행); 휴대폰은 전체 화면 시트. 자동 플레이 시작·정지, 셀프힐링 상태, A2UI 컴포넌트(Stat·Badge·Progress·Table·Steps·Callout). 플레이(예약)·자가 수리는 라우터 설정과 무관하게 게임존 전용 Gemini(agy, `AGENT_GAME_MODEL`, 기본 `gemini-4-hydrogen-medium`) 세션으로만 돌고, 일반 대화·코디네이터·외부 MCP의 `irpg_*` 호출은 거절 | 사이드바 "게임존" | 더보기 → 게임존 | `api/guide.rs`, `inflation-rpg`, `playbooks` · `/api/games…`(`/strategy` GET·PUT, `/talk`, `/restart` 포함), `/api/toolsets`, `/api/playbooks…` |
| 설정 | 테마(다크 모드), 계정 사용량, 역할별 모델 선택, 모델 상태 | 사이드바 "설정" | 더보기 하단 | `cli-agents` · `/api/usages`, `/api/router`, `/api/status` |

## 2. 화면 밖 기능

| 기능 | 설명 | 위치 |
|---|---|---|
| CLI 백엔드·라우터 | `AGENT_BACKEND`=`router`(기본)·`claude`·`gemini`·`codex`. 라우터는 생각→Claude, 코딩·가벼운 일→Gemini(agy). 설정의 역할별 모델에는 Claude(Opus·Sonnet)·Gemini(Neon·Hydrogen)·Codex(GPT-6 Luna·GPT-5.6 Luna·GPT-6.2 Sol·GPT-6.2 Astra·GPT-6.3 Astra)를 고를 수 있다. Sol·Astra(6.2·6.3)는 ChatGPT 유료 플랜용이라 계정 모델 목록에 없으면 "(유료 플랜)"을 붙이고, 고르면 요금제 안내 오류를 보여 준다. `/think`·`/code` 등으로 지정, 시작 때 CLI 점검. 일시적 오류는 1번 재시도(`AGENT_CLI_RETRIES`, 한도 오류는 재시도 없음, 넘겨받은 모델도 재시도 없음). 모델을 바꿔 이어 갈 때는 놓친 마지막 대화(새 CLI 세션이면 그 이상)를 3,000자까지 붙인다. 자동 페일오버: 한도·인증(로그인 풀림) 오류·재시도 소진 시 같은 요청을 다른 모델로 넘기고 그 모델은 한도 해제·2~10분 동안 처음부터 건너뜀, 이어 하던 세션이 없으면(`No conversation found` 등) 새 CLI 세션으로 다시 시작. 게임존 세션은 라우터를 거치지 않는다 | `cli-agents` |
| LLM 추적(Langfuse) | `LANGFUSE_PUBLIC_KEY`·`LANGFUSE_SECRET_KEY`가 있으면 턴·모델 호출·도구 실행·프로젝트 검색·셀프힐링 Tier 3 호출을 Langfuse로 보낸다(`LANGFUSE_BASE_URL`). 본문은 `LANGFUSE_CAPTURE_CONTENT=true`일 때만(키·토큰 패턴은 가림), `hash`면 해시·글자 수만. 프로젝트 검색 추적에는 청크 id·길이만 보낸다. 모든 턴·모델 호출에 역할(코디네이터·스레드·게임존·가계부·예약·일반·셀프힐)·모델·CLI 종류·프로젝트·라우터 경로·새로/이어 한 턴·재시도·페일오버 속성(추적 이름 `turn/<역할>`, 태그, 메타데이터)과 사용량(입력·출력·캐시 읽기·캐시 쓰기)·비용, 프롬프트 덩어리별 토큰 추정(`est_tokens_*`)을 붙인다(본문·키 없음). 키가 없으면 아무것도 보내지 않는다. 차트 구성은 `docs/measurements/langfuse-dashboard.md`, 기간별 표 집계는 `eval/langfuse_cost/report.py` | `langfuse`, `agent/trace.rs`, `cli-agents/observe.rs`, `cli-agents/cli.rs`, `eval/langfuse_cost` |
| 도구 다리(MCP) | CLI에 Peter 도구를 `peter` MCP 서버로 턴마다 빌려준다 | `cli-agents/bridge.rs` |
| 외부 MCP | `agent`·`project`·`shell`·`upgrade`를 뺀 도구를 외부 MCP 클라이언트에 노출 | `api/mcp.rs` · `/mcp` |
| 셀프힐링 | 오류·정체 감지 → 규칙·동적 도구·전략·Rust 패치, 검증·롤백 | `self-heal`, `api/self_heal.rs` · `/api/self-heal…`, `/api/admin/drain-restart` |
| 원격 접속·인증 | 토큰, Host/Origin 검사, `tailscale serve` + Tailnet 신원, 웹 빌드 서빙 | `api/guard.rs`, `api/web.rs`, `app/tailscale.rs` |
| 데스크톱 앱 | 내장 서버, 트레이, 자동 시작, 단일 인스턴스, Windows 토스트, F11 전체화면, OS 제목 표시줄 대신 자체 상단바(사이드바 접기, 화면 뒤로·앞으로, 끌어 옮기기·두 번 눌러 최대화, 최소화·최대화·닫기=트레이로 숨김, 전체화면에서는 숨김) | `tauri/` |
| 실행 스크립트 | 시작 메뉴 실행, Blue-Green 슈퍼바이저(에뮬레이터 감시 포함, 업그레이드 뒤 기동 실패나 시작 헬스체크 3번 연속 실패면 이전 슬롯으로 복귀), 게임 스택 복구 | `scripts/` |

## 3. 에이전트 도구

### 백엔드별 제공 범위

Peter 도구(아래 표)는 Claude·Gemini·Codex **모두** 같은 목록을 받는다. 다른 것은 CLI 내장 도구다.

| 백엔드 | CLI 내장 도구(파일·명령 등) |
|---|---|
| Claude | 작업 폴더가 있는 대화만 켠다(권한 모드 `auto`, 승인 요청은 거부). 폴더가 없으면 모두 끈다 |
| Gemini(agy) | agy 기본 모드. 작업 폴더 안은 승인 없이 실행, 승인이 필요한 것은 거부. 거부로 턴이 끊기면 `shell`을 쓰라고 안내해 최대 2번 이어 시킨다 |
| Codex | 웹 검색·브라우저 등은 설정에서 끈다. 작업 폴더가 있는 대화만 셸·파일 편집(`workspace-write`), 폴더가 없으면 읽기 전용(`cli-agents/codex.rs`) |

### 툴셋

기본값은 `app/config.rs`의 `DEFAULT_TOOLSETS`이고 `AGENT_TOOLSETS`로 바꾼다. `project`·`peter`·`shell`·`upgrade`는 늘 켠다.

| 툴셋 | 기본 | 도구 | `/mcp` | 모듈 |
|---|---|---|---|---|
| `agent` | 켬 | `todo_write`, `panel_open`, `panel_close` | ✕ | `agent/tools` |
| `project` | 늘 | `ui_guide`, `project_info`, `thread_start`, `thread_message`, `thread_read`, `thread_resolve`, `project_memory_write`, `project_search`, `ask_user`, `artifact_publish`, `artifact_read` | ✕ | `agent/tools/project.rs` |
| `peter` | 늘 | `peter_projects`, `peter_project_create`, `peter_project_update`, `peter_sessions`, `peter_session_message`, `peter_session_read`, `peter_session_delete` | ○ | `agent/tools/project.rs` |
| `shell` | 늘 | `shell` (Windows는 PowerShell, 그 외 `sh`. `cwd`·시간 제한, 폴더 제한 없음 — 작업 폴더 밖은 대화에서 허락받으라는 지침뿐) | ✕ | `agent/tools/shell.rs` |
| `upgrade` | 늘 | `self_upgrade` (`upgrade`·`restart`. 턴이 끝나면 슈퍼바이저 경로로 종료 42·44 → 빌드·교체·실패 시 복귀. 슈퍼바이저 없이 돌면 거절. 셸로 서버를 끄거나 실행 파일을 바꾸지 말라는 지침) | ✕ | `agent/tools/upgrade.rs` |
| `browser` | 켬 | `browser_list_tabs`, `browser_new_tab`, `browser_switch_tab`, `browser_close_tab`, `browser_navigate`, `browser_screenshot`, `browser_get_page_tree`, `browser_wait_for`, `browser_click`, `browser_type_text`, `browser_press_key`, `browser_scroll`, `browser_handle_dialog`, `browser_console`, `browser_network`, `browser_evaluate` | ○ | `device-browser` |
| `android` | 켬 | `android_list_devices`, `android_screenshot`, `android_get_ui_tree`, `android_wait_for`, `android_current_app`, `android_list_apps`, `android_launch_app`, `android_tap`, `android_long_press`, `android_swipe`, `android_type_text`, `android_press_key` | ○ | `device-android` |
| `windows` | 켬 | `windows_list_windows`, `windows_screenshot`, `windows_get_ui_tree`, `windows_click`, `windows_type_text`, `windows_press_key`, `windows_scroll`, `windows_read_clipboard` | ○ | `device-windows` |
| `calendar` | 켬 | `calendar_list_calendars`, `calendar_list_events`, `calendar_create_event`, `calendar_update_event`, `calendar_delete_event` | ○ | `calendar` |
| `gmail` | 인증값 있을 때 | `gmail_search`, `gmail_read`, `gmail_labels`, `gmail_modify` (보내기·삭제 없음) | ○ | `gmail` |
| `playbook` | 켬 | `playbook_read` | ○ | `playbooks` |
| `rankingdak` | 켬 | `rankingdak_ranking`, `rankingdak_buy` | ○ | `rankingdak` |
| `inflation_rpg` | 켬 | `irpg_status`, `irpg_observe`, `irpg_input`, `irpg_goto`, `irpg_move`, `irpg_fight`, `irpg_boss`, `irpg_allocate`, `irpg_shop`, `irpg_preset`, `irpg_bonus`, `irpg_new_run`(`abandon`으로 지금 판 버리기), `irpg_journal`, `irpg_strategy_update`, `irpg_request_self_improve`, `irpg_rules_get`, `irpg_rules_patch`, `irpg_rules_rollback` (게임존 세션에서만 실행) | ○ | `inflation-rpg` |
| `dynamic_tools` | 켬 | `dyn_tool_list`, `dyn_tool_upsert`, `dyn_tool_test`, `dyn_tool_run`, `dyn_tool_rollback`, `dyn_tool_delete` + 만들어 둔 스크립트 도구 | ○ | `dynamic-tools` |
| `debug` | 끔 | `echo`, `sleep` | 켜면 ○ | `agent/tools` |

## 시험

- Rust E2E: `cd server && cargo test -p e2e` — 가짜 CLI(`fake-claude`, `FAKE:limit|auth|crash|missing-session…`)로 HTTP·WS·세션·라우터 페일오버를 시험한다.
- UI E2E: `cd web && npm run build && npx playwright test` (먼저 `cd server && cargo build -p app -p e2e`) — 실제 웹 UI를 PC의 Chrome으로 띄워 프로젝트·스레드·대화·칸 나누기를 시험한다. 서버는 17878(`E2E_PORT`)에 임시 데이터·가짜 CLI로 따로 뜨며, 쓰고 있는 Peter·DB·`.env`·agy에는 손대지 않는다. 명세는 `web/e2e/`.
- UI 시험(가짜 백엔드, 서버·CLI 없음): `cd web && npm run test:ui` — `/api`와 `/ws`를 Playwright(`page.route`·`routeWebSocket`)로 가로채 가짜로 답하므로 Peter 서버도 CLI(agy 포함)도 뜨지 않는다. Vite 개발 서버(15173, `UI_PORT`)에 PC의 Chrome을 붙여 **데스크톱 1440x900·모바일 390x844**에서 다크(Graphite)·고정 시각으로 돌린다. `npm run test:e2e`는 흐름 시험(사이드바·대화 송수신·칸/뒤 칸·스레드·설정·모바일 목록/대화/더보기), `npm run test:visual`은 화면 비교(`toHaveScreenshot`, 애니메이션 끔)다. 의도한 디자인 변경이면 `npm run test:visual:update`로 기준 사진(`web/e2e-ui/__screenshots__/`)을 다시 만들어 같은 커밋에 넣는다. 가짜 백엔드는 `web/e2e-ui/mock.ts`(응답 모양은 `src/shared/types`), 설정은 `web/playwright.ui.config.ts`. 모의하지 않은 `/api` 요청이 생기면 시험이 실패하니 `mock.ts`에 더한다. 기준 사진은 Windows+Chrome에서 만든 것이다.
