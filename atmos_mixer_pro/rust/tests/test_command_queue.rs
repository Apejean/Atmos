//! 명령 큐의 넣기 규칙(명령 채널 고정 크기 설계 `docs/superpowers/specs/2026-11-30-fixed-size-command-channel-design.md`
//! 5.2): 끝 예약 칸은 사건 전용, 위치는 엔진이 돌 때만, 가득 차면 상태·위치는 버리고 사건은 거절한다. 보내는 쪽은
//! 절대 기다리지 않는다.
use rust_lib_atmos_mixer_pro::audio::player::SoundInstance;
use rust_lib_atmos_mixer_pro::common::commands::AudioCommand;
use rust_lib_atmos_mixer_pro::common::config::Point3D;
use rust_lib_atmos_mixer_pro::core::command_queue::{
    CommandClass, CommandQueue, CommandRejected, DropKind, DropLog, Sent, COMMAND_QUEUE_CAPACITY,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn state() -> AudioCommand {
    AudioCommand::SetLfeBoostEnabled { enabled: true }
}
fn stop_all() -> AudioCommand {
    AudioCommand::StopAll
}
fn position() -> AudioCommand {
    AudioCommand::UpdateTrajectoryPosition { position: Point3D::default() }
}

#[test]
fn 미리_잡는_명령_큐_메모리는_8mb_이하다() {
    let bytes = COMMAND_QUEUE_CAPACITY * (std::mem::size_of::<AudioCommand>() + 8);
    println!(
        "size_of AudioCommand={} SoundInstance={} 미리 잡는 바이트={bytes}",
        std::mem::size_of::<AudioCommand>(),
        std::mem::size_of::<SoundInstance>()
    );
    assert!(bytes <= 8 * 1024 * 1024, "명령 큐가 미리 잡는 메모리 {bytes}바이트가 8MB를 넘는다");
}

#[test]
fn 예약_경계까지_상태가_들어가고_경계부터는_사건만_들어간다() {
    let q = CommandQueue::new(8, 2);
    for _ in 0..6 {
        assert_eq!(q.send(state(), CommandClass::State, true), Ok(Sent::Queued));
    }
    assert_eq!(q.send(state(), CommandClass::State, true), Ok(Sent::Dropped));
    assert_eq!(q.send(stop_all(), CommandClass::Event, true), Ok(Sent::Queued));
    assert_eq!(q.send(stop_all(), CommandClass::Event, true), Ok(Sent::Queued));
    assert_eq!(q.send(stop_all(), CommandClass::Event, true), Err(CommandRejected::QueueFull));
    assert_eq!(q.send(state(), CommandClass::State, true), Ok(Sent::Dropped));
    assert_eq!(q.len(), 8);
    let c = q.counts();
    assert_eq!((c.state_dropped, c.events_rejected), (2, 1));
}

#[test]
fn 위치_명령은_엔진이_돌_때만_들어간다() {
    let q = CommandQueue::new(8, 2);
    assert_eq!(q.send(position(), CommandClass::Position, false), Ok(Sent::Dropped));
    assert_eq!(q.len(), 0);
    assert_eq!(q.send(position(), CommandClass::Position, true), Ok(Sent::Queued));
    assert_eq!(q.counts().position_dropped, 1);
}

#[test]
fn 위치_명령도_예약_칸은_쓰지_않는다() {
    let q = CommandQueue::new(8, 2);
    for _ in 0..6 {
        assert_eq!(q.send(position(), CommandClass::Position, true), Ok(Sent::Queued));
    }
    assert_eq!(q.send(position(), CommandClass::Position, true), Ok(Sent::Dropped));
    assert_eq!(q.len(), 6);
}

#[test]
fn 여러_스레드가_동시에_보내도_막히지_않는다() {
    let q = Arc::new(CommandQueue::new(8, 2));
    let started = Instant::now();
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let q = q.clone();
            std::thread::spawn(move || {
                for _ in 0..1000 {
                    let _ = q.send(state(), CommandClass::State, true);
                    let _ = q.send(stop_all(), CommandClass::Event, true);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("보내는 스레드가 끝나지 않았다");
    }
    assert!(started.elapsed() < Duration::from_secs(1), "보내기가 막혔다: {:?}", started.elapsed());
    assert!(q.len() <= 8);
}

#[test]
fn 등급_분류() {
    for cmd in [
        AudioCommand::StopAll,
        AudioCommand::StopTrack { room_id: 1, track_id: 2 },
        AudioCommand::StartGroup { group_id: 1 },
        AudioCommand::CancelGroup { group_id: 1 },
        AudioCommand::ClearRoom { room_id: 1 },
    ] {
        assert_eq!(cmd.class(), CommandClass::Event);
    }
    assert_eq!(position().class(), CommandClass::Position);
    assert_eq!(state().class(), CommandClass::State);
    assert_eq!(AudioCommand::SetMasterVolume { room_id: 1, volume: 0.5 }.class(), CommandClass::State);
}

#[test]
fn 묶음_로그는_처음_한_줄_뒤_10초에_한_번만_적는다() {
    let log = DropLog::new();
    let first = log.note(DropKind::StateDropped, 1_000).expect("처음 버린 것은 바로 적는다");
    assert!(first.contains("상태 명령"), "{first}");
    for t in 1_001..1_100 {
        assert!(log.note(DropKind::StateDropped, t).is_none());
    }
    assert!(log.note(DropKind::EventRejected, 5_000).is_none());
    let line = log.note(DropKind::StateDropped, 11_001).expect("10초 뒤 묶은 줄");
    assert!(line.contains("상태 명령 100개") && line.contains("재생·정지 1개"), "{line}");
    assert!(log.note(DropKind::StateDropped, 11_002).is_none());
}
