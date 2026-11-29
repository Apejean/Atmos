//! 무음 채널의 채널 DSP 전체 건너뛰기(설계 `docs/superpowers/specs/2026-11-29-silent-channel-dsp-skip-design.md` 4절 B).
//! 건너뛰어도 소리는 한 샘플도 바뀌지 않아야 한다: 늘 `process()`를 부르는 기준과 출력이 같고(0과 −0은 같은 값으로
//! 본다), 채널을 끄고 켤 때 딸깍이 없다. 지연·EQ·극성·게인·초기반사·리버브를 건 채널과, 무음 동안 설정을 바꾸는
//! 경우도 본다. 구현 전에는 `ChannelDspState::is_idle`·`skip_silent`과 `AudioMixer::dsp_skip`이 없어 컴파일되지
//! 않는다(RED).
use rust_lib_atmos_mixer_pro::audio::denormal::DenormalGuard;
use rust_lib_atmos_mixer_pro::audio::dsp::dsp_utils::ChannelDspState;
use rust_lib_atmos_mixer_pro::audio::mixer::AudioMixer;
use rust_lib_atmos_mixer_pro::audio::player::{SoundData, SoundInstance};
use rust_lib_atmos_mixer_pro::common::config::{EqBand, EqType};
use rust_lib_atmos_mixer_pro::core::state::GLOBAL_STATE;
use std::sync::atomic::Ordering;
use std::sync::Arc;

const FS: u32 = 48_000;
const BLOCK: usize = 480;

fn band(filter_type: EqType, freq: f32, gain: f32, q_factor: f32) -> EqBand {
    EqBand { enabled: true, freq, gain, q_factor, filter_type, slope_db_per_oct: 12 }
}

/// 지연 3ms, EQ 3밴드(로우컷 포함), 게인 −3dB, 극성 반전.
fn eq_delay(d: &mut ChannelDspState) {
    d.update_delay_target(3.0);
    d.update_eq_targets(
        &[
            band(EqType::LowCut, 60.0, 0.0, 0.707),
            band(EqType::Bell, 2_000.0, 3.0, 1.0),
            band(EqType::HighShelf, 8_000.0, -2.0, 0.707),
        ],
        FS as f32,
    );
    d.set_gain_db(-3.0);
    d.phase_invert = true;
}

/// 위 + 초기반사 믹스 0.2(탭을 처리한다 — 반사 탭 건너뛰기가 걸리지 않는 채널).
fn with_reflections(d: &mut ChannelDspState) {
    eq_delay(d);
    d.target_early_ref_mix = 0.2;
    for (i, tap) in d.taps.iter_mut().enumerate() {
        tap.target_delay_ms = 9.0 + 4.0 * i as f32;
        tap.target_gain = 0.5;
        tap.target_hf_shelf_db = -6.0;
    }
}

/// 위 + 채널 리버브 켬(1.5초, 믹스 0.3, 센드 0.5).
fn with_reverb(d: &mut ChannelDspState) {
    with_reflections(d);
    d.reverb.set_full_params(true, 500.0, 1.5, 20.0, 50.0, 80.0, 0.3);
    d.target_reverb_send = 0.5;
}

/// 블록 단위 입력. 진폭 0이면 그 블록은 모두 0이다.
fn blocks(pattern: &[(usize, f32)]) -> Vec<Vec<f32>> {
    let mut t = 0usize;
    let mut out = Vec::new();
    for &(count, amp) in pattern {
        for _ in 0..count {
            let block: Vec<f32> = (0..BLOCK)
                .map(|i| {
                    let n = (t + i) as f32 / FS as f32;
                    amp * ((2.0 * std::f32::consts::PI * 997.0 * n).sin() + 0.3 * (2.0 * std::f32::consts::PI * 41.0 * n).sin())
                })
                .collect();
            t += BLOCK;
            out.push(block);
        }
    }
    out
}

/// 기준(늘 process)과 건너뛰는 채널 DSP의 출력을 블록마다 비교한다. `events`는 (블록, 두 쪽에 같이 할 설정 변경).
/// 반환: 건너뛴 블록 수.
fn compare(
    setup: fn(&mut ChannelDspState),
    pattern: &[(usize, f32)],
    events: &[(usize, fn(&mut ChannelDspState))],
    what: &str,
) -> usize {
    // 실제 콜백(engine.rs)처럼 비정규수를 0으로 다룬다. 없으면 꼬리가 비정규수에 머물러 끝나지 않는다.
    let _denormals = DenormalGuard::new();
    let fs = FS as f32;
    let mut reference = ChannelDspState::new();
    let mut skipping = ChannelDspState::new();
    setup(&mut reference);
    setup(&mut skipping);
    let mut skipped = 0;
    for (b, block) in blocks(pattern).iter().enumerate() {
        for &(at, change) in events {
            if at == b {
                change(&mut reference);
                change(&mut skipping);
            }
        }
        let want: Vec<f32> = block.iter().map(|&x| reference.process(x, fs)).collect();
        let silent = block.iter().all(|&x| x == 0.0);
        let got: Vec<f32> = if silent && skipping.is_idle() {
            skipped += 1;
            skipping.skip_silent(BLOCK);
            vec![0.0; BLOCK]
        } else {
            block.iter().map(|&x| skipping.process(x, fs)).collect()
        };
        for (i, (w, g)) in want.iter().zip(&got).enumerate() {
            assert!(w == g, "{what}: 블록 {b} 표본 {i} — 기준 {w}, 건너뛴 쪽 {g}");
        }
    }
    skipped
}

#[test]
fn 새_채널_dsp는_비어_있어_바로_건너뛸_수_있다() {
    assert!(ChannelDspState::new().is_idle(), "아무 소리도 넣지 않은 채널 DSP는 비어 있어야 한다");
    let mut d = ChannelDspState::new();
    eq_delay(&mut d);
    assert!(!d.is_idle(), "EQ·지연·게인 스무딩이 끝나기 전에는 비었다고 보면 안 된다");
}

#[test]
fn 건너뛴_채널_dsp는_늘_처리하는_것과_출력이_같다() {
    // 소리 → 긴 무음(꼬리가 다 빠질 만큼) → 소리
    let n = compare(eq_delay, &[(50, 0.4), (1_200, 0.0), (50, 0.4), (1_200, 0.0)], &[], "EQ·지연·극성");
    assert!(n > 0, "EQ·지연·극성: 긴 무음에서 한 번도 건너뛰지 않았다");
    let n = compare(with_reflections, &[(50, 0.4), (1_200, 0.0), (50, 0.4)], &[], "초기반사");
    assert!(n > 0, "초기반사: 긴 무음에서 한 번도 건너뛰지 않았다");
    let n = compare(with_reverb, &[(50, 0.4), (3_000, 0.0), (50, 0.4)], &[], "리버브");
    assert!(n > 0, "리버브: 30초 무음에서 한 번도 건너뛰지 않았다");
    // 짧은 무음(한 블록): 꼬리가 남아 건너뛰지 않는다
    assert_eq!(compare(eq_delay, &[(50, 0.4), (1, 0.0), (50, 0.4)], &[], "짧은 무음"), 0);
}

#[test]
fn 무음으로_건너뛰는_동안_설정을_바꿔도_출력이_같다() {
    fn move_delay(d: &mut ChannelDspState) {
        d.update_delay_target(11.0);
    }
    fn change_eq(d: &mut ChannelDspState) {
        d.update_eq_targets(&[band(EqType::Bell, 500.0, -6.0, 2.0)], FS as f32);
        d.set_gain_db(2.0);
        d.phase_invert = false;
    }
    fn move_taps(d: &mut ChannelDspState) {
        for tap in d.taps.iter_mut() {
            tap.target_delay_ms = 30.0;
            tap.target_gain = 0.8;
            tap.target_hf_shelf_db = -3.0;
        }
        d.target_early_ref_mix = 0.4;
    }
    fn reverb_off_on(d: &mut ChannelDspState) {
        d.reverb.set_full_params(true, 900.0, 2.5, 40.0, 30.0, 60.0, 0.5);
        d.target_reverb_send = 1.0;
    }
    // 무음이 길어 건너뛰기 시작한 뒤(약 1,000블록 뒤)에 설정을 바꾸고, 다시 소리를 낸다
    let n = compare(
        with_reverb,
        &[(50, 0.4), (4_000, 0.0), (50, 0.4)],
        &[(3_000, move_delay), (3_100, change_eq), (3_200, move_taps), (3_300, reverb_off_on)],
        "무음 중 설정 변경",
    );
    assert!(n > 0, "무음 중 설정 변경: 한 번도 건너뛰지 않았다");
}

// 아래 셋은 조건 하나만 어긋나는 경우다. 소리가 멈춘 뒤에는 DC 차단 꼬리(약 8초)가 가장 늦게 끝나 다른 조건을 가리므로,
// 꼬리 없이 그 조건만 남는 순간을 만든다(2026-11-30 망가뜨리기 확인에서 일반 흐름으로는 잡히지 않았다).

#[test]
fn 지연선에_소리가_남아_있으면_출력이_0이어도_건너뛰지_않는다() {
    fn long_delay(d: &mut ChannelDspState) {
        d.update_delay_target(900.0);
    }
    // 지연이 자리 잡은 뒤 짧은 소리 한 블록: 900ms 동안 출력은 0이고 DC 차단도 비어 있지만, 소리는 지연선 안에 있다
    compare(long_delay, &[(10, 0.0), (1, 0.4), (300, 0.0)], &[], "긴 지연");
}

#[test]
fn 건너뛰다가_소리가_돌아오는_순간_eq를_바꿔도_출력이_같다() {
    fn change_eq(d: &mut ChannelDspState) {
        d.update_eq_targets(&[band(EqType::Bell, 700.0, 9.0, 3.0)], FS as f32);
    }
    // EQ 계수 스무딩은 64샘플마다 한 걸음이다. 건너뛰는 동안 그 박자(카운터)를 넘기지 않으면 소리가 돌아왔을 때 계수가
    // 바뀌는 표본이 기준과 어긋난다.
    let n = compare(eq_delay, &[(50, 0.4), (1_500, 0.0), (50, 0.4)], &[(1_550, change_eq)], "돌아오는 순간 EQ");
    assert!(n > 0);
}

#[test]
fn 무음_중_반사_고역_셸프를_바꾸면_스무딩이_끝날_때까지_건너뛰지_않는다() {
    fn short_reflections(d: &mut ChannelDspState) {
        eq_delay(d);
        d.target_early_ref_mix = 0.2;
        for tap in d.taps.iter_mut() {
            tap.target_delay_ms = 1.0;
            tap.target_gain = 0.5;
            tap.target_hf_shelf_db = -6.0;
        }
    }
    fn brighten(d: &mut ChannelDspState) {
        for tap in d.taps.iter_mut() {
            tap.target_hf_shelf_db = 0.0;
        }
    }
    // 셸프 값만 바꾼다(믹스·지연·게인은 그대로). 1ms 반사라 소리가 돌아오면 바로 셸프를 지난 소리가 섞인다.
    let n = compare(
        short_reflections,
        &[(50, 0.4), (1_500, 0.0), (50, 0.4)],
        &[(1_400, brighten)],
        "무음 중 셸프 변경",
    );
    assert!(n > 0);
}

#[test]
fn 채널_게인을_크게_올려도_스무딩이_끝나_비게_된다() {
    // +12dB 위(선형 4 이상)에서는 한 걸음(차이 × 0.002)이 f32 반 칸보다 작아져 목표 바로 앞에서 멈췄다
    // (1.0 → 5.0이 4.999881에서 멈춤, 2026-11-30 코드 리뷰 지적). 그러면 그 채널은 영영 건너뛰지 못한다.
    let _denormals = DenormalGuard::new();
    let fs = FS as f32;
    for db in [14.0f32, 18.0] {
        let mut d = ChannelDspState::new();
        d.set_gain_db(db);
        for n in 0..FS as usize * 12 {
            let x = if n < FS as usize / 2 { 0.05 * (n as f32 * 0.05).sin() } else { 0.0 };
            d.process(x, fs);
        }
        assert_eq!(d.current_gain_linear, d.target_gain_linear, "+{db}dB: 게인 스무딩이 목표에 닿지 못했다");
        assert!(d.is_idle(), "+{db}dB: 12초 뒤에도 비었다고 보지 않는다");
    }
}

#[test]
fn 감쇠를_0으로_바꾼_리버브도_비게_된다() {
    // 감쇠 계수가 0이면 감쇠 상태가 더 바뀌지 않고 출력에도 쓰이지 않는다. 그 상태가 0이 아니어도 비었다고 봐야 한다.
    let _denormals = DenormalGuard::new();
    let mut r = rust_lib_atmos_mixer_pro::audio::reverb::VirtualRoomReverb::new(FS as f32);
    r.set_full_params(true, 500.0, 1.5, 20.0, 50.0, 80.0, 0.3);
    for n in 0..FS as usize {
        r.process_mono(0.3 * (n as f32 * 0.07).sin());
    }
    r.set_full_params(true, 500.0, 1.5, 20.0, 0.0, 80.0, 0.3);
    for _ in 0..FS as usize * 40 {
        r.process_mono(0.0);
    }
    assert!(r.is_idle(), "감쇠 0인 리버브가 40초 무음 뒤에도 비었다고 보지 않는다");
}

#[test]
fn 비정규수를_0으로_다루지_않아도_리버브가_비게_된다() {
    // macOS(aarch64)는 DenormalGuard가 아무것도 하지 않는다. 그때도 리버브 지연선 값이 비정규수 범위에 머물지 않고 0이
    // 되어야 리버브를 켠 무음 채널을 건너뛸 수 있다(2026-11-30 #173 macOS CI 실패). 여기서는 가드를 만들지 않는다.
    let mut r = rust_lib_atmos_mixer_pro::audio::reverb::VirtualRoomReverb::new(FS as f32);
    r.set_full_params(true, 500.0, 1.5, 20.0, 50.0, 80.0, 0.3);
    for n in 0..FS as usize {
        r.process_mono(0.3 * (n as f32 * 0.07).sin());
    }
    for _ in 0..FS as usize * 40 {
        r.process_mono(0.0);
    }
    assert!(r.is_idle(), "비정규수 처리 없이 40초 무음 뒤에도 리버브가 비었다고 보지 않는다");
}

#[test]
fn 크로스오버는_상태가_남았거나_주파수를_옮기는_중이면_비지_않았다() {
    use rust_lib_atmos_mixer_pro::audio::crossover::LinkwitzRiley24;
    let _denormals = DenormalGuard::new();
    let fs = FS as f32;
    let mut x = LinkwitzRiley24::new();
    x.set_crossover_freq(80.0, fs);
    assert!(x.is_idle(), "새 크로스오버는 비어 있다");
    x.split(0.5);
    assert!(!x.is_idle(), "소리를 넣은 직후에는 상태가 남아 있다");
    for _ in 0..FS {
        x.split(0.0);
    }
    assert!(x.is_idle(), "1초 무음 뒤에는 비어 있어야 한다");
    x.set_target_freq(120.0, fs);
    assert!(!x.is_idle(), "주파수를 옮기는 중에는 0을 넣어도 계수가 바뀐다");
    for _ in 0..FS * 5 {
        x.split(0.0);
    }
    assert!(x.is_idle(), "주파수가 목표에 닿은 뒤에는 다시 비어 있어야 한다");
}

struct Rig {
    mixer: AudioMixer,
    buf: Vec<f32>,
}

const OUT: usize = 8;
const GATED: usize = 2;

fn rig(amp: f32, skip: bool) -> Rig {
    for slot in GLOBAL_STATE.enabled_channels.iter() {
        slot.store(true, Ordering::SeqCst);
    }
    let (gc_tx, _gc_rx) = crossbeam_channel::bounded(16);
    let mut mixer = AudioMixer::new(FS, OUT, BLOCK, gc_tx, None);
    mixer.startup_ramp.current_gain = 1.0;
    mixer.dsp_skip = skip;
    for ch in 0..OUT {
        eq_delay(&mut mixer.channel_dsp[ch]);
    }
    let frames = 4800;
    let mut samples = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let v = amp * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / FS as f32).cos();
        for _ in 0..4 {
            samples.push(v);
        }
    }
    let data = Arc::new(SoundData { samples, channels: 4, sample_rate: FS });
    mixer.instances[0] = Some(SoundInstance::new(
        1, 7, 1, "t".into(), Some(data), None, FS, 4, true, 1.0, 0, true, None,
        GLOBAL_STATE.enabled_channels.len(),
    ));
    Rig { mixer, buf: vec![0.0; BLOCK * OUT] }
}

impl Rig {
    fn block(&mut self) -> Vec<f32> {
        self.buf.fill(0.0);
        self.mixer.process(&mut self.buf, OUT);
        self.buf.clone()
    }
}

/// 처음부터 소리가 없는 채널(CH5~8) 수.
const ALWAYS_SILENT: u64 = (OUT - 4) as u64;
/// CH3를 닫아 두는 블록 수(30초).
const CLOSED: usize = 3_000;
/// EQ·지연·게인 스무딩이 끝나 소리 없는 채널을 건너뛰기 시작할 때까지 기다리는 블록 수(1초).
const WARMUP: usize = 100;

/// 재생 → CH3 끔 → 오래 무음 → 다시 켬을 채널 DSP 건너뛰기를 켜고 끈 두 믹서로 돌려 출력이 정확히 같은지,
/// 다시 켤 때 샘플 간 최대 변화가 정상의 2배 안인지 본다. 켠 믹서가 CH5~8을 늘, CH3를 닫힌 동안 건너뛰었는지도
/// 센다. 전역 게이트를 쓰므로 두 믹서를 같은 블록에서 번갈아 돈다.
fn reopen_case(amp: f32) {
    let _denormals = DenormalGuard::new();
    let mut on = rig(amp, true);
    let mut off = rig(amp, false);
    let mut prev = 0.0f32;
    let mut steady_jump = 0.0f32;
    let mut reopen_jump = 0.0f32;
    let mut gated_skip_blocks = 0usize;
    let close_at = 200;
    let open_at = close_at + CLOSED;
    let total = open_at + 40;
    for b in 0..total {
        if b == close_at {
            GLOBAL_STATE.enabled_channels[GATED].store(false, Ordering::SeqCst);
        }
        if b == open_at {
            GLOBAL_STATE.enabled_channels[GATED].store(true, Ordering::SeqCst);
        }
        let skipped_before = on.mixer.dsp_skipped;
        let a = on.block();
        let skipped = on.mixer.dsp_skipped - skipped_before;
        let c = off.block();
        for (i, (x, y)) in a.iter().zip(&c).enumerate() {
            assert!(x == y, "진폭 {amp}: 블록 {b} 표본 {i} — 건너뛰기 켬 {x}, 끔 {y}");
        }
        if b >= WARMUP && (b < close_at || b > open_at) {
            assert_eq!(skipped, ALWAYS_SILENT, "진폭 {amp}: 블록 {b} — 소리 없는 CH5~8만 건너뛰어야 한다");
        } else if b >= WARMUP {
            assert!(skipped == ALWAYS_SILENT || skipped == ALWAYS_SILENT + 1, "진폭 {amp}: 블록 {b} 건너뛴 수 {skipped}");
            if skipped == ALWAYS_SILENT + 1 {
                gated_skip_blocks += 1;
            }
        }
        for frame in 0..BLOCK {
            let y = a[frame * OUT + GATED];
            let jump = (y - prev).abs();
            prev = y;
            if (150..close_at).contains(&b) {
                steady_jump = steady_jump.max(jump);
            }
            if (open_at..open_at + 5).contains(&b) {
                reopen_jump = reopen_jump.max(jump);
            }
        }
    }
    assert_eq!(off.mixer.dsp_skipped, 0, "건너뛰기를 끈 믹서가 건너뛰었다");
    assert!(gated_skip_blocks > 0, "진폭 {amp}: CH3를 닫아 둔 30초 동안 CH3 DSP를 한 번도 건너뛰지 않았다");
    assert!(steady_jump > 0.0, "진폭 {amp}: CH3에 소리가 없다");
    assert!(reopen_jump <= steady_jump * 2.0, "진폭 {amp}: 다시 켤 때 튀었다: {reopen_jump}, 정상 {steady_jump}");
    println!("진폭 {amp}: CH3를 닫은 {CLOSED}블록 중 {gated_skip_blocks}블록에서 CH3 채널 DSP를 건너뜀");
}

#[test]
fn 채널을_끄고_오래_둔_뒤_켜도_딸깍_없고_dsp_건너뛰기와_상관없이_출력이_같다() {
    reopen_case(0.5);
    reopen_case(1.4);
}
