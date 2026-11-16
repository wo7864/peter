//! H.264 Annex-B 바이트 스트림을 프레임(access unit) 단위로 나눈다.
//! 브라우저 WebCodecs 디코더는 프레임 단위 입력을 받기 때문이다.
//!
//! 프레임 하나가 슬라이스 하나라고 가정한다(Android 인코더 기본값). 마지막 NAL은 다음 시작 코드가
//! 와야 끝을 알 수 있으므로, 데이터가 잠시 끊기면 `flush`로 내보낸다.

/// 디코더에 넣을 프레임 하나. 앞에 붙은 SPS·PPS 등 비-VCL NAL을 포함한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUnit {
    pub data: Vec<u8>,
    pub keyframe: bool,
    /// 이 프레임에 SPS가 있으면 WebCodecs 코덱 문자열(`avc1.PPCCLL`).
    pub codec: Option<String>,
}

#[derive(Default)]
pub struct AnnexBSplitter {
    /// 아직 끝을 모르는 바이트(마지막 시작 코드부터).
    buffer: Vec<u8>,
    /// 다음 프레임 앞에 붙일 비-VCL NAL들.
    prefix: Vec<u8>,
    keyframe: bool,
    codec: Option<String>,
}

const NAL_IDR: u8 = 5;
const NAL_SPS: u8 = 7;

impl AnnexBSplitter {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<AccessUnit> {
        self.buffer.extend_from_slice(chunk);
        let starts = start_codes(&self.buffer);
        let mut units = Vec::new();
        // 마지막 시작 코드 이후는 아직 끝나지 않았을 수 있으니 남긴다.
        for pair in starts.windows(2) {
            let nal = self.buffer[pair[0]..pair[1]].to_vec();
            if let Some(unit) = self.add_nal(nal) {
                units.push(unit);
            }
        }
        if let Some(&last) = starts.last() {
            self.buffer.drain(..last);
        }
        units
    }

    /// 남은 NAL을 끝난 것으로 보고 내보낸다.
    pub fn flush(&mut self) -> Option<AccessUnit> {
        if start_codes(&self.buffer).is_empty() {
            return None;
        }
        let nal = std::mem::take(&mut self.buffer);
        self.add_nal(nal)
    }

    fn add_nal(&mut self, nal: Vec<u8>) -> Option<AccessUnit> {
        let header = payload_start(&nal)?;
        let kind = nal.get(header)? & 0x1F;
        if kind == NAL_SPS
            && let Some(sps) = nal.get(header..header + 4)
        {
            self.codec = Some(format!("avc1.{:02X}{:02X}{:02X}", sps[1], sps[2], sps[3]));
        }
        self.keyframe |= kind == NAL_IDR;
        self.prefix.extend_from_slice(&nal);
        // 슬라이스(VCL, 1~5)로 프레임이 끝난다.
        if !(1..=5).contains(&kind) {
            return None;
        }
        Some(AccessUnit {
            data: std::mem::take(&mut self.prefix),
            keyframe: std::mem::take(&mut self.keyframe),
            codec: self.codec.take(),
        })
    }
}

/// 시작 코드(`00 00 01`, 앞의 `00` 포함 `00 00 00 01`)가 시작되는 위치.
fn start_codes(data: &[u8]) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut index = 0;
    while index + 3 <= data.len() {
        if data[index] == 0 && data[index + 1] == 0 && data[index + 2] == 1 {
            let start = if index > 0 && data[index - 1] == 0 {
                index - 1
            } else {
                index
            };
            positions.push(start);
            index += 3;
        } else {
            index += 1;
        }
    }
    positions
}

/// NAL 헤더 바이트 위치(시작 코드 다음).
fn payload_start(nal: &[u8]) -> Option<usize> {
    if nal.starts_with(&[0, 0, 0, 1]) {
        Some(4)
    } else if nal.starts_with(&[0, 0, 1]) {
        Some(3)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nal(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut nal = vec![0, 0, 0, 1, kind];
        nal.extend_from_slice(body);
        nal
    }

    #[test]
    fn groups_parameter_sets_with_the_next_frame() {
        let mut stream = Vec::new();
        stream.extend(nal(0x67, &[0x42, 0xC0, 0x2A, 0x8D])); // SPS
        stream.extend(nal(0x68, &[0xCE])); // PPS
        stream.extend(nal(0x65, &[0x88, 0x01])); // IDR
        stream.extend(nal(0x41, &[0x9A])); // P

        let mut splitter = AnnexBSplitter::default();
        let units = splitter.push(&stream);
        assert_eq!(units.len(), 1, "the last NAL waits for the next start code");
        assert!(units[0].keyframe);
        assert_eq!(units[0].codec.as_deref(), Some("avc1.42C02A"));
        assert_eq!(units[0].data.len(), 9 + 6 + 7);

        let last = splitter.flush().unwrap();
        assert!(!last.keyframe);
        assert_eq!(last.codec, None);
        assert_eq!(last.data, nal(0x41, &[0x9A]));
        assert!(splitter.flush().is_none());
    }

    #[test]
    fn handles_start_codes_split_across_chunks() {
        let mut stream = nal(0x65, &[1, 2, 3]);
        stream.extend(nal(0x41, &[4]));
        let mut splitter = AnnexBSplitter::default();
        let mut units = Vec::new();
        for byte in &stream {
            units.extend(splitter.push(&[*byte]));
        }
        units.extend(splitter.flush());
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].data, nal(0x65, &[1, 2, 3]));
        assert_eq!(units[1].data, nal(0x41, &[4]));
    }
}
