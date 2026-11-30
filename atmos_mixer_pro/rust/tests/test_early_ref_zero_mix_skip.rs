//! 반사 믹스가 0인 채널의 초기반사 탭 건너뛰기(설계 `docs/superpowers/specs/2026-11-29-silent-channel-dsp-skip-design.md` 4절 A).
//!
//! 같은 설정·같은 입력의 채널 DSP 두 개를 돌린다: 하나는 건너뛰기를 끄고(지금까지처럼 매 샘플 6탭 처리), 하나는 켠다.
//! - 믹스가 0인 동안: 출력이 비트까지 같고, 켠 쪽은 실제로 탭 처리를 건너뛴다.
//! - 믹스를 0에서 올릴 때: 켠 쪽은 고역 셸프를 최근 64샘플로 다시 데우므로 차이가 1e-6(−120dB) 이하다.
//!   탭 지연을 옮기는 크로스페이드가 도는 중에 올려도 같다.
use rust_lib_atmos_mixer_pro::audio::acoustic::MAX_EARLY_REFLECTION_TAPS;
use rust_lib_atmos_mixer_pro::audio::dsp::dsp_utils::ChannelDspState;
use rust_lib_atmos_mixer_pro::common::config::{EqBand, EqType};

const FS: f32 = 48_000.0;
const MAX_DIFF: f32 = 1e-6;

/// 고역이 많은 시험 신호(셸프 상태 차이가 드러나게 8kHz·12kHz를 섞는다).
fn signal(n: usize) -> f32 {
    let t = n as f32 / FS;
    let tau = 2.0 * std::f32::consts::PI;
    0.3 * (tau * 220.0 * t).sin() + 0.2 * (tau * 8_000.0 * t).sin() + 0.1 * (tau * 12_345.0 * t).sin()
}

fn channel(skip: bool) -> ChannelDspState {
    let mut d = ChannelDspState::new();
    d.early_ref_skip = skip;
    d.update_delay_target(3.0);
    let band = |filter_type, freq, gain, q_factor| EqBand {
        enabled: true,
        freq,
        gain,
        q_factor,
        filter_type,
        slope_db_per_oct: 12,
    };
    d.update_eq_targets(
        &[band(EqType::LowCut, 60.0, 0.0, 0.707), band(EqType::Bell, 2_000.0, 3.0, 1.0)],
        FS,
    );
    for (i, tap) in d.taps.iter_mut().enumerate() {
        tap.target_delay_ms = 7.0 + 2.0 * i as f32;
        tap.target_gain = 0.6 - 0.05 * i as f32;
        tap.target_hf_shelf_db = -6.0 - i as f32;
    }
    d
}

struct Pair {
    always: ChannelDspState,
    skip: ChannelDspState,
    n: usize,
}

impl Pair {
    fn new() -> Self {
        Self { always: channel(false), skip: channel(true), n: 0 }
    }

    /// `samples`개를 돌리고 가장 큰 출력 차이를 돌려준다. `exact`면 매 샘플 비트까지 같아야 한다.
    fn run(&mut self, samples: usize, exact: bool, label: &str) -> f32 {
        let mut worst = 0.0f32;
        for _ in 0..samples {
            let x = signal(self.n);
            let a = self.always.process(x, FS);
            let b = self.skip.process(x, FS);
            assert!(b.is_finite(), "{label}: 샘플 {}에서 출력이 유한하지 않다", self.n);
            if exact {
                assert_eq!(a.to_bits(), b.to_bits(), "{label}: 샘플 {}에서 비트가 다르다(a={a}, b={b})", self.n);
            }
            worst = worst.max((a - b).abs());
            self.n += 1;
        }
        worst
    }

    fn set_mix(&mut self, mix: f32) {
        self.always.target_early_ref_mix = mix;
        self.skip.target_early_ref_mix = mix;
    }

    fn move_taps(&mut self, base_ms: f32, gain: f32) {
        for d in [&mut self.always, &mut self.skip] {
            for (i, tap) in d.taps.iter_mut().enumerate() {
                tap.target_delay_ms = base_ms + 1.5 * i as f32;
                tap.target_gain = gain;
            }
        }
    }
}

#[test]
fn 믹스가_0인_동안은_탭을_건너뛰고_출력이_비트까지_같다() {
    let mut p = Pair::new();
    assert!(ChannelDspState::new().early_ref_skip, "건너뛰기는 기본으로 켜져 있어야 한다");
    p.run(48_000, true, "처음부터 믹스 0");
    assert_eq!(p.always.early_ref_skipped, 0, "건너뛰기를 끈 쪽은 건너뛰지 않아야 한다");
    assert_eq!(p.skip.early_ref_skipped, 48_000, "믹스 0인 동안 매 샘플 탭을 건너뛰어야 한다");
}

#[test]
fn 믹스를_0에서_올리면_셸프를_다시_데워_차이가_1e_6_이하다() {
    let mut p = Pair::new();
    p.run(48_000, true, "처음 1초(믹스 0)");

    // 0 → 0.3: 올리는 동안·올린 뒤
    p.set_mix(0.3);
    let skipped_before = p.skip.early_ref_skipped;
    let up = p.run(24_000, false, "0 → 0.3");
    println!("0 → 0.3 최대 차이 {up:e}");
    assert!(up <= MAX_DIFF, "믹스를 올릴 때 차이 {up:e}가 {MAX_DIFF:e}를 넘는다");
    assert_eq!(p.skip.early_ref_skipped, skipped_before, "믹스가 0보다 큰 동안에는 건너뛰지 않아야 한다");

    // 0.3 → 0: 믹스가 정확히 0이 될 때까지는 처리하고, 그 뒤로는 다시 건너뛴다
    p.set_mix(0.0);
    let down = p.run(24_000, false, "0.3 → 0");
    println!("0.3 → 0 최대 차이 {down:e}");
    assert!(down <= MAX_DIFF, "믹스를 내릴 때 차이 {down:e}");
    assert_eq!(p.skip.current_early_ref_mix, 0.0, "0.5초 뒤에는 믹스가 0에 닿아 있어야 한다");
    assert!(p.skip.early_ref_skipped > skipped_before, "믹스가 0에 닿은 뒤 다시 건너뛰어야 한다");
    p.run(4_800, true, "다시 믹스 0(리버브 없으면 반사 몫이 0이라 비트까지 같다)");
}

/// 탭 지연 `tap_ms`, 표본율 `fs`에서 1초 믹스 0 → 믹스 0.3으로 1초. 건너뛰기를 끈 쪽과 켠 쪽의 최대 출력 차이.
fn rise_diff(fs: f32, tap_ms: f32) -> f32 {
    let mut a = ChannelDspState::new();
    a.early_ref_skip = false;
    let mut b = ChannelDspState::new();
    for d in [&mut a, &mut b] {
        for tap in d.taps.iter_mut() {
            tap.target_delay_ms = tap_ms;
            tap.target_gain = 0.4;
            tap.target_hf_shelf_db = -6.0;
        }
    }
    let tau = 2.0 * std::f32::consts::PI;
    let total = (fs * 2.0) as usize;
    let mut worst = 0.0f32;
    for n in 0..total {
        if n == total / 2 {
            a.target_early_ref_mix = 0.3;
            b.target_early_ref_mix = 0.3;
        }
        let t = n as f32 / fs;
        let x = 0.4 * (tau * 220.0 * t).sin() + 0.2 * (tau * 3_000.0 * t).sin();
        let (ya, yb) = (a.process(x, fs), b.process(x, fs));
        worst = worst.max((ya - yb).abs());
    }
    worst
}

#[test]
fn 탭이_반사_버퍼_끝에_가깝거나_표본율이_높아도_믹스를_올릴_때_차이가_1e_6_이하다() {
    // 반사 버퍼는 9,600표본(48kHz에서 200ms)이라 끝에 가까운 탭은 다시 데울 지난 표본이 덮어써져 있다.
    // 표본율이 높으면 셸프가 지난 입력을 잊는 데 표본이 더 든다(2026-11-30 코드 리뷰 지적).
    for (fs, ms) in [(48_000.0, 200.0), (48_000.0, 199.5), (96_000.0, 150.0), (192_000.0, 20.0)] {
        let d = rise_diff(fs, ms);
        println!("{fs}Hz 탭 {ms}ms: 최대 차이 {d:e}");
        assert!(d <= MAX_DIFF, "{fs}Hz 탭 {ms}ms: 믹스를 올릴 때 차이 {d:e}가 {MAX_DIFF:e}를 넘는다");
    }
}

#[test]
fn 탭을_옮기는_크로스페이드_중에_믹스를_올려도_차이가_1e_6_이하다() {
    let mut p = Pair::new();
    p.run(48_000, true, "처음 1초(믹스 0)");

    // 믹스 0인 동안 탭 지연·게인을 옮긴다(30ms 크로스페이드가 시작된다). 건너뛰는 쪽도 진행은 같아야 한다.
    p.move_taps(12.0, 0.4);
    p.run(480, true, "탭을 옮긴 뒤 10ms(믹스 0)");
    for ti in 0..MAX_EARLY_REFLECTION_TAPS {
        assert_eq!(p.always.taps[ti].current_delay_ms, p.skip.taps[ti].current_delay_ms);
        assert_eq!(p.always.taps[ti].current_gain.to_bits(), p.skip.taps[ti].current_gain.to_bits());
        assert_eq!(p.always.tap_xfade[ti].to_bits(), p.skip.tap_xfade[ti].to_bits(), "탭 {ti} 크로스페이드 진행");
        assert!(p.skip.tap_xfade[ti] < 1.0, "10ms 뒤에는 크로스페이드가 아직 도는 중이어야 한다");
    }

    // 크로스페이드가 도는 중에 믹스를 올린다
    p.set_mix(0.3);
    let up = p.run(24_000, false, "크로스페이드 중 0 → 0.3");
    println!("크로스페이드 중 0 → 0.3 최대 차이 {up:e}");
    assert!(up <= MAX_DIFF, "크로스페이드 중 믹스를 올릴 때 차이 {up:e}가 {MAX_DIFF:e}를 넘는다");

    // 믹스가 0.3인 채로 탭을 또 옮긴다(평소 처리, 차이가 커지지 않아야 한다)
    p.move_taps(5.0, 0.7);
    let moved = p.run(24_000, false, "믹스 0.3에서 탭 이동");
    println!("믹스 0.3에서 탭 이동 최대 차이 {moved:e}");
    assert!(moved <= MAX_DIFF, "믹스 0.3에서 탭을 옮길 때 차이 {moved:e}");
}
