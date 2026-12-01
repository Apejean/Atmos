use crate::api::simple::EngineStateUpdate;
use crate::common::commands::AudioCommand;
use crate::frb_generated::StreamSink;

use lazy_static::lazy_static;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

lazy_static! {
    pub static ref GLOBAL_STATE: Arc<GlobalEngineState> = Arc::new(GlobalEngineState::new());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomState {
    Locked,
    Active,
    Cleared,
}

use crate::audio::player::SoundData;
use crate::common::config::AppConfig;
use std::collections::HashMap;
use std::sync::RwLock;

pub struct GlobalEngineState {
    /// 오디오 콜백으로 가는 명령 큐. 보내는 쪽은 숨기고 `send_command`·`send_event`로만 넣는다(blocking `send`가 생기면
    /// 콜백의 `try_recv`가 잠금을 잡을 수 있다, 명령 채널 고정 크기 설계 4절).
    command_queue: crate::core::command_queue::CommandQueue,
    command_drop_log: crate::core::command_queue::DropLog,
    /// 받는 쪽. 오디오 콜백과 재시작 비우기(`restart_resume`)가 `try_recv`로만 쓴다.
    pub command_receiver: crossbeam_channel::Receiver<AudioCommand>,

    pub active_room_id: RwLock<Option<String>>,
    /// 테마 화면 상태(대시보드 방 카드의 잠금·클리어 표시). Start 버튼과 OSC 테마 시작이 같게 보이도록 엔진이
    /// 갖고 상태 스트림으로 알린다(2026-10-12 사용자 결정). 전시 모드가 아닌 테마 시작에서 켜지고, 전체 정지에서 꺼진다.
    pub theme_started: AtomicBool,
    pub cleared_room_ids: RwLock<Vec<String>>,
    pub is_ducking: AtomicBool,
    /// 루프 더킹 설정(core::ducking). 설정을 읽거나 저장할 때 오디오 스레드 밖에서 넣고, 믹서는 읽기만 한다.
    pub ducking_enabled: AtomicBool,
    /// 더킹 때 루프 무게(선형, f32 비트). 기본 0.3.
    pub ducking_floor: AtomicU32,
    /// 믹서가 정한 더킹 상태. 바뀔 때만 믹서가 저장하고, 감시 스레드가 `is_ducking`(화면 표시)으로 옮긴다.
    pub ducking_engaged: AtomicBool,
    pub enabled_channels: Vec<AtomicBool>,
    /// 정리 채널이 가득 차 믹서가 맡아 둔(다음 블록에 다시 보낸) 연결 표 수와 풀지 못하고 잃은 수. 엔진 점검 루프가
    /// 0이 아니면 앱 로그에 남기고 비운다(매트릭스 라우팅 6.4).
    pub route_garbage_parked: AtomicU32,
    pub route_garbage_forgotten: AtomicU32,
    /// 출력 설정의 종류별 줄 표(0부터 센 시작 채널, core::output_groups). 트랙은 자기 종류의 줄이 켜져 있어야 소리를 낸다
    /// (2026-11-22 "이전처럼 에이블톤처럼 따로"). 설정을 읽기 전에는 채널 게이트처럼 모두 열림.
    pub mono_rows_open: Vec<AtomicBool>,
    pub stereo_rows_open: Vec<AtomicBool>,
    pub multi_rows_open: Vec<AtomicBool>,
    // VU levels for up to 4096 output channels, stored as f32 bits
    pub vu_levels: Vec<AtomicU32>,
    // Spatial gains for up to 4096 output channels, stored as f32 bits
    pub lufs_master: [AtomicU32; 4],
    pub sound_cache: RwLock<HashMap<String, Arc<SoundData>>>,
    pub preloaded_sounds: RwLock<HashMap<String, Arc<SoundData>>>,
    pub config: RwLock<Option<AppConfig>>,
    pub config_version: std::sync::atomic::AtomicU64,
    pub current_master_lufs: AtomicU32,
    pub current_gain_reduction_db: AtomicU32,
    pub hrtf_yaw: AtomicU32,
    pub hrtf_pitch: AtomicU32,
    pub hrtf_roll: AtomicU32,
    pub playing_track_ids: RwLock<HashMap<u64, String>>,
    /// 음원 파일 → 원래 샘플레이트(메모리로 읽을 때 적는다). 재생할 때 트랙별 표로 옮긴다.
    pub source_sample_rates: RwLock<HashMap<String, u32>>,
    /// 트랙 → 원래 샘플레이트(재생을 시작할 때 적는다). 화면의 리샘플링 배지(core::resample_status)가 읽는다.
    pub track_source_rates: RwLock<HashMap<String, u32>>,
    pub broadcast_lock: std::sync::Mutex<()>,

    pub state_sink: RwLock<Option<StreamSink<EngineStateUpdate>>>,

    pub active_device_channels: AtomicU32,
    /// 믹서가 처리하는 채널 수(core::processing_channels::mixer_width). 0이면 엔진이 아직 없다.
    pub processing_channels: AtomicU32,
    /// 출력 설정에서 켠 가장 높은 채널까지의 수(엔진 시작 로그의 "M채널 처리", 믹서 폭과 달리 16 하한 없음). 부하 배너가 쓴다.
    pub output_processing_channels: AtomicU32,
    /// 처리 폭이 바뀌어 엔진을 다시 열어 달라는 요청(출력 설정·스피커 배치 변경). 장치 유실 신호(`device_needs_reset`)와
    /// 따로 둔다 — 엔진 관리 스레드가 꺼낼 때 폭을 다시 비교해 이미 맞으면 건너뛴다
    /// (core::processing_channels::take_width_restart_request, 2026-11-21).
    pub processing_width_restart: AtomicBool,
    /// 오디오 콜백 처리 시간(µs). 콜백은 최댓값·예산 초과 횟수만 원자형으로 남기고,
    /// 엔진 스레드의 점검 루프가 읽어서 비우며 부하가 높으면 앱 로그에 남긴다.
    pub callback_max_us: AtomicU32,
    pub callback_budget_us: AtomicU32,
    pub callback_overruns: AtomicU32,
    /// 점검 사이 콜백 처리 시간 합(µs)과 횟수(평균용), 콜백 시작 간격의 최댓값(µs).
    pub callback_total_us: AtomicU32,
    pub callback_count: AtomicU32,
    pub callback_gap_max_us: AtomicU32,
    /// 콜백 간격이 100ms를 넘었을 때의 간격(µs, 0이면 없음)과 그 시각(unix ms). 엔진 점검 루프가 가져가 사건 로그에 남긴다.
    pub callback_big_gap_us: AtomicU32,
    pub callback_big_gap_at_ms: std::sync::atomic::AtomicU64,
    /// 점검 사이 처리 시간이 자기 버퍼 길이(받은 프레임)의 70%를 넘은 콜백 수, 앞 콜백과의 간격이
    /// 장치를 연 버퍼 길이의 1.5배를 넘은(장치가 늦게 불러 그 사이 이전 버퍼를 다시 냈을 수 있는) 콜백 수.
    pub callback_heavy: AtomicU32,
    pub callback_late: AtomicU32,
    pub engine_sample_rate: AtomicU32,
    pub is_exhibition_mode: AtomicBool,
    pub device_needs_reset: AtomicBool,
    pub watchdog_last_callback: std::sync::atomic::AtomicU64,
    /// 단조 시계 기준점(GLOBAL_STATE를 처음 만든 순간). 워치독처럼 시계 조정(NTP·시간대)에 흔들리면 안 되는 간격을 잰다.
    pub clock_anchor: std::time::Instant,
    pub engine_error: RwLock<Option<String>>,
    pub rta_magnitudes_ref: RwLock<Option<Arc<parking_lot::RwLock<Vec<f32>>>>>,
    /// 사용자가 켠 바이노럴 상태. 믹서는 장치 선택/재스캔 때마다 새로
    /// 만들어지는데, 예전에는 켜짐 여부가 믹서 필드에만 있어서 재시작하면
    /// 조용히 꺼졌다. UI 배지는 켜짐으로 남고 실제로는 바이노럴 없이 ch0 원본이
    /// 왼쪽 출력으로만 나갔다(실기 보고: "Ch1이 왼쪽에서만 들린다", "재스캔하고
    /// 다시 켜야 동작한다"). 새 믹서는 이 값으로 시작한다.
    pub binaural_enabled: AtomicBool,
    /// 사용자가 켠 All Mute. 바이노럴과 같은 이유로 새 믹서가 이 값으로 시작한다. 음소거 상태는 Dart
    /// 화면에만 있고 재동기화가 다시 보내지 않아, 예전에는 엔진이 스스로 재시작하면 음소거가 풀렸다.
    pub master_mute: AtomicBool,
}

impl Default for GlobalEngineState {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalEngineState {
    pub fn new() -> Self {
        let command_queue = crate::core::command_queue::CommandQueue::new(
            crate::core::command_queue::COMMAND_QUEUE_CAPACITY,
            crate::core::command_queue::EVENT_RESERVE,
        );
        let command_receiver = command_queue.receiver();

        let mut vu = Vec::with_capacity(4096);
        let mut enabled = Vec::with_capacity(4096);
        for _ in 0..4096 {
            vu.push(AtomicU32::new(0));
            enabled.push(AtomicBool::new(true));
        }
        let lufs_master = [
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
        ];
        Self {
            command_queue,
            command_drop_log: crate::core::command_queue::DropLog::new(),
            command_receiver,
            active_room_id: RwLock::new(None),
            theme_started: AtomicBool::new(false),
            cleared_room_ids: RwLock::new(Vec::new()),
            is_ducking: AtomicBool::new(false),
            ducking_enabled: AtomicBool::new(true),
            ducking_floor: AtomicU32::new(crate::core::ducking::DEFAULT_FLOOR.to_bits()),
            ducking_engaged: AtomicBool::new(false),
            enabled_channels: enabled,
            route_garbage_parked: AtomicU32::new(0),
            route_garbage_forgotten: AtomicU32::new(0),
            mono_rows_open: (0..4096).map(|_| AtomicBool::new(true)).collect(),
            stereo_rows_open: (0..4096).map(|_| AtomicBool::new(true)).collect(),
            multi_rows_open: (0..4096).map(|_| AtomicBool::new(true)).collect(),
            vu_levels: vu,
            lufs_master,
            sound_cache: RwLock::new(HashMap::new()),
            preloaded_sounds: RwLock::new(HashMap::new()),
            config: RwLock::new(None),
            config_version: std::sync::atomic::AtomicU64::new(0),
            current_master_lufs: AtomicU32::new(0),
            current_gain_reduction_db: AtomicU32::new(0),
            hrtf_yaw: AtomicU32::new(0),
            hrtf_pitch: AtomicU32::new(0),
            hrtf_roll: AtomicU32::new(0),
            playing_track_ids: RwLock::new(HashMap::new()),
            source_sample_rates: RwLock::new(HashMap::new()),
            track_source_rates: RwLock::new(HashMap::new()),
            broadcast_lock: std::sync::Mutex::new(()),
            state_sink: RwLock::new(None),
            active_device_channels: AtomicU32::new(0),
            processing_channels: AtomicU32::new(0),
            output_processing_channels: AtomicU32::new(0),
            processing_width_restart: AtomicBool::new(false),
            callback_max_us: AtomicU32::new(0),
            callback_budget_us: AtomicU32::new(0),
            callback_overruns: AtomicU32::new(0),
            callback_total_us: AtomicU32::new(0),
            callback_count: AtomicU32::new(0),
            callback_gap_max_us: AtomicU32::new(0),
            callback_big_gap_us: AtomicU32::new(0),
            callback_big_gap_at_ms: std::sync::atomic::AtomicU64::new(0),
            callback_heavy: AtomicU32::new(0),
            callback_late: AtomicU32::new(0),
            engine_sample_rate: AtomicU32::new(48000),
            is_exhibition_mode: AtomicBool::new(false),
            device_needs_reset: AtomicBool::new(false),
            watchdog_last_callback: std::sync::atomic::AtomicU64::new(0),
            clock_anchor: std::time::Instant::now(),
            engine_error: RwLock::new(None),
            rta_magnitudes_ref: RwLock::new(None),
            binaural_enabled: AtomicBool::new(false),
            master_mute: AtomicBool::new(false),
        }
    }

    pub fn broadcast_state(&self) {
        let room_id = self.active_room_id.read().unwrap_or_else(|e| e.into_inner()).clone();
        let ducking = self.is_ducking.load(Ordering::Relaxed);
        let playing_track_ids = {
            let guard = self.playing_track_ids.read().unwrap_or_else(|e| e.into_inner());
            let mut unique_ids: Vec<String> = guard.values().cloned().collect();
            unique_ids.sort();
            unique_ids.dedup();
            unique_ids
        };
        let (device_sample_rate, resample) = self.resample_summary(&playing_track_ids);

        let update = EngineStateUpdate {
            active_room_id: room_id,
            ducking_active: ducking,
            playing_track_ids,
            engine_error: self.engine_error.read().unwrap_or_else(|e| e.into_inner()).clone(),
            output_channel_count: self.active_device_channels.load(Ordering::Relaxed),
            short_term_lufs: f32::from_bits(self.current_master_lufs.load(Ordering::Relaxed)),
            gain_reduction_db: f32::from_bits(self.current_gain_reduction_db.load(Ordering::Relaxed)),
            theme_started: self.theme_started.load(Ordering::Relaxed),
            cleared_room_ids: self.cleared_room_ids.read().unwrap_or_else(|e| e.into_inner()).clone(),
            device_sample_rate,
            resampled_source_rates: resample.source_rates,
            resampled_track_count: resample.track_count,
        };

        if let Some(sink) = self.state_sink.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = sink.add(update);
        }
    }

    /// 장치 샘플레이트와, 재생 중인 트랙 중 그와 달라 바꾸고 있는 것의 요약(화면 배지). 설정(config) 잠금은
    /// 잡지 않는다: 재생 함수가 설정 읽기 잠금을 쥔 채 이 상태를 보낸다.
    pub fn resample_summary(
        &self,
        playing_track_ids: &[String],
    ) -> (u32, crate::core::resample_status::ResampleSummary) {
        let device_rate = self.engine_sample_rate.load(Ordering::Relaxed);
        let rates = self.track_source_rates.read().unwrap_or_else(|e| e.into_inner());
        (device_rate, crate::core::resample_status::summarize(device_rate, playing_track_ids, &rates))
    }

    /// 메모리로 읽은 음원 파일의 원래 샘플레이트를 적어 둔다.
    pub fn note_file_source_rate(&self, file_path: &str, rate: u32) {
        self.source_sample_rates
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(file_path.to_string(), rate);
    }

    /// 재생을 시작하는 트랙의 원래 샘플레이트를 적는다. [rate]가 없으면 파일 표에서 찾고, 거기도 없으면 적지 않는다.
    pub fn note_track_source_rate(&self, track_id: &str, file_path: &str, rate: Option<u32>) {
        let rate = rate.or_else(|| {
            self.source_sample_rates
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(file_path)
                .copied()
        });
        if let Some(rate) = rate {
            self.track_source_rates
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .insert(track_id.to_string(), rate);
        }
    }

    /// 테마 시작(true)·전체 정지(false). 클리어한 방 목록도 비운다. 알림은 부른 쪽의 다음 broadcast_state가 한다.
    pub fn set_theme_started(&self, started: bool) {
        self.theme_started.store(started, Ordering::Relaxed);
        self.cleared_room_ids.write().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// 방 클리어(대시보드 버튼·OSC). 알림은 부른 쪽의 다음 broadcast_state가 한다.
    pub fn mark_room_cleared(&self, room_id: &str) {
        let mut cleared = self.cleared_room_ids.write().unwrap_or_else(|e| e.into_inner());
        if !cleared.iter().any(|r| r == room_id) {
            cleared.push(room_id.to_string());
        }
    }

    pub fn set_active_room(&self, room_id: Option<String>) {
        let _lock = self.broadcast_lock.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut guard = self.active_room_id.write().unwrap_or_else(|e| e.into_inner());
            *guard = room_id;
        }
        self.broadcast_state();
    }

    pub fn set_ducking(&self, ducking: bool) {
        let _lock = self.broadcast_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.is_ducking.store(ducking, Ordering::Relaxed);
        self.broadcast_state();
    }

    /// 단조 밀리초(앱 시작 기준, 1부터). 0은 "아직 콜백 없음"으로 쓰므로 1을 더한다. 벽시계가 아니라 시계 조정에
    /// 흔들리지 않는다. 오디오 콜백에서 불러도 된다(할당·잠금 없음).
    pub fn monotonic_ms(&self) -> u64 {
        self.clock_anchor.elapsed().as_millis() as u64 + 1
    }

    /// 오디오 콜백에 명령을 보낸다. 절대 기다리지 않는다. 등급은 명령 종류로 정한다(`AudioCommand::class`). 상태·위치
    /// 명령을 버린 것은 호출한 쪽에 오류가 아니고, 사건(재생·정지 등)을 넣지 못하면 `Err(QueueFull)`이다(설계 5.2).
    pub fn send_command(&self, cmd: AudioCommand) -> Result<(), crate::core::command_queue::CommandRejected> {
        let class = cmd.class();
        self.send_classified(cmd, class)
    }

    /// 사건 등급으로 보낸다. 재생 경로가 `PlayTrack`과 함께 보내는 방 음량처럼, 보내는 경로가 등급을 정할 때 쓴다.
    pub fn send_event(&self, cmd: AudioCommand) -> Result<(), crate::core::command_queue::CommandRejected> {
        self.send_classified(cmd, crate::core::command_queue::CommandClass::Event)
    }

    fn send_classified(
        &self,
        cmd: AudioCommand,
        class: crate::core::command_queue::CommandClass,
    ) -> Result<(), crate::core::command_queue::CommandRejected> {
        use crate::core::command_queue::{CommandClass, DropKind, Sent};
        let engine_active = crate::api::simple::ENGINE_ACTIVE.load(Ordering::SeqCst);
        let result = self.command_queue.send(cmd, class, engine_active);
        let kind = match (&result, class) {
            (Ok(Sent::Dropped), CommandClass::State) => Some(DropKind::StateDropped),
            (Err(_), _) => Some(DropKind::EventRejected),
            _ => None,
        };
        if let Some(line) = kind.and_then(|k| self.command_drop_log.note(k, self.monotonic_ms())) {
            self.log(line);
        }
        result.map(|_| ())
    }

    pub fn log(&self, msg: String) {
        println!("{}", msg);

        // 로그 파일에 남긴다. 크기를 넘으면 뒤로 밀어 개수를 제한한다(core::log_file).
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = crate::core::log_file::append_line(
            &crate::core::log_file::log_dir(),
            &format!("[{}] {}", time, msg),
            crate::core::log_file::MAX_LOG_BYTES,
            crate::core::log_file::KEEP_ROTATED,
        );
    }

    pub fn add_playing_track(&self, instance_id: u64, track_id: String) {
        let _lock = self.broadcast_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut guard = self.playing_track_ids.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(instance_id, track_id);
        drop(guard);
        self.broadcast_state();
    }

    pub fn remove_playing_track(&self, instance_id: u64) {
        let _lock = self.broadcast_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut guard = self.playing_track_ids.write().unwrap_or_else(|e| e.into_inner());
        if guard.remove(&instance_id).is_some() {
            drop(guard);
            self.broadcast_state();
        }
    }

    pub fn remove_playing_tracks_by_track_id(&self, track_id: &str) {
        let _lock = self.broadcast_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut guard = self.playing_track_ids.write().unwrap_or_else(|e| e.into_inner());
        let initial_len = guard.len();
        guard.retain(|_, v| v != track_id);
        if guard.len() != initial_len {
            drop(guard);
            self.broadcast_state();
        }
    }

    /// 방 비우기: 그 방 트랙만 재생 목록에서 뺀다. 엔진의 ClearRoom도 그 방 인스턴스만 멈춘다.
    /// 예전에는 목록 전체를 지워서 다른 방이 계속 재생 중인데 목록에서 사라졌다(재시작 복원과 루프
    /// 중복 방지가 이 목록을 본다).
    pub fn remove_playing_tracks_of_room(&self, room_id: &str) {
        let track_ids: Vec<String> = self
            .config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|c| c.rooms.iter().find(|r| r.id == room_id))
            .map(|r| r.tracks.iter().map(|t| t.id.clone()).collect())
            .unwrap_or_default();
        let _lock = self.broadcast_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut guard = self.playing_track_ids.write().unwrap_or_else(|e| e.into_inner());
        let initial_len = guard.len();
        guard.retain(|_, v| !track_ids.contains(v));
        if guard.len() != initial_len {
            drop(guard);
            self.broadcast_state();
        }
    }

    pub fn clear_playing_tracks(&self) {
        let _lock = self.broadcast_lock.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut guard = self.playing_track_ids.write().unwrap_or_else(|e| e.into_inner());
            guard.clear();
        }
        self.broadcast_state();
    }
}


/// 재생 인스턴스 번호. 재생 목록과 커서 표(audio::playback_cursor)의 열쇠라 겹치면 안 되고, 0은 커서 표의
/// 빈 칸 표시라 쓰지 않는다. 예전에는 시계(나노초)를 썼는데 macOS 해상도가 1µs라 동시 재생에서 겹쳤다.
pub fn next_instance_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// 오디오 스레드에서 쓰는 디버그 플래그.
///
/// `std::env::var`는 전역 락을 잡고 결과 String을 힙에 할당한다. DSP Law 1/2가
/// 금지하는 동작인데, 예전에는 오디오 콜백과 커맨드 핸들러 안에서 직접 불렀다.
/// 스피커를 드래그하면 방위각이 매 콜백 갱신되면서 채널마다 이 호출이 돌아
/// 오디오 스레드가 긁히는 소리("드드륵")가 났다.
///
/// 프로세스 시작 후 한 번만 읽고 그 뒤로는 원자적 bool 읽기만 한다.
pub mod debug_flags {
    use std::sync::OnceLock;

    static BINAURAL: OnceLock<bool> = OnceLock::new();
    static TRACE_CMD: OnceLock<bool> = OnceLock::new();

    /// `ATMOS_DEBUG_BINAURAL`이 설정되어 있는가.
    #[inline(always)]
    pub fn binaural() -> bool {
        *BINAURAL.get_or_init(|| std::env::var("ATMOS_DEBUG_BINAURAL").is_ok())
    }

    /// `ATMOS_TRACE_CMD`가 설정되어 있는가.
    #[inline(always)]
    pub fn trace_cmd() -> bool {
        *TRACE_CMD.get_or_init(|| std::env::var("ATMOS_TRACE_CMD").is_ok())
    }
}
