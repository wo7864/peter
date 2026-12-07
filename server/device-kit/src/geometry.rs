//! 스크린샷 이미지 좌표와 실제 화면 좌표 변환.

/// 모델에게 보여 주는 스크린샷의 긴 변 최대 길이(픽셀).
pub const SCREENSHOT_LONG_SIDE: u32 = 1280;

/// 긴 변이 `max_long_side` 이하가 되도록 줄인 크기. 이미 작으면 그대로 둔다.
pub fn fit(width: u32, height: u32, max_long_side: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= max_long_side || long == 0 {
        return (width, height);
    }
    let scale = |side: u32| {
        let value =
            (u64::from(side) * u64::from(max_long_side) + u64::from(long) / 2) / u64::from(long);
        u32::try_from(value).unwrap_or(max_long_side).max(1)
    };
    (scale(width), scale(height))
}

/// 크기가 `from`인 좌표계의 `value`를 크기가 `to`인 좌표계로 비례 변환한다.
/// 픽셀 중심을 기준으로 맞추고 `to` 안으로 자른다. 어느 쪽 크기든 0이면 그대로 돌려준다.
/// 이미지→화면, 화면→이미지 양쪽에 쓴다.
pub fn rescale(value: u32, from: u32, to: u32) -> u32 {
    if from == 0 || to == 0 {
        return value;
    }
    let scaled = (u64::from(value) * 2 + 1) * u64::from(to) / (u64::from(from) * 2);
    u32::try_from(scaled).unwrap_or(u32::MAX).min(to - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_the_long_side() {
        assert_eq!(fit(1280, 800, 1280), (1280, 800));
        assert_eq!(fit(2560, 1600, 1280), (1280, 800));
        assert_eq!(fit(2560, 1440, 1280), (1280, 720));
        assert_eq!(fit(0, 0, 1280), (0, 0));
    }

    #[test]
    fn rescales_between_coordinate_spaces() {
        assert_eq!(rescale(640, 1280, 1280), 640);
        assert_eq!(rescale(640, 1280, 2560), 1281);
        assert_eq!(rescale(1279, 1280, 640), 639);
        assert_eq!(rescale(288, 576, 1080), 540);
        assert_eq!(rescale(575, 576, 1080), 1079);
        assert_eq!(rescale(9999, 576, 1080), 1079);
        assert_eq!(rescale(5, 0, 100), 5);
    }
}
