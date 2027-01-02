# Protocol & Interfaces — kame-shell

구현(`crates/kame-core/src/routes.rs`와 하위 모듈, 마이그레이션 `0001`~`0015`) 기준 문서입니다. 마이그레이션 `0016`의 체크포인트 · 권한 요청은 계약만 확정되었으며 **0016 예정**으로 표시합니다.

## 1. Client ↔ Core REST API (v1)

| 영역 | 엔드포인트 | 설명 |
|---|---|---|
| **Nodes** | `GET /api/v1/nodes` | 연결된 노드 목록, 상태(`hub`/`connected`/`standalone`/`offline`), 색상/명칭 |
| **Main Host** | `POST /api/v1/nodes/:id/set-main` | 특정 노드를 Main Host로 지정 |
| **Nodes** | `POST /api/v1/nodes`, `PATCH/DELETE /api/v1/nodes/:id` | 노드 등록/수정/삭제 (아래 1.3 참조) |
| **Nodes** | `POST /api/v1/nodes/:id/ping`, `POST /api/v1/nodes/:id/sync` | 노드 `address`로 연결 테스트 및 AI 프로필 동기화 (아래 1.3 참조) |
| **Health** | `GET /api/v1/health` | `{"service": "kame-core", "version"}`. 인증 불필요 |
| **Nodes** | `GET /api/v1/node` | 이 `kame-core`가 실행 중인 노드 자신 |
| **Pairing** | `GET /api/v1/pair`, `POST /api/v1/nodes/pair` | 이 서버의 페어링 코드 조회, 코드로 다른 서버 등록 (아래 1.7 참조) |
| **Mesh** | `POST /api/v1/nodes/mesh-broadcast`, `POST /api/v1/nodes/mesh-sync` | 모든 서버가 서로를 알도록 서버 목록 공유 (아래 1.7 참조) |
| **Discovery** | `POST /api/v1/nodes/:id/discover`, `POST /api/v1/discover` | 설치 · 설정된 AI를 찾아 프로필로 연결 (아래 1.4 참조). 노드 없는 경로는 요청을 받은 서버 자신 |
| **Nodes** | `POST /api/v1/nodes/:id/heartbeat` | 생존 신호. 20초간 없으면 `address`로 다시 확인하고, 응답이 없으면 `offline`으로 전환 후 `node.status` 발행 |
| **Computer Use** | `PATCH /api/v1/nodes/:id/computer-use` | `{"computer_use_enabled": true}`로 켜고 끄기. 변경된 노드를 반환하고 `node.status` 발행. `has_gui`가 `false`면 `400` |
| **Computer Use** | `POST /api/v1/nodes/:id/computer-use` | 동작 1개 실행 (아래 1.1 참조) |
| **Computer Use** | `POST /api/v1/nodes/:id/computer/control` | 이 서버가 그 노드에서 실행 중인 직접 실행(Gemini Flash) 작업에 개입. `{"action": "abort" \| "approve" \| "reject"}` 또는 `{"action": "steer", "instruction": "..."}`. 성공하면 `204`, 진행 중인 작업(또는 대기 중인 확인)이 없으면 `409` |
| **Browser** | `GET /api/v1/browser/state`, `GET .../console`, `POST .../open` · `screenshot` · `click` · `click-at` · `scroll` · `key` · `type` · `eval` · `close` | 웹앱 테스트용 헤드리스 브라우저 (아래 1.8 참조) |
| **Primary AI (Sun)** | `PATCH /api/v1/nodes/:id/primary-ai` | `{"ai_profile_id": "gemini"}`로 노드의 메인 AI 지정. 변경된 노드를 반환하고 `node.status` 발행. 없는 노드/프로필이면 `404` |
| **Projects** | `GET/POST /api/v1/projects`, `DELETE /api/v1/projects/:id` | 프로젝트 등록/조회/삭제 (`node_id` 미지정 시 Main Host 기본 할당, `default_ai_profile_id`로 기본 AI 연결. 없는 프로필이면 `404`). `create_dir` · `init_git`으로 폴더 생성과 `git init`까지 수행 (아래 1.15 참조) |
| **Projects** | `GET /api/v1/browse`, `GET /api/v1/discover-projects`, `GET /api/v1/nodes/:id/browse` · `discover-projects` | 폴더 탐색과 프로젝트 자동 검색 (아래 1.15 참조) |
| **Projects** | `POST /api/v1/projects/:id/copy` | `{"node_id", "parent"?}`. Git 저장소(커밋된 브랜치·태그, 최대 512MB)를 다른 서버로 복사해 프로젝트로 등록. 이미 있으면 그대로 반환 |
| **Worktrees** | `GET /api/v1/projects/:id/worktrees` | Git 워크트리 목록. 생성은 워커의 `worktree_name`으로 수행 (아래 1.14 참조) |
| **Checkpoints** | `GET/POST /api/v1/projects/:id/checkpoints`, `GET .../:cp_id/diff`, `POST .../:cp_id/restore` | 프로젝트 상태 저장 · 비교 · 복원. **0016 예정** (아래 1.19 참조) |
| **Files** | `GET /api/v1/nodes/:id/files/tree?path=...` | 디렉터리 트리 조회 (프로젝트 선택 시 우측 패널) |
| **Files** | `GET/PUT /api/v1/nodes/:id/files/content?path=...` | 파일 읽기/저장 |
| **Files** | `GET /api/v1/nodes/:id/git/diff?path=...` | 워크트리 Git Diff 조회 |
| **Transfer** | `GET/POST /api/v1/transfers`, `POST /api/v1/transfers/receive`, `GET /api/v1/transfers/content` | 노드 간 파일 전송과 최근 이력, 서버 간 내부 전송 (아래 1.9 참조) |
| **AI Profiles** | `GET/POST /api/v1/profiles`, `PATCH /api/v1/profiles/:id` | AI 프로필 조회/생성/수정 (`api`/`cli`/`local`, 색상, 이름, 음성, `base_url`) |
| **AI Profiles** | `GET/PUT /api/v1/profiles/:id/persona` | 역할, `SOUL.md`, `MEMORY.md`, `permission_mode`(`safe` \| `auto_approve`, 빈 문자열이면 `KAME_PERMISSION_MODE`를 따름). 파일당 최대 128KB |
| **Shared Memory** | `GET/PUT /api/v1/shared-memory`, `POST .../sync` | 모든 서버의 모든 AI에게 전달되는 공통 메모리 `{"content"}` (최대 8KB, 초과 시 `413`). 응답은 `content`, `updated_at`, `max_bytes`, 서버별 반영 결과 `servers: [{"name", "error"}]`. `sync`는 서버 간 내부용이며 `updated_at`이 최신인 쪽이 이깁니다. 저장 즉시 전파하고, 꺼져 있던 서버는 60초 주기로 따라잡습니다 |
| **Sessions** | `GET/POST /api/v1/sessions` | 세션 조회(`project_id`, `ai_profile_id`로 필터) 및 생성 |
| **Sessions** | `GET/POST /api/v1/sessions/:id/messages` | 최근 메시지 500개 조회, 메시지 전송 `{"content", "attachments"?}`. 답변이 끝나면 `{"user_message", "assistant_message", "usage"}`를 반환하고 진행 중 내용은 `message.delta`로 발행. 이미 답변 중이면 `409`, 중단되면 `499` |
| **Sessions** | `POST /api/v1/sessions/:id/cancel` | 진행 중인 답변 중단. `{"canceled"}`는 중단한 답변이 있었는지 여부 |
| **Sessions** | `POST /api/v1/sessions/:id/compact` | 최근 4개를 제외한 메시지를 발췌 요약 1개로 교체(AI 호출 없음). `{"compacted", "message"?, "removed_messages", "summary"?}`. 메시지가 6개 미만이면 `compacted: false` |
| **Sessions** | `PATCH /api/v1/sessions/:id/model` | 대화 기록을 유지한 채 AI 프로필(`ai_profile_id`) 및/또는 모델(`model`, 빈 문자열이면 프로필 기본값) · 추론 강도(`effort`: `low`/`medium`/`high`/`max`, 빈 문자열이면 CLI 기본값, 그 외 `400`) 전환. AI 프로필을 바꾸면 함께 지정하지 않은 `model`·`effort`는 초기화. `effort`는 `claude-cli`·`agy-cli`에만 적용 |
| **Attachments** | `POST /api/v1/attachments`, `GET /api/v1/attachments/:id` | 채팅 첨부 파일 업로드/다운로드 (아래 1.16 참조) |
| **Preview** | `GET /api/v1/preview?path=...` | AI가 만든 HTML · SVG · 이미지를 채팅에 인라인 표시 (아래 1.16 참조) |
| **Permissions** | `GET /api/v1/sessions/:id/permissions`, `POST /api/v1/permissions/:id/decide` | CLI AI의 도구 권한 요청 조회 및 승인/거부. **0016 예정** (아래 1.19 참조) |
| **Voice** | `GET/PUT /api/v1/voice/settings`, `POST .../voice/transcribe` · `speak` · `test`, `GET .../voice/voices` | 음성 설정, STT, TTS, 연결 테스트, 음성 목록 (아래 1.18 참조) |
| **Voice Live** | `GET /ws/voice/live` | Gemini Live · OpenAI Realtime 실시간 음성 대화 (아래 2.3 참조) |
| **Failover** | `GET /api/v1/failover/status`, `PUT .../config`, `POST .../resync`, `POST .../resync-now` | Main Host 감시, 단독 모드, 재동기화 (아래 1.10 참조) |
| **Discord** | `GET /api/v1/integrations/discord`, `PUT .../discord/:node_id`, `POST .../:node_id/test` | 노드별 Discord 연결 (아래 1.11 참조) |
| **Discord Voice** | `GET .../discord/:node_id/voice/status`, `POST .../voice/join` · `leave` | Discord 음성 채널 통화 (아래 1.11 참조) |
| **Tasks** | `GET/POST /api/v1/tasks`, `PATCH/DELETE /api/v1/tasks/:id` | 작업 보드 카드 관리. AI를 실행하지는 않음 (아래 1.13 참조) |
| **Workers** | `GET/POST /api/v1/workers`, `GET /api/v1/workers/:id`, `POST /api/v1/workers/:id/cancel` | 백그라운드 AI 워커 병렬 실행 · 조회 · 취소 (아래 1.14 참조) |
| **Automations** | `GET/POST /api/v1/automations`, `PATCH/DELETE .../:id`, `GET .../:id/runs`, `POST .../:id/run` | Cron/일회성/Webhook 자동화 관리, 실행 이력, 즉시 실행 (아래 1.12 참조) |
| **Webhook** | `POST /hooks/:automation_id` | 외부 Webhook 트리거 수신. 인증 불필요, `/api/v1` 밖의 경로 (아래 1.12 참조) |
| **Settings** | `GET /api/v1/settings/providers`, `PUT /api/v1/settings/providers/:provider`, `POST /api/v1/settings/providers/:provider/test` | AI 공급자별 키 · 주소 · CLI 경로 설정 및 연결 테스트 (아래 1.2 참조) |
| **Settings** | `GET /api/v1/nodes/:id/settings/providers`, `PUT .../:provider`, `POST .../:provider/test` | 위와 같은 설정을 노드별로 수행. 원격 노드는 해당 서버로 전달 (아래 1.5 참조) |
| **Models** | `GET /api/v1/providers/:provider/models`, `GET /api/v1/nodes/:id/providers/:provider/models` | 선택할 수 있는 모델 `{"models", "source"}`. `source`는 공급자가 직접 응답하면 `live`, 내장 목록이면 `catalog` |
| **Usage** | `GET /api/v1/usage/summary?from=...&to=...&group_by=model\|profile\|backend\|day` | AI별/프로필별/기간별 토큰 및 비용 집계. 시각은 RFC 3339 또는 UTC 날짜이며 `to`가 날짜면 그날까지 포함. `tz_offset_minutes`(기본 `0`, -720~840으로 제한)로 현지 날짜 기준 일별 집계는 **0016 예정** |
| **Quotas** | `GET /api/v1/quotas`, `GET /api/v1/nodes/:id/quotas` | CLI 구독의 남은 한도와 오늘 비용 (아래 1.17 참조) |

- 인증: 모든 요청에 `Authorization: Bearer <token>` 필요 (`GET /api/v1/health`와 `POST /hooks/:automation_id` 제외). 헤더를 지정할 수 없는 WebSocket(`/ws/client`, `/ws/voice/live`), `GET /api/v1/preview`, `/api/v1/attachments/:id`는 `?token=<token>`도 허용합니다.
- 오류 응답은 `{"error": "..."}`입니다.
- 파일 API(`files/*`, `git/diff`)는 `project_id` 쿼리가 필수이며, `path`는 해당 프로젝트 루트 기준 상대 경로입니다.
- 원격 노드의 파일/AI 실행 요청은 해당 서버로 전달합니다 (아래 1.6 참조).

### 1.1 Computer Use 동작

#### 작업 단위 제어

기본 경로는 `/api/v1/nodes/:id/computer-use`입니다. 아래 경로에 JSON 본문을 POST합니다.

| 경로 | 요청과 응답 |
|---|---|
| `/lease` | `{"task_id":"t","ttl_ms":15000}`로 독점 권한을 얻거나 갱신합니다. 최대 30초이며 `granted`, `owner_task_id`, `expires_in_ms`를 반환합니다. 해제하려면 같은 본문에 `"release":true`를 추가합니다. |
| `/act` | `{"task_id":"t","epoch":1,"seq":1,"action":{"type":"observe","include_screenshot":false,"include_ocr":true}}`처럼 보냅니다. 응답은 `seq`, `status`와 선택적인 `result`, `error`를 포함합니다. `done`, `needs_approval`, `lease_conflict`, `rejected_stale`, `canceled`를 구분합니다. |
| `/fence` | `{"task_id":"t","reason":"steer","min_epoch":2}`는 이전 세대의 입력을 차단합니다. `abort`와 `disconnect`는 해당 작업 ID를 영구 차단합니다. `{"reason":"local_esc"}`는 현재 작업을 종료하고 5초 동안 새 입력을 막습니다. |

`observe` 결과의 `app`, `window_title`, `elements`, `screen_hash`, `capabilities`로 화면을 확인합니다. `include_screenshot`이 참이면 `screenshot`도 받습니다. 요소 ID는 다음 관찰 또는 30초 후 만료됩니다. `invoke_element`, `set_element_value`는 `element_id`를 받고 후자는 `value`도 필요합니다. `click_verified`는 좌표에 `expected_label`, `expected_role`, `expected_app`을 선택적으로 지정합니다.

같은 `task_id`와 `epoch`에서 `seq`를 증가시킵니다. 통신 재시도는 같은 번호와 동일한 동작, 옵션, `target_label`을 사용합니다. 저장된 결과와 다른 요청이면 `409`입니다. 구형 노드는 허브가 권한과 실행 결과를 관리하며 전달 여부가 불분명한 오류도 재전송하지 않습니다.

`needs_approval`이면 `approval_summary`와 일회용 `approval_id`가 발급됩니다. 허브는 `computer.status`의 `confirming` 상태로 사용자에게 묻습니다. 클라이언트는 `POST /api/v1/nodes/:id/computer/control`에 `{"action":"approve","approval_id":"…"}` 또는 `reject`를 보냅니다. 허브는 60초 동안 기다리고 승인되면 기존 요청에 ID만 추가해 한 번 재시도합니다. 노드는 75초간 요청을 보관하며 대상이 바뀌면 거부합니다. CLI는 `cli-` 작업의 `/act`에 `X-Kame-Wait-Approval: 1` 헤더를 보내 허브에 확인을 맡깁니다. AI에는 승인 ID를 전달하지 않습니다.

#### 단일 동작

| 요청 본문 | 응답 |
|---|---|
| `{"type": "screenshot"}` | `{"type": "screenshot", "mime_type", "data_base64", "width", "height", "scale"}` (주 디스플레이) |
| `{"type": "list_windows"}` | `{"type": "windows", "windows": [{"app", "title", "x", "y", "width", "height"}]}` |
| `{"type": "click", "x": 10, "y": 20}` | `{"type": "done"}` (`double_click` · `right_click`도 같은 형식) |
| `{"type": "scroll", "x": 10, "y": 20, "delta_x": 0, "delta_y": -5}` | `{"type": "done"}` (약 한 줄 단위, 양수는 위 · 오른쪽) |
| `{"type": "type_text", "text": "hello"}` | `{"type": "done"}` (최대 4096자, 한글 등 유니코드 지원, 줄바꿈 · 제어 문자는 `400`) |
| `{"type": "hotkey", "keys": ["cmd", "shift", "t"]}` | `{"type": "done"}` (수식 키 + 일반 키 1개) |

- macOS의 `type_text`는 클립보드에 텍스트를 넣고 `Cmd+V`로 붙여넣은 뒤 이전 클립보드를 복원합니다. 복원되는 것은 텍스트뿐이며 이미지 · 파일 등은 사라집니다.
- Windows의 `type_text`는 클립보드를 쓰지 않고 유니코드 입력을 보냅니다. `cmd`는 Windows 키이며, 좌표는 배율과 관계없이 실제 픽셀입니다. 잠금 화면 · UAC 창 · 관리자 권한 프로그램은 조작할 수 없어 `502`입니다.
- CLI: `kame computer observe [--ocr] [--screenshot] | invoke <id> | set-value <id> <value> | screenshot [--out <path>] | windows | click <x> <y> | type <text...> | hotkey <keys...>` (`--node <이름|ID>` 생략 시 접속한 서버의 노드). 스크린샷은 임시 폴더의 `kame-shot-*.png`에 저장하고 절대 경로와 크기를 출력합니다.
- 채팅이 실행되는 노드에서 켜져 있을 때만 CLI AI의 시스템 프롬프트에 사용법 한 줄을 추가하고, `claude-cli`에 `Bash(kame computer:*)`와 저장된 스크린샷 읽기를 허용합니다.
- 좌표는 주 디스플레이 왼쪽 위를 원점으로 하는 화면 포인트입니다. 스크린샷의 픽셀 위치는 `scale`로 나눠 사용합니다 (Retina는 `2.0`).
- 오류: 플랫폼 미지원 `501`, 헤드리스 노드 · 잘못된 입력 `400`, 비활성화 상태 `403`, OS 권한 거부 등 실행 실패 `502`. 원격 노드는 이 서버와 원격 서버 양쪽에서 켜져 있어야 하며, 전달 오류는 1.6을 따릅니다.

### 1.2 AI 공급자 설정

대상 공급자: `anthropic`, `google`, `openai`, `claude-cli`, `gemini-cli`, `codex-cli`, `agy-cli`(Antigravity), `opencode-cli`, `ollama` (그 외는 `404`).

- **조회 `GET`**: 공급자별 `ProviderStatus` 배열. `PUT`도 변경된 항목 1개를 같은 형태로 반환합니다.
  ```json
  {"provider": "anthropic", "backend_type": "api", "configured": true, "has_api_key": true,
   "api_key_masked": "sk-ant-...a1b2", "base_url": null, "cli_path": null,
   "detected_binary": null, "default_model": null}
  ```
  - 전체 키는 어떤 응답에도 포함되지 않습니다. `has_api_key`/`api_key_masked`는 환경 변수에서 읽은 키도 반영하며, `base_url`/`cli_path`/`default_model`은 저장된 값만 표시합니다(`null`이면 기본값 사용).
  - `configured`: API는 키 존재, CLI는 실행 파일 존재, Ollama는 주소 지정(`OLLAMA_HOST` 포함) 또는 설치 감지 여부입니다. 실제 연결 여부는 테스트로 확인합니다.
- **저장 `PUT`**: `{"api_key", "clear_api_key", "base_url", "cli_path", "default_model"}` (모두 선택). 생략하거나 `null`인 필드는 유지하고 빈 문자열은 값을 지웁니다. 단, 빈 `api_key`는 무시하며 키 삭제는 `clear_api_key: true`로만 합니다.
  - 공급자가 쓰지 않는 값(CLI의 `base_url`, API/로컬의 `cli_path`, Ollama · `agy-cli` · `opencode-cli`의 `api_key`)이나 잘못된 URL은 `400`입니다. `cli_path`는 절대 경로, `~/` 경로 또는 명령 이름입니다.
- **테스트 `POST .../test`**: 저장된 설정으로 5초 안에 확인합니다(토큰 사용 없음). 연결 실패도 `200`이며 `ok: false`로 알립니다.
  ```json
  {"provider": "ollama", "ok": true, "message": "connected, 2 models available",
   "latency_ms": 12, "version": null, "models": ["qwen3", "gemma3"]}
  ```
  - CLI는 `<binary> --version`, Ollama는 `/api/tags`, API는 모델 목록 조회를 사용합니다.
- **우선순위**: 프로필의 `base_url`/`model` → 저장된 설정 → 환경 변수 · `kame.env`(`ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENAI_API_KEY`, `OLLAMA_HOST`, `PATH`) → 기본값. 저장 즉시 다음 메시지부터 적용되며, 저장할 때마다 AI 탐지(1.4)를 다시 실행합니다.
- OpenAI 호환 서버(`base_url` 지정)에는 `OPENAI_API_KEY`를 보내지 않고, 해당 주소와 함께 저장된 키 또는 `OPENAI_COMPATIBLE_API_KEY`만 사용합니다.

### 1.3 노드 등록 · 수정 · 삭제 · 연결 테스트

- **등록 `POST /nodes`**: `{"id"?, "name", "os", "address", "accent_color"?, "has_gui"?, "api_token"?}` → `201`과 생성된 노드(`offline`), `node.status` 발행.
  - `id`를 생략하면 `name`에서 만들고, `accent_color` 기본값은 `#38bdf8`, `has_gui` 기본값은 Linux `false` · 그 외 `true`입니다. 같은 `id`가 있으면 `409`입니다.
  - `address`는 HTTP(S) URL, `host:port` 또는 호스트 이름(포트 `7878` 사용)입니다. 하트비트만 보내는 노드는 생략할 수 있습니다.
  - `api_token`은 상대 `kame-core`의 API 토큰(데이터 폴더의 `token` 파일)입니다. 응답에는 저장 여부인 `has_api_token`만 포함됩니다.
- **수정 `PATCH /nodes/:id`**: `{"name"?, "address"?, "api_token"?, "accent_color"?, "has_gui"?}` → 변경된 노드, `node.status` 발행. 생략한 필드는 유지하고, 빈 `address`/`api_token`은 값을 지웁니다. 동기화는 다음 `ping`/`sync`에서 이루어집니다.
- **삭제 `DELETE /nodes/:id`**: `204`, `node.deleted`와 `profiles.updated` 발행. 그 노드에서 동기화한 프로필도 함께 지웁니다. Main Host와 `kame-core`가 실행 중인 노드는 `400`, 프로젝트나 세션이 남아 있으면 `409`입니다.
- **테스트 `POST /nodes/:id/ping`**: 4초 안에 `GET <address>/api/v1/nodes`(실패 시 `/health`)를 확인합니다. `2xx`/`401`/`403`이면 연결된 것으로 보고 `connected`, 아니면 `offline`으로 바꾼 뒤 `node.status`를 발행합니다. 연결 실패도 `200`입니다.
  ```json
  {"ok": true, "status": "connected", "latency_ms": 12,
   "message": "connected to http://myserver:7878 · AI 프로필 2개를 동기화했습니다", "synced_profiles": 2}
  ```
  - 저장된 토큰이 있으면 `Authorization: Bearer`로 보냅니다(리다이렉트는 따르지 않음). 백그라운드 생존 확인에는 보내지 않습니다.
  - API가 열리면 이어서 원격의 AI 프로필을 동기화하고 `profiles.updated`를 발행합니다. 동기화에 실패하면 `synced_profiles`가 `null`이고 이유는 `message`에 담깁니다.
- **동기화 `POST /nodes/:id/sync`**: `ping`과 같지만 프로필까지 가져와야 `ok: true`입니다. 로컬 노드는 `400`입니다.
- **동기화 규칙**:
  - 원격 서버 자신이 실행하는 프로필만 `<node_id>:<profile_id>` ID와 `default_node_id = <node_id>`로 복사합니다. 원격이 다른 서버에서 가져온 프로필은 제외하므로 서로 등록해도 순환하지 않습니다. `home_dir`은 복사하지 않습니다.
  - 원격의 `primary_ai_profile_id`와 `has_gui`도 반영합니다. 원본은 항상 원격이므로 여기서 바꾼 값은 다음 동기화 때 덮어씁니다.
  - 원격에서 사라진 프로필은 지우되, 대화 기록이 있으면 남깁니다.

### 1.4 AI 자동 탐지

시작할 때, 공급자 설정을 저장할 때, `discover`를 호출할 때 `configured`(1.2)인 공급자를 찾아 프로필을 연결합니다.

| 공급자 | 프로필 ID | 이름 | 색상 |
|---|---|---|---|
| `claude-cli` | `claude` | Claude | `#f59e0b` |
| `agy-cli` | `antigravity` | Antigravity | `#60a5fa` |
| `codex-cli` | `codex` | Codex | `#10b981` |
| `opencode-cli` | `opencode` | OpenCode | `#f472b6` |
| `anthropic` | `claude-api` | Claude API | `#f59e0b` |
| `openai` | `openai` | OpenAI | `#10b981` |
| `ollama` | `local` | Local LLM | `#a855f7` |

- 같은 공급자의 프로필이 이미 있으면 추가하지 않고, ID를 다른 프로필이 쓰고 있으면 공급자 이름(예: `codex-cli`)을 ID로 씁니다.
- 쓸 수 없는 공급자의 자동 생성 프로필은 제거합니다. 수정했거나 대화 · 프로젝트 · 프로필 폴더가 있는 프로필은 그대로 둡니다.
- 아무것도 탐지되지 않으면 프로필을 추가하지 않습니다. 설치되지 않은 CLI나 키가 없는 API 공급자로 채팅 · 워커를 시작하면 `400`입니다.
- 프로필의 `default_node_id`는 항상 이 서버 자신입니다. 이전 버전이 비워 둔 값도 이때 채우므로, Main Host를 바꿔도 AI가 다른 서버로 옮겨 가지 않습니다.
- `gemini-cli`와 `google`은 Antigravity가 대신하므로 자동으로 연결하지 않고 UI에도 표시하지 않습니다.
- 노드의 메인 AI가 비어 있으면 (또는 Gemini이면) 위 표의 순서로 쓸 수 있는 첫 프로필을 지정합니다.
- 응답은 `{"node": Node, "detected": ["claude-cli", "agy-cli"], "profiles": [AiProfile]}`이며, 바뀐 것이 있으면 `profiles.updated`와 `node.status`를 발행합니다. 원격 노드는 해당 서버에서 탐지한 뒤 프로필을 동기화합니다.

### 1.5 노드별 공급자 설정

로컬 노드는 직접 처리하고, 원격 노드는 `<address>/api/v1/settings/providers...`로 전달해 응답을 그대로 돌려줍니다. 키는 원격 서버에만 저장됩니다. `PUT` 뒤에는 원격 프로필을 다시 동기화합니다.

| 상태 | 의미 |
|---|---|
| `400` | 노드에 주소가 없거나, 원격이 값을 거부함 |
| `401` | 노드의 API 토큰이 없거나(요청을 보내지 않음) 원격이 거부함 |
| `502` | 연결 실패, 시간 초과(12초), 원격 오류 또는 이 기능이 없는 구버전 |

### 1.6 원격 실행

원격 노드의 `sessions/:id/messages` · `cancel` · `compact`, `files/*`, `git/diff`, `computer-use`, `browse`, `discover-projects`, `quotas`는 그 노드의 `kame-core`가 실행합니다. 오류 상태는 1.5와 같고, 원격의 `4xx`와 `501`은 그대로 전달합니다.

- **채팅**: 원격에 세션(`source: "remote"`)을 만들어 계속 사용하므로 이전 대화가 유지됩니다. 메시지마다 AI 프로필과 모델을 맞추고, 원격에서 세션이 사라졌으면 새로 만듭니다. 메시지와 사용량은 양쪽에 저장되며, 첨부 파일은 원격에 업로드한 뒤 전달합니다.
  - `message.delta` 없이 답변이 끝나면 `message.done`을 발행합니다.
  - 프로젝트 없는 세션에서 동기화된 프로필로 전환하면 `node_id`도 그 노드로 바뀝니다. 다른 노드에서 나눈 이전 대화는 새 노드의 AI에게 전달되지 않습니다.
- **프로젝트**: `project_id`는 이 서버의 ID 또는 원격 서버의 ID입니다. 이 서버에만 등록된 프로젝트는 처음 사용할 때 같은 경로로 원격에도 등록됩니다.

### 1.7 페어링 코드

- **`GET /pair`**: `{"pairing_code": "kame://pair?host=100.64.0.1:7878&name=myserver&os=linux&token=...", "host", "name", "os", "loopback_only"}`. 값은 퍼센트 인코딩합니다. 코드에는 API 토큰이 들어 있으므로 비밀번호처럼 다뤄야 합니다.
  - `host`는 수신 주소가 특정 IP면 그 주소, 아니면 Tailscale IPv4 → LAN IPv4 순으로 찾은 주소와 수신 포트입니다. `loopback_only: true`면 `KAME_BIND`를 바꾸기 전에는 다른 기기에서 접속할 수 없습니다.
- **`POST /nodes/pair`**: `{"pairing_code"}` → `201`과 노드. 등록 후 바로 `ping`과 동기화를 하며, 연결하지 못하면 노드는 `offline`으로 남습니다. 잘못된 코드나 자기 자신의 코드는 `400`입니다.
  - 주소가 같은 노드, 또는 이름이 같고 토큰이 없거나 같은 노드가 있으면 그 노드를 갱신합니다. 그 외에는 새로 등록하며 ID가 겹치면 `-2`를 붙입니다.

#### 전체 서버 상호 동기화 (Full Mesh)

`POST /nodes/pair`와 `POST /nodes/:id/set-main`이 끝나면 백그라운드에서 자동 실행되므로, 서버는 아무 서버에서나 한 번만 페어링하면 됩니다. 그때 꺼져 있던 서버는 `kame mesh-sync` 또는 설정의 `전체 서버 상호 동기화`로 다시 맞춥니다.

- **`POST /nodes/mesh-broadcast`**: 주소와 토큰이 있는 모든 노드에 목록(자신과 받는 서버 포함)을 동시에 보냅니다(서버당 8초) → `{"total_peers", "synced_nodes": [id], "failed_nodes": [{"node_id", "error"}]}`.
  - 자신의 주소는 특정 IP로 수신 중이면 그 주소, 아니면 받는 서버로 가는 경로의 IP입니다. 루프백 주소로 등록된 노드는 다른 기기에 알리지 않습니다.
- **`POST /nodes/mesh-sync`** (서버 간 내부용): `{"peers": [{"id", "name", "os", "address", "api_token", "is_main_host", "has_gui"}]}` → `{"added", "updated", "skipped_self"}`.
  - 토큰 · ID · 주소 중 하나가 자신과 같으면 자신으로 보고 건너뜁니다. 따라서 서버마다 토큰과 ID가 달라야 합니다.
  - 주소가 같은 노드, 또는 ID나 이름이 같고 토큰이 없거나 같은 노드는 갱신하고 나머지는 추가합니다. 연결 중인 노드의 주소는 바꾸지 않습니다. 이후 백그라운드에서 AI 프로필을 가져옵니다.
  - 새 노드를 알게 된 서버는 자신의 목록도 다시 보냅니다. 새로 알게 된 노드가 없으면 끝납니다.
  - 목록의 Main Host가 다른 서버면 `failover_config`가 그 서버를 따르고, 자신이면 따르기를 멈춥니다(1.10). 따라서 페어링하면 페어링을 실행한 서버가 아는 Main Host가 전체에 적용됩니다.
  - 삭제는 전파되지 않습니다. 다른 서버에 남아 있는 노드는 다음 동기화 때 다시 추가됩니다.

### 1.8 헤드리스 브라우저

요청을 받은 `kame-core`의 기기에 설치된 Chrome · Chromium · Brave · Edge를 CDP로 조작합니다(`kame browser`도 이 API를 사용). 탭은 하나이며 요청은 순서대로 처리합니다. 브라우저는 `open`할 때만 시작하고 5분간 사용하지 않으면 종료합니다.

| 요청 | 응답 |
|---|---|
| `GET /browser/state` | `BrowserState` (마지막 동작 시점. 브라우저를 시작하거나 종료를 미루지 않음) |
| `POST /browser/open` `{"url", "width"?, "height"?, "mobile"?}` | `BrowserState`. `http://`는 생략 가능, 크기는 100~4096이며 생략하면 유지(처음에는 1280x800) |
| `POST /browser/click` `{"selector"}` | `BrowserState`. 요소의 가운데를 마우스로 클릭 |
| `POST /browser/click-at` `{"x", "y", "button"?}` | `BrowserState`. 뷰포트 왼쪽 위 기준 CSS 픽셀 좌표를 클릭. `button`은 `left`(기본) \| `right` |
| `POST /browser/scroll` `{"x", "y", "delta_x"?, "delta_y"}` | `BrowserState`. 해당 좌표에서 마우스 휠 이동. 양수는 오른쪽 · 아래 |
| `POST /browser/key` `{"key"?, "text"?}` | `BrowserState`. 포커스된 요소에 입력. 둘 중 하나는 필수이며 함께 주면 `text`부터 입력. `key`는 JavaScript의 `KeyboardEvent.key` 이름(`Enter`, `Backspace`, `ArrowDown`, `a` 등) |
| `POST /browser/type` `{"selector", "text"}` | `BrowserState`. 입력란의 기존 내용 뒤에 입력 |
| `POST /browser/screenshot` `{"full_page"?: false, "width"?, "height"?, "mobile"?}` | `{"mime_type": "image/png", "data_base64", "width", "height", "truncated"}`. 크기를 지정하면 이 캡처에만 적용. 최대 16MB, 전체 페이지는 16384px까지 |
| `POST /browser/eval` `{"js"}` | `{"result"}`. Promise는 기다리며 `undefined`는 `null` |
| `GET /browser/console` | `[{"level", "source", "text", "url", "line", "timestamp"}]` 최근 100개, 오래된 순. `source`는 `console` \| `exception` \| `browser` \| `dialog` |
| `POST /browser/close` | `BrowserState` |

- **`BrowserState`**: `{"active", "url", "title", "status", "loading", "width", "height", "mobile", "error_count", "last_action"}`. `active`는 브라우저 실행 여부, `status`는 페이지의 HTTP 상태 코드(`null` 가능), `last_action`은 `open` \| `click` \| `type` \| `scroll` \| `key` \| `eval` \| `screenshot` \| `close` \| `idle_close` \| `crash` \| `null`입니다.
- `click`과 `type`은 요소가 나타날 때까지 3초간 기다리고, 페이지가 이동하면 로드까지 기다립니다. `alert` 등의 대화상자는 자동으로 수락합니다. 새 탭은 따라가지 않고 주소를 콘솔에 남깁니다.
- **오류**: `400` 잘못된 URL · 크기 · 좌표 · 키, `409` 열린 페이지 없음, `413` 스크린샷이 너무 큼, `422` 요소를 사용할 수 없음(없음 · 가려짐 · 비활성) 또는 스크립트 예외, `501` 설치된 브라우저 없음, `502` 페이지 · 브라우저를 열 수 없음, `504` 페이지가 응답하지 않음.

### 1.9 노드 간 파일 전송

| 요청 | 응답 |
|---|---|
| `GET /transfers` | 최근 전송 100개, 최신순 `FileTransfer[]` |
| `POST /transfers` | 저장까지 끝나면 `201`과 `FileTransfer`. 진행률은 `transfer.progress`로 발행 |
| `POST /transfers/receive?filename=...&sha256=...` | 서버 간 내부용. 본문은 파일 원본이며 `target_path`, `project_id` 쿼리는 선택. `{"saved_path", "size_bytes", "sha256"}` |
| `GET /transfers/content?path=...&project_id=...` | 서버 간 내부용. 파일 원본과 `x-kame-sha256` 헤더 |

```json
{"source_node_id": "mac-studio", "target_node_id": "game-pc", "source_path": "build/app.zip",
 "target_path": "C:/workspace/test/", "project_id": "...", "triggered_by": "ui_drag"}
```

- `source_node_id`를 생략하면 요청을 받은 서버이고, `target_path`를 생략하면 대상 서버의 `<데이터 폴더>/inbox`입니다. 폴더이거나 `/`로 끝나는 `target_path`에는 원래 파일 이름으로 저장합니다.
- 상대 경로는 `project_id`의 프로젝트가 그 노드에 있으면 프로젝트 루트, 아니면 `inbox` 기준입니다. 프로젝트와 `inbox` 밖의 경로는 `403`입니다.
- `triggered_by`는 `ui_drag`(기본) | `chat_command` | `natural_lang` | `cli`입니다.
- 파일은 항상 요청을 받은 서버를 거치며 최대 64MB입니다. SHA-256이 다르면 저장하지 않고 실패합니다.
- 채팅의 `/send` · `/pull`은 [3장](#3-채팅-슬래시-커맨드), CLI는 `kame send <서버> <파일> [--to <경로>]` · `kame pull <서버> <파일> [--to <경로>]`입니다.

### 1.10 장애 조치 (Failover)

보조 노드의 `kame-core`에 상위 Main Host를 지정하면 HTTP로 상태를 감시합니다. Main Host가 응답하지 않으면 단독(`standalone`) 모드로 전환하고, 복구되면 밀린 메시지를 보냅니다.

| 요청 | 응답 |
|---|---|
| `GET /failover/status` | `{"state", "main_host_url", "last_contact_at", "unsynced_messages", "heartbeat_timeout_secs", "auto_standalone"}`. `state`는 `hub`(상위 없음) \| `connected` \| `standalone` \| `resyncing` |
| `PUT /failover/config` | `{"main_host_url"?, "main_host_token"?, "heartbeat_interval_secs"?, "heartbeat_timeout_secs"?, "auto_standalone"?}` → 저장된 설정. 토큰은 `has_main_host_token`으로만 노출 |
| `POST /failover/resync` | 보조 노드 → Main Host 내부용. `{"source_node_id", "source_node"?, "messages"}` → `{"accepted"}` |
| `POST /failover/resync-now` | 지금 재동기화 → `{"accepted"}`. 상위 Main Host가 없으면 `400` |

- 기본값은 3초 간격, 10초 타임아웃이며 각각 1~3600초입니다. 생략한 필드는 유지하고, 빈 `main_host_url`/`main_host_token`은 값을 지웁니다.
- 생존 확인은 Main Host의 `GET /node`를 사용하므로 토큰까지 맞아야 연결된 것으로 봅니다.
- 메시지는 한 번에 최대 100개씩 보내고 ID로 중복을 제거합니다. Main Host가 모르는 노드는 자동으로 등록합니다. 연결 중에 생긴 메시지도 하트비트마다 보냅니다.

### 1.11 Discord 연동

| 요청 | 응답 |
|---|---|
| `GET /integrations/discord` | `DiscordBinding[]`. 토큰과 Webhook 주소는 마스킹 |
| `PUT /integrations/discord/:node_id` | `{"mode"?, "webhook_url"?, "bot_token"?, "channel_id"?, "enabled"?}` → `DiscordBinding` |
| `POST /integrations/discord/:node_id/test` | 확인 후 테스트 메시지 전송. 실패도 `200`이며 `{"ok", "message"}` |
| `GET /integrations/discord/:node_id/voice/status` | `{"connected", "guild_id"?, "channel_id"?, "bridge_installed", "error"?}` |
| `POST /integrations/discord/:node_id/voice/join` | `{"guild_id", "channel_id", "text_channel_id"?}` → 연결된 뒤 상태 |
| `POST /integrations/discord/:node_id/voice/leave` | 나간 뒤 상태 |

- `mode`는 처음 저장할 때 필수입니다. 활성 상태에서 `webhook`은 `webhook_url`, `bot_token`은 `bot_token`과 `channel_id`가 있어야 합니다. 생략한 필드는 유지하고 빈 문자열은 값을 지웁니다.
- `webhook` 모드는 자동화 결과 등의 알림만 보냅니다. `bot_token` 모드는 Gateway에 접속해, 지정 채널의 메시지나 봇 멘션에 노드의 메인 AI가 답합니다. Discord 개발자 포털에서 **Message Content Intent**를 켜야 합니다.
- 음성 메시지는 STT로 변환해 전달하고, 그 밖의 첨부 파일도 AI에게 전달합니다.
- 채널에서 `!join [음성 채널 ID]` · `!leave`(또는 같은 이름의 `/` 메시지)로 통화를 시작하고 끝냅니다. ID를 생략하면 작성자가 있는 음성 채널입니다.
- 음성 통화에는 Node.js 22.12 이상과 `scripts/discord-voice-bridge`의 `npm install`이 필요합니다. 봇이 없거나 브리지가 설치되지 않았으면 `400`, Discord에 연결하지 못하면 `502`입니다.

### 1.12 자동화 · Webhook

| 요청 | 응답 |
|---|---|
| `GET /automations` | `Automation[]`, 생성순 |
| `POST /automations` | `{"name", "ai_profile_id", "trigger_type", "prompt", "schedule"?, "node_id"?, "enabled"?, "notify_discord"?}` → `201` |
| `PATCH /automations/:id` | 위 필드 중 바꿀 것만 → `Automation` |
| `DELETE /automations/:id` | `204`. 실행 이력도 삭제 |
| `GET /automations/:id/runs` | 최근 100개, 최신순 `{"id", "automation_id", "status", "output_summary", "started_at", "finished_at"}`. `status`는 `running` \| `completed` \| `failed` |
| `POST /automations/:id/run` | 지금 실행 → `202`와 실행 기록. 비활성 자동화도 가능 |
| `POST /hooks/:automation_id` | Webhook 실행 → `202`와 실행 기록 |

- `trigger_type`별 `schedule`:
  - `cron`: `0 9 * * mon-fri` 같은 5필드 식, `@hourly` · `@daily` · `@weekly` · `@monthly` · `@yearly`, 또는 `@every 30m` 같은 간격(`m`/`h`/`d`, 1분~1년). 서버의 시간대를 따릅니다.
  - `once`: RFC 3339 시각 또는 시간대 없는 `2026-01-31T09:00`(서버 시간대). 지난 시각은 `400`이며, 실행 후 비활성화됩니다.
  - `webhook`: 사용하지 않습니다.
- 30초마다 확인하며, 서버가 꺼져 있던 동안 지난 일정은 다시 켜졌을 때 한 번 실행합니다. 같은 자동화가 이미 실행 중이면 `409`, 한 시간이 넘으면 실패로 처리합니다.
- 실행마다 새 세션(`source: "automation"`)을 만들고, 시작과 종료 때 `automation.triggered`를 발행합니다. `notify_discord`가 켜져 있으면 노드의 Discord 연결로 결과를 보냅니다.
- `/hooks/:automation_id`는 토큰 없이 호출하므로 **추측할 수 없는 자동화 ID가 비밀번호 역할**을 합니다. 요청 본문은 무시합니다. Webhook 자동화가 아니면 `404`, 비활성이면 `403`입니다.

### 1.13 작업 보드 (Tasks)

| 요청 | 응답 |
|---|---|
| `GET /tasks` | `TaskItem[]`, 최신순 |
| `POST /tasks` | `{"title", "prompt"?, "status"?, "node_id"?, "ai_profile_id"?, "project_id"?}` → `201` |
| `PATCH /tasks/:id` | `{"title"?, "prompt"?, "status"?, "node_id"?, "ai_profile_id"?, "summary"?}` → `TaskItem` |
| `DELETE /tasks/:id` | `204` |

- `TaskItem`: `{"id", "title", "prompt", "status", "node_id", "ai_profile_id", "project_id", "summary", "created_at", "started_at", "finished_at"}`
- `status`는 `todo`(기본) | `running` | `review` | `done` | `failed`입니다. `running`이 되면 `started_at`, `done` · `failed`가 되면 `finished_at`을 기록합니다.
- `node_id`의 기본값은 Main Host입니다. 빈 `ai_profile_id` · `summary`는 값을 지웁니다.
- 생성 · 수정하면 `task.status`를 발행하지만 AI를 실행하지는 않습니다. 실행은 워커(1.14)가 맡습니다.

### 1.14 워커 (Workers)

AI에게 작업을 맡겨 백그라운드에서 여러 개를 동시에 실행합니다. 워커마다 별도 세션(`source: "worker"`)과 같은 ID의 작업 보드 카드가 생깁니다.

| 요청 | 응답 |
|---|---|
| `GET /workers` | `WorkerInfo[]`, 최신순 |
| `POST /workers` | `{"prompt", "title"?, "ai_profile_id"?, "node_id"?, "project_id"?, "worktree_name"?, "model"?, "effort"?}` → 시작 직후 `201` |
| `GET /workers/:id` | `WorkerInfo` |
| `POST /workers/:id/cancel` | 멈춘 뒤의 `WorkerInfo`. 이미 끝난 워커는 그대로 반환 |

- `WorkerInfo`: `{"id", "title", "status", "node_id", "ai_profile_id", "project_id", "worktree_path", "output", "error", "started_at", "finished_at"}`. `status`는 `running` | `done` | `failed` | `canceled`이며, 취소된 워커의 카드는 `failed`가 됩니다.
- `ai_profile_id`에는 프로필 ID 외에 이름이나 공급자(`claude`, `antigravity` 등)도 쓸 수 있고, 생략하면 노드의 메인 AI입니다. 노드는 `node_id` → 프로젝트의 노드 → 동기화된 프로필의 노드 → Main Host 순으로 정합니다.
- `worktree_name`을 주면 `<프로젝트>/.kame-worktrees/<이름>`의 `kame-worker/<이름>` 브랜치에서 작업하며, 없으면 만듭니다. 이 서버에 있는 Git 프로젝트에서만 가능합니다.
- `kame-core`가 재시작되면 실행 중이던 워커는 `failed`가 됩니다.
- CLI: `kame worker spawn [--ai <이름>] [--node <서버>] [--project <이름> [--worktree <이름>]] "<작업>"` | `list` | `wait <id...>` | `cancel <id>`

### 1.15 폴더 탐색 · 프로젝트 검색

| 요청 | 응답 |
|---|---|
| `GET /browse?path=...`, `GET /nodes/:id/browse?path=...` | `{"current_path", "parent_path", "entries": [{"name", "path", "is_git"}]}` |
| `GET /discover-projects`, `GET /nodes/:id/discover-projects` | `[{"name", "path", "is_git"}]` |

- `path`는 절대 경로나 `~/` 경로이며, 생략하면 홈 폴더입니다. 하위 폴더만 최대 200개를 반환하고 숨김 폴더, `node_modules`, `target`은 제외합니다.
- 프로젝트 검색은 홈 폴더와 그 아래 `pj`, `projects`, `workspace`, `workspaces`, `dev`, `code`, `src`를 2단계까지 확인해 최대 50개를 반환합니다.
- `POST /projects`의 `create_dir: true`는 프로젝트 폴더를 만들고(홈 폴더 안에서만, 그 외 `403`), `init_git: true`는 저장소가 아니면 `git init`을 실행합니다. 둘 다 프로젝트가 속한 노드에서 실행합니다.

### 1.16 첨부 파일 · 인라인 미리보기

- **`POST /attachments`**: `{"name", "mime_type", "data_base64"}` → `201`과 `{"id", "name", "mime_type", "size_bytes", "path"}`. 최대 100MB이며 메시지당 20개까지 첨부할 수 있습니다. 메시지를 보낼 때는 이 객체를 `attachments`에 넣으며, 서버는 `id`만 신뢰합니다.
- **`GET /attachments/:id`**: 저장된 MIME 타입으로 파일 원본을 반환합니다.
- **`GET /preview?path=...`**: 요청을 받은 서버의 HTML · SVG · PNG · JPEG · WebP · GIF 파일을 최대 10MB까지 반환합니다. 링크를 따라간 실제 경로가 홈 폴더나 임시 폴더 안이어야 하며, 그 외에는 `403`입니다. `Content-Security-Policy: sandbox allow-scripts`를 적용하므로 HTML의 스크립트는 API와 다른 출처로 실행됩니다.

### 1.17 CLI 구독 한도 (Quotas)

`GET /quotas`는 이 서버, `GET /nodes/:id/quotas`는 해당 노드의 한도를 반환합니다. CLI의 응답은 60초간 재사용하며 `?refresh=1`이면 다시 조회합니다.

```json
{"node_id": "mac-studio", "fetched_at": "...", "providers": [
  {"provider": "claude-cli", "name": "Claude", "plan": null, "reset_at": "...",
   "buckets": [{"id": "...", "label": "...", "window": "5h", "used_percent": 25.0,
                "remaining_percent": 75.0, "reset_at": "..."}],
   "today_cost_usd": 1.23, "status": "live", "error": null}]}
```

- 이 노드에서 사용할 수 있는 공급자만 나옵니다. `window`는 `5h` | `weekly`, 공급자의 `reset_at`은 가장 먼저 초기화되는 5시간 한도의 시각입니다.
- `status`는 한도를 알면 `live`, 비용만 알면 `estimated`, 조회에 실패하면 `unavailable`(`error`에 이유)입니다.
- Claude와 Antigravity는 CLI에 직접 묻습니다. Claude와 Codex는 CLI 로그와 채팅 중 받은 정보도 `quota_snapshots`에 저장해 재시작 후에도 유지합니다.
- `today_cost_usd`는 그 서버의 현지 자정 이후 추정 비용입니다.

### 1.18 음성 (STT · TTS)

| 요청 | 응답 |
|---|---|
| `GET /voice/settings`, `PUT /voice/settings` | `VoiceSettings`. `PUT`은 바꿀 필드만 전송 |
| `POST /voice/transcribe` | `{"audio_base64", "mime_type", "language"?}` → `{"text", "backend"}`. 요청 본문은 최대 24MB |
| `POST /voice/speak` | `{"text", "voice_id"?}` → `{"mime_type", "audio_base64", "spoken_text", "backend"}`. Markdown은 정리하고 코드는 읽지 않음 |
| `POST /voice/test` | `{"stt_ok", "stt_message", "tts_ok", "tts_message"}` |
| `GET /voice/voices` | `{"voices": [{"id", "name", "language", "backend", "installed"}], "voices_dir"}`. Piper 모델(`.onnx`, `.onnx.json`)은 `voices_dir`에 저장 |
| `GET /voice/live-voices` | `[{"id", "name", "gender", "description"}]`. Gemini 확장 라이브러리의 한국어 목소리. `gemini-live-1` · `gemini-4-live`에서만 사용 가능. 키가 없으면 `501` |

| `VoiceSettings` 필드 | 값 |
|---|---|
| `stt_backend` | `browser`(기본) \| `local_whisper` \| `openai_api` \| `google_api` |
| `tts_backend` | `macos_say`(macOS 기본) \| `browser`(그 외 기본) \| `local_piper` \| `openai_api` \| `edge_tts` \| `custom_http` \| `custom_cmd` |
| `voice_mode` | `off`(기본) \| `push_to_talk` \| `hands_free_vad` |
| `auto_speak_reply` | AI 답변 자동 음성 출력 여부 |
| `language` | `auto`(기본) \| `ko` \| `en` |
| `voice_id` | TTS 음성. `null`이면 백엔드 기본값 |
| `speech_rate` | 말하기 속도 0.5~2.5 (기본 1.25). 벗어난 값은 가까운 한계로 조정 |
| `custom_tts_url` | `custom_http`용. OpenAI `/v1/audio/speech`와 호환되는 주소 |
| `custom_tts_cmd` | `custom_cmd`용. `{text}`, `{out}`, `{rate}`, `{voice}`를 쓰는 명령. 셸을 거치지 않음 |
| `live_backend` | `off`(기본) \| `gemini_live` \| `openai_realtime` (2.3 참조) |
| `live_model` | 실시간 모델. `null`이면 백엔드 기본값 |
| `live_output` | `model`(기본) \| `tts`. `tts`면 Gemini Live 답변을 `tts_backend`로 읽음 (2.3 참조) |

- `voice_id`, `custom_tts_url`, `custom_tts_cmd`, `live_model`은 빈 문자열로 지웁니다.
- `browser`는 UI가 직접 처리합니다. 이 설정에서 서버로 요청이 오면(Discord 등) 서버에서 쓸 수 있는 백엔드를 로컬부터 찾아 사용합니다.
- UI와 Discord 브리지는 답변을 문장 단위로 나눠 `speak`를 미리 호출하는 방식으로 스트리밍 재생합니다. 서버의 `speak` 응답 자체는 스트림이 아닙니다.
- 오류: `400` 잘못된 입력, `501` 필요한 프로그램 · 모델 · API 키 없음, `502` 실행 실패, `504` 시간 초과.

### 1.19 체크포인트 · 권한 요청 (0016 예정)

> 마이그레이션 `0016_checkpoints_and_approvals.sql`과 함께 추가될 API입니다. `0015`까지의 서버에는 없습니다.

| 요청 | 응답 |
|---|---|
| `POST /projects/:id/checkpoints` | `{"label"?}` → `201`과 `CheckpointInfo` |
| `GET /projects/:id/checkpoints` | `CheckpointInfo[]`, 최신순 |
| `GET /projects/:id/checkpoints/:cp_id/diff` | `{"diff"}` |
| `POST /projects/:id/checkpoints/:cp_id/restore` | `{"restored", "checkpoint_id", "backup_checkpoint_id"}`. `backup_checkpoint_id`는 `null` 가능 |
| `GET /sessions/:id/permissions` | `PermissionRequest[]` |
| `POST /permissions/:id/decide` | `{"decision"}` → `{"id", "status", "tool_name", "retry_prompt"}`. `retry_prompt`는 `null` 가능 |

- **`CheckpointInfo`**: `{"id", "project_id", "label", "git_ref", "head_sha", "changed_files", "created_at"}`
- **`PermissionRequest`**: `{"id", "session_id", "node_id", "ai_profile_id", "tool_name", "prompt", "status", "created_at", "decided_at"}`. `status`는 `pending` | `allowed` | `always_allowed` | `denied`입니다.
- `decision`은 `allow` | `always_allow` | `deny`입니다.

## 2. 실시간 WebSocket 스트림

### 2.1 Client WS (`/ws/client`)

연결하면 모든 노드의 `node.status`를 먼저 보내고, 이후 발생하는 이벤트를 `{"type", "data"}` 형태로 보냅니다.

| 이벤트 | `data` |
|---|---|
| `node.status` | `Node`. `mode`는 `hub` \| `connected` \| `standalone` \| `offline` |
| `node.deleted`, `main_host.changed`, `profiles.updated` | `{"node_id"}` |
| `projects.updated`, `automations.updated` | `{}` |
| `worktrees.updated` | `{"project_id"}` |
| `node.activity` | 아래 참조 |
| `computer.pointer` | `{"node_id", "action", "x", "y", "text_preview"}` |
| `computer.status` | `{"node_id", "state", "status_text", "highlight_x", "highlight_y", "highlight_label", "confirm_prompt"}` |
| `message.delta` | `{"session_id", "message_id", "text"}` |
| `message.done` | 전체 내용이 담긴 `Message` |
| `message.failed` | `{"session_id", "message_id", "error"}` |
| `usage.recorded` | `{"session_id", "usage"}` |
| `browser.updated` | `BrowserState` (아래 참조) |
| `transfer.progress` | `{"id", "status", "bytes_sent", "total_bytes"}` |
| `transfer.done` | `FileTransfer` |
| `transfer.failed` | `{"id", "error"}` |
| `automation.triggered` | `{"automation_id", "run_id", "status"}`. 시작과 종료 때 발행 |
| `task.status` | `TaskItem`. 카드 생성 · 수정과 워커의 시작 · 종료 때 발행 |
| `worker.updated` (**0016 예정**) | `{"id", "title", "status", "node_id", "ai_profile_id", "project_id", "output", "error", "started_at", "finished_at"}` |
| `permission.requested` (**0016 예정**) | `{"id", "session_id", "node_id", "ai_profile_id", "tool_name", "prompt", "created_at"}` |
| `permission.decided` (**0016 예정**) | `{"id", "session_id", "tool_name", "decision"}` |

- **`profiles.updated`**: `{"node_id": "nas"}`. 해당 노드의 AI 프로필이 추가 · 변경 · 삭제되었으므로 `GET /profiles`로 다시 불러옵니다.
- **`projects.updated` · `worktrees.updated` · `automations.updated`**: 프로젝트, 해당 프로젝트의 워크트리, 자동화가 생성 · 변경 · 병합 · 삭제되었으므로 목록을 다시 불러옵니다. UI, `kame` CLI, HTTP API 중 어디서 바꿔도 발행합니다.
- **`computer.pointer`**: Computer Use의 `click` · `double_click` · `right_click` · `scroll` · `type_text` · `hotkey`를 실행하기 직전에 발행합니다. `action`은 `click` | `double_click` | `right_click` | `scroll` | `type` | `hotkey`, `x`·`y`는 클릭 · 스크롤 좌표(화면 포인트, 키 입력이면 `null`), `text_preview`는 입력한 글자(40자까지) 또는 `cmd+t`처럼 `+`로 이은 키입니다. 해당 컴퓨터의 데스크톱 앱이 가상 커서로 그립니다.
- **`computer.status`**: 직접 실행 컴퓨터 작업의 상태입니다. `state`는 `running` | `confirming` | `aborted` | `idle`이며, 나머지 필드는 해당 없으면 `null`입니다. `highlight_x`·`highlight_y`(화면 포인트)와 `highlight_label`은 클릭 · 스크롤 직전의 대상, `confirm_prompt`는 `confirming`일 때 승인을 기다리는 동작입니다(60초 안에 `approve`가 없으면 실행하지 않음). 해당 컴퓨터의 데스크톱 앱이 화면에 표시하며, 작업 중 `Esc`를 두 번 누르면 `abort`를 보냅니다(키를 가로채지 않음).
- **`node.activity` (노드 간 통신 펄스)**: 채팅 턴이나 Computer Use 동작이 노드에서 시작될 때 `active: true`, 성공 · 실패와 관계없이 끝날 때 `active: false`로 발행합니다. 거부된 요청에는 발행하지 않습니다.
  ```json
  {"type": "node.activity", "data": {"from_node_id": "mac-studio", "to_node_id": "gpu-box", "kind": "chat", "active": true}}
  ```
  - `kind`는 `chat` | `computer_use`, `from_node_id`는 원격 노드에 맡긴 작업이면 이 `kame-core`의 노드, 로컬 작업이면 Main Host입니다. Main Host가 직접 실행하면 두 ID가 같습니다.
  - 같은 노드에서 여러 작업이 겹칠 수 있으므로 클라이언트는 시작/종료 수를 세어 표시합니다. 연결이 끊기면 종료 이벤트를 놓칠 수 있으므로 재연결 시 초기화합니다.

- **`browser.updated`**: `BrowserState`(1.8). `open` · `click` · `type` · `scroll` · `key` · `screenshot` · `close`를 처리한 뒤와 브라우저가 스스로 종료된 뒤(`idle_close` · `crash`)에 발행합니다. 스크린샷을 찍어도 발행되므로, 이 이벤트를 받아 스크린샷을 요청하는 클라이언트는 `last_action`이 `screenshot`이면 무시해야 합니다.

### 2.2 노드 간 통신
별도의 노드용 WebSocket(`/ws/node`)은 없습니다. 각 기기의 `kame-core`가 서로의 REST API를 호출합니다.
- **Main Host → 노드**: 등록된 `address`와 토큰으로 원격 실행 (1.6). 생존 확인은 하트비트 또는 `ping`
- **노드 → Main Host**: `GET /node`로 생존 확인, `POST /failover/resync`로 재동기화 (1.10)

### 2.3 Voice Live WS (`/ws/voice/live`)
`kame-core`가 클라이언트와 실시간 음성 모델 사이를 중계합니다. API 키는 서버에만 있고 클라이언트에는 전달하지 않습니다. 음성 설정(1.18)의 `live_backend`로 모델을 고릅니다.

| `live_backend` | 기본 모델 | 필요한 키 |
|---|---|---|
| `gemini_live` | `models/gemini-2.5-flash-native-audio-preview-12-2025` | `google` 설정 또는 `GEMINI_API_KEY` |
| `openai_realtime` | `gpt-realtime-2.1` | `openai` 설정 또는 `OPENAI_API_KEY` |

메시지는 모두 `type`이 있는 JSON 텍스트 프레임입니다.

| 클라이언트 → 서버 | 의미 |
|---|---|
| `{"type": "audio", "data"}` | Base64 PCM16 리틀 엔디언, **16kHz** 모노. 메시지당 최대 1MB |
| `{"type": "text", "text"}` | 말 대신 입력한 텍스트. 바로 답변 |
| `{"type": "end_turn"}` | 발화 종료 (마이크를 끌 때 등) |

| 서버 → 클라이언트 | 의미 |
|---|---|
| `{"type": "ready", "backend", "model", "sample_rate"}` | 준비 완료. 이때부터 오디오를 받음 |
| `{"type": "audio", "data", "sample_rate"}` | Base64 PCM16 모노, **24kHz** |
| `{"type": "speech", "mime_type", "data"}` | `audio` 대신 보내는 TTS 음성. Base64로 인코딩한 완전한 오디오 파일(문장 단위) |
| `{"type": "transcript", "role", "text"}` | 한 차례의 전체 발화 내용. `role`은 `user` \| `assistant` |
| `{"type": "interrupted"}` | 사용자가 끼어듦(Barge-in). 아직 재생하지 않은 오디오를 버려야 함 |
| `{"type": "tool_status", "name", "status", "summary"?}` | 도구 실행 상태. `status`는 `running` \| `done` |
| `{"type": "error", "message"}` | 오류. 계속할 수 없으면 이어서 연결을 닫음 |

- TTS 음성: `live_output`이 `tts`, `live_backend`가 `gemini_live`, `tts_backend`가 `browser`가 아니고, 클라이언트가 `?speech=1`로 연결한 경우에만 `speech`를 보냅니다. 그 외에는 모델 목소리(`audio`)입니다.
- 발화의 시작과 끝은 모델이 감지합니다. 설정이 꺼져 있거나 키가 없거나 30초 안에 준비되지 않으면 `error`를 보내고 연결을 닫습니다.
- 모델이 쓸 수 있는 도구:
  - `kame_ask_node(node, message)`: 다른 노드의 메인 AI에게 묻고 답을 받습니다. 180초가 지나면 작업은 그 노드의 채팅에서 계속됩니다.
  - `kame_spawn_worker(ai, prompt)`: 백그라운드 워커(1.14)를 시작합니다.

## 3. 채팅 슬래시 커맨드

`POST /sessions/:id/messages`의 내용이 아래 문법이면 AI를 호출하지 않고(0토큰) 바로 처리합니다.
- `/send @<서버> <파일 경로> [/to <저장 경로>]`: 채팅이 실행되는 노드의 파일을 `<서버>`로 보냅니다.
- `/pull @<서버> <원격 파일 경로> [/to <저장 경로>]`: `<서버>`의 파일을 가져옵니다.
- `/compact`: 오래된 메시지를 요약으로 압축합니다.

`<서버>`는 노드 ID 또는 이름입니다. 전송에 실패하면 이유를 답변으로 남깁니다. 채널 참여자 누구나 파일을 옮길 수 없도록 Discord에서는 `/send` · `/pull`을 거부합니다.

## 4. 통합 `AiProvider` & `MessengerAdapter` 트레이트

### 4.1 `AiProvider` (API · CLI · Local 공통)
```rust
#[async_trait]
pub trait AiProvider: Send + Sync {
    fn backend_type(&self) -> BackendType; // Api | Cli | Local
    async fn stream_chat(
        &self,
        req: ChatRequest,
        chunk_tx: mpsc::Sender<StreamEvent>,
    ) -> anyhow::Result<TokenUsageRecord>;
}
```
- **API**: 응답 JSON의 `usage` 필드(`input_tokens`, `output_tokens`, `cache_*`)를 기록.
- **CLI**: `claude`/`gemini`의 `--output-format stream-json`, `agy --output-format stream-json`, `codex exec --json`, `opencode run --format json`의 usage 이벤트를 파싱. 프롬프트는 stdin으로 전달.
- **Local**: Ollama/llama.cpp/vLLM 응답의 토큰 수를 기록하되 `estimated_cost_usd = 0.0` 처리.
- **단가표 (`pricing.toml`)**: 모델별 1M 토큰당 단가를 설정 파일로 분리 관리.

### 4.2 `MessengerAdapter`
```rust
#[async_trait]
pub(crate) trait MessengerAdapter: Send + Sync {
    fn platform(&self) -> &'static str;
    /// 누구의 이름으로 보내는지 확인
    async fn verify(&self, target: &MessageTarget) -> Result<String, String>;
    async fn send_message(&self, target: &MessageTarget, message: &OutgoingMessage)
        -> Result<(), String>;
}
```
- 현재 구현체는 Discord(`DiscordAdapter`)이며, Telegram · Slack은 [ROADMAP](ROADMAP.md)의 Phase 4 남은 항목입니다.
- Discord 메시지 수신은 이 트레이트와 별개로 Gateway 연결(`discord_gateway.rs`)이 맡습니다. 사용법과 봇 명령은 [1.11](#111-discord-연동)을 참고하세요.
