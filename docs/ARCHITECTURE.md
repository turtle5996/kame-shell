# Architecture — kame-shell

## 1. 시스템 구성도 (Main Host 중심 하이브리드 구조)

`kame-shell`은 사용자가 지정한 **Main Host(`kame-core`)**를 중심으로 여러 서버/PC(`kame-node`)와 다양한 AI(`API` · `CLI` · `Local`)를 하나로 통합 관리하는 플랫폼입니다. Main Host가 종료되거나 연결이 끊기면, 각 노드는 내장 경량 코어를 통해 **단독(Standalone) 모드**로 자동 전환되어 작업을 이어갑니다.

```text
┌─────────────────────────────────────────────────────────────────────────┐
│                             Clients                                     │
│  [kame-ui (Web / Tauri Desktop)]  [kame-cli]  [Voice I/O (STT / TTS)]   │
│  [Discord Bot (기본)]  [Telegram / Slack (확장)]                         │
└───────────────────────────────┬─────────────────────────────────────────┘
                                │ REST + WebSocket (Tailscale / Tunnel / Relay)
                                ▼
┌─────────────────────────────────────────────────────────────────────────┐
│                Main Host — kame-core (사용자 지정 중앙 허브)              │
│  - HTTP/WS Gateway (axum)          - AI Profile & Memory Manager        │
│  - Orchestrator & Task Queue       - File Transfer Broker               │
│  - Voice Pipeline (STT/TTS)        - Automation Scheduler (Cron/Event)  │
│  - Messenger Bridge (Discord 등)   - Token Usage & Cost Tracker         │
│  - SQLite (sqlx, WAL mode)         - 기본 프로젝트 실행 노드 (Default)   │
└───────────────────────────────┬─────────────────────────────────────────┘
                                │ WebSocket (JSON-RPC / Stream / Heartbeat)
                ┌───────────────┼───────────────┐
                ▼               ▼               ▼
      ┌──────────────┐ ┌──────────────┐ ┌──────────────┐
      │  kame-node   │ │  kame-node   │ │  kame-node   │
      │   (macOS)    │ │ (Linux GPU)  │ │  (Windows)   │
      │ - Local Core │ │ - Local Core │ │ - Local Core │  ← Main Host 끊김 시
      │   (Failover) │ │   (Failover) │ │   (Failover) │    단독(Standalone) 승격
      │ - Git / File │ │ - Git / File │ │ - Git / File │
      │ - AI Runner  │ │ - AI Runner  │ │ - AI Runner  │
      │ (API/CLI/Loc)│ │ (API/CLI/Loc)│ │ (API/CLI/Loc)│
      └──────────────┘ └──────────────┘ └──────────────┘
```

## 2. 핵심 설계 원칙

### 2.1 Main Host & 자동 단독 작동 (Failover / Standalone)
1. **Main Host 지정**: 사용자가 보유한 기기 중 하나(예: 집 Mac Studio, 홈서버 `homeserver`, 또는 상시 Cloud VPS)를 **Main Host**로 지정합니다.
2. **어디서든 단일 접속**: 외부(모바일, 노트북, 웹)에서는 Main Host 주소 하나에만 연결하면 모든 하위 서버와 AI를 통합 제어할 수 있습니다. (Tailscale / Cloudflare Tunnel / 자체 Relay 지원)
3. **프로젝트 실행 노드와 기본 에이전트**: 프로젝트를 만들 때 실행할 노드와 연결할 AI 프로필(`default_ai_profile_id`)을 함께 선택합니다. 프로젝트를 생성하거나 실행할 때 별도 노드를 지정하지 않으면 **기본적으로 Main Host 컴퓨터**에서 실행됩니다.
4. **Main Host 중단 시 개인(Standalone) 모드 전환**:
   - 각 `kame-node`는 경량 로컬 SQLite와 로컬 AI 실행기를 내장합니다.
   - Main Host와의 WebSocket Heartbeat가 일정 시간(기본 10초) 응답하지 않으면 해당 노드는 자동으로 **Standalone 모드**로 전환됩니다.
   - Standalone 모드에서도 해당 기기의 로컬 프로젝트·파일·AI(API/CLI/Local)를 그대로 사용할 수 있습니다.
   - Main Host가 복구되면 연결을 재수립하고, 오프라인 동안 발생한 대화/작업 로그를 Main Host로 자동 재동기화(Re-sync)합니다.

### 2.2 통합 AI 실행 계층 (`API` · `CLI` · `Local`) 및 모델 즉시 전환
모든 AI 백엔드는 단일 `AiProvider` 트레이트로 추상화됩니다. 각 AI 프로필은 고유 **색상(Color)**과 **별칭(Alias)**을 가지며 허브 UI에서 직관적으로 구분됩니다.

| 방식 | 대상 예시 | 특징 및 용도 |
|---|---|---|
| **API** | Anthropic, Google Gemini, OpenAI, 호환 REST API | 직접 HTTP/SSE 스트리밍, Prompt Caching 지원, 정확한 토큰·비용 집계 |
| **CLI** | `claude`, `gemini`, `codex` CLI (`stream-json`) | 기존 구독·로컬 도구 체인 그대로 활용, 크로스플랫폼 파이프 실행 |
| **Local** | Ollama, llama.cpp, vLLM, MLX | 오프라인·민감 데이터 처리, 비용 0원, 경량 작업 및 폴백 엔진 |

- **원클릭 / 슬래시 모델 전환**: 세션 도중에도 UI 드롭다운 1클릭 또는 `/model <provider>:<model>` 명령으로 `API ↔ CLI ↔ Local` 및 모델 등급(Fast / Balanced / Heavy)을 대화 맥락을 유지한 채 즉시 변경할 수 있습니다.

### 2.3 서버별 하위 에이전트(Subagent) 오케스트레이션
각 서버의 AI는 단일 대화에 머무르지 않고 **하위 에이전트(워커)**를 자유롭게 생성·지휘할 수 있습니다.
- **병렬 위임 & 컨텍스트 격리**: 탐색·코드 작성·테스트 등 세부 작업을 하위 에이전트에 병렬로 맡기고, 하위 에이전트는 독립된 짧은 컨텍스트에서 작업한 뒤 **핵심 결과 요약만 부모 AI에게 반환**합니다.
- **크로스 노드 위임**: Main Host의 AI가 Linux GPU 서버의 Local AI나 Windows PC의 CLI AI에게 하위 작업을 위임하고 결과를 취합할 수 있습니다.
- **모델 차등 배정**: 부모 AI는 고성능 모델을 쓰더라도, 단순 파일 탐색·요약 하위 에이전트는 경량 모델이나 Local LLM(0원)으로 자동 배정할 수 있습니다.

### 2.4 토큰 절약 엔진 (Token Optimization)
1. **Prompt Caching 적극 활용**: 시스템 프롬프트, `SOUL.md`, 고정 프로젝트 컨텍스트에 prefix/cache_control을 적용해 반복 입력 토큰 비용 최대 70~90% 절감.
2. **하위 에이전트 컨텍스트 격리**: 긴 탐색 로그나 실패 시도를 부모 대화창에 쌓지 않고 요약 결과만 반환해 입력 토큰 폭증 차단.
3. **자동 컨텍스트 압축(Compaction)**: 대화가 길어지면 오래된 턴을 Local LLM 또는 경량 모델로 핵심 요약본으로 압축하고, `MEMORY.md` 1줄 인덱스 + 필요 시 부분 읽기(Line-range read) 적용.
4. **도구 출력 트리밍 & 중복 읽기 방지**: 긴 빌드/테스트 로그는 에러 핵심 라인 + 앞/뒤 일부만 전달하고, 파일 해시 캐시로 수정되지 않은 파일의 중복 전문 읽기를 방지.
5. **계층형 모델 라우팅(Tiered Routing)**: 단순 요약·분류·검색 → Local/경량 모델, 핵심 구현·디버깅 → 주력 모델로 자동/수동 분기.

### 2.5 Computer Use (GUI 노드 전용 · 옵트인)
AI와 클라이언트가 노드의 데스크톱을 보고 조작하는 기능입니다. 스크린샷, 창 목록, 클릭, 텍스트 입력, 단축키를 지원합니다.
- **GUI 감지(`has_gui`)**: `kame-core`가 시작될 때마다 로컬 노드의 데스크톱 세션 유무를 다시 감지합니다. macOS는 콘솔에 로그인한 사용자, Windows는 대화형 세션(`SESSIONNAME`), Linux는 `DISPLAY`/`WAYLAND_DISPLAY`를 기준으로 하며, 헤드리스 서버는 `false`입니다.
- **옵트인(`computer_use_enabled`)**: 기본값은 꺼짐이며 사용자가 노드별로 직접 켜야 합니다. 헤드리스 노드에서는 켤 수 없고, 데스크톱 세션 없이 재시작되면 자동으로 꺼집니다.
- **이중 검사**: REST 계층과 `kame-node`의 실행 함수가 모두 두 조건을 확인한 뒤에만 `ComputerUseDriver`를 호출합니다.
- **플랫폼 드라이버**: macOS는 `osascript`/`screencapture`로 동작하며 손쉬운 사용 · 자동화 · 화면 기록 권한이 필요합니다. Windows/Linux 드라이버는 아직 없어 미지원 오류(`501`)를 반환합니다.
- 현재는 로컬 노드에서만 실행되며, 원격 노드 실행은 Phase 2의 `/ws/node`에서 지원할 예정입니다.

### 2.6 컴포넌트 책임 분리
- **`kame-core` (Main Host 중앙 서버)**: 전체 노드 상태 집계, 실시간 허브 브로드캐스트, 프로젝트·메모리 단일 진실 공급원, 파일 전송 브로커, 음성(STT/TTS) 파이프라인, Discord 메신저 브리지, 자동화 스케줄러, 토큰·비용 집계.
- **`kame-node` (기기별 에이전트)**: 아웃바운드 WebSocket으로 Main Host에 연결. 파일 트리/읽기/쓰기/전송, Git/Worktree 관리, `API/CLI/Local` AI 실행기, Computer Use 드라이버, Main Host 단절 시 Standalone 경량 코어 활성화.
- **`kame-ui` (웹 / Tauri 데스크톱 클라이언트)**: 방사형 허브(Constellation) + 컨텍스트 사이드바 기반 UI. 상세 규격은 [docs/UI_UX.md](UI_UX.md) 참조.
- **`kame-cli` (터미널 클라이언트)**: 터미널에서 노드 상태 확인, 채팅, 파일 전송(`/send`), 자동화 제어.

## 3. Cargo Workspace 구조 (예정)

```text
kame-shell/
├── Cargo.toml                  # Rust workspace root
├── crates/
│   ├── kame-protocol/          # 공용 DTO, WS 메시지, Heartbeat/Failover, 파일 전송, 음성 이벤트
│   ├── kame-ai/                # 통합 AiProvider 트레이트 (API / CLI / Local 어댑터)
│   ├── kame-core/              # axum 서버, SQLite, 오케스트레이터, 파일 브로커, 음성 파이프라인, Discord
│   ├── kame-node/              # 크로스 플랫폼 노드 에이전트 (FS, Git, AI Runner, Standalone 폴백)
│   └── kame-cli/               # 터미널 제어용 CLI (`kame ...`)
├── ui/                         # React + TypeScript + Vite + Tailwind (+ Tauri 2)
└── docs/                       # 설계 및 개발 문서
```

## 4. 크로스 플랫폼 및 보안 전략
- **경로 처리**: `camino` (`Utf8PathBuf`) 기반으로 macOS/Windows/Linux 경로를 정규화하고, 등록된 프로젝트 루트 밖으로 벗어나는 Path Traversal을 차단합니다.
- **프로세스 실행**: OS별 PTY 편차를 줄이기 위해 CLI AI 실행은 비대화형 `stdin/stdout/stderr` 파이프 + JSON 스트리밍을 기본으로 채택합니다.
- **인증 및 네트워크**: 기본 네트워크는 Tailscale 사설망을 권장하며, Core ↔ Node / Client 간 모든 HTTP/WS 요청은 `Bearer <token>` 인증을 필수로 요구합니다.
