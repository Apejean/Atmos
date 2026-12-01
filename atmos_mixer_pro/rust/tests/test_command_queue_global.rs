//! 전역 명령 큐(`GLOBAL_STATE.send_command`)의 넣기 규칙(명령 채널 고정 크기 설계 5.2, 6절 4·5·6·7).
//! 전역 큐·유지자 상태·`ENGINE_ACTIVE`를 함께 쓰므로 이 파일의 시험은 잠금으로 하나씩 돈다.
use rust_lib_atmos_mixer_pro::api::simple::{
    api_set_crossover_frequency, api_set_lfe_boost_enabled, api_update_sound_source_position, ENGINE_ACTIVE,
};
use rust_lib_atmos_mixer_pro::common::commands::AudioCommand;
use rust_lib_atmos_mixer_pro::core::engine_keeper::{self, EngineState, OpenRequest, StartFailure};
use rust_lib_atmos_mixer_pro::core::state::GLOBAL_STATE;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn drain() -> Vec<AudioCommand> {
    std::iter::from_fn(|| GLOBAL_STATE.command_receiver.try_recv().ok()).collect()
}

fn never_found(_req: &OpenRequest) -> Result<(), StartFailure> {
    Err(StartFailure::NotFound("없음".into()))
}

fn no_resume() {}

#[test]
fn 위치_명령은_엔진이_멈춘_동안_쌓이지_않고_재생은_들어간다() {
    let _g = serial();
    ENGINE_ACTIVE.store(false, Ordering::SeqCst);
    drain();
    for _ in 0..5000 {
        api_update_sound_source_position("global_trajectory".into(), 0.0, 0.0, 0.0);
    }
    assert_eq!(GLOBAL_STATE.command_receiver.len(), 0, "엔진이 멈춘 동안 위치 명령이 큐에 쌓였다");
    assert!(GLOBAL_STATE.send_command(AudioCommand::StopAll).is_ok());
    assert_eq!(GLOBAL_STATE.command_receiver.len(), 1);
    drain();
}

#[test]
fn 유지자가_대기여도_상태_명령은_들어간다() {
    let _g = serial();
    engine_keeper::set_test_hooks(never_found, no_resume, 5);
    engine_keeper::user_started(Some("[ASIO] 시험 장치".into()), &Err(StartFailure::NotFound("없음".into())));
    assert_eq!(engine_keeper::state(), EngineState::WaitingForDevice);
    drain();
    // 장치 복귀 때 Dart 재동기화는 유지자 상태가 아직 대기일 때 올 수 있다(설계 2절). 그래도 들어가야 한다.
    api_set_lfe_boost_enabled(true);
    api_set_crossover_frequency(90.0);
    assert_eq!(drain().len(), 2, "유지자가 대기인 동안 상태 명령이 버려졌다");
}
