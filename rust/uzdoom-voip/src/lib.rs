//! uzdoom-rs-voip: núcleo de VoIP posicional para o push-to-talk do UZDoom-RS.
//!
//! Responsabilidades:
//! - codec G.711 µ-law (8 bits por amostra, 8 kHz, sem dependências externas);
//! - empacotamento com número de sequência de 16 bits (detecta perdas e duplicatas);
//! - jitter buffer por emissor, com latência máxima limitada;
//! - mixagem estéreo com atenuação por distância e panorâmica pela direção.
//!
//! Convenções (iguais às do Doom): X para leste, Y para norte, yaw em radianos
//! com 0 apontando para +X e crescendo no sentido anti-horário.
//!
//! Formato do pacote (little-endian):
//!   [0]    versão (PACKET_VERSION)
//!   [1]    flags reservadas (0)
//!   [2..4] número de sequência u16
//!   [4..]  amostras µ-law (1 byte por amostra)

use std::collections::{HashMap, VecDeque};
use std::f32::consts::FRAC_PI_4;
use std::ffi::c_void;
use std::sync::Mutex;

pub const PACKET_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 4;
pub const MAX_FRAME_SAMPLES: usize = 960;
pub const MAX_PACKET_SIZE: usize = HEADER_LEN + 1 + MAX_FRAME_SAMPLES;

const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 48_000;
/// Latência máxima acumulada por emissor antes de descartar as amostras mais antigas.
const JITTER_MAX_MS: usize = 200;
/// Quantos quadros perdidos consecutivos são preenchidos com silêncio.
const MAX_CONCEALED_FRAMES: u16 = 8;
const MAX_OUTBOX_PACKETS: usize = 64;
/// Ganho máximo por emissor (300%).
const MAX_SPEAKER_GAIN: f32 = 3.0;
/// Tempo sem pacotes até um emissor deixar de ser marcado como "falando".
const SPEAKER_HOLD_MS: usize = 300;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UzrsVoipConfig {
    pub sample_rate: u32,
    pub frame_samples: u32,
    /// Até esta distância o volume é máximo.
    pub full_volume_distance: f32,
    /// A partir desta distância o som é silenciado.
    pub max_distance: f32,
}

// ---------------------------------------------------------------------------
// Codec G.711 µ-law
// ---------------------------------------------------------------------------

const ULAW_BIAS: i32 = 0x84;
const ULAW_CLIP: i32 = 32_635;

pub fn linear_to_ulaw(sample: i16) -> u8 {
    let mut pcm = sample as i32;
    let sign = if pcm < 0 {
        pcm = -pcm;
        0x80
    } else {
        0
    };
    if pcm > ULAW_CLIP {
        pcm = ULAW_CLIP;
    }
    pcm += ULAW_BIAS;

    let mut exponent: i32 = 7;
    let mut mask: i32 = 0x4000;
    while exponent > 0 && (pcm & mask) == 0 {
        exponent -= 1;
        mask >>= 1;
    }
    let mantissa = (pcm >> (exponent + 3)) & 0x0F;
    let byte = sign | (exponent << 4) | mantissa;
    (!byte) as u8
}

pub fn ulaw_to_linear(byte: u8) -> i16 {
    let u = (!byte) as i32;
    let sign = u & 0x80;
    let exponent = (u >> 4) & 0x07;
    let mantissa = u & 0x0F;
    let mut sample = (((mantissa << 3) + ULAW_BIAS) << exponent) - ULAW_BIAS;
    if sign != 0 {
        sample = -sample;
    }
    sample as i16
}

fn encode_packet(seq: u16, pcm: &[i16], level: f32) -> Vec<u8> {
    let mut packet = Vec::with_capacity(HEADER_LEN + 1 + pcm.len());
    packet.push(PACKET_VERSION);
    packet.push(1);
    packet.extend_from_slice(&seq.to_le_bytes());
    packet.push((level.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
    packet.extend(pcm.iter().map(|&s| linear_to_ulaw(s)));
    packet
}

// ---------------------------------------------------------------------------
// Estado
// ---------------------------------------------------------------------------


struct Speaker {
    jitter: VecDeque<i16>,
    position: [f32; 3],
    last_seq: Option<u16>,
    gain: f32,
    voice_level: f32,
    talking: bool,
    silent_samples: usize,
    played_block: bool,
}

impl Default for Speaker {
    fn default() -> Self {
        Self {
            jitter: VecDeque::new(),
            position: [0.0; 3],
            last_seq: None,
            gain: 1.0,
            voice_level: 0.0,
            talking: false,
            silent_samples: 0,
            played_block: false,
        }
    }
}

struct State {
    frame_samples: usize,
    full_volume_distance: f32,
    max_distance: f32,
    max_jitter_samples: usize,
    hold_samples: usize,
    outbox: VecDeque<Vec<u8>>,
    outbound_seq: u16,
    speakers: HashMap<u8, Speaker>,
    listener_pos: [f32; 3],
    listener_yaw: f32,
}

impl State {
    /// Ganhos esquerdo e direito para um emissor na posição informada.
    fn spatial_gains(&self, position: &[f32; 3]) -> (f32, f32) {
        let dx = position[0] - self.listener_pos[0];
        let dy = position[1] - self.listener_pos[1];
        let dist = (dx * dx + dy * dy).sqrt();

        let span = self.max_distance - self.full_volume_distance;
        let falloff = if dist <= self.full_volume_distance {
            1.0
        } else if dist >= self.max_distance {
            0.0
        } else {
            1.0 - (dist - self.full_volume_distance) / span
        };
        if falloff <= 0.0 {
            return (0.0, 0.0);
        }

        let (fwd_x, fwd_y) = (self.listener_yaw.cos(), self.listener_yaw.sin());
        // Vetor "direita" do ouvinte (no Doom, girar o ângulo no sentido horário).
        let (right_x, right_y) = (self.listener_yaw.sin(), -self.listener_yaw.cos());

        let (dir_x, dir_y) = if dist > f32::EPSILON {
            (dx / dist, dy / dist)
        } else {
            (0.0, 0.0)
        };

        // pan: -1 esquerda, +1 direita.
        let pan = (dir_x * right_x + dir_y * right_y).clamp(-1.0, 1.0);
        // front: -1 atrás, +1 à frente. Sons atrás ficam levemente mais baixos.
        let front = dir_x * fwd_x + dir_y * fwd_y;
        let facing = 0.7 + 0.3 * (front + 1.0) * 0.5;

        // Panorâmica com potência constante.
        let angle = (pan + 1.0) * FRAC_PI_4;
        let gain = falloff * facing;
        (gain * angle.cos(), gain * angle.sin())
    }
}

pub struct VoipEngine {
    inner: Mutex<State>,
}

impl VoipEngine {
    pub fn new(config: UzrsVoipConfig) -> Option<Self> {
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&config.sample_rate) {
            return None;
        }
        let frame = config.frame_samples as usize;
        if frame == 0 || frame > MAX_FRAME_SAMPLES {
            return None;
        }
        if !(config.full_volume_distance >= 0.0
            && config.max_distance > config.full_volume_distance)
        {
            return None;
        }

        let max_jitter_samples =
            (config.sample_rate as usize * JITTER_MAX_MS) / 1000;

        Some(Self {
            inner: Mutex::new(State {
                frame_samples: frame,
                full_volume_distance: config.full_volume_distance,
                max_distance: config.max_distance,
                max_jitter_samples,
                hold_samples: (config.sample_rate as usize * SPEAKER_HOLD_MS) / 1000,
                outbox: VecDeque::new(),
                outbound_seq: 0,
                speakers: HashMap::new(),
                listener_pos: [0.0; 3],
                listener_yaw: 0.0,
            }),
        })
    }

    /// Codifica um quadro capturado do microfone e o coloca na fila de saída.
    pub fn submit_capture(&self, pcm: &[i16]) -> bool {
        let Ok(mut st) = self.inner.lock() else {
            return false;
        };
        if pcm.is_empty() || pcm.len() > st.frame_samples {
            return false;
        }
        let seq = st.outbound_seq;
        st.outbound_seq = seq.wrapping_add(1);
        if st.outbox.len() >= MAX_OUTBOX_PACKETS {
            st.outbox.pop_front();
        }
        let level = ((pcm.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>()
            / pcm.len() as f64).sqrt() / 32768.0).clamp(0.0, 1.0);
        st.outbox.push_back(encode_packet(seq, pcm, level as f32));
        true
    }

    /// Copia o próximo pacote de saída para `out`. Retorna o tamanho, ou 0 se não houver.
    pub fn pop_packet(&self, out: &mut [u8]) -> usize {
        let Ok(mut st) = self.inner.lock() else {
            return 0;
        };
        let Some(front) = st.outbox.front() else {
            return 0;
        };
        let len = front.len();
        if len > out.len() {
            return 0;
        }
        out[..len].copy_from_slice(front);
        st.outbox.pop_front();
        len
    }

    /// Recebe um pacote de voz de um emissor remoto e o enfileira no jitter buffer.
    pub fn receive(&self, speaker_id: u8, data: &[u8], position: [f32; 3]) -> bool {
        if data.len() <= HEADER_LEN + 1 || data[0] != PACKET_VERSION || data[1] & 1 == 0 {
            return false;
        }
        let payload = &data[HEADER_LEN + 1..];
        if payload.len() > MAX_FRAME_SAMPLES {
            return false;
        }
        let seq = u16::from_le_bytes([data[2], data[3]]);

        let Ok(mut st) = self.inner.lock() else {
            return false;
        };
        let frame = st.frame_samples;
        let max_jitter = st.max_jitter_samples;

        let speaker = st.speakers.entry(speaker_id).or_default();
        speaker.position = position;
        speaker.talking = true;
        speaker.silent_samples = 0;
        speaker.voice_level = data[HEADER_LEN] as f32 / 255.0;

        if let Some(last) = speaker.last_seq {
            let diff = seq.wrapping_sub(last);
            // Duplicado ou atrasado demais: descarta.
            if diff == 0 || diff > 0x8000 {
                return true;
            }
            // Pacotes perdidos: preenche com silêncio, limitado.
            let gap = diff - 1;
            if gap > 0 && gap <= MAX_CONCEALED_FRAMES {
                let new_len = speaker.jitter.len() + frame * gap as usize;
                speaker.jitter.resize(new_len, 0);
            }
        }

        speaker
            .jitter
            .extend(payload.iter().map(|&b| ulaw_to_linear(b)));
        speaker.last_seq = Some(seq);

        while speaker.jitter.len() > max_jitter {
            speaker.jitter.pop_front();
        }
        true
    }

    pub fn set_speaker_gain(&self, speaker_id: u8, gain: f32) {
        if let Ok(mut st) = self.inner.lock() {
            let speaker = st.speakers.entry(speaker_id).or_default();
            speaker.gain = gain.clamp(0.0, MAX_SPEAKER_GAIN);
        }
    }

    pub fn get_speaker_gain(&self, speaker_id: u8) -> f32 {
        match self.inner.lock() {
            Ok(st) => st.speakers.get(&speaker_id).map_or(1.0, |s| s.gain),
            Err(_) => 1.0,
        }
    }

    pub fn speaker_talking(&self, speaker_id: u8) -> bool {
        self.inner.lock().ok().and_then(|st| st.speakers.get(&speaker_id).map(|s| s.talking)).unwrap_or(false)
    }

    pub fn speaker_voice_level(&self, speaker_id: u8) -> f32 {
        self.inner.lock().ok().and_then(|st| st.speakers.get(&speaker_id).map(|s| s.voice_level)).unwrap_or(0.0)
    }

    pub fn remove_speaker(&self, speaker_id: u8) {
        if let Ok(mut st) = self.inner.lock() {
            st.speakers.remove(&speaker_id);
        }
    }

    pub fn set_listener(&self, position: [f32; 3], yaw: f32) {
        if let Ok(mut st) = self.inner.lock() {
            st.listener_pos = position;
            st.listener_yaw = yaw;
        }
    }

    /// Mixa todas as vozes em `out` (estéreo intercalado: L, R, L, R...).
    /// Deve ser chamado pelo backend de áudio com o tamanho do bloco.
    pub fn mix_stereo(&self, out: &mut [i16]) {
        out.fill(0);
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        let st = &mut *guard;

        let mut gains: Vec<(u8, f32, f32)> = Vec::with_capacity(st.speakers.len());
        for (&id, sp) in st.speakers.iter() {
            let (l, r) = st.spatial_gains(&sp.position);
            gains.push((id, l * sp.gain, r * sp.gain));
        }

        let frames = out.len() / 2;
        for frame in 0..frames {
            let mut left = 0.0f32;
            let mut right = 0.0f32;
            for &(id, gl, gr) in &gains {
                if let Some(sp) = st.speakers.get_mut(&id) {
                    if let Some(sample) = sp.jitter.pop_front() {
                        sp.played_block = true;
                        let s = sample as f32;
                        left += s * gl;
                        right += s * gr;
                    }
                }
            }
            out[frame * 2] = left.clamp(-32768.0, 32767.0) as i16;
            out[frame * 2 + 1] = right.clamp(-32768.0, 32767.0) as i16;
        }

        // Quem não teve amostra neste bloco acumula silêncio. Após SPEAKER_HOLD_MS,
        // o emissor deixa de estar "falando" e o volume de voz volta a zero.
        let hold = st.hold_samples;
        for sp in st.speakers.values_mut() {
            if sp.played_block {
                sp.silent_samples = 0;
            } else {
                sp.silent_samples = sp.silent_samples.saturating_add(frames);
            }
            if sp.silent_samples >= hold {
                sp.talking = false;
                sp.voice_level = 0.0;
            }
            sp.played_block = false;
        }
    }
}

// ---------------------------------------------------------------------------
// ABI C
// ---------------------------------------------------------------------------

fn engine_ref<'a>(handle: *const c_void) -> Option<&'a VoipEngine> {
    if handle.is_null() {
        None
    } else {
        Some(unsafe { &*(handle as *const VoipEngine) })
    }
}

#[no_mangle]
pub extern "C" fn uzrs_voip_create(config: *const UzrsVoipConfig) -> *mut c_void {
    if config.is_null() {
        return std::ptr::null_mut();
    }
    let config = unsafe { *config };
    match VoipEngine::new(config) {
        Some(engine) => Box::into_raw(Box::new(engine)) as *mut c_void,
        None => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn uzrs_voip_destroy(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(handle as *mut VoipEngine));
    }
}

#[no_mangle]
pub extern "C" fn uzrs_voip_set_listener(
    handle: *const c_void,
    x: f32,
    y: f32,
    z: f32,
    yaw: f32,
) {
    if let Some(engine) = engine_ref(handle) {
        engine.set_listener([x, y, z], yaw);
    }
}

#[no_mangle]
pub extern "C" fn uzrs_voip_submit_capture(
    handle: *const c_void,
    pcm: *const i16,
    count: u32,
) -> bool {
    let Some(engine) = engine_ref(handle) else {
        return false;
    };
    if pcm.is_null() || count == 0 {
        return false;
    }
    let samples = unsafe { std::slice::from_raw_parts(pcm, count as usize) };
    engine.submit_capture(samples)
}

#[no_mangle]
pub extern "C" fn uzrs_voip_pop_packet(
    handle: *const c_void,
    out: *mut u8,
    capacity: u32,
) -> u32 {
    let Some(engine) = engine_ref(handle) else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    let buf = unsafe { std::slice::from_raw_parts_mut(out, capacity as usize) };
    engine.pop_packet(buf) as u32
}

#[no_mangle]
pub extern "C" fn uzrs_voip_receive(
    handle: *const c_void,
    speaker_id: u8,
    data: *const u8,
    len: u32,
    x: f32,
    y: f32,
    z: f32,
) -> bool {
    let Some(engine) = engine_ref(handle) else {
        return false;
    };
    if data.is_null() || len == 0 {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
    engine.receive(speaker_id, bytes, [x, y, z])
}

#[no_mangle]
pub extern "C" fn uzrs_voip_remove_speaker(handle: *const c_void, speaker_id: u8) {
    if let Some(engine) = engine_ref(handle) {
        engine.remove_speaker(speaker_id);
    }
}

#[no_mangle]
pub extern "C" fn uzrs_voip_mix_stereo(
    handle: *const c_void,
    out: *mut i16,
    sample_count: u32,
) {
    if out.is_null() {
        return;
    }
    let buf = unsafe { std::slice::from_raw_parts_mut(out, sample_count as usize) };
    match engine_ref(handle) {
        Some(engine) => engine.mix_stereo(buf),
        None => buf.fill(0),
    }
}

// ---------------------------------------------------------------------------
#[no_mangle]
pub extern "C" fn uzrs_voip_set_speaker_gain(handle: *const c_void, speaker_id: u8, gain: f32) {
    if let Some(engine) = engine_ref(handle) {
        engine.set_speaker_gain(speaker_id, gain);
    }
}

#[no_mangle]
pub extern "C" fn uzrs_voip_get_speaker_gain(handle: *const c_void, speaker_id: u8) -> f32 {
    match engine_ref(handle) {
        Some(engine) => engine.get_speaker_gain(speaker_id),
        None => 1.0,
    }
}

#[no_mangle]
pub extern "C" fn uzrs_voip_speaker_talking(handle: *const c_void, speaker_id: u8) -> bool {
    engine_ref(handle).is_some_and(|e| e.speaker_talking(speaker_id))
}

#[no_mangle]
pub extern "C" fn uzrs_voip_speaker_voice_level(handle: *const c_void, speaker_id: u8) -> f32 {
    engine_ref(handle).map_or(0.0, |e| e.speaker_voice_level(speaker_id))
}

// Testes: cargo test -p uzdoom-rs-voip
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn test_engine() -> VoipEngine {
        VoipEngine::new(UzrsVoipConfig {
            sample_rate: 8_000,
            frame_samples: 160,
            full_volume_distance: 100.0,
            max_distance: 1000.0,
        })
        .expect("configuração válida")
    }

    #[test]
    fn ulaw_roundtrip_preserves_sign_and_bounds_error() {
        for &s in &[0i16, 100, -100, 1000, -1000, 16000, -16000, 32000] {
            let d = ulaw_to_linear(linear_to_ulaw(s));
            let err = (d as i32 - s as i32).abs();
            assert!(err <= (s.abs() as i32 / 16).max(64), "s={s} d={d}");
            assert!(d == 0 || d.signum() == s.signum(), "s={s} d={d}");
        }
    }

    #[test]
    fn rejects_invalid_config() {
        let bad = UzrsVoipConfig {
            sample_rate: 8_000,
            frame_samples: 160,
            full_volume_distance: 500.0,
            max_distance: 100.0,
        };
        assert!(VoipEngine::new(bad).is_none());
    }

    #[test]
    fn capture_to_positional_mix_pans_toward_speaker() {
        let engine = test_engine();
        // Ouvinte olhando para norte (yaw = 90°); emissor a leste, ou seja, à direita.
        engine.set_listener([0.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2);

        let pcm = vec![8000i16; 160];
        assert!(engine.submit_capture(&pcm));

        let mut buf = [0u8; MAX_PACKET_SIZE];
        let n = engine.pop_packet(&mut buf);
        assert!(n > HEADER_LEN);

        assert!(engine.receive(7, &buf[..n], [50.0, 0.0, 0.0]));

        let mut out = [0i16; 320];
        engine.mix_stereo(&mut out);
        let (left, right) = (out[0].abs(), out[1].abs());
        assert!(right > 0 && right > left, "L={left} R={right}");
    }

    #[test]
    fn duplicate_packet_is_not_played_twice() {
        let engine = test_engine();
        let pcm = vec![4000i16; 160];
        assert!(engine.submit_capture(&pcm));
        let mut buf = [0u8; MAX_PACKET_SIZE];
        let n = engine.pop_packet(&mut buf);

        assert!(engine.receive(1, &buf[..n], [0.0, 0.0, 0.0]));
        assert!(engine.receive(1, &buf[..n], [0.0, 0.0, 0.0]));

        let mut out = vec![0i16; 2 * 160];
        engine.mix_stereo(&mut out);
        let mut after = vec![0i16; 2 * 160];
        engine.mix_stereo(&mut after);
        assert!(after.iter().all(|&s| s == 0), "quadro duplicado foi reproduzido");
    }

    #[test]
    fn talking_flag_clears_after_hold_time() {
        let engine = test_engine();
        let pcm = vec![4000i16; 160];
        assert!(engine.submit_capture(&pcm));
        let mut buf = [0u8; MAX_PACKET_SIZE];
        let n = engine.pop_packet(&mut buf);
        assert!(engine.receive(2, &buf[..n], [0.0, 0.0, 0.0]));
        assert!(engine.speaker_talking(2));

        // Bloco com a voz: continua falando.
        let mut first = [0i16; 320];
        engine.mix_stereo(&mut first);
        assert!(engine.speaker_talking(2));

        // 300 ms de silêncio a 8 kHz = 2400 quadros.
        let mut silence = vec![0i16; 2 * 2400];
        engine.mix_stereo(&mut silence);
        assert!(!engine.speaker_talking(2));
        assert_eq!(engine.speaker_voice_level(2), 0.0);
    }
}
