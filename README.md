# kame-shell 🐢💻

macOS · Windows · Linux를 모두 지원하는 **Main Host 중심 멀티서버 AI 오케스트레이션 플랫폼**.

## 핵심 특징
- **통합 AI 런타임 (`API` · `CLI` · `Local`)**: Anthropic/Gemini/OpenAI API, `claude`/`gemini`/`codex` CLI, Ollama/llama.cpp/MLX 로컬 모델을 단일 인터페이스로 통합 실행
- **Main Host & 자동 단독 작동(Failover)**: 사용자가 지정한 Main Host로 어디서든 모든 서버를 관리하되, Main Host가 꺼지면 각 서버가 자동으로 개인 단독(Standalone) 모드로 전환 후 복구 시 자동 재동기화
- **방사형 허브 UI + 컨텍스트 사이드바**: AI별 색상·명칭이 표시되는 Constellation Hub에서 노드 클릭 시 부드럽게 줌인 진입, 오프라인 서버는 실시간 비활성화. 프로젝트 선택 시에만 우측 파일 관리 패널 표시
- **텍스트로 쉬운 파일 공유/전송**: `/send @서버 ./파일` 또는 자연어 지시로 멀티서버 간 파일 즉시 전송
- **양방향 음성 시스템 (STT + TTS)**: 말로 설명하고 AI가 음성으로 대답하는 Push-to-Talk / Hands-Free 음성 대화 지원 (로컬 오프라인 모드 호환)
- **프로젝트 & 자동화 & 비용 모니터링**: 기본 프로젝트는 Main Host에서 실행, Discord 메신저 연동, Cron/Webhook 자동화, 모델별 토큰·비용 집계

## 개발 문서 인덱스
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Main Host/Standalone 아키텍처, 통합 AI(`API/CLI/Local`), Cargo 워크스페이스
- [docs/UI_UX.md](docs/UI_UX.md) — 방사형 허브(Constellation) UI, 노드 줌인 전환, 좌/우 컨텍스트 사이드바 설계
- [docs/VOICE_AND_TRANSFER.md](docs/VOICE_AND_TRANSFER.md) — 텍스트·자연어 기반 파일 전송 및 양방향 음성(STT/TTS) 파이프라인
- [docs/DATA_MODEL.md](docs/DATA_MODEL.md) — SQLite 스키마 (`nodes`, `projects`, `ai_profiles`, `file_transfers`, `voice_settings`, `token_usage`)
- [docs/PROTOCOL.md](docs/PROTOCOL.md) — REST/WebSocket API, Heartbeat/Failover, 음성 WS, 슬래시 커맨드, `AiProvider` 규격
- [docs/ROADMAP.md](docs/ROADMAP.md) — Phase 1~4 단계별 구현 로드맵 및 완료 기준(DoD)
- [docs/MOBILE_SETUP.md](docs/MOBILE_SETUP.md) — 모바일 앱 빌드·설치, 멀티 서버 페일오버, Firebase(FCM) 푸시 알림 설정 가이드

## 설치 (릴리스)

[Releases](https://github.com/turtle5996/kame-shell/releases/latest)에서 받습니다.

- **Windows 앱**: `kame-shell-windows-x64-setup.exe`
- **macOS 앱** (Apple Silicon): `kame-shell-macos-aarch64.app.tar.gz`를 풀어 `kame-shell.app`을 응용 프로그램 폴더로 옮깁니다. 서명되지 않은 앱이라 처음 한 번은 `xattr -cr /Applications/kame-shell.app` 후 실행합니다.
- **서버만** (화면 없는 기기): 아래 한 줄이면 최신 릴리스를 받아 체크섬을 확인하고, 로그인/부팅 때 자동 실행되게 등록한 뒤 페어링 코드를 출력합니다. Tailscale이 있으면 그 주소로 엽니다.

```sh
# Linux (x86_64, arm64) · macOS
curl -fsSL https://raw.githubusercontent.com/turtle5996/kame-shell/main/scripts/install.sh | sh
```

```powershell
# Windows
irm https://raw.githubusercontent.com/turtle5996/kame-shell/main/scripts/install.ps1 | iex
```

출력된 `kame://pair?...` 코드를 앱의 **설정 → 서버 → 서버 추가**에 붙여 넣으면 연결됩니다. 앱은 설정의 **업데이트**에서 새 버전을 받아 다시 시작합니다.

릴리스에서 받은 `kame-core`는 앱의 **업데이트** 버튼으로 최신 릴리스를 받아 스스로 교체하고 다시 시작합니다(체크섬 확인 포함). 소스에서 빌드한 서버는 `git pull` 후 다시 빌드하며, `KAME_UPDATE_CMD`를 지정하면 그 명령을 대신 실행합니다.

음악 재생과 음성 변환에 쓰는 `yt-dlp`와 `ffmpeg`는 따로 설치할 필요가 없습니다. 앱과 서버가 시작할 때 데이터 폴더의 `tools`에 받고(체크섬 확인 포함), `yt-dlp`는 하루에 한 번 최신 버전으로 바꿉니다. `ffmpeg`는 기기에 이미 있으면 그것을 씁니다.

## 실행 방법 (소스)

필요: Rust(stable), Node.js 20+, 그리고 OS별 [Tauri 2 준비물](https://v2.tauri.app/start/prerequisites/).

```sh
# 데스크톱 앱 (kame-core가 실행 중이 아니면 앱이 내장 코어를 직접 시작)
cd ui
npm install
npm run app:dev      # 개발 모드
npm run app:build    # 배포용 빌드 → ui/src-tauri/target/release/bundle/

# 서버만 실행 / 터미널에서 제어 (저장소 루트에서)
cargo run --release -p kame-core
cargo run --release -p kame-cli -- nodes
cargo run --release -p kame-cli -- projects add .
cargo run --release -p kame-cli -- chat --project kame-shell "안녕"
cargo run --release -p kame-cli -- usage --group-by backend

# 다른 서버 연결: 상대 서버에서 코드를 출력해 앱에 붙여 넣은 뒤, 그 서버의 AI에게 질문
cargo run --release -p kame-cli -- pair
cargo run --release -p kame-cli -- ask myserver "안녕"

# 설치된 Chrome/Chromium/Brave/Edge를 헤드리스로 띄워 웹앱 테스트 (5분간 쓰지 않으면 자동 종료)
cargo run --release -p kame-cli -- browser open localhost:3000
cargo run --release -p kame-cli -- browser screenshot   # PNG 경로 출력
```

데이터(`kame.db`, API 토큰 `token`, 프로필)는 OS별 사용자 데이터 폴더의 `kame-shell/`에 저장됩니다(macOS: `~/Library/Application Support/kame-shell`).

다른 기기를 Main Host로 지정하면 데스크톱 앱은 그 서버에 직접 연결하고, 이 기기의 `kame-core`도 계속 실행합니다. Main Host가 약 15초 동안 응답하지 않으면 이 기기의 서버로 자동 전환하며(단독 모드), 복구되면 상태 표시줄의 **재연결**로 돌아갑니다.

| 설정 | 용도 |
|---|---|
| `<데이터 폴더>/kame.env` | `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENAI_API_KEY`, `OPENAI_COMPATIBLE_API_KEY`(`base_url`을 지정한 OpenAI 호환 서버용). 같은 이름의 환경 변수가 우선하며, 변경 후 재시작이 필요합니다. |
| `KAME_DATA_DIR` | 데이터 폴더 변경 |
| `KAME_BIND` | `kame-core` 수신 주소 (기본 `127.0.0.1:7878`) |
| `KAME_SERVER`, `KAME_TOKEN` | CLI·데스크톱 앱이 접속할 다른 기기의 Main Host와 토큰. CLI는 `KAME_URL`을 우선합니다. |
| `KAME_BROWSER_PATH` | `kame browser`가 사용할 브라우저 실행 파일. Linux에서 root로 실행한다면 `exec chromium --no-sandbox "$@"` 같은 스크립트를 지정해야 합니다. |
| `KAME_PERMISSION_MODE` | CLI AI의 도구 권한. `safe`(기본): 미리 허용한 도구만 사용. `auto_approve`: `claude`·`agy`에 `--dangerously-skip-permissions`를 전달해 **모든 도구를 확인 없이 실행**(Discord 등에서 온 요청 포함). AI가 실행되는 서버에 설정하며 `kame.env`에도 쓸 수 있습니다. 프로필별 설정(`permission_mode`)이 우선합니다. `claude`는 root로 실행 중이면 이 모드를 거부합니다. |
| `KAME_UPDATE_CMD` | 업데이트 버튼이 실행할 명령. 없으면 소스 빌드는 `git pull` + `cargo build`, 릴리스 설치본은 최신 릴리스로 교체 |
| `KAME_UPDATE_REPO` | 릴리스를 받을 GitHub 저장소 (기본 `turtle5996/kame-shell`) |
| `KAME_PRICING` | 모델 단가표 (`crates/kame-ai/pricing.toml` 형식) |
