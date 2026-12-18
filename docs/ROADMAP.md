# Development Roadmap — kame-shell

## Phase 1: 코어 서버 + 통합 AI (`API/CLI/Local`) + macOS 네이티브 앱 기반 (목표: 1~2주)
- [x] Cargo Workspace 초기화 (`kame-protocol`, `kame-ai`, `kame-core`, `kame-node`, `kame-cli`)
- [x] SQLite 마이그레이션 (`nodes`, `projects`, `ai_profiles`, `sessions`, `file_transfers`, `token_usage`)
- [x] **통합 `AiProvider` 구현**: API(Anthropic/Gemini/OpenAI) + CLI(`claude`/`gemini`) + Local(Ollama/OpenAI-compatible)
- [x] **Main Host 기본 정책**: 프로젝트 미지정 시 Main Host 자동 할당, 파일 API(`tree`/`read`/`write`/`git diff`) + Path Traversal 방어
- [x] **macOS 네이티브 데스크톱 앱 (Tauri 2)**: `ui/` + `src-tauri/` 초기화 (macOS 우선 빌드, Windows/Linux 크로스플랫폼 구조 준수) 및 초기 Constellation Hub + 좌/우 컨텍스트 사이드바 프로토타입 연결
- [x] **완료 기준(DoD)**: `cargo test` 통과, `kame-core`/`kame-cli`에서 AI 호출(실제 `claude`·`agy` CLI 및 API/Ollama 목 서버 테스트) 및 파일/토큰 API 동작 확인, macOS Tauri 2 데스크톱 앱 빌드/실행 확인

## Phase 2-A: 원격 실행 + 페어링 + AI 역할/`SOUL.md`/`MEMORY.md` ✅ (완료)
- [x] **원격 서버 실제 실행**: 원격 채팅·파일 트리/읽기/쓰기·Git Diff·Computer Use 프록시 및 `node.activity` 은하계 통신 모션
- [x] **1클릭 페어링 코드**: `GET /api/v1/pair`, `POST /api/v1/nodes/pair` (`kame://pair?...`) + `kame pair` / `kame ask` CLI
- [x] **AI 역할 · `SOUL.md` · `MEMORY.md`**: `GET/PUT /api/v1/profiles/:id/persona` + 초경량 시스템 프롬프트 자동 주입 + 설정창 편집 탭

## Phase 2-B: Main Host 페일오버 + 쉬운 파일 전송 + Discord/자동화 + 풀페이지 설정창 ✅ (완료)
- [x] **Main Host ↔ Node Heartbeat & Standalone Failover**: Main Host 중단 시 `kame-node` 단독 모드 전환 + 복구 시 로그 자동 재동기화 (`/api/v1/failover/*`)
- [x] **텍스트 기반 파일 전송**: `/send`, `/pull` 슬래시 커맨드(0토큰 즉시 처리) + `kame send`/`pull` CLI + `SHA-256` 무결성 검증 + 우측 파일 패널 전송 버튼
- [x] **Discord 연동 & 자동화 엔진**: 노드별 Webhook/독립 봇 토큰 어댑터 + Cron/일회성(`once`)/Webhook(`POST /hooks/:id`) 스케줄러
- [x] **오르카 스타일 풀페이지 설정창 (`SettingsView`)**: 좌측 검색/카테고리 내비게이션 + 우측 그룹 카드·토글 스위치
- [x] **Computer Use CLI & 초경량 내장 브라우저**: `kame computer`(한글 타이핑 포함) + 순수 Rust CDP `kame-browser` + 우측 `파일 | 브라우저` 패널

## Phase 3: 방사형 허브 UI (`kame-ui`) + 컨텍스트 사이드바 ✅ (완료)
- [x] React + TypeScript + Vite + Tailwind (+ Tauri 2) 클라이언트 구축
- [x] **중앙 Constellation Hub**: Main Host 중심 방사형 노드 그래프, AI별 색상/명칭/방식 배지, 오프라인 서버 실시간 비활성화(Dimmed)
- [x] **노드 줌인(Zoom-in) 전환**: 허브에서 노드 클릭 시 확대되며 작업/채팅 화면으로 자연스럽게 진입
- [x] **좌/우 사이드바**: 좌측(검색·작업·자동화·프로젝트 목록, 봇 리스트 제외) + 우측(**프로젝트 선택 시에만** 열리는 파일 탐색기·Diff·노드 전송 메뉴)
- [x] 토큰/비용 대시보드 및 자동화 관리 화면

## Phase 4: 양방향 음성 시스템 (STT/TTS) + 워커 · 한도 + 멀티 플랫폼 확장 (OS 검증 · 어댑터 남음)
- [x] **음성 파이프라인 (`kame-voice` + `/api/v1/voice/*`)**: STT(로컬 Whisper / 브라우저 / OpenAI / Gemini Audio) + TTS(macOS `say` / 브라우저 / 로컬 Piper / OpenAI TTS / Edge TTS / 사용자 지정 HTTP · 명령)
- [x] Push-to-Talk (`Option+Space`) & Hands-Free VAD 모드 + 끼어들기(Barge-in) + 코드 블록 스킵 필터
- [x] **스트리밍 TTS**: 문장 단위 선행 합성 · 재생 + 말하기 속도 조절 + 550ms VAD
- [x] **Discord 음성 연동**: `.ogg` 음성 메시지 자동 STT + 실시간 음성채팅방 브리지 (`!join` / `!leave`, VAD + Barge-in)
- [x] **실시간 음성 대화 (`/ws/voice/live`)**: Gemini Live · OpenAI Realtime 중계 + 노드 질문 · 워커 실행 도구 호출 + Live Call UI
- [x] **CLI 구독 한도 (`/api/v1/quotas`)**: Claude · Antigravity 직접 조회 + Codex 로그 분석 + `quota_snapshots` 저장 + 상태 표시줄 팝오버
- [x] **워커 오케스트레이션 (`kame worker`, `/api/v1/workers`)**: 백그라운드 병렬 실행 · 취소 + Git 워크트리 격리 + 작업 보드 연동
- [ ] **체크포인트 & 권한 승인 (마이그레이션 `0016`)**: 프로젝트 상태 저장 · 비교 · 복원 + CLI AI의 도구 권한 요청 승인 (`PROTOCOL.md` 1.19)
- [ ] Telegram/Slack 어댑터 확장

### 멀티 OS 통합 검증
- [ ] **macOS**: Main Host + 데스크톱 앱 전체 기능 점검
- [ ] **Linux / NAS (`homeserver`)**: 헤드리스 `kame-core` 상시 실행, 페어링, 원격 채팅 · 파일 전송, 재부팅 후 재연결
- [ ] **Windows (`game-pc`)**: 아래 항목을 실제 기기에서 확인
  - [x] 설치 스크립트 작성 ([`scripts/install-windows.ps1`](../scripts/install-windows.ps1))
  - [ ] 스크립트로 빌드 · 설치 후 Tailscale 주소로 실행, MacBook 허브에 페어링
  - [ ] 원격 채팅(CLI AI) · 파일 전송 · 헤드리스 브라우저
  - [ ] Computer Use 드라이버 (현재 macOS만 지원, Windows/Linux는 `501`)
- [ ] 세 OS 간 장애 조치: Main Host 중단 → 단독 모드 → 복구 후 재동기화

## 리스크 및 절단선
- **PTY 제외(초기)**: Windows ConPTY 호환성 이슈를 피하기 위해 CLI AI 실행은 비대화형 JSON 스트리밍 파이프로 우선 통일.
- **단계적 검증**: Phase 1~2(통합 AI, 페일오버, 파일 전송)를 먼저 실사용으로 안정화한 뒤 Phase 3(Constellation UI)과 Phase 4(음성)를 순차적으로 쌓아 올림.
