use crate::audio::player::SoundInstance;

// PlayTrack이 인스턴스를 값으로 담아 다른 명령보다 크다. 콜백에서 Box를 풀지 않으려고 일부러 그렇게 둔다.
#[allow(clippy::large_enum_variant)]
pub enum AudioCommand {
    /// 재생할 인스턴스는 오디오 스레드 밖(api_play_track, FRB 워커 스레드)에서
    /// 미리 생성해 보낸다. 오디오 스레드는 풀 슬롯에 옮겨 담기만 하므로
    /// 콜백 내 힙 할당이 발생하지 않는다(Law 1). Box에 담지 않고 값으로 보낸다. Box에서 꺼내면
    /// 그 메모리가 콜백 안에서 풀렸다(2026-10-30).
    PlayTrack {
        instance: SoundInstance,
        room_volume: f32,
    },
    StopTrack {
        room_id: u32,
        track_id: u32,
    },
    StopAll,
    /// 그룹 시작: 대기(armed) 중인 같은 그룹의 인스턴스를 이 명령이 든 블록의 첫 샘플에서 함께 시작한다
    /// (docs/superpowers/specs/2026-11-12-group-start-design.md). 인스턴스는 PlayTrack으로 먼저 들어와 있고,
    /// 이 명령은 id만 싣는다(콜백 안 할당 금지).
    StartGroup {
        group_id: u64,
    },
    /// 그룹 취소: 준비하는 동안 정지가 끼어들었을 때, 아직 대기 중인 그 그룹 인스턴스를 들리지 않게 정리한다.
    CancelGroup {
        group_id: u64,
    },
    SetBinauralEnabled {
        enabled: bool,
    },
    SetReverbParams {
        mix: f32,
        decay: f32,
    },
    SetMasterMute {
        muted: bool,
    },
    ApplyAllChannelTunings {
        tunings: Vec<(usize, f32, Vec<crate::common::config::EqBand>, bool, f32)>,
    },
    SetMasterVolume {
        room_id: u32,
        volume: f32,
    },
    SetTrackVolume {
        room_id: u32,
        track_id: u32,
        volume: f32,
    },
    SetTrackOutput {
        room_id: u32,
        track_id: u32,
        output_channel: usize,
        output_stereo: bool,
    },
    /// 트랙의 연결 표를 바꾼다(매트릭스 라우팅 6.4). `entries`는 오디오 스레드 밖에서 검증·변환했다
    /// (`audio::route::resolve_routes`). 콜백은 인스턴스가 미리 잡은 배열에 복사만 하고, 받은 Vec은 정리 스레드로 넘긴다.
    SetTrackRoutes {
        room_id: u32,
        track_id: u32,
        entries: Vec<crate::audio::route::RouteEntry>,
    },
    ClearRoom {
        room_id: u32,
    },
    SetChannelDelay {
        channel: usize,
        delay_ms: f32,
    },
    SetSpatialReverb {
        is_enabled: bool,
        room_size: f32,
        decay_time: f32,
        pre_delay_ms: f32,
        damp: f32,
        density: f32,
        dry_wet: f32,
    },
    SetChannelSpatialReverb {
        channel: usize,
        is_enabled: bool,
        room_size: f32,
        decay_time: f32,
        pre_delay_ms: f32,
        damp: f32,
        density: f32,
        dry_wet: f32,
    },
    SetChannelReverbSend {
        channel: usize,
        send: f32,
    },
    /// LFE +10dB 토글. 서브 채널 자기 신호(.1 LFE 트랙)를 120Hz 로우패스 이후에 +10dB.
    SetLfeBoostEnabled {
        enabled: bool,
    },
    // 서브우퍼 지정(베이스 매니지먼트)은 방별이라 스피커 속성으로 UpdateSpatialConfig에
    // 실려 온다(channel_is_sub, bass_route). 예전의 전역 SetBassManagementEnabled /
    // SetLfeChannel은 서브가 하나뿐이라 다른 방 저역까지 모아서 없앴다.
    SetCrossoverFrequency {
        freq: f32,
    },
    SetChannelEq {
        channel: usize,
        bands: Vec<crate::common::config::EqBand>,
    },
    ApplyChannelTuning {
        channel: usize,
        delay_ms: f32,
        eq_bands: Vec<crate::common::config::EqBand>,
        phase_invert: bool,
        gain_db: f32,
    },
    UpdateSpatialConfig {
        /// 리스너(마네킹) 기준점. 방위각 계산의 기준이며, RoomZone이 없어도
        /// 스피커 위치가 반영되게 한다. 없으면 엔진이 폴백한다.
        listener_position: Option<crate::common::config::Point3D>,
        channel_positions: Vec<Option<crate::common::config::Point3D>>,
        /// 채널별 스피커가 속한 방 ID(RoomZone.room_id). 없으면 좌표로 찾는다
        /// (acoustic::bind_channel_zone 참고).
        channel_room_ids: Vec<Option<u32>>,
        /// 지금 화면에서 보고 있는 방. 헤드폰 미리듣기(바이노럴)를 이 방 기준으로
        /// 계산한다. None이면 전체 채널을 렌더링한다.
        active_room_id: Option<u32>,
        room_zones: Vec<crate::common::config::RoomZone>,
        trajectory: Option<crate::common::config::Trajectory>,
        // 채널별 초기반사음(1차 반사) 탭 6슬롯. len == channel_positions.len().
        // api_update_spatial_config_json()(비-오디오 스레드)에서 미리 계산되어 실려온다.
        early_reflection_taps: Vec<[crate::audio::acoustic::EarlyReflectionTap; 6]>,
        /// 채널별 서브우퍼 지정(스피커 인스펙터의 Set as LFE Subwoofer).
        channel_is_sub: Vec<bool>,
        /// 채널별 저역을 보낼 같은 방 서브 채널(audio::bass_route::compute_bass_route).
        /// 비-오디오 스레드에서 미리 계산해 오디오 스레드는 표를 바꿔 끼우기만 한다.
        bass_route: Vec<Option<usize>>,
        /// 채널별 현장 물리 밴드(헤드폰 미리듣기 전용, 슬롯 고정). Dart position_eq.dart의
        /// computeFieldPhysicsBands가 자동 EQ와 같은 모델로 계산해 보낸다.
        channel_sim_bands:
            Vec<[crate::common::config::EqBand; crate::audio::binaural::MAX_SIM_BANDS]>,
    },
    SetChannelEarlyRefMix {
        channel: usize,
        mix: f32,
    },
    UpdateTrajectoryPosition {
        position: crate::common::config::Point3D,
    },
    UpdateSingleBandEq {
        channel: usize,
        band: usize,
        freq: f32,
        gain_db: f32,
        q_factor: f32,
        filter_type_idx: u8,
    },
    /// 문자열 대신 bool로 보낸다 — 콜백이 명령을 버릴 때 문자열이 풀렸다(명령 채널 고정 크기 설계 5.4). 참이면 궤적이
    /// 없을 때 새로 만든다(예전 `sound_id`가 "global_trajectory"·"trajectory"일 때).
    UpdateSoundSourcePosition {
        create_trajectory: bool,
        x: f32,
        y: f32,
        z: f32,
    },
    ApplyGlobalTuning {
        master_headroom_db: f32,
        peak_limiter_enabled: bool,
    },
}

impl AudioCommand {
    /// 명령 큐의 넣기 등급(설계 `2026-11-30-fixed-size-command-channel-design.md` 5.2). 재생 경로가 함께 보내는 방
    /// 음량처럼 보내는 경로가 등급을 정하는 경우는 `GlobalEngineState::send_event`가 따로 맡는다.
    pub fn class(&self) -> crate::core::command_queue::CommandClass {
        use crate::core::command_queue::CommandClass;
        match self {
            AudioCommand::PlayTrack { .. }
            | AudioCommand::StopTrack { .. }
            | AudioCommand::StopAll
            | AudioCommand::StartGroup { .. }
            | AudioCommand::CancelGroup { .. }
            | AudioCommand::ClearRoom { .. } => CommandClass::Event,
            AudioCommand::UpdateTrajectoryPosition { .. } | AudioCommand::UpdateSoundSourcePosition { .. } => {
                CommandClass::Position
            }
            _ => CommandClass::State,
        }
    }
}
