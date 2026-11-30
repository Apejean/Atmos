//! 오디오 콜백 안의 명령 처리와 블록 처리는 힙을 잡거나 풀지 않는다(3법칙 1·2, 2026-10-30).
//!
//! 이 시험 파일에만 쓰는 전역 할당자가, 시험 스레드에서 무장한 동안의 할당·재할당·해제 횟수를 센다(정리
//! 스레드처럼 다른 스레드가 푸는 것은 세지 않는다). 예전에는 콜백 안에서 이런 일이 있었다(HANDOFF "기존 3법칙
//! 위반"): 재생 명령의 Box 해제, 한 밴드 EQ 변경의 `target_bands` 복제, 채널 튜닝 일괄 적용의 Vec 해제, 장치가
//! 임시 버퍼보다 큰 블록을 줄 때의 `temp_buf.resize`.
use rust_lib_atmos_mixer_pro::audio::engine::{AudioEngine, ENGINE_GENERATION};
use rust_lib_atmos_mixer_pro::audio::mixer::AudioMixer;
use rust_lib_atmos_mixer_pro::audio::player::SoundInstance;
use rust_lib_atmos_mixer_pro::common::commands::AudioCommand;
use rust_lib_atmos_mixer_pro::common::config::EqBand;
use rust_lib_atmos_mixer_pro::core::state::GLOBAL_STATE;
use rust_lib_atmos_mixer_pro::core::command_queue::{CommandClass, CommandQueue, COMMAND_QUEUE_CAPACITY, EVENT_RESERVE};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::Ordering;

const FS: u32 = 48_000;
const CH: usize = 2;
const BLOCK: usize = 480;

struct CountingAlloc;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static HEAP_OPS: Cell<usize> = const { Cell::new(0) };
}

fn count() {
    // const 초기화 TLS만 읽는다(지연 초기화가 할당자 안에서 다시 할당하지 않게).
    let _ = ARMED.try_with(|armed| {
        if armed.get() {
            HEAP_OPS.with(|n| n.set(n.get() + 1));
        }
    });
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc_zeroed(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static ALLOCATOR: CountingAlloc = CountingAlloc;

/// `f`를 도는 동안 이 스레드의 힙 할당·재할당·해제 횟수.
fn heap_ops(f: impl FnOnce()) -> usize {
    // 전역 상태는 처음 읽을 때 만들어진다. 그 할당을 세지 않게 무장 전에 한 번 읽는다.
    let _ = GLOBAL_STATE.enabled_channels.len();
    HEAP_OPS.with(|n| n.set(0));
    ARMED.with(|a| a.set(true));
    f();
    ARMED.with(|a| a.set(false));
    HEAP_OPS.with(|n| n.get())
}

fn instance(instance_id: u64) -> SoundInstance {
    SoundInstance::new(
        instance_id, 1, 1, "t".into(), None, None, FS, 1, false, 1.0, 1, false, None,
        GLOBAL_STATE.enabled_channels.len(),
    )
}

/// 명령 하나를 콜백 첫머리(begin_callback)로 처리하고, 그동안의 힙 연산 횟수를 돌려준다.
fn ops_for_command(mixer: &mut AudioMixer, cmd: AudioCommand) -> usize {
    let (cmd_tx, cmd_rx) = crossbeam_channel::bounded(4);
    cmd_tx.send(cmd).unwrap();
    let generation = ENGINE_GENERATION.load(Ordering::SeqCst);
    let mut handled = false;
    let ops = heap_ops(|| handled = AudioEngine::begin_callback(mixer, &cmd_rx, generation));
    assert!(handled);
    ops
}

fn mixer() -> AudioMixer {
    let (gc_tx, _gc_rx) = crossbeam_channel::bounded(16);
    AudioMixer::new(FS, CH, BLOCK, gc_tx, None)
}

#[test]
fn 재생_명령을_풀에_담을_때_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    let cmd = AudioCommand::PlayTrack { instance: instance(7), room_volume: 1.0 };
    assert_eq!(ops_for_command(&mut mixer, cmd), 0, "재생 명령 처리 중 콜백에서 힙을 잡거나 풀었다");
    assert!(mixer.instances.iter().flatten().any(|i| i.instance_id == 7));
}

#[test]
fn 한_밴드_eq_변경은_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    let cmd = AudioCommand::UpdateSingleBandEq {
        channel: 1,
        band: 2,
        freq: 1000.0,
        gain_db: -3.0,
        q_factor: 1.4,
        filter_type_idx: 2,
    };
    assert_eq!(ops_for_command(&mut mixer, cmd), 0, "한 밴드 EQ 변경 중 콜백에서 힙을 잡거나 풀었다");
    let band = &mixer.channel_dsp[1].target_bands[2];
    assert_eq!((band.freq, band.gain, band.q_factor), (1000.0, -3.0, 1.4));
}

#[test]
fn 채널_튜닝_일괄_적용은_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    let bands = vec![EqBand { gain: 2.0, ..EqBand::default() }; 3];
    let tunings = vec![(0, 1.5, bands.clone(), true, -2.0), (1, 0.0, bands, false, 0.0)];
    let cmd = AudioCommand::ApplyAllChannelTunings { tunings };
    assert_eq!(ops_for_command(&mut mixer, cmd), 0, "채널 튜닝 적용 중 콜백에서 Vec을 풀었다");
    assert!(mixer.channel_dsp[0].phase_invert);
    assert_eq!(mixer.channel_dsp[0].target_bands[0].gain, 2.0);
}

#[test]
fn 장치가_임시_버퍼보다_큰_블록을_줘도_늘리지_않고_나눠서_모두_채운다() {
    let mut mixer = mixer();
    // 임시 버퍼는 100프레임분, 장치는 333프레임을 달라고 한다(4조각).
    let mut temp_buf = vec![0.0f32; 100 * CH];
    let mut data = vec![0.5f32; 333 * CH];
    let mut frames = 0;
    let ops = heap_ops(|| frames = AudioEngine::render_block(&mut mixer, &mut temp_buf, &mut data, CH, CH));
    assert_eq!(ops, 0, "큰 블록에서 콜백 안 임시 버퍼를 늘렸다");
    assert_eq!(frames, 333);
    assert_eq!(temp_buf.len(), 100 * CH);
    // 재생 중인 소리가 없으니 믹서 출력은 무음이다. 마지막 프레임까지 모두 덮어써야 한다.
    assert!(data.iter().all(|&s| s == 0.0), "임시 버퍼를 넘는 뒤쪽 프레임을 채우지 않았다");
}

#[test]
fn 그룹_시작과_밀린_만큼_건너뛰기는_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    let (mut tx, rx) = rtrb::RingBuffer::<Vec<f32>>::new(64);
    let mut inst = instance(9);
    inst.stream_receiver = Some(rx);
    inst.arm_for_group(5);
    mixer.instances[0] = Some(inst);
    let cmd = AudioCommand::StartGroup { group_id: 5 };
    assert_eq!(ops_for_command(&mut mixer, cmd), 0, "그룹 시작 처리 중 콜백에서 힙을 건드렸다");

    let mut temp = vec![0.0f32; BLOCK * CH];
    let mut data = vec![0.0f32; BLOCK * CH];
    // 첫 묶음이 아직 없어 한 블록 밀린다.
    let ops = heap_ops(|| {
        AudioEngine::render_block(&mut mixer, &mut temp, &mut data, CH, CH);
    });
    assert_eq!(ops, 0, "묶음을 기다리며 밀린 프레임을 셀 때 힙을 건드렸다");
    // 디코더가 이제 보낸다(할당은 시험 스레드에서, 세지 않는 동안).
    for _ in 0..4 {
        assert!(tx.push(vec![0.1f32; 300]).is_ok());
    }
    let ops = heap_ops(|| {
        AudioEngine::render_block(&mut mixer, &mut temp, &mut data, CH, CH);
    });
    assert_eq!(ops, 0, "밀린 만큼 건너뛰며 묶음을 바꿀 때 콜백에서 힙을 건드렸다");
    assert_eq!(mixer.instances[0].as_ref().map(|i| i.lag_frames), Some(0.0), "밀린 프레임을 다 건너뛰지 않았다");
}

// ---- 매트릭스 라우팅(설계 6.4, 8.2): 연결 표 명령과 표 경로 블록 ----

use rust_lib_atmos_mixer_pro::audio::mixer::SpatialGarbage;
use rust_lib_atmos_mixer_pro::audio::player::SoundData;
use rust_lib_atmos_mixer_pro::audio::route::RouteEntry;

/// 소리가 있는 루프 인스턴스(표 경로의 샘플 루프가 실제로 돌게).
fn sounding(instance_id: u64) -> SoundInstance {
    let data = std::sync::Arc::new(SoundData { samples: vec![0.1f32; 4800], channels: 1, sample_rate: FS });
    SoundInstance::new(
        instance_id, 1, 1, "t".into(), Some(data), None, FS, 1, true, 1.0, 0, false, None,
        GLOBAL_STATE.enabled_channels.len(),
    )
}

fn routes_cmd(cells: &[(u16, u16, f32)]) -> AudioCommand {
    AudioCommand::SetTrackRoutes {
        room_id: 1,
        track_id: 1,
        entries: cells.iter().map(|&(src, out, gain)| RouteEntry { src, out, gain }).collect(),
    }
}

#[test]
fn 연결_표_바꾸기와_표_경로_블록은_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    mixer.instances[0] = Some(sounding(7));
    assert_eq!(ops_for_command(&mut mixer, routes_cmd(&[(0, 0, 1.0), (0, 1, 0.5)])), 0, "연결 표 명령 처리 중 힙을 건드렸다");
    {
        let inst = mixer.instances[0].as_ref().unwrap();
        assert!(inst.table_active);
        assert_eq!(inst.routes.len(), 2);
    }
    // 페이드 도중 또 바꾼다(대기). 블록을 돌며 페이드·대기 승격·표 경로 믹스가 모두 일어난다.
    assert_eq!(ops_for_command(&mut mixer, routes_cmd(&[(0, 1, 1.0)])), 0, "대기에 둘 때 힙을 건드렸다");
    let mut temp = vec![0.0f32; BLOCK * CH];
    let mut data = vec![0.0f32; BLOCK * CH];
    let ops = heap_ops(|| {
        for _ in 0..4 {
            AudioEngine::render_block(&mut mixer, &mut temp, &mut data, CH, CH);
        }
    });
    assert_eq!(ops, 0, "표 경로 블록(페이드·대기 승격 포함)에서 힙을 건드렸다");
    let inst = mixer.instances[0].as_ref().unwrap();
    assert!(inst.pending_path.is_none(), "대기한 표가 적용되지 않았다");
    assert_eq!(inst.routes.as_slice(), &[RouteEntry { src: 0, out: 1, gain: 1.0 }]);
}

#[test]
fn 정리_채널이_가득_차도_연결_표를_콜백에서_풀지_않는다() {
    let mut mixer = mixer();
    let (tx, rx) = crossbeam_channel::bounded::<SpatialGarbage>(1);
    tx.send(SpatialGarbage::Routes(Vec::new())).unwrap(); // 가득 참(받는 쪽이 비우지 않는다)
    mixer.spatial_gc_tx = tx;
    mixer.instances[0] = Some(sounding(8));
    let parked_before = GLOBAL_STATE.route_garbage_parked.load(Ordering::Relaxed);
    assert_eq!(ops_for_command(&mut mixer, routes_cmd(&[(0, 0, 1.0)])), 0, "정리 채널이 가득 찼을 때 콜백에서 표를 풀었다");
    assert_eq!(mixer.route_garbage.len(), 1, "못 보낸 표를 맡아 두지 않았다");
    assert!(GLOBAL_STATE.route_garbage_parked.load(Ordering::Relaxed) > parked_before, "맡아 둔 횟수를 세지 않았다");
    let mut temp = vec![0.0f32; BLOCK * CH];
    let mut data = vec![0.0f32; BLOCK * CH];
    let ops = heap_ops(|| {
        AudioEngine::render_block(&mut mixer, &mut temp, &mut data, CH, CH);
    });
    assert_eq!(ops, 0, "블록 끝에 다시 보내다가 힙을 건드렸다");
    assert_eq!(mixer.route_garbage.len(), 1, "아직 가득 차 있으니 그대로 맡고 있어야 한다");
    drop(rx);
}

#[test]
fn 무음_채널의_리미터_건너뛰기는_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    assert!(mixer.limiter_skip, "리미터 건너뛰기는 기본으로 켜져 있어야 한다");
    assert!(
        mixer.limiters.iter().take(CH).all(|l| l.is_idle()),
        "새 리미터는 비어 있으니 처음부터 건너뛸 수 있어야 한다"
    );
    let mut temp = vec![0.0f32; BLOCK * CH];
    let mut data = vec![0.0f32; BLOCK * CH];
    let ops = heap_ops(|| {
        for _ in 0..4 {
            AudioEngine::render_block(&mut mixer, &mut temp, &mut data, CH, CH);
        }
    });
    assert_eq!(ops, 0, "무음 블록에서 리미터를 건너뛰다가 힙을 건드렸다");
    assert!(data.iter().all(|&s| s == 0.0));
    assert_eq!(mixer.limiter_skipped, 4 * CH as u64, "무음 블록마다 모든 채널의 리미터를 건너뛰어야 한다");
    assert!(mixer.limiters.iter().take(CH).all(|l| l.is_idle()));
}

#[test]
fn 반사_믹스가_0인_탭_건너뛰기와_믹스를_올릴_때_다시_데우기는_힙을_건드리지_않는다() {
    use rust_lib_atmos_mixer_pro::audio::dsp::dsp_utils::ChannelDspState;
    let mut dsp = ChannelDspState::new();
    assert!(dsp.early_ref_skip);
    for tap in dsp.taps.iter_mut() {
        tap.target_delay_ms = 10.0;
        tap.target_gain = 0.5;
    }
    let fs = FS as f32;
    let ops = heap_ops(|| {
        for n in 0..BLOCK * 4 {
            dsp.process((n as f32 * 0.05).sin(), fs);
        }
        dsp.target_early_ref_mix = 0.3;
        for n in 0..BLOCK * 4 {
            dsp.process((n as f32 * 0.05).sin(), fs);
        }
    });
    assert_eq!(ops, 0, "반사 탭 건너뛰기·다시 데우기가 힙을 건드렸다");
    assert_eq!(dsp.early_ref_skipped, (BLOCK * 4) as u64, "믹스 0인 동안만 건너뛰어야 한다");
}

#[test]
fn 무음_채널의_채널_dsp_건너뛰기는_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    assert!(mixer.dsp_skip, "채널 DSP 건너뛰기는 기본으로 켜져 있어야 한다");
    assert!(
        mixer.channel_dsp.iter().take(CH).all(|d| d.is_idle()),
        "새 채널 DSP는 비어 있으니 처음부터 건너뛸 수 있어야 한다"
    );
    let mut temp = vec![0.0f32; BLOCK * CH];
    let mut data = vec![0.0f32; BLOCK * CH];
    let ops = heap_ops(|| {
        for _ in 0..4 {
            AudioEngine::render_block(&mut mixer, &mut temp, &mut data, CH, CH);
        }
    });
    assert_eq!(ops, 0, "무음 블록에서 채널 DSP를 건너뛰다가 힙을 건드렸다");
    assert!(data.iter().all(|&s| s == 0.0));
    assert_eq!(mixer.dsp_skipped, 4 * CH as u64, "무음 블록마다 모든 채널의 DSP를 건너뛰어야 한다");
}

/// 명령 큐는 명령이 많이 쌓여도 콜백이 꺼내는 동안 힙을 건드리지 않는다(명령 채널 고정 크기 설계 6절 1). 크기 제한 없는
/// 큐는 명령 31개마다 블록을 해제했다 — 예전 시험은 명령을 하나씩 크기 4짜리 큐로 보내 이것을 잡지 못했다.
#[test]
fn 명령_큐는_명령이_많아도_콜백에서_힙을_건드리지_않는다() {
    let mut mixer = mixer();
    let queue = CommandQueue::new(COMMAND_QUEUE_CAPACITY, EVENT_RESERVE);
    for _ in 0..100 {
        let sent = queue.send(AudioCommand::SetLfeBoostEnabled { enabled: true }, CommandClass::State, true);
        assert!(sent.is_ok());
    }
    let rx = queue.receiver();
    let generation = ENGINE_GENERATION.load(Ordering::SeqCst);
    let ops = heap_ops(|| {
        AudioEngine::begin_callback(&mut mixer, &rx, generation);
    });
    assert_eq!(ops, 0, "명령 100개를 꺼내는 동안 콜백에서 힙을 잡거나 풀었다");
    assert_eq!(queue.len(), 0);
}

/// 위치 명령이 콜백에서 문자열을 풀지 않는다(명령 채널 고정 크기 설계 5.4). 궤적이 없을 때(새로 만듦)와 있을 때 둘 다.
#[test]
fn 위치_명령은_콜백에서_문자열을_풀지_않는다() {
    let mut mixer = mixer();
    mixer.trajectory = None;
    let cmd = AudioCommand::UpdateSoundSourcePosition { create_trajectory: true, x: 1.0, y: 2.0, z: 3.0 };
    assert_eq!(ops_for_command(&mut mixer, cmd), 0, "궤적이 없을 때 위치 명령이 콜백에서 힙을 건드렸다");
    let cmd = AudioCommand::UpdateSoundSourcePosition { create_trajectory: true, x: 4.0, y: 5.0, z: 6.0 };
    assert_eq!(ops_for_command(&mut mixer, cmd), 0, "궤적이 있을 때 위치 명령이 콜백에서 힙을 건드렸다");
    assert_eq!(mixer.trajectory.as_ref().map(|t| t.current_position.x), Some(4.0));
}
