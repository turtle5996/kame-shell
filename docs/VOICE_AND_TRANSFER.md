# Voice System & File Sharing — kame-shell

본 문서는 `kame-shell`의 핵심 편의 기능인 **텍스트 기반 멀티노드 파일 공유/전송**과 **양방향 음성 대화 시스템(STT + TTS)**의 설계 규격을 정의합니다.

---

## 1. 쉬운 파일 공유 및 노드 간 전송 (File Sharing & Transfer)

여러 서버(Main Host, GPU 서버, 노트북, 윈도우 PC 등)를 오가며 작업할 때 별도의 `scp`/`rsync` 명령을 외우지 않고 **채팅 텍스트·슬래시 커맨드·UI**로 즉시 파일을 주고받습니다.

### 1.1 사용 방식 (3가지 진입점)
1. **채팅 슬래시 커맨드 (가장 빠름)**
   - `/send @linux-gpu ./dataset.csv` — 현재 프로젝트(기본 Main Host)의 파일을 지정 노드로 전송
   - `/send @win-pc ./build/app.exe /to C:/workspace/test/` — 대상 경로 직접 지정
   - `/pull @linux-gpu ~/outputs/result.png` — 원격 노드의 파일을 현재 작업 노드로 가져오기
   - `/share ./report.md` — 일회성 다운로드 링크 또는 연결된 Discord 채널로 공유
2. **자연어 지시 (AI Tool Calling 연동)**
   - 사용자가 채팅이나 음성으로 *"방금 만든 `config.toml` 리눅스 서버로 보내줘"*라고 말하면, AI가 내장 도구 `transfer_file(source_node, target_node, source_path, target_path)`를 호출해 자동 전송 후 결과를 보고합니다.
3. **우측 파일 패널 (프로젝트 선택 시)**
   - 파일 트리에서 우클릭 → **"다른 노드로 전송..."** 선택 또는 허브의 대상 노드로 드래그 앤 드롭.

### 1.2 전송 아키텍처
- **경로 우선순위**:
  1. **직접 전송 (Direct over Tailscale)**: 두 노드가 동일 사설망(Tailscale/LAN)에 있으면 Main Host를 거치지 않고 노드 간 직접 스트리밍.
  2. **Main Host 릴레이 (Core Relay)**: 직접 연결이 불가능한 NAT 환경에서는 Main Host가 청크 단위로 중계.
- **신뢰성**:
  - 대용량 파일은 청크(예: 1MB) 단위 스트리밍 전송 및 진행률(`transfer.progress`) 실시간 UI 표시.
  - 전송 완료 후 `SHA-256` 해시로 무결성 검증.
  - 등록된 프로젝트 루트 또는 지정된 `inbox/` 폴더 외 임의 시스템 경로 덮어쓰기 차단.

---

## 2. 양방향 음성 시스템 (STT + TTS)

사용자가 말로 작업을 설명하고, AI도 음성으로 대답할 수 있는 양방향 음성 파이프라인을 제공합니다. API, CLI, Local AI 어느 백엔드를 쓰든 동일하게 음성 입출력을 사용할 수 있습니다.

### 2.1 음성 파이프라인 흐름
```text
[사용자 마이크 입력]
        │  (VAD 자동 감지 또는 Push-to-Talk)
        ▼
[STT 엔진 (Speech-to-Text)]  ── Local (Whisper.cpp / MLX-Whisper) 또는 Cloud API
        │  변환된 텍스트 (+ 채팅창에 실시간 표시)
        ▼
[AI Provider (API / CLI / Local)]
        │  스트리밍 텍스트 응답 (문장 단위 청킹)
        ▼
[TTS 엔진 (Text-to-Speech)]  ── Local (Kokoro / Piper / macOS say) 또는 Cloud API
        │  오디오 스트림 재생 (사용자 발화 감지 시 즉시 중단 / Barge-in)
        ▼
[사용자 스피커 출력]
```

### 2.2 지원 백엔드 (로컬 · 클라우드 하이브리드)
| 구분 | Local 옵션 (오프라인/무료) | Cloud API 옵션 (고품질) |
|---|---|---|
| **STT (음성 → 텍스트)** | `whisper.cpp`, `mlx-whisper` (Apple Silicon 최적화) | OpenAI Whisper/Transcribe API, Google Gemini Audio |
| **TTS (텍스트 → 음성)** | `Kokoro-ONNX`, `Piper TTS`, macOS `say` / OS 네이티브 | OpenAI TTS, ElevenLabs, Google Cloud TTS |

- **Standalone(단독) 모드 호환**: Main Host나 인터넷이 끊겨도 `Local STT + Local LLM + Local TTS` 조합으로 완전 오프라인 음성 대화가 가능합니다.

### 2.3 UX 인터랙션 모드
1. **Push-to-Talk (기본)**: 단축키(예: `Option + Space`) 또는 입력창 마이크 버튼을 누르고 말한 뒤 떼면 전송.
2. **Hands-Free 음성 대화 모드**: VAD(Voice Activity Detection)로 말 시작/끝을 자동 감지해 연속 대화. AI가 말하는 도중 사용자가 말을 시작하면 즉시 재생을 멈추는 **끼어들기(Barge-in)** 지원.
3. **하이브리드 응답**: 코드 블록이나 긴 로그는 화면 텍스트로만 출력하고, 요약/설명 문장만 음성으로 읽어주는 **코드 스킵(Code-skip) 필터** 적용.

### 2.4 Discord 음성 지시 연동 (Voice Message + 실시간 음성 채널)
동일한 STT/TTS 파이프라인에 Discord 입력/출력 어댑터를 연결해 외부에서도 말로 서버를 제어할 수 있습니다.
1. **Discord 음성 메시지(Voice Message) — 1단계 (경량/즉시 적용)**
   - 모바일·PC Discord 채팅창에서 녹음해 보낸 `.ogg` 음성 메시지를 봇이 자동 다운로드 → STT 변환 → 해당 채널에 바인딩된 서버/AI로 작업 전달 → 텍스트(및 선택적 음성 첨부)로 응답.
2. **Discord 실시간 음성 채널 통화 — 2단계 (`songbird` 연동)**
   - 봇이 지정된 Discord 음성 채널에 참가(`/join`)해 사용자 Opus 오디오 스트림을 수신.
   - VAD로 발화 종료를 감지하면 STT → 지정 서버/AI 실행 → TTS 오디오를 음성 채널로 직접 재생.

---

## 3. 노드별 Discord 봇 & 채널 손쉬운 연동

각 서버(노드)를 Discord 채널에 개별 봇처럼 배치해 관리할 수 있도록 **2가지 모드**를 모두 지원합니다.

| 방식 | 설정 난이도 | 동작 및 장점 |
|---|---|---|
| **A. 원클릭 Webhook/채널 바인딩 (기본)** | 봇 토큰 **1개**만 필요 | 메인 봇 1개만 서버에 초대하면 각 노드별 이름·색상 아바타로 채널별 자동 매핑 (`#mac-studio`, `#linux-gpu`) |
| **B. 노드별 독립 봇 토큰 (고급/권장)** | 노드당 봇 토큰 1개 입력 | 각 노드가 Discord 멤버 목록에 **실제 온라인/오프라인/Standalone 상태**로 표시됨. **Main Host가 꺼져도 해당 노드가 직접 Discord에서 응답 가능** |

- **간편 등록 플로우**: UI 또는 CLI에서 `kame node bind-discord <node-id> --channel <id> [--token <bot-token>]` 한 줄(또는 UI 설정 폼)로 즉시 연결.
