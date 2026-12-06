# Peter 아이폰 PWA · Tailscale 원격 접속 · Web Push 기획서

> 상태: 확정 · 작성일: 2026-12-06 · 브랜치: `wo7864/pwa` (베이스 `wo7864/tauri-app`)

## 1. 목적과 범위

Windows에서는 Tauri iOS 앱을 빌드할 수 없으므로, 아이폰에서는 **Tailscale(HTTPS) + PWA(홈 화면에 추가) + Web Push(VAPID)** 조합으로 Peter를 앱처럼 쓰고 잠금화면 알림까지 받는다. PC(Tauri 데스크톱 앱 또는 `agent-server`)가 켜져 있는 동안 아이폰에서 언제든 접속할 수 있다.

이번 작업 범위:
1. Tailscale 설치·연동 설정(`tailscale serve`로 Tailnet 전용 HTTPS 제공)
2. 원격 접속 보안(Tailscale 신원 기반 토큰 발급, Host·Origin 동적 허용)과 Rust 서버의 정적 UI(`web/dist`) 서빙
3. PWA(manifest, iOS 메타·아이콘, Service Worker)와 iOS Web Push 일정 알림
4. 아이폰 세로 화면 기준 모바일 반응형 UI(핵심 화면)
5. 실제 아이폰에서 동작 검증

범위 밖: Tailscale Funnel(공개 인터넷 노출), 오프라인 동작(API 캐시), Android 전용 최적화, Tauri 모바일 빌드.

---

## 2. 결정 사항 요약

| 항목 | 결정 |
|---|---|
| 접속 경로 | `tailscale serve --bg http://127.0.0.1:7878` → `https://<pc>.<tailnet>.ts.net`. 서버는 계속 `127.0.0.1`에만 바인딩한다 |
| 단일 Origin | Rust 서버가 `web/dist`(SPA, SW, manifest)와 `/api`·`/ws`를 함께 서빙한다. 아이폰은 ts.net 주소 하나로 UI·API·WS·푸시 구독을 처리한다 |
| Host·Origin 허용 | 기존 로컬 목록에 Tailnet 호스트(`<pc>.<tailnet>.ts.net`)와 `https://<그 호스트>`를 더한다. `AGENT_PUBLIC_HOST`로 지정하거나, 없으면 `tailscale status --json`에서 자동 감지한다(감지될 때까지 60초마다 재시도) |
| 원격 인증 | **Tailscale 신원 자동 발급**. Tailnet 호스트로 들어온 요청은 `tailscale serve`가 붙이는 `Tailscale-User-Login`이 허용 계정(`AGENT_TAILSCALE_USERS`, 기본값은 이 PC의 Tailscale 로그인 계정)일 때만 `/api/token` 발급과 API 사용을 허용한다. 로그인 화면은 없다 |
| 로그인 유지 | 토큰은 기존처럼 `sessionStorage`에 둔다. iOS PWA를 다시 실행해 비어 있으면 `/api/token`으로 자동 재발급한다(신원 헤더가 매번 붙으므로 사용자 조작 없음) |
| 알림 정책 | **구독한 모든 기기에 항상 푸시**. PC(Tauri)는 기존대로 창에 포커스가 없을 때 WinRT 토스트를 띄운다. 같은 기기 안의 중복은 `tag = reminder id`로 합친다 |
| VAPID | 서버가 처음 실행될 때 P-256 키를 만들어 `~/.agent/vapid.json`에 저장한다(`AGENT_VAPID_FILE`로 변경). `sub`는 `AGENT_VAPID_SUBJECT`, 없으면 `https://<Tailnet 호스트>`(Apple이 `localhost` 연락처를 거부함) |
| 푸시 구현 | `web-push-native`(순수 Rust: RFC 8291 암호화, RFC 8292 VAPID)로 요청을 만들고 기존 `reqwest`로 보낸다. OpenSSL 의존을 피한다 |
| 구독 저장 | SQLite `push_subscriptions` 테이블(스키마 v6). 푸시 서비스가 404·410을 돌려주면 구독을 지운다 |
| 모바일 UI | **핵심 화면 최적화**: Safe Area, 하단 탭 내비게이션, 채팅(키보드 대응), 캘린더, 비서 알림 카드, 세션 목록 드로어. 디바이스 화면·게임존·예약은 깨지지 않는 수준 |

---

## 3. 아키텍처

```
 iPhone (Tailscale 앱 로그인)                       PC (Windows, Tailscale 서비스)
┌──────────────────────────────┐   WireGuard   ┌───────────────────────────────────────────┐
│ Safari PWA (홈 화면)          │ ───────────▶ │ tailscaled: tailscale serve :443 (HTTPS)  │
│  https://pc.tailnet.ts.net    │               │  + Tailscale-User-Login 등 신원 헤더 주입  │
│  ├ Service Worker (push,      │               │        │ http://127.0.0.1:7878             │
│  │  notificationclick, 셸 캐시)│               │ ┌──────▼──────────────────────────────┐  │
│  └ React UI (모바일 레이아웃)   │               │ │ Peter 서버 (Tauri 내장 또는 CLI)      │  │
└──────────────▲───────────────┘               │ │  /           web/dist 정적 파일(SPA)   │  │
               │ APNs 경유 Web Push            │ │  /api, /ws   Host·Origin·신원·토큰 검사 │  │
┌──────────────┴───────────────┐   HTTPS POST  │ │  알림 루프 → /ws/calendar (PC 화면)     │  │
│ web.push.apple.com            │ ◀──────────── │ │           → PushService (VAPID 발송)  │  │
└──────────────────────────────┘               │ └─────────────────────────────────────┘  │
                                                └───────────────────────────────────────────┘
```

---

## 4. 상세 설계

### 4.1 Tailscale 설정 (사용자 1회)

1. PC: Tailscale 설치(`winget install Tailscale.Tailscale`) → 로그인.
2. 관리 콘솔(`login.tailscale.com/admin/dns`): **MagicDNS**와 **HTTPS Certificates** 켜기.
3. PC: `tailscale serve --bg http://127.0.0.1:7878` (재부팅 후에도 유지됨). 확인은 `tailscale serve status`.
4. 아이폰: App Store에서 Tailscale 설치 → 같은 계정 로그인 → VPN 켜기(온디맨드 권장).
5. 아이폰 Safari에서 `https://<pc>.<tailnet>.ts.net` 열기 → 공유 → **홈 화면에 추가** → 홈 화면 아이콘으로 실행 → 사이드바(설정)의 "알림 켜기".

### 4.2 서버: 정적 UI 서빙 (`server/api`, `server/app/src/config.rs`)

- `api::router`에 `web_dist: Option<PathBuf>`를 받는다. 있으면 `/api`·`/ws`·`/mcp` 외 경로를 `tower-http::ServeDir`로 서빙하고, 파일이 없으면 `index.html`로 폴백한다(SPA·해시 라우팅).
- 캐시 정책: `/assets/*`(해시 파일명)은 `public, max-age=31536000, immutable`, 그 외(`index.html`, `sw.js`, `manifest.webmanifest`)는 `no-cache`.
- 정적 파일은 토큰 검사를 받지 않는다(공개 번들이며 비밀이 없다).
- 경로 결정: `AGENT_WEB_DIST` → 저장소 `web/dist`(컴파일 시 `CARGO_MANIFEST_DIR` 기준) → `~/.agent/web` 순으로 `index.html`이 있는 첫 폴더. 없으면 정적 서빙을 끈다(로그로 안내).
- Tauri 내장 서버도 같은 순서로 찾는다. 저장소를 옮기거나 다른 PC에 설치했다면 `web/dist`를 `~/.agent/web`에 복사하거나 `AGENT_WEB_DIST`를 지정한다.

### 4.3 서버: Tailnet 호스트와 신원 검사 (`server/api/src/guard.rs`)

- `GuardConfig`에 `tailnet: Arc<RwLock<Option<Tailnet>>>`를 더한다. `Tailnet { host: String, users: Vec<String> }`.
- 감지(`server/app`): `AGENT_PUBLIC_HOST`·`AGENT_TAILSCALE_USERS`가 있으면 그대로 쓴다. 없으면 `tailscale status --json`(3초 타임아웃)의 `Self.DNSName`(끝의 `.` 제거)과 `User[Self.UserID].LoginName`을 쓴다. 실패하면 60초마다 다시 시도한다(서버가 Tailscale보다 먼저 켜진 경우).
- 검사 규칙:
  - 허용 Host = 기존 로컬 목록 ∪ {Tailnet 호스트}. 허용 Origin = 기존 목록 ∪ {`https://<Tailnet 호스트>`}.
  - **Host가 Tailnet 호스트인 API·WS·토큰 요청**은 `Tailscale-User-Login`이 허용 계정 목록에 있어야 한다. 없거나 다르면 `403 tailnet identity required`. Funnel(공개)로 들어온 요청은 신원 헤더가 없으므로 모두 거부된다.
  - `/api/token`은 위 조건과 기존 Origin 검사를 모두 통과해야 발급한다.
- 위협 모델: Tailnet 안의 다른 사용자·태그 기기는 신원 검사로 막는다. 로컬 프로세스가 헤더를 위조할 수 있지만, 기존에도 로컬 프로세스는 Origin 위조로 토큰을 받을 수 있었으므로 위험이 늘지 않는다.
- 실측 결과 `tailscale serve`는 원래 `Host`(`<pc>.<tailnet>.ts.net`)를 그대로 전달하고, 클라이언트가 보낸 신원 헤더는 실제 신원으로 덮어쓴다.

### 4.4 서버: Web Push

- **도메인 포트(`server/domain/src/push.rs`)**: `PushSubscription { endpoint, p256dh, auth, label, created_at }`, `PushStore`(save/list/delete), `PushSender`(`send(sub, payload) -> Result<PushOutcome>`, `PushOutcome::{Sent, Gone}`), `PushMessage { title, body, tag, url }`.
- **저장(`server/store-sqlite/src/push.rs`)**: `push_subscriptions(endpoint TEXT PRIMARY KEY, p256dh TEXT, auth TEXT, label TEXT, created_at INTEGER)`. `SCHEMA_VERSION` 6.
- **발송 어댑터(`server/web-push/`)**: VAPID 키 로드·생성(`~/.agent/vapid.json`, 공개키는 URL-safe base64 비압축 65바이트), `WebPushBuilder`로 암호화 요청을 만들고 `reqwest`로 보낸다. 헤더 `TTL: 3600`, `Urgency: high`. 응답 404·410은 `Gone`.
- **유스케이스(`server/agent/src/push.rs` `PushService`)**: 구독 저장·삭제, `notify(message)`로 모든 구독에 병렬 발송하고 `Gone`이면 삭제.
- **알림 루프 연결**: `CalendarService`에 알림 전용 채널(`subscribe_reminders()`)을 더한다(기존 `notices` 채널의 수신자 수로 판단하는 "놓친 알림" 의미를 바꾸지 않기 위해). 앱 조립부가 이 채널을 받아 `PushService::notify`를 호출한다. 푸시가 한 기기라도 성공하면 그 알림을 전달됨으로 표시해 다음 접속 때 "놓친 알림"으로 다시 뜨지 않게 한다.
- 푸시 내용: 제목 `Peter 일정 알림`, 본문은 웹 카드와 같은 문구(`30분 뒤 치과 정기 검진 · 강남 미소치과`), `tag = reminder id`, `url = /#calendar/week/<date>/<instance_id>`.
- **API** (토큰 필요):

| 메서드 | 경로 | 설명 |
|---|---|---|
| GET | `/api/push/key` | VAPID 공개키 |
| POST | `/api/push/subscriptions` | 구독 저장 `{ endpoint, keys: { p256dh, auth }, label }` |
| POST | `/api/push/unsubscribe` | 구독 삭제 `{ endpoint }` |
| POST | `/api/push/test` | 지정 구독(없으면 전체)에 테스트 알림 |

### 4.5 웹: PWA

- `web/public/manifest.webmanifest`: `name: Peter`, `display: standalone`, `start_url: /`, `scope: /`, 테마·배경색, 아이콘 180·192·512(Tauri 아이콘에서 생성, iOS용은 불투명 배경).
- `web/index.html`: `viewport-fit=cover`, `apple-mobile-web-app-capable`, `apple-mobile-web-app-status-bar-style: default`(밝은 배경에서 상태 표시줄 글자가 보이도록), `apple-mobile-web-app-title`, `apple-touch-icon`, `theme-color`(라이트·다크), manifest 링크.
- `web/public/sw.js`(빌드 없이 그대로 배포):
  - `install`/`activate`: 앱 셸(`/`, `index.html`) 최소 캐시, 즉시 활성화.
  - `fetch`: 탐색 요청만 네트워크 우선 → 실패 시 캐시된 셸. `/api`·`/ws`는 건드리지 않는다.
  - `push`: 페이로드로 **항상** `showNotification`(iOS는 보이지 않는 푸시를 허용하지 않는다).
  - `notificationclick`: 열린 창이 있으면 `focus()` 후 `postMessage({ type: 'open', url })`, 없으면 `clients.openWindow(url)`.
- `web/src/shared/platform/push.ts`: 지원 판별(`serviceWorker`·`PushManager`·standalone 여부), SW 등록, 구독·해제·상태 조회, 테스트 발송. Tauri에서는 쓰지 않는다(WinRT 토스트 사용).
- `ReminderCenter`: SW의 `open` 메시지를 받아 해당 일정으로 이동한다. 푸시를 구독한 기기에서는 웹 `Notification`을 따로 띄우지 않는다(SW 푸시와 중복 방지).
- 캘린더 사이드바 "푸시 알림": iOS Safari 탭에서 열었으면 홈 화면 추가 안내, standalone이면 "알림 켜기"(사용자 탭에서 권한 요청 → 구독), 켜진 상태면 "테스트 알림 보내기"·"알림 끄기". 서비스 워커가 없는 환경(개발 서버)은 기존 브라우저 알림 UI를 쓴다.
- 앱을 열 때마다 기존 구독을 서버에 다시 등록한다(서버 DB 초기화 대비). VAPID 키가 바뀌었으면 "알림 켜기" 때 다시 구독한다.

### 4.6 웹: 모바일 반응형 (`max-width: 899px`)

- 전역: `env(safe-area-inset-*)` 패딩, 입력 글꼴 16px 이상(iOS 확대 방지), 가로 스크롤 없음.
- 키보드: `visualViewport` 높이를 `--app-height`로 앱 높이에 반영하고, 키보드가 열리면 하단 탭 바를 숨긴다(`shared/platform/viewport.ts`).
- 내비게이션: 상단 페이지 내비를 화면 아래 고정 탭 바(채팅·캘린더·게임존·예약)로 바꾸고 홈 인디케이터 영역을 피한다.
- 세션 사이드바: 기본 숨김, 상단 버튼으로 여는 드로어.
- 채팅: 메시지 영역만 스크롤, 입력창은 하단 고정(키보드가 올라와도 보이도록 `visualViewport` 대응).
- 캘린더: 모바일은 기본 보기를 일(목록) 보기로, 일정 상세·편집은 전체 화면 시트.
- 비서 알림 카드: 화면 폭에 맞추고 하단 탭 바 위에 띄운다.
- 디바이스 화면·게임존·예약: 한 열 배치로 깨지지 않게만 한다.

### 4.7 PC 상시 운영

- Tauri 데스크톱 앱(트레이 상주, 자동 시작 켜기 권장)이 내장 서버를 띄운다. Tailscale은 Windows 서비스로 부팅 시 자동 실행되고 `serve` 설정이 유지되므로 별도 조작이 필요 없다.
- PC가 절전에 들어가면 접속·푸시가 멈춘다. 필요하면 Windows 전원 설정에서 절전을 끈다(문서 안내만).

---

## 5. 검증 계획

1. 서버: `cargo test`(guard Tailnet 신원 검사·Host/Origin, 정적 서빙·SPA 폴백·캐시 헤더, 구독 저장 마이그레이션, 푸시 요청 생성·Gone 처리, 알림 루프→푸시 연결), `cargo clippy --workspace --all-targets -- -D warnings`.
2. 웹: `npm test`(푸시 지원 판별, 알림 이동 URL), `npm run lint`, `npm run build`.
3. Tauri: `cargo check`(`tauri/`).
4. Tailscale 실측: `tailscale serve` 뒤에서 Host·신원 헤더 확인(클라이언트가 보낸 `Tailscale-User-Login`은 tailscaled가 실제 신원으로 덮어씀), ts.net 주소로 UI·`/api/token`·WSS 확인.
5. 아이폰 실기기: Safari 접속 → 홈 화면 추가 → 실행 → 채팅·캘린더 동작 → 알림 켜기 → 테스트 알림(잠금화면) → 알림 탭 시 앱이 열리고 해당 일정으로 이동 → 실제 일정 알림 수신 → 앱 종료 후 재실행 시 자동 로그인.

## 6. 리스크

| 리스크 | 대응 |
|---|---|
| iOS 푸시는 홈 화면 앱(iOS 16.4+)에서만, 사용자 탭으로만 권한 요청 가능 | 사이드바 버튼에서만 요청하고, Safari 탭이면 설치 안내를 보여 준다 |
| Apple이 VAPID `sub`를 엄격히 검사(`BadJwtToken`) | 기본값을 `https://<Tailnet 호스트>`로 하고 `AGENT_VAPID_SUBJECT`로 바꿀 수 있게 한다 |
| 서버가 Tailscale보다 먼저 켜져 호스트를 모름 | 60초마다 재감지, `AGENT_PUBLIC_HOST`로 고정 가능 |
| 서버 재시작으로 토큰이 바뀜 | 기존 재발급 흐름(`renew`)이 신원 헤더로 자동 처리 |
| PC 절전·꺼짐 시 알림 없음 | 범위 밖. Google 캘린더 동기화 일정은 Google 앱 알림이 보완 |
