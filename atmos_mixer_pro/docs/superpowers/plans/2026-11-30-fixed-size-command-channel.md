# 명령 채널 고정 크기 구현 계획

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 오디오 콜백이 명령 큐·정리 큐 때문에 힙을 풀거나 잠금을 잡지 않게, 명령 큐를 미리 잡은 고정 크기 큐로 바꾸고 보내기를 한 함수로 모으며, 위치 명령의 문자열과 정리 스레드의 잠든 기다림을 없앤다.

**Architecture:** 새 `core/command_queue.rs`가 crossbeam `bounded` 큐와 등급별 넣기 규칙(상태·위치·사건, 끝 1024칸 사건 예약)을 갖는다. `GLOBAL_STATE`는 보내는 쪽을 숨기고 `send_command`/`send_event`만 내보내며, 받는 쪽 `command_receiver`는 지금 이름 그대로 둔다. 정리 스레드 셋은 새 `audio/gc.rs`의 10ms 확인 반복으로 바꾼다.

**Tech Stack:** Rust 2021, crossbeam-channel 0.5.16(`Cargo.lock`), 기존 시험 하네스(`tests/test_audio_thread_no_heap.rs`의 힙 연산 세기).

**Spec:** `docs/superpowers/specs/2026-11-30-fixed-size-command-channel-design.md`(승인 2026-11-30)

## Global Constraints

- 오디오 스레드 3법칙: 콜백 안 할당·해제·잠금·블로킹 금지.
- `COMMAND_QUEUE_CAPACITY = 4096`, `EVENT_RESERVE = 1024`. 미리 잡는 메모리(4096 × (`size_of::<AudioCommand>()` + 8))가 8MB를 넘으면 멈추고 Main에 보고.
- `GC_POLL_INTERVAL = 10ms`. 묶음 로그 간격 10초(10_000ms).
- 명령 큐에 blocking `send()`·`recv()`를 쓰지 않는다. 정리 큐 셋에 `recv()`를 쓰지 않는다.
- FRB API(`rust/src/api/`의 `pub fn` 인자·반환 모양)와 `config.json` 구조를 바꾸지 않는다 — `flutter_rust_bridge_codegen generate` 없음. Dart 변경 없음.
- 운영 코드 `unwrap()` 금지, Rust 주석·문서는 한국어, 로그 문구 한국어, 외과적 변경.
- 명령은 `tool/windows/run.ps1`로 돌려 `D:\dev\logs\<날짜>\`에 증거를 남긴다. 엔진 전체 시험은 `cargo test -- --skip test_cpal_hosts`(ASIO 드라이버를 모두 불러오는 시험 제외, 앱이 소리 내는 중에는 돌리지 않음). `cargo clippy --lib --bins` 경고 25개가 기준.
- 이 세션은 커밋하지 않는다. 각 과제 끝의 "기록" 단계는 증거 로그 경로를 `D:\dev\harness\PROGRESS.md`에 적는 것이고, 커밋·PR은 "PR 머지 작업" 세션이 한다(과제 6).
- 작업 폴더 `D:/dev/worktrees/cmd-channel`(브랜치 `win/fixed-size-command-channel`, main d60ae96 기준). 아래 경로는 `atmos_mixer_pro/` 기준.

실행 명령 형식(아래에서 `RUN <gate> "<cmd>"`로 줄여 쓴다):

```bash
MSYS_NO_PATHCONV=1 powershell -NoProfile -ExecutionPolicy Bypass -File D:/dev/worktrees/cmd-channel/atmos_mixer_pro/tool/windows/run.ps1 -Gate <gate> -Cwd D:/dev/worktrees/cmd-channel/atmos_mixer_pro/rust -Run "<cmd>"
```

## Review Focus

1. 엔진이 사용자 정지·재시작으로 멈춘 동안 OSC 트래킹이 계속 들어와도 큐가 차지 않고, 다시 열린 뒤 재생이 거절되지 않는다 → 과제 2 `위치_명령은_엔진이_멈춘_동안_쌓이지_않고_재생은_들어간다`.
2. 여러 스레드가 동시에 보내도 아무도 막히지 않고 큐 길이가 칸 수를 넘지 않는다 → 과제 1 `여러_스레드가_동시에_보내도_막히지_않는다`.
3. 장치 복귀 때 유지자 상태가 아직 대기인 동안 보낸 재동기화가 들어간다 → 과제 2 `유지자가_대기여도_상태_명령은_들어간다`.
4. 예약 경계를 넘긴 큐에서 재생하면 방 음량과 재생이 같이 들어간다 → 과제 3 `재생_경로의_방_음량은_재생과_같이_들어간다`.
5. 가득 차서 거절된 재생이 재생 목록·그룹 준비 표시에 남지 않는다 → 과제 3 `가득_차서_거절된_재생은_재생_목록에_남지_않는다`.

---

### Task 1: 고정 크기 명령 큐와 넣기 규칙

**Files:**
- Create: `rust/src/core/command_queue.rs`
- Modify: `rust/src/core/mod.rs`(모듈 추가), `rust/src/common/commands.rs`(등급 함수)
- Test: `rust/tests/test_command_queue.rs`(새), `rust/tests/test_audio_thread_no_heap.rs`(추가)

**Interfaces:**
- Produces (`core::command_queue`):
  - `pub const COMMAND_QUEUE_CAPACITY: usize = 4096;` `pub const EVENT_RESERVE: usize = 1024;`
  - `pub enum CommandClass { State, Position, Event }`(`Debug, Clone, Copy, PartialEq, Eq`)
  - `pub enum Sent { Queued, Dropped }`, `pub enum CommandRejected { QueueFull }`(둘 다 `Debug, PartialEq, Eq`)
  - `pub struct DropCounts { pub state_dropped: u64, pub position_dropped: u64, pub events_rejected: u64 }`
  - `pub struct CommandQueue`: `pub fn new(capacity: usize, reserve: usize) -> Self`, `pub fn send(&self, cmd: AudioCommand, class: CommandClass, engine_active: bool) -> Result<Sent, CommandRejected>`, `pub fn receiver(&self) -> crossbeam_channel::Receiver<AudioCommand>`(복제), `pub fn len(&self) -> usize`, `pub fn counts(&self) -> DropCounts`
- Produces (`common::commands`): `impl AudioCommand { pub fn class(&self) -> CommandClass }` — `PlayTrack`·`StopTrack`·`StopAll`·`StartGroup`·`CancelGroup`·`ClearRoom` → `Event`, `UpdateTrajectoryPosition`·`UpdateSoundSourcePosition` → `Position`, 나머지 `State`.

- [ ] **Step 1: crossbeam 0.5.16 근거 확인**

`cargo fetch` 뒤 `~/.cargo/registry/src/*/crossbeam-channel-0.5.16/src/`에서 확인하고 결과를 설계 문서 11절(새로)에 적는다: `flavors/list.rs`의 블록 해제(`Block::destroy`, `BLOCK_CAP`), `flavors/array.rs`의 `with_capacity`(미리 잡음)와 `read`/`write` 뒤 `notify()`, `waker.rs` `SyncWaker::notify`가 `is_empty`를 먼저 보고 거짓일 때만 `inner.lock()`. 다르면 멈추고 Main에 보고.

- [ ] **Step 2: 실패하는 시험 쓰기 — 큐가 콜백에서 힙을 풀지 않는다**

`tests/test_audio_thread_no_heap.rs`에 추가:

```rust
#[test]
fn 명령_큐는_명령이_많아도_콜백에서_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    let queue = CommandQueue::new(COMMAND_QUEUE_CAPACITY, EVENT_RESERVE);
    for _ in 0..100 {
        queue.send(AudioCommand::SetLfeBoostEnabled { enabled: true }, CommandClass::State, true).unwrap();
    }
    let rx = queue.receiver();
    let generation = ENGINE_GENERATION.load(Ordering::SeqCst);
    let ops = heap_ops(|| { AudioEngine::begin_callback(&mut mixer, &rx, generation); });
    assert_eq!(ops, 0, "명령 100개를 꺼내는 동안 콜백에서 힙을 잡거나 풀었다");
    assert_eq!(queue.len(), 0);
}
```

그리고 `CommandQueue::new`를 **임시로 `crossbeam_channel::unbounded()`로** 만든다(지금 운영 코드와 같은 큐). 나머지 메서드는 시험이 컴파일될 만큼만.

- [ ] **Step 3: 실패 확인**

`RUN W_cmdq_t1_red "cargo test --test test_audio_thread_no_heap 명령_큐는 -- --nocapture"` → FAIL(힙 연산 ≥ 1, 31개마다 블록 해제).

- [ ] **Step 4: `bounded(capacity)`로 바꾸고 넣기 규칙 구현**

`send` 규칙(설계 5.2 표):
1. `Position`이고 `!engine_active` → `Ok(Dropped)`, `position_dropped += 1`.
2. `class != Event`이고 `len() >= capacity - reserve` → `Ok(Dropped)`, 상태면 `state_dropped`, 위치면 `position_dropped` += 1.
3. `try_send`: 성공 → `Ok(Queued)`. `Full(cmd)` → 사건이면 `Err(QueueFull)`·`events_rejected += 1`, 아니면 `Ok(Dropped)`·해당 수 += 1. 돌려받은 `cmd`는 보내는 쪽 스레드에서 버린다. `Disconnected`는 큐가 받는 쪽을 쥐고 있어 생기지 않지만 `Ok(Dropped)`로 처리.
세는 값은 `AtomicU64`(`Relaxed`). `AudioCommand::class`도 이 단계에서 쓴다.

- [ ] **Step 5: 통과 확인**

`RUN W_cmdq_t1_green "cargo test --test test_audio_thread_no_heap -- --nocapture"` → 기존 시험 포함 모두 PASS.

- [ ] **Step 6: 규칙 시험 쓰기**(`tests/test_command_queue.rs`)

```rust
#[test] fn 미리_잡는_명령_큐_메모리는_8mb_이하다() {
    let bytes = COMMAND_QUEUE_CAPACITY * (std::mem::size_of::<AudioCommand>() + 8);
    println!("size_of AudioCommand={} SoundInstance={} 미리 잡는 바이트={bytes}",
        std::mem::size_of::<AudioCommand>(), std::mem::size_of::<SoundInstance>());
    assert!(bytes <= 8 * 1024 * 1024);
}
#[test] fn 예약_경계까지_상태가_들어가고_경계부터는_사건만_들어간다() {
    let q = CommandQueue::new(8, 2);
    for _ in 0..6 { assert_eq!(q.send(state(), CommandClass::State, true), Ok(Sent::Queued)); }
    assert_eq!(q.send(state(), CommandClass::State, true), Ok(Sent::Dropped));
    assert_eq!(q.send(stop_all(), CommandClass::Event, true), Ok(Sent::Queued));
    assert_eq!(q.send(stop_all(), CommandClass::Event, true), Ok(Sent::Queued));
    assert_eq!(q.send(stop_all(), CommandClass::Event, true), Err(CommandRejected::QueueFull));
    assert_eq!(q.len(), 8);
    let c = q.counts(); assert_eq!((c.state_dropped, c.events_rejected), (1, 1));
}
#[test] fn 위치_명령은_엔진이_돌_때만_들어간다() {
    let q = CommandQueue::new(8, 2);
    assert_eq!(q.send(position(), CommandClass::Position, false), Ok(Sent::Dropped));
    assert_eq!(q.len(), 0);
    assert_eq!(q.send(position(), CommandClass::Position, true), Ok(Sent::Queued));
    assert_eq!(q.counts().position_dropped, 1);
}
#[test] fn 여러_스레드가_동시에_보내도_막히지_않는다() {
    // 8칸·예약 2칸 큐, 소비자 없음. 8스레드 × 1000번 상태 보내기가 1초 안에 끝나고 len() <= 8.
}
#[test] fn 등급_분류() {
    // PlayTrack 대신 StopAll·StartGroup·CancelGroup·ClearRoom·StopTrack → Event,
    // UpdateTrajectoryPosition → Position, SetLfeBoostEnabled·UpdateSpatialConfig 등 → State.
}
```

`state()` = `AudioCommand::SetLfeBoostEnabled { enabled: true }`, `stop_all()` = `AudioCommand::StopAll`, `position()` = `AudioCommand::UpdateTrajectoryPosition { position: Point3D::default() }`.

- [ ] **Step 7: 통과 확인**

`RUN W_cmdq_t1_rules "cargo test --test test_command_queue -- --nocapture"` → PASS, 출력의 `size_of` 값과 미리 잡는 바이트를 설계 문서 11절에 적는다.

- [ ] **Step 8: 기록** — 로그 경로를 PROGRESS.md에.

### Task 2: GLOBAL_STATE 보내기 함수와 35군데 바꾸기, 묶음 로그

**Files:**
- Modify: `rust/src/core/state.rs:25-27,125,141`(필드·생성), `rust/src/core/command_queue.rs`(묶음 로그 추가), `rust/src/api/simple.rs`(32곳), `rust/src/api/acoustics.rs:104`, `rust/src/core/group_start.rs:129`, `rust/src/osc/listener.rs:264`, `rust/tests/stress_test.rs:36,90`
- Test: `rust/tests/test_command_queue.rs`(묶음 로그), `rust/tests/test_command_queue_global.rs`(새 — 전역 큐를 채우는 시험은 이 바이너리에만)

**Interfaces:**
- Consumes: Task 1 전부.
- Produces:
  - `core::command_queue::DropLog`: `pub fn new() -> Self`, `pub fn note(&self, kind: DropKind, now_ms: u64) -> Option<String>`; `pub enum DropKind { StateDropped, EventRejected }`. 처음 한 번은 바로 한 줄(이유와 종류), 그 뒤 마지막 줄에서 10_000ms 안이면 세기만 하고 `None`, 지나면 묶은 줄 "명령 큐가 가득 차 상태 명령 N개를 버리고 재생·정지 M개를 거절했다(최근 10초)"를 돌려주고 수를 0으로.
  - `impl From<CommandRejected> for crate::api::error::AtmosError`(`core/command_queue.rs`에 둔다 — `api/` 밖이라 FRB가 보지 않는다): 메시지 "명령 큐가 가득 차 재생·정지 명령을 거절했다".
  - `GlobalEngineState`: `command_sender` 필드 **삭제**, 비공개 `command_queue: CommandQueue`·`drop_log: DropLog` 추가, `pub command_receiver`는 `command_queue.receiver()`로 그대로 둔다.
  - `pub fn send_command(&self, cmd: AudioCommand) -> Result<(), CommandRejected>` — 등급은 `cmd.class()`, `engine_active`는 `crate::api::simple::ENGINE_ACTIVE.load(SeqCst)`. 상태를 버리면 `DropKind::StateDropped`, 사건 거절이면 `EventRejected`로 `drop_log.note(.., self.monotonic_ms())` → `Some(line)`이면 `self.log(line)`. 위치를 버린 것은 로그 없음. `Ok(Sent::Dropped)`도 호출한 쪽에는 `Ok(())`.
  - `pub fn send_event(&self, cmd: AudioCommand) -> Result<(), CommandRejected>` — 등급을 `Event`로 고정, 나머지 같음.

- [ ] **Step 1: 실패하는 시험 쓰기**

`tests/test_command_queue.rs`에:

```rust
#[test] fn 묶음_로그는_처음_한_줄_뒤_10초에_한_번만_적는다() {
    let log = DropLog::new();
    assert!(log.note(DropKind::StateDropped, 1_000).is_some());
    for t in 1_001..1_100 { assert!(log.note(DropKind::StateDropped, t).is_none()); }
    assert!(log.note(DropKind::EventRejected, 5_000).is_none());
    let line = log.note(DropKind::StateDropped, 11_001).expect("10초 뒤 묶은 줄");
    assert!(line.contains("상태 명령 100개") && line.contains("재생·정지 1개"), "{line}");
}
```

`tests/test_command_queue_global.rs`에:

```rust
#[test] fn 유지자가_대기여도_상태_명령은_들어간다() {
    // test_engine_keeper.rs 102~105줄처럼 유지자를 WaitingForDevice로 만든 뒤
    // (그 파일의 script/dev/not_found 도우미를 이 파일로 옮겨 쓴다)
    drain();
    api_set_lfe_boost_enabled(true);
    api_set_crossover_frequency(90.0);
    assert_eq!(drain().len(), 2);
}
#[test] fn 위치_명령은_엔진이_멈춘_동안_쌓이지_않고_재생은_들어간다() {
    ENGINE_ACTIVE.store(false, SeqCst);
    drain();
    for _ in 0..5000 { api_update_sound_source_position("global_trajectory".into(), 0.0, 0.0, 0.0); }
    assert_eq!(GLOBAL_STATE.command_receiver.len(), 0);
    // 이어서 재생 사건(StopAll)이 큐에 들어간다
    GLOBAL_STATE.send_command(AudioCommand::StopAll).unwrap();
    assert_eq!(GLOBAL_STATE.command_receiver.len(), 1);
}
```

두 시험은 같은 전역을 쓰므로 한 시험 함수 안에서 차례로 하거나 `serial` 잠금(파일 안 `static M: Mutex<()>`)으로 순서를 지킨다. `drain()` = `std::iter::from_fn(|| GLOBAL_STATE.command_receiver.try_recv().ok()).collect::<Vec<_>>()`.

- [ ] **Step 2: 실패 확인**

`RUN W_cmdq_t2_red "cargo test --test test_command_queue --test test_command_queue_global -- --nocapture"` → 컴파일 실패(`DropLog`·`send_command` 없음) 또는 위치 시험 FAIL(지금은 5000개가 쌓임).

- [ ] **Step 3: 구현** — `DropLog`, `From<CommandRejected>`, `GlobalEngineState` 필드·함수.

- [ ] **Step 4: 35군데 바꾸기**

규칙: `.send(cmd).map_err(..)?` → `GLOBAL_STATE.send_command(cmd)?`(From으로 `AtmosError`), `let _ = ...send(cmd)` → `let _ = GLOBAL_STATE.send_command(cmd)`. 예외: `play_track_from_in`의 방 음량 `SetMasterVolume`(501~506줄 근처)은 `send_event`, `PlayTrack` 네 곳(568·624·667·719줄 근처)은 과제 3이 바꾸므로 이 단계에서는 `send_command(..)?`로만. `stress_test.rs` 두 곳도 `send_command`. 끝나면 `grep -rn "command_sender" rust/src rust/tests`가 비어야 한다.

- [ ] **Step 5: 통과 확인**

`RUN W_cmdq_t2_green "cargo test --test test_command_queue --test test_command_queue_global --test test_engine_keeper --test test_keeper_absorbs_queued_plays --test test_restart_resume --test stress_test -- --nocapture"` → PASS.

- [ ] **Step 6: 기록**

### Task 3: 재생 경로의 거절 처리

**Files:**
- Modify: `rust/src/api/simple.rs`(재생 네 곳, 그 근처에 도우미 하나)
- Test: `rust/tests/test_command_queue_global.rs`

**Interfaces:**
- Consumes: `GLOBAL_STATE.send_command`, `GLOBAL_STATE.send_event`, `GLOBAL_STATE.remove_playing_track(instance_id: u64)`(있음, `core/state.rs:321`).
- Produces: `fn send_play(instance_id: u64, cmd: AudioCommand) -> Result<(), AtmosError>`(`api/simple.rs` 비공개) — 거절되면 `remove_playing_track(instance_id)` 뒤 `Err`. 스트리밍 경로(568줄 근처)는 거절이면 그 앞에서 넣은 그룹 준비 표시(`g.ready.push(..)`)도 `g.ready.pop()`으로 뺀다.
- 정지·방 비우기·그룹 시작/취소는 거절돼도 이미 바꾼 기록을 되돌리지 않는다(설계 5.2, Main 판단) — `send_command`의 로그·오류만.

- [ ] **Step 1: 실패하는 시험 쓰기**(`tests/test_command_queue_global.rs`, 위 시험과 같은 잠금 안에서)

```rust
#[test] fn 가득_차서_거절된_재생은_재생_목록에_남지_않는다() {
    // test_play_track_routes.rs처럼 방 하나·트랙 하나(짧은 WAV, 메모리 재생 경로)의 설정을 넣는다.
    drain();
    while GLOBAL_STATE.send_command(AudioCommand::StopAll).is_ok() {}   // 4096칸을 사건으로 채움
    let before = GLOBAL_STATE.playing_track_ids.read().unwrap().len();
    assert!(api_play_track(room, track).is_err());
    assert_eq!(GLOBAL_STATE.playing_track_ids.read().unwrap().len(), before);
    drain();
}
#[test] fn 재생_경로의_방_음량은_재생과_같이_들어간다() {
    drain();
    for _ in 0..(COMMAND_QUEUE_CAPACITY - EVENT_RESERVE) {
        GLOBAL_STATE.send_command(AudioCommand::SetLfeBoostEnabled { enabled: true }).unwrap();
    }
    api_play_track(room, track).unwrap();
    let cmds = drain();
    assert!(cmds.iter().any(|c| matches!(c, AudioCommand::SetMasterVolume { .. })));
    assert!(cmds.iter().any(|c| matches!(c, AudioCommand::PlayTrack { .. })));
}
```

- [ ] **Step 2: 실패 확인** — `RUN W_cmdq_t3_red "cargo test --test test_command_queue_global -- --nocapture"` → 첫 시험 FAIL(재생 목록에 남음). 두 번째는 과제 2에서 `send_event`로 바꿨으면 이미 PASS일 수 있다 — 그러면 과제 2 Step 4의 `send_event`를 잠시 `send_command`로 되돌려 FAIL을 본 뒤 원복하고, 보고에 적는다.

- [ ] **Step 3: `send_play` 구현, 네 곳 바꾸기**

- [ ] **Step 4: 통과 확인** — `RUN W_cmdq_t3_green "cargo test --test test_command_queue_global --test test_play_track_routes --test test_group_start_theme --test test_theme_start --test test_osc_room_routing -- --nocapture"` → PASS.

- [ ] **Step 5: 기록**

### Task 4: 위치 명령의 문자열 없애기

**Files:**
- Modify: `rust/src/common/commands.rs:156-161`(변형), `rust/src/api/simple.rs:37-41`(API 안 변환), `rust/src/audio/engine.rs:1060-1085`(처리)
- Test: `rust/tests/test_audio_thread_no_heap.rs`

**Interfaces:**
- Produces: `AudioCommand::UpdateSoundSourcePosition { create_trajectory: bool, x: f32, y: f32, z: f32 }`. `api_update_sound_source_position(sound_id: String, x, y, z)` 모양은 그대로, `create_trajectory = sound_id == "global_trajectory" || sound_id == "trajectory"`.

- [ ] **Step 1: 실패하는 시험 쓰기**(지금 모양으로)

```rust
#[test]
fn 위치_명령은_콜백에서_문자열을_풀지_않는다() {
    let mut mixer = mixer();               // 궤적 없음
    let cmd = AudioCommand::UpdateSoundSourcePosition { sound_id: "global_trajectory".into(), x: 1.0, y: 2.0, z: 3.0 };
    assert_eq!(ops_for_command(&mut mixer, cmd), 0, "궤적 없을 때 위치 명령이 힙을 건드렸다");
    let cmd = AudioCommand::UpdateSoundSourcePosition { sound_id: "global_trajectory".into(), x: 4.0, y: 5.0, z: 6.0 };
    assert_eq!(ops_for_command(&mut mixer, cmd), 0, "궤적 있을 때 위치 명령이 힙을 건드렸다");
    assert_eq!(mixer.trajectory.as_ref().map(|t| t.current_position.x), Some(4.0));
}
```

- [ ] **Step 2: 실패 확인** — `RUN W_cmdq_t4_red "cargo test --test test_audio_thread_no_heap 위치_명령은 -- --nocapture"` → FAIL(문자열 해제 1회).

- [ ] **Step 3: 변형·API·처리 바꾸고 시험을 새 모양(`create_trajectory: true`)으로 고친다.** 처리 결과는 지금과 같게: `create_trajectory`면 궤적이 없을 때 만들고, 아니면 있을 때만 위치를 옮긴다.

- [ ] **Step 4: 통과 확인** — `RUN W_cmdq_t4_green "cargo test --test test_audio_thread_no_heap -- --nocapture"` → PASS.

- [ ] **Step 5: 기록**

### Task 5: 정리 스레드는 잠들어 기다리지 않는다

**Files:**
- Create: `rust/src/audio/gc.rs`
- Modify: `rust/src/audio/mod.rs`(모듈 추가), `rust/src/audio/engine.rs:400-420`(인스턴스 정리), `rust/src/audio/mixer.rs:234-246`(버퍼·표 정리)
- Test: `rust/tests/test_gc_thread.rs`(새)

**Interfaces:**
- Produces (`audio::gc`): `pub const GC_POLL_INTERVAL: std::time::Duration = Duration::from_millis(10);` `pub fn spawn_gc_thread<T: Send + 'static>(rx: crossbeam_channel::Receiver<T>, on_item: impl FnMut(T) + Send + 'static) -> std::thread::JoinHandle<()>` — 반복: `try_recv` → `Ok(x)`면 `on_item(x)`, `Empty`면 `sleep(GC_POLL_INTERVAL)`, `Disconnected`면 끝. 인스턴스 정리의 기존 일(재생 목록 id 지우기·추적 출력)은 `on_item` 안으로 옮긴다.

- [ ] **Step 1: 실패하는 시험 쓰기**

```rust
#[test] fn 정리_스레드는_보낸_것을_100ms_안에_처리한다() {
    let (tx, rx) = crossbeam_channel::bounded::<u32>(16);
    let seen = Arc::new(AtomicU32::new(0));
    let s = seen.clone();
    let _h = spawn_gc_thread(rx, move |v| { s.fetch_add(v, Ordering::SeqCst); });
    tx.try_send(3).unwrap(); tx.try_send(4).unwrap();
    wait_until(Duration::from_millis(100), || seen.load(Ordering::SeqCst) == 7);
}
#[test] fn 보내는_쪽이_모두_사라지면_정리_스레드가_끝난다() {
    let (tx, rx) = crossbeam_channel::bounded::<u32>(16);
    let h = spawn_gc_thread(rx, |_| {});
    drop(tx);
    wait_until(Duration::from_millis(100), || h.is_finished());
}
```

- [ ] **Step 2: 실패 확인** — `RUN W_cmdq_t5_red "cargo test --test test_gc_thread"` → 컴파일 실패(`spawn_gc_thread` 없음).

- [ ] **Step 3: `audio/gc.rs` 구현, 세 곳을 `spawn_gc_thread`로 바꾸기.**

- [ ] **Step 4: 통과 확인** — `RUN W_cmdq_t5_green "cargo test --test test_gc_thread --test test_audio_thread_no_heap --test test_restart_resume -- --nocapture"` → PASS.

- [ ] **Step 5: 잠금 없음 확인(코드)** — `grep -rnE "\.recv\(\)|command_sender|\.send\(" rust/src/audio/engine.rs rust/src/audio/mixer.rs rust/src/core/state.rs rust/src/core/command_queue.rs` 결과를 로그로 남기고, 명령 큐·정리 큐 셋에 `recv()`·blocking `send()`가 없음을 확인(`audio/offline.rs`는 대상 아님).

- [ ] **Step 6: 기록**

### Task 6: 전체 확인, 문서, 넘기기

**Files:**
- Modify: `docs/HANDOFF.md`(8번 ①, 6번·19번 한 줄 — 새 main 기준), `docs/superpowers/specs/2026-11-30-fixed-size-command-channel-design.md`(11절 결과)

- [ ] **Step 1: 엔진 전체 시험** — `RUN W_cmdq_cargo_test_all "cargo test -- --skip test_cpal_hosts"`(백그라운드, 첫 빌드는 오래 걸림) → 0 failed. 통과 수를 기록(기준 469 + 새 시험).
- [ ] **Step 2: clippy** — `RUN W_cmdq_clippy "cargo clippy --lib --bins"` → 경고 25개(늘면 새 경고를 고친다).
- [ ] **Step 3: 문서** — HANDOFF 8번 ① 줄을 "고쳤다(명령 큐 4096칸 고정·사건 예약 1024칸·보내기 한 함수, 위치 명령 문자열 제거, 정리 스레드 10ms 확인 — 설계 문서 경로)"로, 6번에 "장치 대기 중 상태 명령이 끝없이 쌓이던 경로를 막음(가설, 확인은 조사에서)" 한 줄. 설계 문서 11절에 0.5.16 확인·명령 크기·미리 잡은 바이트·시험 결과.
- [ ] **Step 4: 넘기기** — "PR 머지 작업" 세션에 바뀐 파일 목록, 증거 로그 경로, PR 본문 초안(한국어: 요약/변경/검증(Windows 증거)/macOS 영향(공용 엔진, macOS CI)/Mac 세션 확인 요청(`cargo test --test test_command_queue --test test_gc_thread --test test_audio_thread_no_heap`)/남은 일(장치 확인))을 보낸다. Draft PR로.
- [ ] **Step 5: 장치 확인(사용자 확인 뒤)** — 설계 7절: 개발 빌드(`flutter build windows --release`, 백그라운드)로 현장 프로젝트 재생·정지·음량·EQ·트랙 출력 바꾸기 같은 소리(사람), 재스캔 뒤 설정 그대로(사람), 30분 부하(예산 초과·늦은 콜백 0), 로그에 큐 가득 참 줄 없음. 소리 나는 시험 전 출력 장치·음량을 사용자에게 확인받고, 앱 데이터는 `backup-appdata.ps1`로 먼저 백업.
