# Peter Tauri 2 데스크톱 앱 기획서

> 상태: 확정 · 작성일: 2026-12-04 · 브랜치: `wo7864/tauri-app`

## 1. 목적과 범위

Chrome 백그라운드 탭 절전으로 인해 브라우저 `Notification` API 기반 비서 알림이 안정적으로 울리지 않는 문제를 해결하고, 향후 모바일(iOS·Android) 확장까지 이어 갈 수 있도록 Peter를 **Tauri 2** 기반 앱으로 래핑한다.

### 1단계 범위 (이번 작업 — Windows 데스크톱)
- 루트 `tauri/` 독립 Tauri 2 프로젝트 구성(향후 모바일 공용 구조)
- **내장 Peter 서버(in-process)** 자동 실행 및 이미 실행 중이거나 사용자가 지정한 **외부 서버 연결** 지원
- **시스템 트레이 상주**(창 닫기 시 트레이 숨김, 복원/종료 메뉴), **단일 인스턴스**, **자동 시작 토글**(기본 꺼짐)
- `server/api` 다중 Origin 허용 및 CORS 처리(기존 웹 브라우저 접속과 100% 호환)
- **OS 네이티브 알림** 연동: `tauri-plugin-notification` + **Windows WinRT 토스트 활성화**로 알림 클릭 시 트레이에 숨겨진 앱 창을 복원·포커스하고 해당 일정으로 바로 이동
- 향후 모바일 확장을 위한 프론트엔드 플랫폼 어댑터 경계(`server`, `notify`, `storage`, `window`) 구축

### 다음 단계 (모바일 — 범위 외, 경계만 확보)
- iOS/Android Tauri 모바일 빌드(`cfg(not(any(target_os = "android", target_os = "ios")))`로 데스크톱 전용 크레이트 분리)
- 원격 Peter 서버 접속(HTTPS/Tailscale) 및 수동 토큰·자격 증명 저장
- 모바일 로컬 예약 알림(`tauri-plugin-notification` 스케줄 확장)

---

## 2. 결정 사항 요약

| 항목 | 결정 |
|---|---|
| 서버 실행/연결 방식 | **내장 서버(in-process) 자동 실행** + 이미 실행 중이거나 지정된 **외부 서버 연결** 지원 |
| 백그라운드 유지 | 창 닫기(`X`) 시 종료 대신 **시스템 트레이로 숨김**. 트레이 클릭으로 복원, 메뉴에서 열기/자동 시작/종료 |
| 중복 실행 방지 | `tauri-plugin-single-instance`로 두 번째 실행 시 기존 창을 앞으로 가져옴 |
| 자동 시작 | `tauri-plugin-autostart` 포함, **기본 꺼짐**. 트레이 메뉴에서 토글 |
| 프로젝트 위치 | 저장소 루트 `tauri/` 독립 Cargo 프로젝트(`server/` 워크스페이스와 분리, 향후 모바일 공용) |
| Origin / CORS | `server/api`에 다중 Origin(`AGENT_WEB_ORIGINS`, 기존 `AGENT_WEB_ORIGIN` 호환) + 엄격한 CORS 미들웨어 추가 |
| 인증 | 웹·Tauri·모바일 공통으로 기존 `POST /api/token` + `Bearer` / `Sec-WebSocket-Protocol` 유지. 내장 서버일 때는 Tauri 커맨드로 즉시 서버 URL·토큰 제공 |
| OS 알림 & 클릭 동작 | `tauri-plugin-notification`을 표준 어댑터로 두고, **Windows에서는 WinRT Toast + `Activated` 핸들러**로 클릭 시 앱 창 복원·포커스 및 해당 일정(`#calendar/week/<date>?event=<id>`) 바로 열기 구현 |

---

## 3. 아키텍처

```
┌─────────────────────────── Peter Desktop (tauri/) ───────────────────────────┐
│  WebView2 (web/dist 또는 개발 시 http://localhost:5173)                       │
│   ├─ shared/platform/                                                        │
│   │   ├─ server.ts   (서버 HTTP/WS Base URL, Tauri 연결 정보 조회)            │
│   │   ├─ notify.ts   (Tauri/Windows WinRT 알림 vs Web Notification 분기)      │
│   │   ├─ storage.ts  (토큰·설정 저장 경계)                                    │
│   │   └─ window.ts   (포커스·가시성 감지 및 창 복원)                          │
│   └─ ReminderCenter  (/ws/calendar reminder → 인앱 카드 + OS 알림)            │
│          │ IPC (invoke / event)              │ HTTP + WS (CORS + Bearer)     │
│  ┌───────▼───────────────────────┐   ┌───────▼────────────────────────────┐  │
│  │ Tauri Core (Rust)             │   │ Peter Server (127.0.0.1:7878)      │  │
│  │ - 트레이 / 단일 인스턴스       │   │ - 기본: server/app in-process 실행 │  │
│  │ - 자동 시작 (autostart)        │   │ - 이미 실행 중이면 기존 서버 연결   │  │
│  │ - WinRT Toast + Activated     │   │ - 외부 URL 지정 시 원격 연결       │  │
│  │ - 앱 종료 시 graceful shutdown │   │ - /api/*, /ws/*, /mcp 그대로 제공  │  │
│  └───────────────────────────────┘   └────────────────────────────────────┘  │
└──────────────────────────────────────────────────────────────────────────────┘
```

### 모바일 확장 경계
- **Rust 측 (`tauri/Cargo.toml`)**: `app`(내장 서버), `tauri-plugin-single-instance`, `tauri-plugin-autostart`, 트레이 아이콘은 `[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]`로 분리하고, Windows WinRT 토스트 코드는 `cfg(target_os = "windows")`로 격리한다. 모바일 빌드 시 서버·Windows 의존성이 전혀 끌려오지 않는다.
- **프론트엔드 측 (`web/src/shared/platform/`)**: 환경 판별(`isTauri()`), 서버 Base URL(`apiUrl`, `wsUrl`), 알림 어댑터, 저장소, 창 제어를 한 곳에 모아 기능 코드(`features/*`)가 Tauri API나 `window.location.host`를 직접 알지 않게 한다.

---

## 4. 상세 설계

### 4.1 서버 변경 (`server/api`, `server/app`)

1. **다중 Origin & CORS (`server/api/src/guard.rs`, `server/api/src/lib.rs`, `server/app/src/config.rs`)**
   - `Config::from_env()`는 `AGENT_WEB_ORIGINS`(쉼표 구분)를 지원한다.
   - 미설정 시 기본 허용 목록:
     - `AGENT_WEB_ORIGIN`(기본 `http://localhost:5173`)
     - `http://127.0.0.1:5173`
     - `http://tauri.localhost`
     - `https://tauri.localhost`
     - `tauri://localhost`
   - `server/api`에 `guard::cors` 미들웨어를 `guard::check` 바깥 계층에 배치한다.
     - `Host` 검증은 `OPTIONS` 프리플라이트에도 적용한다(DNS 리바인딩 방어 유지).
     - 허용된 `Origin`의 `OPTIONS` 요청은 `204 No Content`와 `Access-Control-Allow-Origin`, `Access-Control-Allow-Methods`, `Access-Control-Allow-Headers: Authorization, Content-Type`, `Vary: Origin`으로 응답한다.
     - 허용되지 않은 `Origin`의 `OPTIONS` 요청은 `403 Forbidden`을 반환한다.
     - 일반 응답(`101 Switching Protocols` 제외)에 허용된 `Origin`을 반사한다.

2. **내장 서버 라이브러리화 (`server/app/src/lib.rs`)**
   - 기존 `server/app/src/main.rs`의 서버 조립·실행 로직을 `server/app/src/lib.rs`로 옮겨 `pub async fn start(config: Config) -> anyhow::Result<RunningServer>`와 `pub async fn run(config: Config, shutdown: ...) -> anyhow::Result<()>`를 제공한다.
   - `RunningServer`는 `port`, `token`, `shutdown()`(graceful shutdown 트리거 + `store.flush()` 대기)을 제공한다.
   - `.env` 탐색은 기존 저장소 루트 `.env`가 없을 때 `~/.agent/.env`도 폴백으로 읽도록 보강한다(패키징된 데스크톱 앱 실행 대비).
   - 기존 `cargo run -p app` CLI 바이너리(`agent-server`)는 `app::run(...)`을 호출하는 얇은 진입점으로 그대로 유지한다.

### 4.2 Tauri 서버 연결 모드 (`tauri/src/server_bridge.rs`)

앱 시작 시 아래 순서로 연결할 서버를 결정한다.

1. **외부 서버 명시 (`PETER_SERVER_URL` 환경변수 또는 저장된 설정)**:
   - 내장 서버를 띄우지 않고 지정된 URL에 연결(`mode: "external"`).
   - 토큰은 저장된 값 또는 `POST <url>/api/token`으로 획득.
2. **자동 모드(기본, 로컬 포트 7878 기준)**:
   - 먼저 `http://127.0.0.1:<port>/api/token`에 짧은 타임아웃(500ms, `Origin: http://tauri.localhost`)으로 프로브한다.
   - 이미 Peter 서버가 실행 중이면(`200 OK`로 토큰 반환) 그 서버에 연결한다(`mode: "attached"`). 앱을 종료해도 외부 서버는 끄지 않는다.
   - 실행 중인 서버가 없으면 `server/app` 내장 서버를 백그라운드 태스크로 띄운다(`mode: "embedded"`). 내장 서버의 URL과 토큰을 Tauri 커맨드(`get_server_connection`)로 프론트엔드에 즉시 제공한다.
   - 앱 완전 종료 시(`종료` 메뉴) 내장 서버에 shutdown 신호를 보내고 `store.flush()` 완료를 기다린 뒤 종료한다.

### 4.3 시스템 트레이, 단일 인스턴스, 자동 시작 (`tauri/src/tray.rs`, `tauri/src/lib.rs`)

- **창 닫기 가로채기**: `WindowEvent::CloseRequested`에서 기본 닫기를 막고(`prevent_close()`) 창을 `hide()`한다. 프로세스와 WebView 연결(`/ws/calendar`)이 유지된다.
- **트레이 아이콘 & 메뉴**:
  - 아이콘: Peter 브랜드 마크(탭 링) 기반 앱/트레이 아이콘 생성
  - 좌클릭: 창 표시(`show` + `unminimize` + `set_focus`)
  - 우클릭 메뉴:
    - `Peter 열기`
    - `서버 상태 표시` (비활성 라벨: `내장 서버 (127.0.0.1:7878)` / `외부 서버 연결됨`)
    - `Windows 시작 시 자동 실행` (체크 메뉴 항목, `tauri-plugin-autostart` 연동, 기본 꺼짐)
    - `종료` (내장 서버 graceful shutdown 후 `app.exit(0)`)
- **단일 인스턴스**: `tauri-plugin-single-instance` 콜백에서 기존 `main` 창을 `show` + `unminimize` + `set_focus` 한다.

### 4.4 네이티브 알림 & Windows WinRT 토스트 클릭 (`tauri/src/notify.rs`, `web/src/shared/platform/notify.ts`)

- **발송 조건**: `ReminderCenter`가 `/ws/calendar`로 `reminder` 이벤트를 받으면:
  - 인앱 비서 알림 카드는 항상 추가한다.
  - 창이 숨겨져 있거나 포커스가 없을 때(`!isWindowFocused()`) OS 네이티브 알림을 발송한다.
- **Windows 구현 (`cfg(target_os = "windows")`)**:
  - 시작 시 현재 사용자 레지스트리 `HKCU\Software\Classes\AppUserModelId\com.peter.desktop`에 앱 표시 이름(`Peter`)과 아이콘 경로를 등록한다(관리자 권한 불필요, 개발/설치 환경 모두 동작).
  - Tauri 커맨드 `send_reminder_notification` 호출 시 WinRT `ToastNotificationManager::CreateToastNotifierWithId("com.peter.desktop")`로 토스트 XML을 생성·표시한다.
  - 토스트에 `Activated` 이벤트 핸들러를 등록한다. 사용자가 토스트를 클릭하면:
    1. `main` 창을 `show()` → `unminimize()` → `set_focus()`로 복원·활성화
    2. WebView로 `peter://open-reminder` 이벤트(`{ reminderId, instanceId, date }`) 발행
    3. `ReminderCenter`가 이벤트를 받아 `#calendar/week/<date>?event=<instanceId>`로 이동해 해당 일정 상세를 연다.
  - WinRT 호출이 실패할 경우 `tauri-plugin-notification`으로 안전하게 폴백한다.
- **비-Windows / 모바일**: `@tauri-apps/plugin-notification`을 통해 권한 확인·요청·발송.
- **일반 웹 브라우저**: 기존 Web `Notification` API 유지. `Sidebar.tsx`의 알림 상태 UI는 환경에 따라 "데스크톱 알림" 또는 "브라우저 알림"으로 표시하고, Tauri 데스크톱에서는 "테스트 알림 보내기" 동작도 지원해 사용자가 바로 확인할 수 있게 한다.

### 4.5 프론트엔드 플랫폼 경계 (`web/src/shared/platform/`)

| 파일 | 책임 |
|---|---|
| `runtime.ts` | `isTauri()` 판별 및 Tauri 동적 모듈 브리지(웹 번들·테스트 환경 안전 보장) |
| `server.ts` | 서버 Base URL·초기 연결 정보 관리(`apiUrl(path)`, `wsUrl(path)`, `initServerConnection()`) |
| `notify.ts` | 알림 권한 조회/요청, 일정 알림 발송, 알림 클릭 리스너(`onReminderClick`) |
| `storage.ts` | 세션/영구 저장소 경계(`token`, `serverUrl` 등) |
| `window.ts` | 창 포커스·가시성 확인(`isAppFocused()`) |

---

## 5. 검증 계획

1. **서버 단위/통합 테스트**: `cargo test` (`server/` 워크스페이스) — 다중 Origin, CORS 프리플라이트(`OPTIONS`), 허용/거부 Origin, `POST /api/token` 및 `cargo clippy --workspace --all-targets -- -D warnings`.
2. **프론트엔드 검증**: `npm test`, `npm run lint`, `npm run build` (`web/`) — 플랫폼 어댑터 URL 조립 및 웹 환경 하위 호환 단위 테스트 포함.
3. **Tauri 빌드 및 정적 검사**: `cargo check` / `cargo clippy` / `cargo test` (`tauri/`), `npm run tauri build` 또는 debug 바이너리 빌드.
4. **Windows 실동작 검증**:
   - Tauri 앱 실행 → 내장 서버 자동 기동(및 이미 떠 있는 서버 attach 확인) → WebView UI 로드·WebSocket 연결 확인
   - 창 닫기 → 트레이 상주 유지 확인
   - 실제 일정 알림 트리거(또는 테스트 알림 커맨드) → Windows OS 토스트 표시 확인
   - 알림 활성화 이벤트 → 창 복원·포커스 및 캘린더 일정 이동 경로 검증
