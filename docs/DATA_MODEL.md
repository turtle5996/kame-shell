# Data Model — kame-shell

SQLite (WAL 모드, `sqlx` 마이그레이션)를 기본 저장소로 사용합니다. 각 기기의 `kame-core`가 자신의 DB(`<데이터 폴더>/kame.db`)를 가지며, 보조 노드는 Main Host와 연결이 끊겨도 로컬 DB로 계속 동작하고 재연결 시 메시지를 동기화합니다. 시각은 모두 밀리초까지의 ISO-8601 UTC 문자열입니다.

## 1. 핵심 테이블 스키마

### `nodes` (연결된 서버 · 기기)
| 컬럼 | 타입 | 설명 |
|---|---|---|
| `id` | TEXT PK | 노드 고유 ID (예: `mac-studio`, `homeserver`, `game-pc`) |
| `name` | TEXT | 사용자 지정 표시 이름 |
| `os` | TEXT | `macos` \| `windows` \| `linux` |
| `is_main_host` | INTEGER | `1`이면 중앙 Main Host (전체 중 1대 지정) |
| `mode` | TEXT | `hub` \| `connected` \| `standalone` \| `offline` |
| `accent_color` | TEXT | 허브 UI 노드 대표 색상 HEX (예: `#38bdf8`) |
| `address` | TEXT | Tailscale/로컬 접속 주소 (직접 전송 및 페일오버용) |
| `discord_binding_json` | TEXT | 사용하지 않음. `discord_bindings` 테이블이 대신합니다 |
| `last_seen_at` | TEXT | ISO-8601 UTC (Heartbeat 기준) |
| `has_gui` | INTEGER | 데스크톱 세션 유무 (`0` \| `1`, 기본 `0`). 로컬 노드는 시작할 때마다 자동 감지 |
| `computer_use_enabled` | INTEGER | Computer Use 사용자 동의 (`0` \| `1`, 기본 `0`). `has_gui = 1`일 때만 켤 수 있음 |
| `primary_ai_profile_id` | TEXT (FK) | 노드의 메인 AI(Sun) 프로필 (nullable). 로컬 노드는 비어 있으면 탐지된 AI 중에서(`claude`, `antigravity` 우선) 지정하고, 원격 노드는 동기화한 값 사용 |
| `api_token` | TEXT | 원격 `kame-core`의 API 토큰 (nullable). 평문 저장이며 API에는 `has_api_token`으로만 노출 |

### `projects` & `worktrees` (프로젝트 · 워크트리)
| 테이블 | 주요 컬럼 | 비고 |
|---|---|---|
| `projects` | `id`, `node_id` (FK), `name`, `root_path`, `kind` (`git` \| `folder`), `default_branch`, `default_ai_profile_id` (FK, nullable), `created_at` | `node_id` 미지정 시 **Main Host의 `node_id`가 기본값**. `default_ai_profile_id`는 프로젝트에 연결된 기본 AI |
| `worktrees` | `id`, `project_id` (FK), `branch`, `path`, `status` (`active` \| `archived`), `created_at` | 프로젝트별 격리 작업 브랜치. 워커가 `worktree_name`으로 만들면 등록됩니다 |

### `ai_profiles` (AI 프로필 — 기존 `bots` 확장)
| 컬럼 | 타입 | 설명 |
|---|---|---|
| `id` | TEXT PK | 프로필 ID (예: `claude-main`, `gemini-fast`, `local-qwen`). 원격 노드에서 동기화한 것은 `<node_id>:<profile_id>` |
| `name` | TEXT | 허브 UI에 표시되는 사용자 지정 명칭 |
| `color` | TEXT | AI 고유 식별 색상 HEX (예: Claude `#f59e0b`, Gemini `#38bdf8`, Local `#a855f7`) |
| `backend_type` | TEXT | `api` \| `cli` \| `local` |
| `provider` | TEXT | `anthropic` \| `google` \| `openai` \| `claude-cli` \| `gemini-cli` \| `codex-cli` \| `agy-cli` \| `opencode-cli` \| `ollama` \| `llamacpp` \| `vllm` \| `mlx` |
| `model` | TEXT | 기본 모델명 |
| `default_node_id` | TEXT | 실행 노드. 미지정 시 프로필을 만든 서버 자신이며, 이전 버전의 `NULL` 값은 시작할 때 채웁니다. Main Host를 바꿔도 변하지 않습니다 |
| `voice_id` | TEXT | TTS 응답에 사용할 음성 ID (nullable) |
| `home_dir` | TEXT | 프로필 폴더 (nullable). `SOUL.md`와 `MEMORY.md`는 항상 2장의 경로에 저장 |
| `base_url` | TEXT | 엔드포인트 재정의 (OpenAI 호환 서버 등, nullable) |
| `messenger_bindings` | TEXT (JSON) | 사용하지 않음 (기본 `[]`). Discord 연결은 `discord_bindings`에 저장 |
| `role_title`, `role_description` | TEXT | AI의 역할과 설명 (nullable). 시스템 프롬프트에 포함 |
| `permission_mode` | TEXT | CLI AI의 도구 권한 `safe` \| `auto_approve`. `NULL`이면 `KAME_PERMISSION_MODE`를 따름 |

- 설치된 CLI와 설정된 API 공급자만 자동으로 연결합니다. 하나도 없으면 아무 프로필도 추가하지 않습니다. 수정한 프로필은 덮어쓰지 않습니다 (`PROTOCOL.md` 1.4).
- 동기화한 프로필은 `default_node_id`가 해당 노드이고 `home_dir`은 비어 있으며, 노드를 삭제하면 함께 삭제됩니다 (`PROTOCOL.md` 1.3).

### `provider_configs` (AI 공급자 설정)
| 컬럼 | 타입 | 설명 |
|---|---|---|
| `provider` | TEXT PK | `anthropic` \| `google` \| `openai` \| `claude-cli` \| `gemini-cli` \| `codex-cli` \| `agy-cli` \| `opencode-cli` \| `ollama` |
| `api_key` | TEXT | API 키 (nullable). 평문 저장이므로 DB 파일은 소유자만 읽을 수 있게 생성(`0600`, Unix). API 응답에는 마스킹해서만 노출 |
| `base_url` | TEXT | 엔드포인트 재정의 (nullable) |
| `cli_path` | TEXT | CLI 실행 파일 경로 (nullable, 없으면 자동 탐색) |
| `default_model` | TEXT | 프로필에 모델이 없을 때 사용할 모델 (nullable) |
| `updated_at` | TEXT | 마지막 변경 시각 |

값이 없으면 환경 변수로 대체됩니다.

### `sessions` & `messages` (대화 세션)
- `sessions`: `id`, `ai_profile_id` (FK), `node_id` (FK), `project_id` (nullable), `worktree_id` (nullable), `model` (nullable, 프로필 기본 모델 재정의), `effort` (nullable, `low` | `medium` | `high` | `max`), `source`, `external_thread_id`, `remote_session_id`, `created_at`, `updated_at`
  - `source`: `ui` | `voice` | `discord` | `automation` | `worker` | `remote`(다른 서버가 맡긴 대화). CHECK 제약은 없습니다.
  - `external_thread_id`: 이어서 대화할 외부 스레드. 예: `discord:<node>:<channel>`, `voice:<node>`
  - `remote_session_id`: 원격 노드가 실행하는 대화의 그쪽 세션 ID
- `messages`: `id`, `session_id` (FK, 세션과 함께 삭제), `role` (`user` | `assistant` | `tool` | `system`), `content`, `input_modality` (`text` | `voice`), `attachments_json`, `synced_at` (Main Host로 보낸 시각, 미전송이면 `NULL`), `created_at`

### `file_transfers` (노드 간 파일 공유 · 전송 이력)
| 컬럼 | 타입 | 설명 |
|---|---|---|
| `id` | TEXT PK | 전송 작업 ID |
| `source_node_id` | TEXT | 출발 노드 ID |
| `target_node_id` | TEXT | 도착 노드 ID |
| `source_path` | TEXT | 원본 경로 |
| `target_path` | TEXT | 저장 경로 |
| `size_bytes` | INTEGER | 파일 크기 |
| `sha256` | TEXT | 무결성 검증 해시 |
| `status` | TEXT | `queued` \| `transferring` \| `completed` \| `failed`. 서버가 재시작되면 진행 중이던 전송은 `failed` |
| `triggered_by` | TEXT | `chat_command` \| `natural_lang` \| `ui_drag` \| `cli` |
| `created_at` | TEXT | 생성 시각 |

### `failover_config` (상위 Main Host)
한 행(`id = 'default'`)만 있으며, 이 서버가 보조 노드일 때 따라갈 Main Host를 저장합니다 (`PROTOCOL.md` 1.10).

| 컬럼 | 타입 | 설명 |
|---|---|---|
| `id` | TEXT PK | 항상 `default` |
| `main_host_url` | TEXT | Main Host 주소. `NULL`이면 이 서버가 허브 |
| `main_host_token` | TEXT | Main Host의 API 토큰. 응답에는 `has_main_host_token`으로만 노출 |
| `heartbeat_interval_secs` | INTEGER | 확인 간격 (기본 `3`) |
| `heartbeat_timeout_secs` | INTEGER | 단독 모드로 전환하기까지의 시간 (기본 `10`) |
| `auto_standalone` | INTEGER | 감시와 자동 전환 여부 (`0` \| `1`, 기본 `1`) |
| `updated_at` | TEXT | 마지막 변경 시각 |

### `discord_bindings` (노드별 Discord 연결)
| 컬럼 | 타입 | 설명 |
|---|---|---|
| `node_id` | TEXT PK (FK) | 노드. 노드와 함께 삭제 |
| `mode` | TEXT | `webhook` \| `bot_token` |
| `webhook_url`, `bot_token` | TEXT | 비밀 값. API 응답에는 마스킹해서만 노출 |
| `channel_id` | TEXT | 봇이 사용할 채널 (nullable) |
| `enabled` | INTEGER | `0` \| `1` (기본 `1`) |
| `updated_at` | TEXT | 마지막 변경 시각 |

### `automations` & `automation_runs` (자동화)
- `automations`: `id`, `name`, `node_id` (FK), `ai_profile_id` (FK), `enabled`, `trigger_type` (`cron` | `once` | `webhook`), `schedule` (nullable), `prompt`, `notify_discord`, `last_run_at`, `next_run_at` (활성 자동화가 시각을 기다릴 때만 존재), `created_at`
- `automation_runs`: `id`, `automation_id` (FK, 자동화와 함께 삭제), `status` (`running` | `completed` | `failed`), `output_summary`, `started_at`, `finished_at`. 자동화마다 `running`은 하나만 허용합니다(부분 고유 인덱스).

### `tasks` (작업 보드)
| 컬럼 | 타입 | 설명 |
|---|---|---|
| `id` | TEXT PK | 카드 ID. 워커의 카드는 `workers.id`와 같음 |
| `title`, `prompt` | TEXT | 제목과 AI에게 맡길 내용 |
| `status` | TEXT | `todo` \| `running` \| `review` \| `done` \| `failed` |
| `node_id` | TEXT (FK) | 작업할 노드 |
| `ai_profile_id`, `project_id` | TEXT (FK) | 담당 AI와 프로젝트 (nullable) |
| `backend_type` | TEXT | 담당 AI의 `api` \| `cli` \| `local` (nullable) |
| `summary` | TEXT | 결과 요약 (nullable) |
| `created_at`, `started_at`, `finished_at` | TEXT | 생성 · 시작 · 종료 시각 |
| `parent_session_id`, `parent_task_id`, `worktree_id`, `role`, `override_model` | TEXT | 하위 에이전트 트리용으로 예약. 현재 API는 사용하지 않음 |

### `workers` (백그라운드 AI 워커)
| 컬럼 | 타입 | 설명 |
|---|---|---|
| `id` | TEXT PK | 워커 ID |
| `title` | TEXT | 제목 |
| `status` | TEXT | `running` \| `done` \| `failed` \| `canceled` |
| `node_id`, `ai_profile_id` | TEXT | 실행 노드와 AI |
| `project_id`, `worktree_path` | TEXT | 프로젝트와 워크트리 경로 (nullable) |
| `output`, `error` | TEXT | AI의 답변 또는 실패 이유 (nullable) |
| `started_at`, `finished_at` | TEXT | 시작 · 종료 시각 |

외래 키가 없으므로 카드를 옮기거나 지워도 결과가 남습니다.

### `voice_settings` (음성 시스템 설정)
한 행(`id = 'default'`)만 있습니다. 값의 의미는 `PROTOCOL.md` 1.18을 참고하세요.

| 컬럼 | 타입 | 설명 |
|---|---|---|
| `id` | TEXT PK | `default` |
| `stt_backend` | TEXT | `browser` \| `local_whisper` \| `openai_api` \| `google_api` |
| `tts_backend` | TEXT | `browser` \| `macos_say` \| `local_piper` \| `openai_api` \| `edge_tts` \| `custom_http` \| `custom_cmd` |
| `voice_mode` | TEXT | `push_to_talk` \| `hands_free_vad` \| `off` |
| `auto_speak_reply` | INTEGER | AI 답변 자동 음성 출력 여부 (`0` \| `1`) |
| `language` | TEXT | `ko` \| `en` \| `auto` |
| `voice_id` | TEXT | TTS 음성 (nullable) |
| `speech_rate` | REAL | 말하기 속도 (기본 `1.25`) |
| `custom_tts_url`, `custom_tts_cmd` | TEXT | 사용자 지정 TTS 주소와 명령 (nullable) |
| `live_backend` | TEXT | `off`(기본) \| `gemini_live` \| `openai_realtime` |
| `live_model` | TEXT | 실시간 음성 모델 (nullable) |
| `live_output` | TEXT | `model`(기본) \| `tts`: Gemini Live 답변을 TTS 설정의 목소리로 읽을지 여부 |

컬럼 기본값과 달리 서버는 첫 사용 시 `stt_backend = 'browser'`, `tts_backend`는 macOS에서 `macos_say`, 그 외에는 `browser`로 행을 만듭니다.

### `token_usage` (토큰 · 비용)
`id`, `ai_profile_id`, `node_id`, `session_id` (nullable), `task_id` (nullable, 현재 기록하지 않음), `backend_type`, `provider`, `model`, `input_tokens` (캐시 제외), `output_tokens`, `cache_read_tokens`, `cache_write_tokens`, `estimated_cost_usd` (`local`은 항상 `0.0`), `created_at`

### `quota_snapshots` (CLI 구독 한도)
CLI가 마지막으로 알려 준 한도입니다 (`PROTOCOL.md` 1.17). 기본 키는 (`provider`, `bucket_id`)입니다.

| 컬럼 | 타입 | 설명 |
|---|---|---|
| `provider`, `bucket_id` | TEXT | 공급자와 한도 ID |
| `label` | TEXT | 표시 이름 |
| `window` | TEXT | `5h` \| `weekly` |
| `remaining_percent` | REAL | 남은 비율 (0~100) |
| `reset_at` | TEXT | 초기화 시각 (nullable) |
| `updated_at` | TEXT | CLI가 알려 준 시각. 로그에서 찾은 시각이 아님 |

### `core_meta` (서버 메타데이터)
`key` (PK), `value`. 이 서버가 실행 중인 노드의 ID(`local_node_id`)를 저장합니다.

### `checkpoints`, `permission_requests`, `permission_allowlist` (0016 예정)
`0016_checkpoints_and_approvals.sql`에서 추가될 테이블입니다 (`PROTOCOL.md` 1.19).

- `checkpoints`: `id` (PK), `project_id` (FK, 프로젝트와 함께 삭제), `label`, `git_ref`, `head_sha`, `changed_files` (INTEGER, 기본 `0`), `created_at`
- `permission_requests`: `id` (PK), `session_id` (FK, 세션과 함께 삭제), `node_id`, `ai_profile_id`, `tool_name`, `prompt`, `status` (`pending` | `allowed` | `always_allowed` | `denied`), `created_at`, `decided_at` (nullable)
- `permission_allowlist`: `ai_profile_id`, `tool_name`, `created_at`. 기본 키는 (`ai_profile_id`, `tool_name`)

### 마이그레이션 이력
| 파일 | 내용 |
|---|---|
| `0001_initial.sql` | `core_meta`, `nodes`, `projects`, `worktrees`, `ai_profiles`, `sessions`, `messages`, `tasks`, `file_transfers`, `voice_settings`, `token_usage` |
| `0002_gui_and_project_agent.sql` | `nodes.has_gui` · `computer_use_enabled`, `projects.default_ai_profile_id` |
| `0003_settings_and_sun_ai.sql` | `nodes.primary_ai_profile_id`, `provider_configs` |
| `0004_node_api_token.sql` | `nodes.api_token` |
| `0005_profile_roles.sql` | `ai_profiles.role_title` · `role_description` |
| `0006_failover_resync.sql` | `failover_config`, 미전송 메시지 인덱스 |
| `0007_discord_and_automations.sql` | `discord_bindings`, `automations`, `automation_runs` |
| `0008_external_threads.sql` | `sessions.remote_session_id` (기존 `external_thread_id` 값을 이동) |
| `0009_task_board.sql` | `tasks` 재구성 (`title`, `project_id`, `created_at`, 상태 제약) |
| `0010_effort_and_permission_mode.sql` | `sessions.effort`, `ai_profiles.permission_mode` |
| `0011_workers.sql` | `workers` |
| `0012_voice.sql` | `voice_settings.voice_id` |
| `0013_voice_extensibility.sql` | `voice_settings.speech_rate` · `custom_tts_url` · `custom_tts_cmd` |
| `0014_quota_snapshots.sql` | `quota_snapshots` |
| `0015_voice_live.sql` | `voice_settings.live_backend` · `live_model` |
| `0016_checkpoints_and_approvals.sql` (예정) | `checkpoints`, `permission_requests`, `permission_allowlist` |

## 2. 데이터 폴더 구조

위치는 `KAME_DATA_DIR` 또는 OS별 사용자 데이터 폴더의 `kame-shell/`입니다 (macOS `~/Library/Application Support`, Windows `%APPDATA%`, Linux `~/.local/share`).

```text
<데이터 폴더>/
├── kame.db                  # SQLite
├── token                    # 이 서버의 API 토큰
├── kame.env                 # API 키, KAME_PERMISSION_MODE 등 (선택)
├── profiles/<profile-id>/
│   ├── SOUL.md              # 페르소나 및 행동 지침
│   └── MEMORY.md            # 장기 기억 (AI가 직접 수정 가능)
├── inbox/                   # 다른 노드에서 받은 파일
├── attachments/             # 채팅 첨부 파일
├── voices/                  # Piper 음성 모델
└── discord-voice-bridge/    # 소스 코드 없이 설치했을 때의 음성 브리지
```
