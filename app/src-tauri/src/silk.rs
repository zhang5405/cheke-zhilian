//! 微信语音的解码和打包。微信存的是 SILK_V3（Skype 的 SILK 编码器），这里调 Skype 公开的
//! SILK SDK（C 源码在 `third_party/silk`，BSD 协议，`build.rs` 编进来）把它解成 PCM，
//! 再包成 WAV 送去转写。解码的写法照 SILK SDK 自带的例子和 `rust-silk` 这个工具。
//!
//! 库里存的音频已经去掉了微信在最前面多放的那一个字节（0x02），这里两种都认。

use std::os::raw::{c_int, c_short, c_uchar, c_void};

const SILK_HEADER: &[u8] = b"#!SILK_V3";
/// 微信存的音频在最前面多放的一个字节
const TENCENT_PREFIX: u8 = 0x02;
const MAX_BYTES_PER_FRAME: usize = 250;
const MAX_INPUT_FRAMES: usize = 5;
const FRAME_MS: i32 = 20;
const MAX_FRAME_MS: i32 = 60;

/// 送转写用的采样率：语音识别通行的 16 千赫
pub const ASR_SAMPLE_RATE: i32 = 16_000;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct DecControl {
    api_sample_rate: c_int,
    frame_size: c_int,
    frames_per_packet: c_int,
    more_internal_decoder_frames: c_int,
    inband_fec_offset: c_int,
}

/// 编码器程序里用不着，测试和种沙箱拿它造一段真语音。
/// 字段的顺序照 `SKP_Silk_control.h`，错一个就编不出东西
#[cfg(test)]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct EncControl {
    api_sample_rate: c_int,
    max_internal_sample_rate: c_int,
    /// 一个包有几个采样点（20 毫秒 = 采样率 ÷ 50）
    packet_size: c_int,
    bit_rate: c_int,
    packet_loss_percentage: c_int,
    complexity: c_int,
    use_inband_fec: c_int,
    use_dtx: c_int,
}

unsafe extern "C" {
    fn SKP_Silk_SDK_Get_Decoder_Size(dec_size_bytes: *mut c_int) -> c_int;
    fn SKP_Silk_SDK_InitDecoder(dec_state: *mut c_void) -> c_int;
    fn SKP_Silk_SDK_Decode(
        dec_state: *mut c_void,
        dec_control: *mut DecControl,
        lost_flag: c_int,
        in_data: *const c_uchar,
        n_bytes_in: c_int,
        samples_out: *mut c_short,
        n_samples_out: *mut c_short,
    ) -> c_int;
}

#[cfg(test)]
unsafe extern "C" {
    fn SKP_Silk_SDK_Get_Encoder_Size(enc_size_bytes: *mut c_int) -> c_int;
    fn SKP_Silk_SDK_InitEncoder(enc_state: *mut c_void, enc_status: *mut EncControl) -> c_int;
    fn SKP_Silk_SDK_Encode(
        enc_state: *mut c_void,
        enc_control: *const EncControl,
        samples_in: *const c_short,
        n_samples_in: c_int,
        out_data: *mut c_uchar,
        n_bytes_out: *mut c_short,
    ) -> c_int;
}

/// 解出来的声音
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    pub sample_rate: i32,
    pub samples: Vec<i16>,
}

#[cfg(test)]
impl Pcm {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / self.sample_rate as f64
    }
}

/// 去掉开头那个 0x02 和「#!SILK_V3」，回到第一个包。不是这个格式的报错
fn silk_body(bytes: &[u8]) -> Result<&[u8], String> {
    let rest = if bytes.first() == Some(&TENCENT_PREFIX) { &bytes[1..] } else { bytes };
    if rest.len() < SILK_HEADER.len() {
        return Err("这段音频太短，不是微信的语音".into());
    }
    if &rest[..SILK_HEADER.len()] != SILK_HEADER {
        return Err("这段音频不是微信的 SILK 格式".into());
    }
    Ok(&rest[SILK_HEADER.len()..])
}

/// SILK_V3 → PCM。坏包跳过（补一小段静音，时长才对得上），不因为一个坏包整条丢掉
pub fn decode(bytes: &[u8], sample_rate: i32) -> Result<Pcm, String> {
    let body = silk_body(bytes)?;
    if ![8_000, 12_000, 16_000, 24_000, 48_000].contains(&sample_rate) {
        return Err(format!("{sample_rate} 不是 SILK 认的采样率"));
    }
    let mut samples: Vec<i16> = Vec::new();
    unsafe {
        let mut dec_size: c_int = 0;
        if SKP_Silk_SDK_Get_Decoder_Size(&mut dec_size) != 0 || dec_size <= 0 {
            return Err("SILK 解码器起不来".into());
        }
        let mut state = vec![0u8; dec_size as usize];
        if SKP_Silk_SDK_InitDecoder(state.as_mut_ptr().cast()) != 0 {
            return Err("SILK 解码器初始化失败".into());
        }
        let mut control = DecControl { api_sample_rate: sample_rate, ..Default::default() };
        let frame_samples = (FRAME_MS * sample_rate / 1000) as usize;
        let mut out = vec![0i16; (MAX_FRAME_MS * sample_rate / 1000) as usize];
        let mut payload = vec![0u8; MAX_BYTES_PER_FRAME * MAX_INPUT_FRAMES];

        let mut cursor = std::io::Cursor::new(body);
        loop {
            let mut size_buf = [0u8; 2];
            use std::io::Read;
            match cursor.read_exact(&mut size_buf[..1]) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(e.to_string()),
            }
            // 最后一个包后面跟着 0xFFFF，表示完了
            if size_buf[0] == 0xFF && cursor.read_exact(&mut size_buf[1..]).is_ok() && size_buf[1] == 0xFF {
                break;
            }
            cursor.read_exact(&mut size_buf[1..]).map_err(|_| "语音的包被截断了".to_string())?;
            let n_bytes = i16::from_le_bytes(size_buf);
            if n_bytes < 0 {
                break;
            }
            let n_bytes = n_bytes as usize;
            if n_bytes > payload.len() {
                return Err("语音里有个包大得离谱，多半不是 SILK 格式".into());
            }
            if n_bytes > 0 {
                cursor.read_exact(&mut payload[..n_bytes]).map_err(|_| "语音的包被截断了".to_string())?;
            }
            if n_bytes == 0 {
                // 丢包：让解码器猜着补
                let mut out_len: c_short = 0;
                let ret = SKP_Silk_SDK_Decode(
                    state.as_mut_ptr().cast(), &mut control, 1, payload.as_ptr(), 0, out.as_mut_ptr(), &mut out_len,
                );
                if ret == 0 {
                    samples.extend_from_slice(&out[..out_len as usize]);
                } else {
                    samples.extend(std::iter::repeat_n(0, frame_samples));
                }
                continue;
            }
            let mut frames = 0;
            loop {
                let mut out_len: c_short = 0;
                let ret = SKP_Silk_SDK_Decode(
                    state.as_mut_ptr().cast(), &mut control, 0, payload.as_ptr(), n_bytes as c_int,
                    out.as_mut_ptr(), &mut out_len,
                );
                if ret != 0 || out_len as usize > out.len() {
                    // 坏包：补静音，接着解下一个
                    samples.extend(std::iter::repeat_n(0, frame_samples));
                    break;
                }
                samples.extend_from_slice(&out[..out_len as usize]);
                frames += 1;
                if frames > MAX_INPUT_FRAMES || control.more_internal_decoder_frames == 0 {
                    break;
                }
            }
        }
    }
    Ok(Pcm { sample_rate, samples })
}

/// PCM → WAV（单声道 16 位）。语音识别的接口都要这个
pub fn wav(pcm: &Pcm) -> Vec<u8> {
    let data_len = pcm.samples.len() * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // 单声道
    out.extend_from_slice(&(pcm.sample_rate as u32).to_le_bytes());
    out.extend_from_slice(&((pcm.sample_rate * 2) as u32).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in &pcm.samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// 从 WAV 里把时长（秒）读出来，不看内容
#[cfg(test)]
pub fn wav_seconds(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let rate = u32::from_le_bytes(bytes[24..28].try_into().ok()?) as f64;
    let data_len = u32::from_le_bytes(bytes[40..44].try_into().ok()?) as f64;
    (rate > 0.0).then(|| data_len / rate / 2.0)
}

/// PCM → SILK_V3（带微信那个开头字节）。程序里用不着，测试拿它造一段真语音
#[cfg(test)]
pub fn encode(samples: &[i16], sample_rate: i32) -> Vec<u8> {
    let frame = (FRAME_MS * sample_rate / 1000) as usize;
    let mut out = vec![TENCENT_PREFIX];
    out.extend_from_slice(SILK_HEADER);
    unsafe {
        let mut enc_size: c_int = 0;
        if SKP_Silk_SDK_Get_Encoder_Size(&mut enc_size) != 0 || enc_size <= 0 {
            return out;
        }
        let mut state = vec![0u8; enc_size as usize];
        // 先让它填上默认值，再改我们要的。InitEncoder 是把默认值写进 control，不是从里面读
        let mut control = EncControl::default();
        if SKP_Silk_SDK_InitEncoder(state.as_mut_ptr().cast(), &mut control) != 0 {
            return out;
        }
        control.api_sample_rate = sample_rate;
        control.max_internal_sample_rate = sample_rate.min(24_000);
        control.packet_size = frame as c_int;
        control.complexity = 2;

        let mut payload = vec![0u8; MAX_BYTES_PER_FRAME];
        for chunk in samples.chunks(frame) {
            let mut padded = [0i16; 48_000 * FRAME_MS as usize / 1000];
            let used = chunk.len();
            padded[..used].copy_from_slice(chunk);
            let mut n_bytes: c_short = payload.len() as c_short;
            let ret = SKP_Silk_SDK_Encode(
                state.as_mut_ptr().cast(), &control, padded.as_ptr(), frame as c_int,
                payload.as_mut_ptr(), &mut n_bytes,
            );
            if ret != 0 {
                break;
            }
            out.extend_from_slice(&n_bytes.to_le_bytes());
            out.extend_from_slice(&payload[..n_bytes as usize]);
        }
    }
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一段像人声的声音：220 赫兹的方波，响一下停一下
    fn tone(seconds: f64, rate: i32) -> Vec<i16> {
        (0..(seconds * rate as f64) as usize)
            .map(|i| {
                let t = i as f64 / rate as f64;
                let on = (t * 2.0).fract() < 0.6;
                if on && ((t * 220.0).fract() < 0.5) { 8_000 } else { 0 }
            })
            .collect()
    }

    #[test]
    fn silk_round_trips_and_the_wav_is_well_formed() {
        let rate = 24_000;
        let silk = encode(&tone(1.0, rate), rate);
        assert_eq!(&silk[..10], &[0x02, b'#', b'!', b'S', b'I', b'L', b'K', b'_', b'V', b'3']);

        let pcm = decode(&silk, rate).expect("自己编的应该能解回来");
        assert!((pcm.seconds() - 1.0).abs() < 0.05, "解出来 {:.3} 秒", pcm.seconds());
        assert!(pcm.samples.iter().any(|s| s.abs() > 100), "解出来的不该是静音");

        // 去掉微信那个字节也认
        assert_eq!(decode(&silk[1..], rate).unwrap(), pcm);

        // 解成 16 千赫送给转写：解码器自己重采样
        let pcm16 = decode(&silk, ASR_SAMPLE_RATE).expect("16 千赫也该能解");
        assert!((pcm16.seconds() - 1.0).abs() < 0.08, "16 千赫解出来 {:.3} 秒", pcm16.seconds());
        assert_eq!(pcm16.sample_rate, 16_000);

        let file = wav(&pcm16);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(&file[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(file[24..28].try_into().unwrap()), 16_000);
        assert!((wav_seconds(&file).unwrap() - pcm16.seconds()).abs() < 1e-9);
    }

    #[test]
    fn bad_input_is_rejected_and_bad_packets_are_skipped() {
        assert!(decode(b"", 16_000).is_err());
        assert!(decode(b"\x02#!SILK_V9", 16_000).is_err());
        assert!(decode(&[7u8; 40], 16_000).unwrap_err().contains("不是微信的 SILK"));
        assert!(decode(b"\x02#!SILK_V3", 16_000).unwrap().samples.is_empty(), "只有头没有包：空的，不算错");
        assert!(decode(b"\x02#!SILK_V3", 11_000).is_err(), "不认的采样率");

        // 一个好包、一个坏包、一个好包：坏的那个跳过，时长照旧
        let rate = 24_000;
        let good = encode(&tone(0.2, rate), rate);
        let body = &good[10..good.len() - 2];
        let mut mixed = vec![0x02];
        mixed.extend_from_slice(SILK_HEADER);
        let first_packet_len = 2 + i16::from_le_bytes([body[0], body[1]]) as usize;
        mixed.extend_from_slice(&body[..first_packet_len]);
        // 坏包：长度说是 40 个字节，内容全是 0xAA
        mixed.extend_from_slice(&40i16.to_le_bytes());
        mixed.extend(std::iter::repeat(0xAAu8).take(40));
        mixed.extend_from_slice(&body[first_packet_len..]);
        mixed.extend_from_slice(&0xFFFFu16.to_le_bytes());
        // 一个好包 0.02 秒 + 坏包补的静音 0.02 秒 + 剩下九个好包 0.18 秒
        let pcm = decode(&mixed, rate).expect("坏包不该让整条丢掉");
        assert!((pcm.seconds() - 0.22).abs() < 0.03, "解出来 {:.3} 秒", pcm.seconds());
        // 对照：不带坏包的那条
        let clean = decode(&good, rate).unwrap();
        assert!((clean.seconds() - 0.20).abs() < 0.03, "{:.3}", clean.seconds());
    }

    #[test]
    fn a_truncated_packet_is_reported_not_crashed() {
        let silk = encode(&tone(0.5, 24_000), 24_000);
        let cut = &silk[..silk.len() - 5];
        let result = decode(cut, 16_000);
        // 解得出来也行，报「截断」也行，不能崩
        assert!(result.as_ref().err().map(|e| e.contains("截断")).unwrap_or(true), "{result:?}");
    }
}
