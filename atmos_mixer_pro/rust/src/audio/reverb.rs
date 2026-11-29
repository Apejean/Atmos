#[derive(Clone)]
pub struct DelayLine {
    buffer: Vec<f32>,
    write_idx: usize,
    delay_samples: usize,
}

impl DelayLine {
    pub fn new(max_len: usize) -> Self {
        Self {
            buffer: vec![0.0; max_len],
            write_idx: 0,
            delay_samples: max_len.saturating_sub(1).max(1),
        }
    }

    pub fn set_delay(&mut self, samples: usize) {
        self.delay_samples = samples.clamp(1, self.buffer.len() - 1);
    }

    pub fn process(&mut self, input: f32) -> f32 {
        let read_idx = (self.write_idx + self.buffer.len() - self.delay_samples) % self.buffer.len();
        let out = self.buffer[read_idx];
        self.buffer[self.write_idx] = input;
        self.write_idx = (self.write_idx + 1) % self.buffer.len();
        out
    }
}

#[derive(Clone)]
pub struct VirtualRoomReverb {
    delays: Vec<DelayLine>,
    feedback_matrix: [[f32; 4]; 4],
    pub decay: f32,
    pub mix: f32,
    pub room_size: f32,
    pub pre_delay_ms: f32,
    pub damp: f32,
    pub density: f32,
    pub is_enabled: bool,
    
    base_lengths: [f32; 4],
    lpf_states: [f32; 4],
    allpass_delays: Vec<DelayLine>,
    pre_delay_line: DelayLine,
    sample_rate: f32,
    /// 지연선(선지연·전역 통과·피드백)에 0만 쓴 연속 샘플 수. 가장 긴 지연선 길이 이상이면 모든 지연선이 0이다
    /// (무음 채널 DSP 건너뛰기 판단용, 설계 `2026-11-29-silent-channel-dsp-skip-design.md` 4절 B).
    /// `process_mono`만 센다. `process_stereo`는 0으로 돌린다(그 쓰임에서는 비었다고 보지 않는다).
    zero_write_run: usize,
    /// 가장 긴 지연선 길이(샘플).
    max_line_len: usize,
    /// 이번 샘플에 0이 아닌 값을 지연선에 썼거나, 전역 통과를 건너뛰어 그 지연선이 0인지 모르는가.
    wrote_nonzero: bool,
}

impl VirtualRoomReverb {
    pub fn new(sample_rate: f32) -> Self {
        let base_lengths = [
            0.0297 * sample_rate, 
            0.0371 * sample_rate, 
            0.0411 * sample_rate, 
            0.0437 * sample_rate
        ];
        
        let mut delays = Vec::new();
        for &l in &base_lengths {
            // Allocate for up to 3x room size
            delays.push(DelayLine::new((l * 3.0) as usize));
        }

        let mut allpass_delays = Vec::new();
        // 4 allpass filters for diffusion
        let ap_lengths = [
            0.0051 * sample_rate, 
            0.0126 * sample_rate, 
            0.0100 * sample_rate, 
            0.0077 * sample_rate, 
        ];
        for &l in &ap_lengths {
            allpass_delays.push(DelayLine::new((l * 2.0) as usize));
        }
        
        let q = 0.5;
        let feedback_matrix = [
            [q, q, q, q],
            [q, -q, q, -q],
            [q, q, -q, -q],
            [q, -q, -q, q],
        ];

        let pre_delay_line = DelayLine::new((sample_rate * 0.5) as usize);
        let max_line_len = delays
            .iter()
            .chain(allpass_delays.iter())
            .map(|d| d.buffer.len())
            .chain(std::iter::once(pre_delay_line.buffer.len()))
            .max()
            .unwrap_or(0);

        Self {
            delays,
            feedback_matrix,
            decay: 0.5,
            mix: 0.0,
            room_size: 1.0,
            pre_delay_ms: 0.0,
            damp: 0.5,
            density: 1.0,
            is_enabled: true,
            
            base_lengths,
            lpf_states: [0.0; 4],
            allpass_delays,
            pre_delay_line,
            sample_rate,
            // 새 지연선은 모두 0이다.
            zero_write_run: max_line_len,
            max_line_len,
            wrote_nonzero: false,
        }
    }

    /// 0을 넣으면 출력이 0이고 상태도 (쓰기 위치 말고는) 바뀌지 않는가: 모든 지연선이 0이고 감쇠 필터 상태가 0이다.
    /// 감쇠 계수가 0이면 감쇠 상태는 바뀌지도 출력에 쓰이지도 않으므로 0이 아니어도 된다 — 다만 1e-15 아래 값은
    /// `process_mono`가 0으로 붙이므로(상태가 바뀐다) 그런 값은 안 된다(2026-11-30 코드 리뷰 지적).
    /// 꺼져 있거나(`is_enabled` 거짓·믹스 0) `process_mono`가 바로 돌려주는 동안은 이 값과 상관없이 상태를 건드리지 않는다.
    pub fn is_idle(&self) -> bool {
        if self.zero_write_run < self.max_line_len {
            return false;
        }
        let damp_coeff = self.damp.clamp(0.0, 1.0) * 0.5;
        if damp_coeff == 0.0 {
            self.lpf_states.iter().all(|&s| s == 0.0 || s.abs() >= 1e-15)
        } else {
            self.lpf_states.iter().all(|&s| s == 0.0)
        }
    }

    /// 비어 있을 때(`is_idle`) 0을 n개 넣은 것과 같게 쓰기 위치만 넘긴다. 할당 없음.
    pub fn skip_silent(&mut self, n: usize) {
        for d in self
            .delays
            .iter_mut()
            .chain(self.allpass_delays.iter_mut())
            .chain(std::iter::once(&mut self.pre_delay_line))
        {
            d.write_idx = (d.write_idx + n) % d.buffer.len();
        }
        self.zero_write_run = self.zero_write_run.saturating_add(n);
    }

    pub fn set_params(&mut self, decay: f32, mix: f32) {
        self.decay = decay.clamp(0.0, 0.99);
        self.mix = mix.clamp(0.0, 1.0);
    }

    /// UI/OSC에서 오는 리버브 파라미터 전체를 안전 범위로 클램프해 반영하는
    /// 유일한 진입점. `engine.rs`의 `SetSpatialReverb`/`SetChannelSpatialReverb`
    /// 핸들러가 예전에는 이 필드들을 직접 대입해서 `set_params()`의 클램프를
    /// 건너뛰었다.
    ///
    /// 특히 `decay`(FDN 피드백 계수, `process_stereo`/`process_mono`의
    /// `next_inputs[i] = input + feedback * self.decay`)가 클램프 없이
    /// 대입됐다. UI의 "Decay Time" 슬라이더는 최대 20("초"로 표시)까지
    /// 허용하는데, Rust는 그 숫자를 그대로 피드백 게인으로 쓴다. 1.0을 넘는
    /// 피드백 게인은 FDN을 발진시켜 몇 밀리초 안에 값이 폭주하고, f32
    /// 범위를 넘으면 Inf/NaN이 되어 리버브의 딜레이 라인 상태(`self.delays`)
    /// 에 영구히 눌러앉는다. 리버브는 채널 간 공유 상태라서, 한 번 오염되면
    /// 그 뒤로 재생하는 어떤 트랙도 무음이 된다(사용자 실기 재현: "소리가
    /// 커지더니 이후 소리가 안 나고, 트랙을 다시 재생해도 소리가 안 남").
    ///
    /// `room_size`/`damp`/`density`/`pre_delay_ms`는 이미 사용 지점에서
    /// 클램프되어 있어(`update_dsp_params`, `process_allpass`,
    /// `process_stereo`의 damp 계수 등) 극단값이 들어와도 안정적이지만,
    /// 방어적으로 여기서도 한 번 더 클램프해 "안전 범위 보장은 이 함수 하나
    /// 만으로 충분하다"는 불변식을 만든다.
    /// UI가 보내는 **물리 단위**를 내부 DSP 계수로 변환한다.
    ///
    /// 예전에는 UI 값을 그대로 필드에 넣고 사용 지점에서 clamp만 했는데,
    /// UI 범위와 DSP 계수 범위가 전혀 달라서 슬라이더 대부분이 최댓값에
    /// 붙박이로 고정됐다(= 움직여도 소리가 안 변함).
    ///
    /// | 파라미터 | UI 단위/범위 | 예전 결과 |
    /// |---|---|---|
    /// | room_size | m³ 50~2000 | `clamp(0.1,3.0)` -> 항상 3.0 |
    /// | decay_time | 초 0.2~20 | `clamp(0,0.99)` -> 1초 넘으면 전부 0.99 |
    /// | damp | % 0~100 | `clamp(0,1)` -> 1% 넘으면 전부 최대 |
    /// | density | % 0~100 | `clamp(0,0.99)` -> 1% 넘으면 전부 최대 |
    #[allow(clippy::too_many_arguments)]
    pub fn set_full_params(
        &mut self,
        is_enabled: bool,
        room_size_m3: f32,
        decay_time_sec: f32,
        pre_delay_ms: f32,
        damp_percent: f32,
        density_percent: f32,
        dry_wet: f32,
    ) {
        self.is_enabled = is_enabled;

        // 방 크기(m³) -> 딜레이 길이 배율. 부피는 선형 치수의 세제곱이므로
        // 세제곱근으로 환산한다. 기본값 800m³가 배율 1.0이 되도록 기준을 잡는다.
        // 50m³ -> 0.40, 800 -> 1.00, 2000 -> 1.36.
        const REFERENCE_ROOM_M3: f32 = 800.0;
        let size_ratio = (room_size_m3.max(1.0) / REFERENCE_ROOM_M3).cbrt();
        self.room_size = size_ratio.clamp(0.1, 3.0);

        // 감쇠 시간(RT60, 초) -> FDN 피드백 계수.
        // 표준 슈뢰더 공식: g = 10^(-3 * T_delay / RT60).
        // T_delay는 딜레이 라인 4개의 평균 길이(초)이며 방 크기 배율을 반영한다.
        // 이 공식은 구조상 항상 0 < g < 1이라 발진하지 않는다.
        let mean_delay_sec = {
            let sum: f32 = self.base_lengths.iter().sum();
            (sum / 4.0) / self.sample_rate.max(1.0) * self.room_size
        };
        let rt60 = decay_time_sec.max(0.05);
        self.decay = (10.0f32.powf(-3.0 * mean_delay_sec / rt60)).clamp(0.0, 0.985);

        self.pre_delay_ms = pre_delay_ms.clamp(0.0, 400.0);
        self.damp = (damp_percent / 100.0).clamp(0.0, 1.0);
        self.density = (density_percent / 100.0).clamp(0.0, 1.0);
        self.mix = dry_wet.clamp(0.0, 1.0);
    }

    fn update_dsp_params(&mut self) {
        let pd_samples = ((self.pre_delay_ms / 1000.0) * self.sample_rate).max(1.0) as usize;
        self.pre_delay_line.set_delay(pd_samples);
        let size_mult = self.room_size.clamp(0.1, 3.0);
        for i in 0..4 {
            let samples = (self.base_lengths[i] * size_mult) as usize;
            self.delays[i].set_delay(samples);
        }
    }

    fn process_allpass(&mut self, input: f32, idx: usize) -> f32 {
        // Density controls the allpass coefficient
        let g = self.density.clamp(0.0, 0.99) * 0.7; // Max g = 0.7
        if g <= 0.01 {
            // 이 지연선은 쓰지도 읽지도 않는다 — 옛 값이 남았을 수 있으니 비었다고 보지 않는다.
            self.wrote_nonzero = true;
            return input;
        }
        
        // y[n] = -g * x[n] + x[n-D] + g * y[n-D]
        // This can be done by:
        // delay_in = x[n] + g * delay_out
        // y[n] = -g * x[n] + delay_out
        
        // Wait, DelayLine process reads first, then writes. But DelayLine process takes input and returns output.
        // We can't do delay_in easily without splitting read and write.
        // Let's just use the current delay line process:
        // Read delay_out:
        let delay_out = self.allpass_delays[idx].process(0.0);
        
        let v = input - g * delay_out;
        // 지연선에 쓰는 아주 작은 값은 0으로 붙인다(svf·DC 차단과 같은 1e-15). 비정규수를 0으로 다루지 않는 macOS(aarch64)
        // 에서는 꼬리가 비정규수 범위에 머물러 0이 되지 않았다 — 무음 채널 건너뛰기가 리버브를 비었다고 보지 못했다(2026-11-30).
        let v = if v.abs() < 1e-15 { 0.0 } else { v };
        let out = g * v + delay_out;
        
        // Write back v to the delay line (overwrite what was just written by process(0.0))
        let write_idx = (self.allpass_delays[idx].write_idx + self.allpass_delays[idx].buffer.len() - 1) % self.allpass_delays[idx].buffer.len();
        self.allpass_delays[idx].buffer[write_idx] = v;
        if v != 0.0 {
            self.wrote_nonzero = true;
        }
        
        out
    }

    pub fn process_stereo(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        if self.mix <= 0.0 || !self.is_enabled {
            return (in_l, in_r);
        }
        self.zero_write_run = 0;

        self.update_dsp_params();

        let input_mono = (in_l + in_r) * 0.5;
        let mut input = self.pre_delay_line.process(input_mono);
        
        // Apply diffusion (density)
        for i in 0..4 {
            input = self.process_allpass(input, i);
        }

        let mut d_out = [0.0; 4];
        let mut out_sum_l = 0.0;
        let mut out_sum_r = 0.0;
        
        for i in 0..4 {
            let mut out = self.delays[i].process(0.0);
            
            // Damp (Lowpass filter in the feedback loop)
            // LPF formula: y[n] = y[n-1] + alpha * (x[n] - y[n-1])
            // Damp ranges from 0 (no damp) to 1 (max damp)
            let damp_coeff = self.damp.clamp(0.0, 1.0) * 0.5; // Max damp = 0.5 to keep it stable
            self.lpf_states[i] += damp_coeff * (out - self.lpf_states[i]);
            // 아주 작은 값은 0으로 붙인다(svf·DC 차단과 같은 1e-15). 비정규수를 0으로 다루면 줄일 몫(상태 × 계수)이
            // 0이 되어 상태가 1e-38 근처에서 영원히 멈췄다 — 소리에는 드러나지 않지만 무음 채널 DSP 건너뛰기가 리버브를
            // 비었다고 보지 못했다(2026-11-30).
            if self.lpf_states[i].abs() < 1e-15 {
                self.lpf_states[i] = 0.0;
            }
            out = self.lpf_states[i] * damp_coeff + out * (1.0 - damp_coeff);
            
            d_out[i] = out;
            
            if i % 2 == 0 {
                out_sum_l += out;
            } else {
                out_sum_r += out;
            }
        }

        let mut next_inputs = [0.0; 4];
        for i in 0..4 {
            let mut feedback = 0.0;
            for j in 0..4 {
                feedback += self.feedback_matrix[i][j] * d_out[j];
            }
            next_inputs[i] = input + feedback * self.decay;
            if next_inputs[i].abs() < 1e-15 {
                next_inputs[i] = 0.0;
            }
            let idx = (self.delays[i].write_idx + self.delays[i].buffer.len() - 1) % self.delays[i].buffer.len();
            self.delays[i].buffer[idx] = next_inputs[i];
        }

        let out_l = (in_l * (1.0 - self.mix)) + (out_sum_l * 0.5 * self.mix);
        let out_r = (in_r * (1.0 - self.mix)) + (out_sum_r * 0.5 * self.mix);

        (out_l, out_r)
    }

    pub fn process_mono(&mut self, input: f32) -> f32 {
        if self.mix <= 0.0 || !self.is_enabled {
            return input;
        }

        self.update_dsp_params();
        self.wrote_nonzero = input != 0.0;

        let delayed_input = self.pre_delay_line.process(input);
        let mut diffused_input = delayed_input;
        for i in 0..4 {
            diffused_input = self.process_allpass(diffused_input, i);
        }

        let mut d_out = [0.0; 4];
        let mut out_sum = 0.0;
        
        for i in 0..4 {
            let mut out = self.delays[i].process(0.0);
            
            let damp_coeff = self.damp.clamp(0.0, 1.0) * 0.5;
            self.lpf_states[i] += damp_coeff * (out - self.lpf_states[i]);
            // 아주 작은 값은 0으로 붙인다(svf·DC 차단과 같은 1e-15). 비정규수를 0으로 다루면 줄일 몫(상태 × 계수)이
            // 0이 되어 상태가 1e-38 근처에서 영원히 멈췄다 — 소리에는 드러나지 않지만 무음 채널 DSP 건너뛰기가 리버브를
            // 비었다고 보지 못했다(2026-11-30).
            if self.lpf_states[i].abs() < 1e-15 {
                self.lpf_states[i] = 0.0;
            }
            out = self.lpf_states[i] * damp_coeff + out * (1.0 - damp_coeff);
            
            d_out[i] = out;
            out_sum += out;
        }

        let mut next_inputs = [0.0; 4];
        for i in 0..4 {
            let mut feedback = 0.0;
            for j in 0..4 {
                feedback += self.feedback_matrix[i][j] * d_out[j];
            }
            next_inputs[i] = diffused_input + feedback * self.decay;
            // 아주 작은 값은 0으로(위 process_allpass와 같은 까닭).
            if next_inputs[i].abs() < 1e-15 {
                next_inputs[i] = 0.0;
            }
            let idx = (self.delays[i].write_idx + self.delays[i].buffer.len() - 1) % self.delays[i].buffer.len();
            self.delays[i].buffer[idx] = next_inputs[i];
            if next_inputs[i] != 0.0 {
                self.wrote_nonzero = true;
            }
        }
        self.zero_write_run = if self.wrote_nonzero { 0 } else { self.zero_write_run.saturating_add(1) };

        (input * (1.0 - self.mix)) + (out_sum * 0.25 * self.mix)
    }
}
