//! 큐가 가득 찼을 때의 재생 경로(명령 채널 고정 크기 설계 5.2, 6절 6·7). 유지자를 대기로 바꾸는 시험과 섞이면 재생이
//! 다른 이유(대기 중 재생 거절)로 실패하므로 따로 둔다. 전역 큐를 쓰므로 하나씩 돈다.
use rust_lib_atmos_mixer_pro::api::simple::api_play_track;
use rust_lib_atmos_mixer_pro::common::commands::AudioCommand;
use rust_lib_atmos_mixer_pro::common::config::{AppConfig, RoomConfig, TrackConfig};
use rust_lib_atmos_mixer_pro::core::command_queue::{COMMAND_QUEUE_CAPACITY, EVENT_RESERVE};
use rust_lib_atmos_mixer_pro::core::group_start::{current_epoch, play_group_outcome};
use rust_lib_atmos_mixer_pro::core::state::GLOBAL_STATE;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;

static SERIAL: Mutex<()> = Mutex::new(());

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("atmos_command_queue_play_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 2채널 16bit 0.2초 WAV.
fn stereo_wav(path: &Path) {
    let spec = hound::WavSpec { channels: 2, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..9_600 {
        let v = ((i as f32 * 0.05).sin() * 3000.0) as i16;
        w.write_sample(v).unwrap();
        w.write_sample(v / 2).unwrap();
    }
    w.finalize().unwrap();
}

/// 방 하나에 트랙 하나. `is_loop`이면 디스크 스트리밍 경로, 아니면 메모리 경로로 재생한다.
fn install(path: &Path, is_loop: bool) {
    GLOBAL_STATE.engine_sample_rate.store(48_000, Ordering::SeqCst);
    *GLOBAL_STATE.config.write().unwrap() = Some(AppConfig {
        rooms: vec![RoomConfig {
            id: "room_q".to_string(),
            name: "방".to_string(),
            color_hex: "#000000".to_string(),
            volume: 0.7,
            clear_osc_address: String::new(),
            tracks: vec![TrackConfig {
                id: "t".to_string(),
                name: "t".to_string(),
                file_path: path.to_string_lossy().into_owned(),
                volume: 1.0,
                is_loop,
                is_streaming: is_loop,
                output_channel: 0,
                output_stereo: true,
                play_osc_address: String::new(),
                stop_osc_address: String::new(),
                routes: vec![],
            }],
        }],
        ..AppConfig::default()
    });
    GLOBAL_STATE.clear_playing_tracks();
    drain();
}

fn drain() -> Vec<AudioCommand> {
    std::iter::from_fn(|| GLOBAL_STATE.command_receiver.try_recv().ok()).collect()
}

fn playing_count() -> usize {
    GLOBAL_STATE.playing_track_ids.read().unwrap().len()
}

#[test]
fn 가득_차서_거절된_재생은_재생_목록에_남지_않는다() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let wav = dir().join("full.wav");
    stereo_wav(&wav);
    for is_loop in [true, false] {
        install(&wav, is_loop);
        while GLOBAL_STATE.send_command(AudioCommand::StopAll).is_ok() {}
        assert_eq!(GLOBAL_STATE.command_receiver.len(), COMMAND_QUEUE_CAPACITY);
        let before = playing_count();
        assert!(api_play_track("room_q".into(), "t".into()).is_err(), "가득 찬 큐에 재생이 들어갔다(is_loop={is_loop})");
        assert_eq!(playing_count(), before, "거절된 재생이 재생 목록에 남았다(is_loop={is_loop})");
        drain();
    }
}

#[test]
fn 재생_경로의_방_음량은_재생과_같이_들어간다() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let wav = dir().join("reserve.wav");
    stereo_wav(&wav);
    install(&wav, false);
    for _ in 0..(COMMAND_QUEUE_CAPACITY - EVENT_RESERVE) {
        GLOBAL_STATE.send_command(AudioCommand::SetLfeBoostEnabled { enabled: true }).unwrap();
    }
    api_play_track("room_q".into(), "t".into()).unwrap();
    let cmds = drain();
    assert!(
        cmds.iter().any(|c| matches!(c, AudioCommand::SetMasterVolume { volume, .. } if (*volume - 0.7).abs() < 1e-6)),
        "예약 칸에서 재생의 방 음량이 빠졌다"
    );
    assert!(cmds.iter().any(|c| matches!(c, AudioCommand::PlayTrack { .. })));
    GLOBAL_STATE.clear_playing_tracks();
}

/// 그룹 시작(StartGroup)이 가득 찬 큐에 거절되면 대기(armed)로 보낸 트랙은 영영 시작되지 않는다. 그 트랙이 재생 목록에
/// 남으면 화면은 "재생 중"이고, 루프는 중복 재생 막기에 걸려 다시 틀어도 나지 않는다(최종 검토 지적). 그래서 시작하지
/// 않았다고 돌려주고 재생 목록에서 빼며, 그 트랙들을 실패로 돌려준다.
#[test]
fn 그룹_시작이_거절되면_재생_목록에서_빼고_시작하지_않았다고_돌려준다() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let wav = dir().join("group.wav");
    stereo_wav(&wav);
    install(&wav, true);
    let extra = {
        let mut cfg = GLOBAL_STATE.config.write().unwrap();
        let room = &mut cfg.as_mut().unwrap().rooms[0];
        let mut t2 = room.tracks[0].clone();
        t2.id = "t2".to_string();
        t2.name = "t2".to_string();
        room.tracks.push(t2);
        room.tracks.len()
    };
    assert_eq!(extra, 2);
    // 트랙마다 사건 두 개(방 음량 + 재생)가 들어갈 자리만 남기고 채운다. 그룹 시작은 자리가 없다.
    while GLOBAL_STATE.command_receiver.len() < COMMAND_QUEUE_CAPACITY - 4 {
        GLOBAL_STATE.send_command(AudioCommand::StopAll).unwrap();
    }
    let plan = vec![
        ("room_q".to_string(), "t".to_string(), 0.0),
        ("room_q".to_string(), "t2".to_string(), 0.0),
    ];
    let outcome = play_group_outcome(&plan, current_epoch());
    let queued_plays = drain().iter().filter(|c| matches!(c, AudioCommand::PlayTrack { .. })).count();
    assert_eq!(queued_plays, 2, "두 트랙의 재생 명령은 큐에 들어갔어야 한다");
    assert!(!outcome.started, "그룹 시작이 거절됐는데 시작했다고 돌려줬다");
    assert_eq!(playing_count(), 0, "시작되지 못한 그룹 트랙이 재생 목록에 남았다");
    assert_eq!(outcome.failed.len(), 2, "시작되지 못한 트랙을 실패로 돌려줘야 한다");
}
