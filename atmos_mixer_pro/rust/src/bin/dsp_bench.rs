//! 무음 채널의 채널 DSP를 단계별로 나눠 잰다(무음 채널 DSP 건너뛰기 설계의 1단계 측정). 조사용이다(자동 시험 아님).
//!
//!   cargo run --release --bin dsp_bench -- [반복 블록 수]
//!
//! 블록 1024프레임, 48kHz, 입력은 모두 0, 비정규수 가드 켬(실제 콜백과 같게).
//! 1) 채널 하나의 `ChannelDspState::process` 전체: 기본값 / EQ 4밴드 / 리버브 켬
//! 2) 그 안의 단계를 `dsp.rs`와 같은 식으로 따로: 지연 읽기, EQ 8칸, DC 차단, 스무딩·극성, 초기반사 6탭, 리버브
//! 3) 소리가 멈춘 뒤 출력이 정확히 0이 될 때까지 걸리는 시간(건너뛰기가 언제부터 걸릴 수 있는지)

use rust_lib_atmos_mixer_pro::audio::acoustic::MAX_EARLY_REFLECTION_TAPS;
use rust_lib_atmos_mixer_pro::audio::crossover::LinkwitzRiley24;
use rust_lib_atmos_mixer_pro::audio::dsp::dsp_utils::{
    interpolate_hermite, prevent_denormal, ChannelDspState, DcBlocker, EqFilterState, DELAY_BUFFER_SIZE,
    EARLY_REFLECTION_BUFFER_SIZE, MAX_EQ_BANDS,
};
use rust_lib_atmos_mixer_pro::audio::limiter::PeakLimiter;
use rust_lib_atmos_mixer_pro::audio::mixer::AudioMixer;
use rust_lib_atmos_mixer_pro::audio::player::{SoundData, SoundInstance};
use rust_lib_atmos_mixer_pro::audio::reverb::VirtualRoomReverb;
use rust_lib_atmos_mixer_pro::audio::svf::SvfFilter;
use rust_lib_atmos_mixer_pro::common::config::{EqBand, EqType};
use rust_lib_atmos_mixer_pro::core::state::GLOBAL_STATE;
use std::hint::black_box;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

const FS: f32 = 48_000.0;
const BLOCK: usize = 1024;

fn bands() -> Vec<EqBand> {
    let band = |filter_type, freq, gain, q_factor| EqBand {
        enabled: true,
        freq,
        gain,
        q_factor,
        filter_type,
        slope_db_per_oct: 12,
    };
    vec![
        band(EqType::LowCut, 40.0, 0.0, 0.707),
        band(EqType::Bell, 250.0, -3.0, 1.4),
        band(EqType::Bell, 2_500.0, 2.0, 1.0),
        band(EqType::HighShelf, 8_000.0, -2.0, 0.707),
    ]
}

/// 리버브를 켠 값(UI 기본에 가까운 값: 방 500m³, 1.5초, 선지연 20ms, 감쇠 50%, 밀도 80%, 믹스 0.3).
fn reverb_on(r: &mut VirtualRoomReverb) {
    r.set_full_params(true, 500.0, 1.5, 20.0, 50.0, 80.0, 0.3);
}

/// 블록 하나에 쓰는 시간(µs, 평균). `f`는 한 샘플을 처리한다.
fn time_per_block(blocks: usize, mut f: impl FnMut(f32) -> f32) -> f64 {
    // 데우기
    for _ in 0..50 * BLOCK {
        black_box(f(black_box(0.0)));
    }
    let t = Instant::now();
    for _ in 0..blocks {
        for _ in 0..BLOCK {
            black_box(f(black_box(0.0)));
        }
    }
    t.elapsed().as_secs_f64() * 1e6 / blocks as f64
}

fn whole(blocks: usize) {
    let mut d = ChannelDspState::new();
    let base = time_per_block(blocks, |x| d.process(x, FS));

    let mut d = ChannelDspState::new();
    d.update_eq_targets(&bands(), FS);
    for _ in 0..200 * BLOCK {
        d.process(0.0, FS);
    }
    let eq = time_per_block(blocks, |x| d.process(x, FS));

    let mut d = ChannelDspState::new();
    reverb_on(&mut d.reverb);
    let rev = time_per_block(blocks, |x| d.process(x, FS));

    let mut d = ChannelDspState::new();
    d.update_eq_targets(&bands(), FS);
    reverb_on(&mut d.reverb);
    for _ in 0..200 * BLOCK {
        d.process(0.0, FS);
    }
    let eq_rev = time_per_block(blocks, |x| d.process(x, FS));

    println!(
        "[전체] 채널 DSP 하나, 블록 하나: 기본 {base:.1}µs · EQ 4밴드 {eq:.1}µs · 리버브 켬 {rev:.1}µs · EQ 4밴드+리버브 {eq_rev:.1}µs"
    );

    // 반사 믹스 0인 탭 건너뛰기(설계 4절 A)를 끈 것과 비교. 위 [전체]는 기본값(켬)이다.
    let mut d = ChannelDspState::new();
    d.early_ref_skip = false;
    let base_off = time_per_block(blocks, |x| d.process(x, FS));
    let mut d = ChannelDspState::new();
    d.early_ref_skip = false;
    d.update_eq_targets(&bands(), FS);
    for _ in 0..200 * BLOCK {
        d.process(0.0, FS);
    }
    let eq_off = time_per_block(blocks, |x| d.process(x, FS));
    let mut d = ChannelDspState::new();
    d.target_early_ref_mix = 0.3;
    for t in d.taps.iter_mut() {
        t.target_delay_ms = 20.0;
        t.target_gain = 0.5;
    }
    for _ in 0..200 * BLOCK {
        d.process(0.0, FS);
    }
    let er_on = time_per_block(blocks, |x| d.process(x, FS));
    println!(
        "[탭 건너뛰기] 기본: 켬 {base:.1}µs / 끔 {base_off:.1}µs (줄어듦 {:.1}µs) · EQ 4밴드: 켬 {eq:.1}µs / 끔 {eq_off:.1}µs (줄어듦 {:.1}µs) · 반사 믹스 0.3(건너뛰지 않음) {er_on:.1}µs",
        base_off - base,
        eq_off - eq
    );
}

fn parts(blocks: usize) {
    // 지연: 버퍼에 쓰고 hermite로 읽기(dsp.rs process의 크로스페이드 없는 길, 지연 0ms)
    let mut buf = vec![0.0f32; DELAY_BUFFER_SIZE];
    let mut w = 0usize;
    let delay_ms = 0.0f32;
    let delay = time_per_block(blocks, |x| {
        buf[w] = x;
        let delay_samples = (black_box(delay_ms) / 1000.0 * FS).clamp(0.0, (DELAY_BUFFER_SIZE - 4) as f32);
        let delay_int = delay_samples.floor() as usize;
        let delay_frac = delay_samples - delay_int as f32;
        let i0 = (w + DELAY_BUFFER_SIZE - delay_int + 1) % DELAY_BUFFER_SIZE;
        let i1 = (w + DELAY_BUFFER_SIZE - delay_int) % DELAY_BUFFER_SIZE;
        let i2 = (w + DELAY_BUFFER_SIZE - delay_int - 1) % DELAY_BUFFER_SIZE;
        let i3 = (w + DELAY_BUFFER_SIZE - delay_int - 2) % DELAY_BUFFER_SIZE;
        let mut out = interpolate_hermite(buf[i0], buf[i1], buf[i2], buf[i3], delay_frac);
        prevent_denormal(&mut out);
        w = (w + 1) % DELAY_BUFFER_SIZE;
        out
    });

    // EQ 8칸 모두 꺼짐(기본) — 꺼진 칸은 바로 통과
    let mut eq_off: Vec<EqFilterState> = (0..MAX_EQ_BANDS).map(|_| EqFilterState::new()).collect();
    let eq_off_us = time_per_block(blocks, |mut x| {
        for f in eq_off.iter_mut() {
            x = f.process(x, FS);
        }
        x
    });

    // EQ 4밴드 켬 + 4칸 꺼짐(스무딩이 끝난 뒤)
    let mut eq_on: Vec<EqFilterState> = (0..MAX_EQ_BANDS).map(|_| EqFilterState::new()).collect();
    for (f, b) in eq_on.iter_mut().zip(bands().iter()) {
        f.update(b, FS);
    }
    for _ in 0..200 * BLOCK {
        let mut x = 0.0;
        for f in eq_on.iter_mut() {
            x = f.process(x, FS);
        }
        black_box(x);
    }
    let eq_on_us = time_per_block(blocks, |mut x| {
        for f in eq_on.iter_mut() {
            x = f.process(x, FS);
        }
        x
    });

    // 64샘플마다 EQ 계수 스무딩 단계(변화가 없을 때) — ChannelDspState의 pub 함수로
    let mut d = ChannelDspState::new();
    let mut counter = 0u32;
    let smooth_us = time_per_block(blocks, |x| {
        counter += 1;
        if counter >= 64 {
            counter = 0;
            d.smooth_eq_step(FS);
        }
        x
    });

    // DC 차단
    let mut dc = DcBlocker::new();
    let dc_us = time_per_block(blocks, |x| dc.process(x, FS));

    // 게인·극성·초기반사 믹스·리버브 센드 스무딩(모두 목표에 닿은 상태)
    let (mut gain, target_gain) = (1.0f32, 1.0f32);
    let mut polarity = 1.0f32;
    let (mut er_mix, er_target) = (0.0f32, 0.0f32);
    let (mut send, send_target) = (1.0f32, 1.0f32);
    let scalar_us = time_per_block(blocks, |mut out| {
        if (gain - black_box(target_gain)).abs() > 0.0001 {
            gain += (target_gain - gain) * 0.002;
        } else {
            gain = target_gain;
        }
        out *= gain;
        let target_polarity = 1.0f32;
        let dp = target_polarity - polarity;
        if dp.abs() > 1e-6 {
            polarity += dp.signum() * (1000.0 / (10.0 * FS)).min(dp.abs());
        } else {
            polarity = target_polarity;
        }
        out *= polarity;
        if (er_mix - black_box(er_target)).abs() > 0.0001 {
            er_mix += (er_target - er_mix) * 0.005;
        } else {
            er_mix = er_target;
        }
        if (send - black_box(send_target)).abs() > 0.0001 {
            send += (send_target - send) * 0.005;
        } else {
            send = send_target;
        }
        out + er_mix * send
    });

    // 초기반사 6탭: 버퍼 쓰기 + 탭마다 읽기·고역 셸프 SVF·게인(믹스 0이어도 dsp.rs는 매 샘플 돈다)
    let mut er_buf = vec![0.0f32; EARLY_REFLECTION_BUFFER_SIZE];
    let mut er_w = 0usize;
    let mut shelves: [SvfFilter; MAX_EARLY_REFLECTION_TAPS] = std::array::from_fn(|_| SvfFilter::new());
    let mut tap_gain = [0.0f32; MAX_EARLY_REFLECTION_TAPS];
    let tap_delay_ms = [0.0f32; MAX_EARLY_REFLECTION_TAPS];
    let er_us = time_per_block(blocks, |x| {
        er_buf[er_w] = x;
        let mut sum = 0.0;
        for ti in 0..MAX_EARLY_REFLECTION_TAPS {
            let target_gain = black_box(0.0f32);
            if (target_gain - tap_gain[ti]).abs() > 0.0001 {
                tap_gain[ti] += (target_gain - tap_gain[ti]) * 0.005;
            } else {
                tap_gain[ti] = target_gain;
            }
            let delay_samples =
                (black_box(tap_delay_ms[ti]) / 1000.0 * FS).clamp(0.0, (EARLY_REFLECTION_BUFFER_SIZE - 1) as f32) as usize;
            let reflected = er_buf[(er_w + EARLY_REFLECTION_BUFFER_SIZE - delay_samples) % EARLY_REFLECTION_BUFFER_SIZE];
            sum += shelves[ti].process(reflected) * tap_gain[ti];
        }
        er_w = (er_w + 1) % EARLY_REFLECTION_BUFFER_SIZE;
        sum
    });

    // 리버브(믹스 > 0일 때만 dsp.rs가 부른다)
    let mut rev = VirtualRoomReverb::new(FS);
    reverb_on(&mut rev);
    let rev_us = time_per_block(blocks, |x| rev.process_mono(x));

    // 참고: 채널 DSP 밖에서 무음 채널마다 도는 것
    let mut xo = LinkwitzRiley24::new();
    xo.set_crossover_freq(80.0, FS);
    let xo_us = time_per_block(blocks, |x| {
        let (l, h) = xo.split(x);
        l + h
    });
    let mut lim = PeakLimiter::new(FS, 1.0, 500.0, 0.99);
    let lim_us = time_per_block(blocks, |x| lim.process(x));

    let sum = delay + eq_off_us + smooth_us + dc_us + scalar_us + er_us;
    println!(
        "[단계] 지연 {delay:.1}µs · EQ 8칸 꺼짐 {eq_off_us:.1}µs · EQ 4밴드 켬+4칸 꺼짐 {eq_on_us:.1}µs · EQ 스무딩 단계(64샘플마다) {smooth_us:.1}µs · DC 차단 {dc_us:.1}µs · 스무딩·극성 {scalar_us:.1}µs · 초기반사 6탭 {er_us:.1}µs · 리버브 켬 {rev_us:.1}µs"
    );
    println!("[단계 합] 기본(리버브 끔, EQ 꺼짐) = {sum:.1}µs — [전체] 기본과 비교");
    println!("[참고, 채널 DSP 밖] 크로스오버 {xo_us:.1}µs · 리미터 {lim_us:.1}µs");
}

/// 1초 소리(0.1 사인 220Hz) 뒤 입력을 0으로 두고, 출력이 정확히 0이 되어 그 뒤로 계속 0인 첫 시점(초).
fn time_to_zero(label: &str, mut d: ChannelDspState) {
    let seconds = 40usize;
    for i in 0..FS as usize {
        d.process(0.1 * (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / FS).sin(), FS);
    }
    let mut last_nonzero: Option<usize> = None;
    for i in 0..seconds * FS as usize {
        if d.process(0.0, FS) != 0.0 {
            last_nonzero = Some(i);
        }
    }
    match last_nonzero {
        None => println!("[0이 되기까지] {label}: 소리가 멈춘 바로 다음 샘플부터 0"),
        Some(i) if i + 1 >= seconds * FS as usize => {
            println!("[0이 되기까지] {label}: {seconds}초 안에 0이 되지 않음")
        }
        Some(i) => println!("[0이 되기까지] {label}: {:.2}초", (i + 1) as f64 / FS as f64),
    }
}

/// 믹서 전체(limiter_bench와 같은 조건: 소리 나는 채널 12개 = 스테레오 6트랙 → CH1~12, 그 채널마다 EQ 4밴드, 리미터와
/// 리미터 건너뛰기 켬)에서 A(반사 탭 건너뛰기)·B(무음 채널 DSP 건너뛰기)를 켜고 끈 블록 시간. 반환: (평균 µs, 최대 µs).
fn mixer_run(width: usize, er_skip: bool, dsp_skip: bool, iterations: usize) -> (f64, u128) {
    const PLAYING: usize = 12;
    for (i, slot) in GLOBAL_STATE.enabled_channels.iter().enumerate() {
        slot.store(i < width, Ordering::SeqCst);
    }
    let (gc_tx, _gc_rx) = crossbeam_channel::bounded(4096);
    let mut m = AudioMixer::new(FS as u32, width, BLOCK, gc_tx, None);
    m.startup_ramp.current_gain = 1.0;
    m.dsp_skip = dsp_skip;
    for d in m.channel_dsp.iter_mut() {
        d.early_ref_skip = er_skip;
    }
    for k in 0..PLAYING / 2 {
        let frames = 48_000;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            for c in 0..2 {
                samples.push(0.1 * ((i as f32) * 0.01 * (c as f32 + 1.0)).sin());
            }
        }
        let d = Arc::new(SoundData { samples, channels: 2, sample_rate: FS as u32 });
        m.instances[k] = Some(SoundInstance::new(
            k as u64 + 1, k as u32 + 1, 1, format!("t{k}"), Some(d), None, FS as u32, 2, true, 1.0, k * 2, true, None,
            GLOBAL_STATE.enabled_channels.len(),
        ));
    }
    for ch in 0..PLAYING {
        m.channel_dsp[ch].update_eq_targets(&bands(), FS);
    }
    let mut out = vec![0.0f32; BLOCK * width];
    for _ in 0..200 {
        out.fill(0.0);
        m.process(&mut out, width);
    }
    let (mut total, mut worst) = (0u128, 0u128);
    for _ in 0..iterations {
        out.fill(0.0);
        let t = Instant::now();
        m.process(&mut out, width);
        let us = t.elapsed().as_micros();
        total += us;
        worst = worst.max(us);
    }
    black_box(&out);
    (total as f64 / iterations as f64, worst)
}

fn mixer_compare(iterations: usize) {
    for width in [16usize, 94] {
        let (none_avg, none_max) = mixer_run(width, false, false, iterations);
        let (a_avg, a_max) = mixer_run(width, true, false, iterations);
        let (ab_avg, ab_max) = mixer_run(width, true, true, iterations);
        println!(
            "[믹서 폭 {width}, 12채널 재생] 둘 다 끔 평균 {none_avg:.1}µs·최대 {none_max}µs / A만 {a_avg:.1}µs·{a_max}µs / A+B {ab_avg:.1}µs·{ab_max}µs → A+B로 {:.1}µs({:.0}%) 줄어듦",
            none_avg - ab_avg,
            (none_avg - ab_avg) / none_avg * 100.0
        );
    }
}

fn main() {
    let _denormals = rust_lib_atmos_mixer_pro::audio::denormal::DenormalGuard::new();
    let blocks: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(2000);
    println!("블록 {BLOCK}프레임 · {FS}Hz · 예산 {:.0}µs · 입력 0 · 반복 {blocks}블록", BLOCK as f64 / FS as f64 * 1e6);
    whole(blocks);
    parts(blocks);
    mixer_compare(blocks);

    time_to_zero("기본", ChannelDspState::new());
    let mut d = ChannelDspState::new();
    d.update_eq_targets(&bands(), FS);
    time_to_zero("EQ 4밴드(로우컷 40Hz 포함)", d);
    let mut d = ChannelDspState::new();
    d.target_early_ref_mix = 0.3;
    for t in d.taps.iter_mut() {
        t.target_delay_ms = 20.0;
        t.target_gain = 0.5;
        t.target_hf_shelf_db = -6.0;
    }
    time_to_zero("초기반사 켬(6탭 20ms, 믹스 0.3)", d);
    let mut d = ChannelDspState::new();
    reverb_on(&mut d.reverb);
    time_to_zero("리버브 켬(1.5초, 믹스 0.3)", d);
}
