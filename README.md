# Peter

내 PC에서 돌아가는 개인 코딩·업무 비서. Claude CLI와 Gemini CLI(agy)를 조율하고, 프로젝트·스레드·코디네이터로 일을 나눠 맡기며, 데스크톱(Tauri)과 휴대폰(PWA)에서 같은 화면으로 확인하고 지시할 수 있다.

- Rust 서버(`server/`) + React 웹 UI(`web/`) + Tauri 데스크톱 앱(`tauri/`)
- 프로젝트별 코디네이터와 스레드(전용 git 워크트리), 아티팩트 미리보기, A2UI(에이전트가 만드는 양식·카드)
- 내장 브라우저, Android 에뮬레이터 화면·조작, 캘린더(Google 동기화), 예약 실행, Web Push 알림
- 기능 전체 목록은 [`docs/FEATURES.md`](docs/FEATURES.md)

> 개인 프로젝트입니다. Windows PC에서 매일 쓰는 용도로 만들었고 다른 환경에서는 검증이 덜 되어 있습니다.
> 서버는 내 PC의 파일과 셸을 에이전트에 열어 주므로 인터넷에 그대로 노출하지 마세요(아래 보안 참고).

## 준비물

- Rust(stable), Node.js 20+
- 쓰려는 에이전트 CLI: [Claude Code](https://claude.com/claude-code), Gemini CLI(agy), 선택으로 Codex CLI. 각각 미리 로그인해 둡니다.
- (선택) 휴대폰 접속용 Tailscale, Android 에뮬레이터

## 실행

```sh
cp .env.example .env          # 필요한 값만 채운다
npm --prefix web ci
npm --prefix web run build    # 서버가 web/dist 를 서빙한다
cargo run --manifest-path server/Cargo.toml -p app   # http://127.0.0.1:7878
```

웹 UI 개발은 `npm --prefix web run dev`(5173). 데스크톱 앱은 `npm --prefix web run tauri:dev` / `tauri:build`.
Windows에서는 `scripts/peter-launch.ps1`(단일 인스턴스 실행)과 `scripts/peter-supervisor.ps1`(감독·자동 재시작)을 쓸 수 있습니다.

## 설정

환경 변수(또는 `.env`)로 설정합니다. 예시는 [`.env.example`](.env.example), 전체 목록은 `server/app/src/config.rs`의 `Config` 주석에 있습니다.

## 테스트

```sh
cargo test --manifest-path server/Cargo.toml
npm --prefix web test
```

## 보안

- 에이전트는 서버를 띄운 사용자 권한으로 파일을 읽고 쓰고 셸을 실행합니다. 신뢰하는 PC에서만 돌리세요.
- 원격 접속은 `tailscale serve`(tailnet 안에서만)를 전제로 하고, 서버는 Host·Origin 검사와 토큰·Tailscale 신원 확인을 합니다. 포트 포워딩이나 Funnel로 공개 인터넷에 열지 마세요.
- `.env`, 토큰, OAuth 자격 증명은 저장소에 커밋하지 않습니다.

## 라이선스

[MIT](LICENSE)
