# 명령 채널 고정 크기 설계 (2026-11-30)

- 상태: 설계 승인(사용자 "승인해", 2026-11-30)
- 결정(사용자, 2026-11-30)
  - "명령 채널 고정 크기 설계 시작해"
  - 가득 찼을 때 처리 "A로 해": 상태 명령은 버리고(화면이 다시 보냄) 재생·정지는 거절해 오류로 남긴다, 보내는 쪽은 멈추지 않는다.
  - 방법 "1번으로 하고 문자열도 같이 고쳐": crossbeam 고정 크기 큐 + 위치 명령의 문자열 제거.
  - 검토 뒤 "1번은 바꾼 방식으로, 2번도 같이 고쳐": 엔진이 멈춘 동안에도 상태 명령은 큐에 넣고(위치 명령만 예외), 끝 1024칸은 재생·정지 전용(5.2). 정리 스레드 큐의 콜백 잠금도 함께 고친다(5.5).
- 근거 기록: `docs/HANDOFF.md` 8번 "오디오 스레드 3법칙" 줄의 ①(명령 채널), 19번 "다음 할 일"(명령 채널 고정 크기 — 엔진 구조라 Main이 설계부터)
- 범위: Rust 엔진(`rust/src/core/state.rs`, `rust/src/api/*.rs`, `rust/src/osc/listener.rs`, `rust/src/core/group_start.rs`, `rust/src/common/commands.rs`, `rust/src/audio/engine.rs`, `rust/src/audio/mixer.rs`)과 시험. 화면(Dart)·FRB API 함수 모양·`config.json` 구조는 바꾸지 않는다.

## 1. 왜 하는가

오디오 스레드 1·2법칙(콜백 안 할당·해제·잠금 금지)을 지키기 위해서다.

- **명령 큐의 해제**: 화면·OSC 등이 오디오 콜백에 보내는 명령 큐(`GLOBAL_STATE.command_sender`/`command_receiver`)는 crossbeam의 크기 제한 없는 큐(`crossbeam_channel::unbounded()`, `core/state.rs` `GlobalEngineState::new`)다. 명령 31개짜리 블록을 이어 붙이는 구조라(`flavors/list.rs` `BLOCK_CAP = LAP - 1 = 31`), 꺼내는 쪽(오디오 콜백, `AudioEngine::process_commands`의 `try_recv`)이 블록을 다 읽을 때마다 그 블록을 해제한다(`Block::destroy` → `Box::from_raw` drop). 명령 약 31개마다 콜백 안에서 힙 해제가 한 번 일어난다. 지금 시험(`tests/test_audio_thread_no_heap.rs` `ops_for_command`)은 명령 하나를 크기 4짜리 고정 큐(`bounded(4)`)로 보내 재므로 이것을 잡지 못한다.
- **위치 명령의 문자열**: `AudioCommand::UpdateSoundSourcePosition { sound_id: String, .. }`의 문자열은 콜백이 명령을 다 쓰고 버릴 때 해제된다.
- **정리 스레드 큐의 잠금**: 콜백은 다 쓴 인스턴스·버퍼·표를 정리 스레드로 `try_send`한다(`gc_sender`, `buf_gc_tx`, `spatial_gc_tx`). 정리 스레드 셋은 `recv()`로 잠들어 기다린다(`audio/engine.rs` 402줄 근처, `audio/mixer.rs` 234~246줄). crossbeam 고정 크기 큐는 보낼 때 잠든 받는 쪽을 깨우려고 `receivers.notify()`를 부르고, 잠든 받는 쪽이 있으면 내부 `Mutex`를 잡는다(`waker.rs` `SyncWaker::notify`: `is_empty`가 거짓일 때 `inner.lock()`). 정리 스레드는 거의 늘 잠들어 있으므로, 콜백이 정리 큐에 보낼 때마다(디스크 스트리밍 묶음마다 `mixer.rs` 690·1182줄, 명령 처리 중 `engine.rs` 780·923~1001·1116줄, 연결 표 `mixer.rs` 431·1170줄, 인스턴스 `mixer.rs` 1197줄) 잠금을 잡는다.
- 위 crossbeam 내부 근거는 이 PC 레지스트리의 0.5.15 소스로 읽었다. `Cargo.lock`은 **0.5.16**을 고정한다(`Cargo.toml`은 "0.5.15"). 구현 첫 단계에서 0.5.16 소스로 같은 구조인지 다시 확인한다(9절).

## 2. 지금 구조

- 보내는 곳 35군데(모두 `command_sender.send(..)`, 결과는 대부분 `let _ =`로 버림)
  - `api/simple.rs` 32곳: 재생(`play_track_from_in` — 방 음량 `SetMasterVolume`을 `PlayTrack` 바로 앞에 함께 보냄, 501~506줄 근처), 정지(`api_stop_track`·`stop_all`), 방 비우기(`api_clear_room`·`clear_room_and_advance`), 상태(음량·뮤트·트랙 출력·연결 표·채널 지연·EQ·튜닝·공간 설정·리버브·LFE·크로스오버·바이노럴·반사 믹스·위치), `api_get_config`의 튜닝 일괄 적용, `resync_routing`
  - `api/acoustics.rs` 1곳(리버브 값), `core/group_start.rs` 1곳(그룹 시작·취소), `osc/listener.rs` 1곳(OSC 트래킹 위치 `UpdateTrajectoryPosition`, OSC 패킷마다 하나)
- 꺼내는 곳
  - 오디오 콜백: `AudioEngine::begin_callback` → `process_commands`, 콜백마다 큐를 다 비운다(`while let Ok(cmd) = rx.try_recv()`).
  - 오디오 밖: 엔진 재시작 때 `core/restart_resume.rs` `take_snapshot`(큐를 비우며 재생 명령을 재개 항목으로), 대기·실패로 들어갈 때 `absorb_queued_plays`(같음, `core/engine_keeper.rs` `apply_failure`가 부름). 상태 명령은 여기서 버리고, 엔진이 다시 열리면 Dart 재동기화가 다시 보낸다.
- 엔진이 다시 열릴 때의 순서(검토에서 확인)
  - `api/simple.rs` 엔진 시작: 스트림이 열리면 `ENGINE_ACTIVE = true`(1334줄 근처) → 첫 콜백(`ENGINE_INIT_SIGNAL`)을 10ms 간격으로 기다림 → 시작 결과를 돌려줌. 유지자 상태가 대기에서 실행으로 바뀌는 것은 그 결과를 받은 뒤(`engine_keeper.rs` `settle` → `apply_success` → `publish`).
  - 장치 이벤트 스레드는 `api_is_engine_ready()`(`ENGINE_ACTIVE` && `ENGINE_INIT_SIGNAL`)를 100ms마다 보고 "EngineReady"를 보낸다(1715줄 근처). Dart는 이를 받자마자 재동기화한다(`lib/main.dart` 212~214줄 근처, 여러 API가 `frb(sync)`). 곧이어 오는 "EngineRestarted"에서는 500ms 안이면 다시 하지 않는다(`lib/core/state/engine_resync.dart` `RestartResyncGate`).
  - 즉 재동기화 명령은 유지자 상태가 아직 "대기"일 때 올 수 있다. 유지자 상태로 상태 명령을 거르면 이것이 버려진다 — 그래서 상태 명령은 유지자 상태로 거르지 않는다(5.2).
- Dart 재동기화(`resyncEngineStateToBackend`)가 다시 보내는 것은 공간 설정·채널별 팬 트림·리버브 센드·초기반사 믹스·채널 튜닝·공간 리버브·베이스 매니지먼트뿐이다. 뮤트·바이노럴은 Rust 전역에도 적어 새 믹서가 읽지만(`api_set_master_mute`, `api_set_binaural_enabled`), 방 음량(`api_set_master_volume`) 등은 큐에만 있다. 엔진이 멈춘 동안 상태 명령을 버리면 이런 값이 사라진다 — 그래서 멈춘 동안에도 넣는다(5.2).
- 장치를 기다리거나 실패한 동안(`engine_keeper::accepts_play()`가 거짓): 재생 명령은 이미 큐에 넣지 않고 오류로 돌려준다(유지 스레드 설계 D11, `reject_if_engine_down`). 상태 명령은 엔진이 다시 열릴 때까지 큐에 쌓인다 — 고정 크기가 되면 미리 잡은 칸 안에서만 쌓이므로 메모리는 늘지 않는다.
  - 관련 가설(확인 안 함): HANDOFF 6번 "장치 대기 중 증가(시간당 약 0.11MB)"의 원인 후보다. 고정 크기로 바꾸면 이 경로는 막힌다. 확인은 6번 조사에서 한다(이 설계의 완료 조건이 아님).
- 위치 명령의 문자열 `sound_id`는 콜백에서 "global_trajectory"·"trajectory"와 같은지만 본다. 같으면 궤적이 없을 때 새로 만들고, 다르면 궤적이 있을 때만 위치를 옮긴다(`audio/engine.rs` `UpdateSoundSourcePosition` 처리). Dart에서 이 API(`api_update_sound_source_position`)를 부르는 곳은 지금 없다(생성된 바인딩만 있음). `Trajectory::default()`는 할당하지 않는다(`common/config.rs` 47~52줄).

## 3. 목표 · 하지 않을 것 · 실패로 볼 것

- 목표
  - 명령 큐가 콜백 안에서 힙을 잡거나 풀지 않는다(명령을 많이 보내도 0회, 시험으로 잰다).
  - 위치 명령이 콜백 안에서 문자열을 풀지 않는다.
  - 콜백이 명령 큐·정리 큐 때문에 잠금을 잡지 않는다.
  - 보내는 쪽(화면 API·OSC·유지자·그룹 시작)은 큐가 가득 차도 절대 기다리지 않는다.
  - 엔진이 멈춘 동안 큐가 미리 잡은 칸보다 자라지 않는다.
- 하지 않을 것
  - 명령을 사건·연속 값으로 나누기(방법 3), rtrb로 바꾸기(방법 2).
  - FRB API 함수의 인자·반환 모양 바꾸기(코드 생성 없음), Dart 변경.
  - 재시작·대기 때 큐를 비우는 규칙(`take_snapshot`·`absorb_queued_plays`)과 재동기화 규칙 바꾸기.
- 실패로 볼 것(돌아가도 실패)
  - 화면이나 OSC 스레드가 큐 때문에 멈춘다(어느 경로든 blocking `send`가 남는다).
  - 재생·정지가 흔적 없이 사라진다(거절이면 반드시 호출한 쪽 오류 또는 로그가 남는다).
  - 엔진 재시작·장치 복귀 뒤 설정이 화면과 다르다(재동기화 명령이 버려진다).
  - 소리가 바뀐다(같은 명령 순서면 출력이 전과 같아야 한다).
  - 콜백 안에 잠금이 남는다(명령 큐·정리 큐의 crossbeam 깨우기 잠금).

## 4. 제약

- 오디오 스레드 3법칙. crossbeam 고정 크기 큐는 보내기·받기 뒤에 상대편을 깨우는 `notify()`를 부르고, **잠든 상대편이 있을 때만** 내부 `Mutex`를 잡는다. 그래서
  - 명령 큐: blocking `send()`가 한 곳이라도 남으면(보내는 쪽이 잠듦) 콜백의 `try_recv`가 잠금을 잡을 수 있다 → 모든 보내기는 `try_send`, 보내는 쪽은 바깥에서 직접 못 쓰게 막는다(5.2). 명령 큐의 받는 쪽도 `recv()`로 잠들면 안 된다(지금 운영 코드는 모두 `try_recv`).
  - 정리 큐: 받는 쪽이 `recv()`로 잠들면 콜백의 `try_send`가 잠금을 잡는다 → 정리 스레드는 잠들어 기다리지 않는다(5.5).
- 고정 크기 큐는 처음에 "칸 수 × 칸 크기"를 한 번에 잡는다(`array.rs` `with_capacity`). 재생 명령은 트랙 인스턴스(`SoundInstance`)를 값으로 싣는다(1.3.6에서 Box를 뺀 결정 — 콜백에서 Box를 풀지 않으려고). 칸 크기는 가장 큰 명령의 크기다.
- 운영 코드에서 `unwrap()` 금지, Rust 주석·문서는 한국어, 외과적 변경.
- macOS·Windows 공용 엔진 코드.

## 5. 설계

### 5.1 방법(사용자 선택 "1번")

| 방법 | 내용 | 버린 이유 |
|---|---|---|
| **1. crossbeam 고정 크기 큐(채택)** | 같은 라이브러리의 `bounded(N)`(미리 잡은 배열). 보내기를 함수 하나로 모아 `try_send`만 쓴다. 여러 스레드가 보내고 오디오 밖 스레드가 비우는 지금 쓰임새를 그대로 받는다. | — |
| 2. rtrb 링 버퍼 | 이 프로젝트의 무잠금 SPSC. | 보내는 스레드가 여럿이고 재시작 때 오디오 밖에서 비우므로, 보내는 쪽 잠금과 비우기 재설계가 필요하다. 1보다 나은 점이 없다. |
| 3. 사건 큐 + 마지막 값 칸 | 재생·정지는 큐, 위치처럼 계속 바뀌는 값은 마지막 값만 남는 칸. | 몰릴 때 마지막 위치를 잃지 않지만, 믹서 명령 처리를 크게 고친다. 지금은 과하다. |

### 5.2 큐와 보내기 함수

- 큐: `crossbeam_channel::bounded::<AudioCommand>(COMMAND_QUEUE_CAPACITY)`.
  - `COMMAND_QUEUE_CAPACITY = 4096`, 그중 끝 `EVENT_RESERVE = 1024`칸은 사건 명령(아래) 전용(Main 판단). 콜백이 21ms마다 큐를 다 비우므로 엔진이 도는 동안 3072개가 쌓이려면 한 블록 사이에 몰려야 한다. Dart 재동기화·튜닝 일괄 적용은 명령 몇 개~수십 개다. 64~256채널로 늘려도 채널별 명령은 수백 개다.
  - 미리 잡는 메모리 = 4096 × `size_of::<AudioCommand>()`(+ 칸마다 스탬프 8바이트). 구현 첫 단계에서 `size_of::<AudioCommand>()`와 `size_of::<SoundInstance>()`를 재서 이 문서에 기록한다. 8MB를 넘으면 진행하지 말고 Main에 보고한다.
- 큐를 한 구조로 감싼다(이름은 빌더 판단, 예: `CommandQueue`). `new(capacity, reserve)`로 만들 수 있어야 시험이 작은 큐로 가득 찬 경우를 잰다. `GLOBAL_STATE`는 위 값으로 하나를 갖는다.
  - 보내는 쪽(`Sender`)은 이 구조 밖으로 내보내지 않는다. 지금 `pub command_sender` 필드는 없애고 `GLOBAL_STATE.send_command(cmd)`(또는 같은 뜻의 함수)만 둔다.
  - 받는 쪽(`command_receiver`)은 지금처럼 공개로 둔다(재시작 비우기와 시험이 `try_recv`로 쓴다). 콜백에 넘기는 복제(엔진 시작의 `command_receiver.clone()`)도 그대로다.
- 명령의 세 등급(분류 함수는 `AudioCommand`에 하나, 빌더 판단)
  - **사건**: `PlayTrack`, `StopTrack`, `StopAll`, `StartGroup`, `CancelGroup`, `ClearRoom`, 그리고 재생 경로(`play_track_from_in`)가 `PlayTrack`과 함께 보내는 방 음량 `SetMasterVolume`(Main 판단 — 재생만 들어가고 그 방 음량이 빠져 옛 `room_volumes` 값이 남는 일을 막는다, `mixer.rs` 493~499줄 근처). 사건 등급은 명령 종류가 아니라 보내는 경로가 정한다 — 같은 `SetMasterVolume`이라도 `api_set_master_volume`에서 보내면 상태다. `send_command`에 등급을 넘기거나 사건용 함수를 따로 둔다(빌더 판단).
  - **위치**: `UpdateTrajectoryPosition`, `UpdateSoundSourcePosition` — 계속 들어오는 값.
  - **상태**: 나머지 전부.
- `send_command` 규칙(처리 방식 A + 검토 뒤 사용자 결정)

| 상황 | 상태 명령 | 위치 명령 | 사건 명령 |
|---|---|---|---|
| 큐 길이 < 4096 − 1024 | 넣음 | 엔진이 돌 때(`ENGINE_ACTIVE`)만 넣음, 아니면 넣지 않음(로그 없음, 셈) | 넣음 |
| 4096 − 1024 ≤ 큐 길이 < 4096 | 버림, 로그(5.3), 호출한 쪽에는 지금처럼 성공 | 버림(로그 없음, 셈) | 넣음 |
| 큐가 가득 참 | 버림, 로그 | 버림 | **거절**: `Err(QueueFull)` — 결과를 돌려주는 API는 `AtmosError`로(OSC 답·화면 오류), 아니면 로그 |

  - 엔진이 멈춘 동안(사용자 정지·재시작·장치 대기·실패)도 상태·사건 명령은 위 표대로 넣는다(지금과 같은 동작, 칸 수 안에서). 재생은 장치 대기·실패 동안 지금처럼 앞에서 `reject_if_engine_down`이 거절한다(D11, 바꾸지 않음).
  - 위치 명령을 `ENGINE_ACTIVE`로 거르는 이유: OSC 트래킹이 초당 100번이면 엔진이 멈춘 40초에 4096칸을 채운다. 위치는 다음 패킷이 곧 새 값을 주므로 버려도 된다. `ENGINE_ACTIVE`는 스트림이 열린 뒤 첫 콜백 전에 참이 되므로(2절) 엔진이 다시 열린 뒤의 위치는 들어간다.
  - 큐 길이는 `Sender::len()`으로 본다. 길이 확인과 넣기 사이에 다른 스레드가 넣을 수 있어 예약 칸 경계는 몇 칸 어긋날 수 있다 — 허용(보내는 스레드 수만큼).
  - 사건 명령이 거절되는 것은 엔진이 큐를 비우지 못하는 채로 사건이 1024개 넘게 쌓였을 때뿐이다. 정지·방 비우기는 큐에 넣기 전에 재생 목록·재개 대기·정지 카운터를 이미 바꾼다(`api/simple.rs` 760~776·785~818·825~857·912~919줄 근처). 거절돼도 이 기록은 되돌리지 않고 오류·로그만 남긴다(Main 판단 — 그때는 엔진이 큐를 비우지 못하는 상태라 소리도 나지 않고, 다음 재시작의 `take_snapshot`이 재생 목록 기준으로 정리한다).
  - 재생이 거절될 때는 그 앞에서 한 일(재생 목록에 id 넣기, 그룹 대기 표시 등)이 남지 않게 되돌린다 — 대기 중 재생 거절(`reject_if_engine_down` 두 번째 검사)과 같은 정리.
- 35군데를 모두 이 함수로 바꾼다. 시험 파일(`tests/stress_test.rs` 등)의 `command_sender.send`도 바꾼다.

### 5.3 로그

- 상태 명령을 버리거나 사건 명령을 거절한 첫 번째는 바로 한 줄(`GLOBAL_STATE.log`, 보내는 쪽 스레드에서 — 콜백이 아님): 이유와 명령 종류.
- 그 뒤로는 세기만 하고 10초에 한 번 이하로 묶어 적는다: "명령 큐가 가득 차 상태 명령 N개를 버리고 재생·정지 M개를 거절했다(최근 10초)". 위치 명령을 넣지 않거나 버린 것은 로그 없이 센다(정상 동작이라 로그를 채우지 않는다). 세는 값은 원자형.
- 문구는 기존 로그처럼 한국어.

### 5.4 위치 명령의 문자열

- `AudioCommand::UpdateSoundSourcePosition { sound_id: String, x, y, z }` → `{ create_trajectory: bool, x, y, z }`(이름은 빌더 판단). API 함수 `api_update_sound_source_position(sound_id: String, ..)`의 모양은 그대로 두고, 그 안(오디오 밖)에서 `sound_id`가 "global_trajectory"·"trajectory"인지를 bool로 바꿔 보낸다. 콜백 처리 결과는 지금과 같다.

### 5.5 정리 스레드는 잠들어 기다리지 않는다

- 정리 스레드 셋(`audio/engine.rs`의 인스턴스 정리 `gc_rx`, `audio/mixer.rs` `AudioMixer::new`의 `buf_gc_rx`·`spatial_gc_rx`)의 `while let Ok(x) = rx.recv()`를 "있으면 다 꺼내 버리고, 비었으면 짧게 쉬고, 보내는 쪽이 모두 사라지면 끝" 반복으로 바꾼다: `try_recv` → `Ok`면 버림(인스턴스 정리의 기존 일 — 재생 목록 id 지우기 등 — 그대로), `Empty`면 `sleep(GC_POLL_INTERVAL)`, `Disconnected`면 끝.
  - `GC_POLL_INTERVAL = 10ms`(Main 판단). 스레드 셋이 초당 100번씩 깨는 비용은 무시할 만하다. 정리가 최대 10ms 늦어지는 것은 메모리 해제 시점만 늦출 뿐이다(큐 칸: 인스턴스 8192, 버퍼 65536, 표 1024 — 10ms에 이만큼 쌓이지 않는다).
  - 받는 쪽이 잠들지 않으므로 콜백의 `try_send` 뒤 `notify()`가 잠금을 잡지 않는다.
- 엔진 시험·오프라인 렌더(`audio/offline.rs`, 콜백 아님)의 다른 crossbeam 큐는 바꾸지 않는다.

## 6. 시험(실패하는 시험 먼저)

1. **큐가 콜백에서 힙을 풀지 않는다**: 운영 코드와 같은 생성 경로로 만든 큐에 가벼운 상태 명령 100개를 무장 전에 넣고, `AudioEngine::begin_callback`이 다 비우는 동안 힙 연산 0회. 생성 함수를 먼저 만들어 지금처럼 `unbounded()`를 돌려주게 한 상태에서 실패를 본 뒤 `bounded`로 바꾼다. (`tests/test_audio_thread_no_heap.rs`에 추가)
2. **위치 명령이 콜백에서 문자열을 풀지 않는다**: 지금 모양(`sound_id: "global_trajectory".into()`)으로 `ops_for_command`가 0이 아님을 먼저 보고, 모양을 바꾼 뒤 0회. 궤적이 없을 때·있을 때 두 경우.
3. **가득 차도 보내는 쪽은 멈추지 않는다**: 작은 큐(예: 8칸, 예약 2칸)를 소비자 없이 채우며 — 예약 경계까지 상태 명령은 들어가고, 경계부터 상태는 버림·셈 증가·사건은 들어가고, 가득 차면 사건은 `QueueFull`. 시간 제한(예: 100ms 안)으로 막힘이 없음을 확인.
4. **위치 명령은 엔진이 돌 때만 넣는다**: `ENGINE_ACTIVE` 거짓이면 위치 API·OSC 트래킹 경로가 큐에 넣지 않고, 참이면 넣는다. 상태 명령은 `ENGINE_ACTIVE`·유지자 상태와 상관없이 들어간다(유지자를 대기로 만든 뒤 — `tests/test_engine_keeper.rs` 102~105줄 방식 — 음량 API가 큐에 들어감).
5. **장치 복귀 재동기화가 버려지지 않는다**: 유지자 상태가 아직 대기일 때 보낸 재동기화 명령(공간 설정·튜닝 등)이 큐에 들어간다(4번과 함께 볼 수 있음).
6. **재생 경로의 방 음량은 재생과 같이 들어간다**: 예약 경계를 넘긴 작은 큐에서 재생을 보내면 `SetMasterVolume`과 `PlayTrack`이 둘 다 들어간다.
7. **거절된 재생은 흔적을 남기지 않는다**: 가득 찬 큐에서 재생이 거절되면 재생 목록(`playing_track_ids`)·그룹 대기에 남지 않는다.
8. **로그 묶기**: 첫 번째 한 줄, 그 뒤 10초 안에는 줄이 늘지 않고 수만 는다(시간을 넣을 수 있게 만들거나 묶는 함수를 따로 시험).
9. **정리 스레드**: 콜백 쪽에서 정리 큐로 보낸 것이 오디오 밖에서 정리된다(예: 인스턴스 정리 뒤 재생 목록에서 id가 빠짐, 100ms 안), 보내는 쪽을 모두 버리면 스레드가 끝난다. 잠금이 없다는 것은 시험으로 직접 잴 수 없으므로 코드 확인으로 대신한다: 세 정리 큐와 명령 큐에 `recv()`·`send()`가 남지 않았음을 검색 결과로 보고에 적는다.
10. 기존 시험 모두 통과: 큐를 직접 쓰는 시험 21개 파일(`diag_multi_mono_start`, `stress_test`, `test_bass_route_payload`, `test_channel_calibration_mono_first`, `test_clear_room_advance`, `test_engine_keeper`, `test_group_start_theme`, `test_keeper_absorbs_queued_plays`, `test_multi_room_field_scenario`, `test_osc_room_routing`, `test_play_track_routes`, `test_restart_loop_dup`, `test_restart_resume`, `test_restart_resume_races`, `test_resume_tail_all_dropped`, `test_resume_tail_rule`, `test_room_binding_per_speaker_room`, `test_show_resume`, `test_show_resume_waiting`, `test_sim_bands_payload`, `test_theme_start`)과 엔진 전체 `cargo test -- --skip test_cpal_hosts`, `cargo clippy` 경고 수가 기준과 같음. 한 시험 바이너리 안에서 3072개 넘게 보내고 비우지 않는 시험이 있으면 그 시험을 고친다(동작 변경이 아니라 시험 가정 변경 — 보고에 적는다).

## 7. 확인(장치)

- 이 PC 개발 빌드, 현장 프로젝트: 재생·정지·음량·EQ·트랙 출력 바꾸기가 전과 같고 같은 소리(사람), 30분 부하 기록(예산 초과·늦은 콜백 0).
- 재스캔(엔진 다시 시작) 뒤 설정이 그대로(공간·튜닝·방 음량) — 사람이 듣고 확인.
- 로그에 큐 가득 참 줄이 없음.
- 장치 대기 중 메모리 변화는 HANDOFF 6번 조사에서 본다(완료 조건 아님).

## 8. 문서

- HANDOFF 8번 ① 줄: 고쳤음을 적고, 정리 큐 잠금도 함께 고쳤음을 적는다(이 브랜치, 새 main 기준). 6번·19번에는 "장치 대기 중 상태 명령이 끝없이 쌓이던 경로를 막음(가설, 확인은 조사에서)"을 한 줄.
- 이 설계 문서: 구현 뒤 결과(잰 명령 크기·미리 잡은 메모리·시험 결과·0.5.16 확인)를 덧붙인다.

## 9. 빌더에게 맡기는 것

- 첫 단계: `Cargo.lock`의 crossbeam-channel **0.5.16** 소스(`cargo fetch` 뒤 레지스트리)에서 1·4절 근거(list flavor 블록 해제, array flavor 미리 잡기, `SyncWaker::notify`의 `is_empty` 확인 뒤 잠금)를 다시 확인한다. 다르면 멈추고 Main에 보고한다.
- 구조·함수·등급 이름, 등급을 넘기는 방식, 로그 묶는 방식의 세부(시간 주입 방법), 시험 파일 배치.
- `play_track_from_in`이 큐에 넣기 전에 바꾸는 상태의 목록과 거절 때 되돌리는 방법(5.2) — 대기 중 재생 거절 경로와 같은 방식이면 된다.
- 권하는 모델: Opus(오디오 콜백·여러 모듈에 걸침). 브랜치 `win/fixed-size-command-channel`(작업 폴더 `D:/dev/worktrees/cmd-channel`, 새 main d60ae96 기준).
- 에스컬레이션: 명령 크기 때문에 미리 잡는 메모리가 8MB를 넘을 때, 0.5.16 내부가 다를 때, `AudioCommand`를 Dart가 직접 보는 곳이 있어 FRB 코드 생성이 필요할 때, 재시작·대기 비우기 규칙이나 재동기화 규칙을 바꿔야 할 때.

## 10. Main이 정한 것(사용자 확인용)

- 큐 4096칸, 사건 예약 1024칸, 미리 잡는 메모리 8MB 넘으면 멈춤.
- 재생 경로의 방 음량을 사건 등급으로.
- 거절된 정지·방 비우기의 기록은 되돌리지 않음(오류·로그만).
- 위치 명령은 `ENGINE_ACTIVE`로 거름.
- 로그는 첫 번째 바로, 그 뒤 10초에 한 번 묶음.
- 정리 스레드 10ms마다 확인.

## 11. 구현 결과(2026-11-30, Windows 개발 PC)

- crossbeam-channel **0.5.16**(`Cargo.lock`, 레지스트리 `D:/dev/rust/cargo/registry`) 소스로 1·4절 근거 다시 확인: list flavor `BLOCK_CAP = LAP - 1 = 31`·`Block::destroy`의 `Box::from_raw` 해제, array flavor `with_capacity`가 `Box<[Slot<T>]>`를 미리 잡음, `SyncWaker::notify`는 `is_empty`가 거짓일 때만 `inner.lock()`. 0.5.15와 같다.
- 크기: `size_of::<AudioCommand>()` 432바이트, `size_of::<SoundInstance>()` 424바이트 → 미리 잡는 메모리 4096 × (432 + 8) = 1,802,240바이트(약 1.7MB, 8MB 기준 안).
- 바뀐 파일: `rust/src/core/command_queue.rs`(새: 큐·등급 규칙·묶음 로그·`From<CommandRejected> for AtmosError`), `rust/src/audio/gc.rs`(새: `spawn_gc_thread`, 10ms), `core/state.rs`(`command_sender` 없앰, `send_command`·`send_event`), `common/commands.rs`(`AudioCommand::class`, 위치 명령 `create_trajectory: bool`), `api/simple.rs`(32곳, 재생 네 곳은 `send_play`로 거절 때 재생 목록·그룹 준비 표시 되돌림, 재생 경로 방 음량은 `send_event`), `api/acoustics.rs`·`core/group_start.rs`·`osc/listener.rs`(한 곳씩), `audio/engine.rs`·`audio/mixer.rs`(정리 스레드 셋).
- 시험(실패 먼저 → 통과, 증거 `D:/dev/logs/2026-11-30/W1130_cmdq_*`)
  - 명령 100개를 꺼낼 때 힙 연산: 크기 제한 없는 큐 3회 → 고정 크기 0회(`test_audio_thread_no_heap`).
  - 넣기 규칙 7개(`test_command_queue`): 예약 경계·가득 참·위치 거르기·여러 스레드 동시 보내기(1초 안, 칸 수 이하)·등급 분류·묶음 로그·8MB 이하.
  - 전역 2개(`test_command_queue_global`): 엔진이 멈춘 동안 위치 명령 5000개가 쌓이지 않고 사건은 들어감, 유지자가 대기여도 상태 명령이 들어감.
  - 재생 2개(`test_command_queue_play`): 가득 차 거절된 재생이 재생 목록에 남지 않음(스트리밍·메모리 두 길), 예약 칸에서 재생의 방 음량이 함께 들어감.
  - 위치 명령 문자열: 해제 1회 → 0회(궤적 없을 때·있을 때).
  - 정리 스레드 3개(`test_gc_thread`): 10ms, 100ms 안에 처리·쉬었다가 다시 처리, 보내는 쪽이 사라지면 끝.
  - 잠금 확인(코드 검색, `W1130_cmdq_t5_nolock_grep_*.log`): 명령 큐·정리 큐 셋에 `recv()`·blocking `send()` 없음. 남은 `recv()`·`send()`는 엔진 시작 결과 전달(std 채널)·오프라인 렌더·OSC 답장 스레드뿐(콜백 아님).
- 엔진 전체 `cargo test --no-fail-fast -- --skip test_cpal_hosts`: 최종 검토 고침 뒤 486개 통과·0개 실패·12개 무시(기준 469 + 새 17, `W1130_cmdq_final_test_all2_202125.log`). `cargo clippy --lib --bins` 경고 25개(기준과 같음, `W1130_cmdq_final_clippy2_*.log`).
- 구현 중 판단(설계와 다른 점 없음, 세부만): 첫 묶음 로그는 명령 종류 대신 등급(상태/재생·정지)을 적는다. 기존 `format!(.., e)` 다섯 곳을 그대로 두려고 `CommandRejected`에 `Display`를 붙였다. 재생 시험은 유지자를 대기로 바꾸는 시험과 섞이지 않게 따로 뒀다.
- 최종 검토(새 에이전트, Opus): 고칠 것 1 — 그룹 시작·취소(`StartGroup`·`CancelGroup`)가 가득 찬 큐에 거절되면 대기로 보낸 그룹 트랙이 재생 목록에 남아, 화면은 "재생 중"이고 루프는 중복 재생 막기 때문에 다시 틀어도 나지 않았다 → 고침: 그룹이 넣은 재생(인스턴스·트랙 id)을 적어 두고(`GroupStart::sent`), 거절되면 재생 목록에서 빼고 실패로 돌려주며 `started = false`(시험 `그룹_시작이_거절되면_재생_목록에서_빼고_시작하지_않았다고_돌려준다`, 실패 먼저 확인). 믹서에 남은 대기 인스턴스는 소리 없이 남았다가 다음 정지·엔진 재시작 때 정리된다(큐가 가득 차 취소도 보낼 수 없음).
- 잠금 없음의 단서: crossbeam 고정 크기 큐는 보내는 쪽이 칸을 잡고(tail CAS) 값을 다 쓰기(stamp) 전이면 받는 쪽이 잠깐 돈다(`Backoff::spin`, 잠금 아님). 보내는 스레드가 그 사이에 밀리면 콜백이 그만큼 기다린다 — 예전 크기 제한 없는 큐도 같았다(새로 생긴 것 아님).
- 기록만(큐가 가득 찬 비정상 상황에서만): 묶음 로그의 첫 줄 경쟁·마지막 묶음이 다음 기록 때까지 안 적힘, 거절된 스트리밍 재생의 디코더 정리가 보내는 쪽 스레드에서 잠금을 쥔 채 일어남, OSC 답에 큐 가득 참 전용 이유 코드 없음.
- 남은 것: 장치 확인(7절), macOS CI.
