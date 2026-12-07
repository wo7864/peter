//! 화면 좌표와 스크린샷 이미지 좌표 사이의 변환. Win32를 부르지 않는 순수 함수만 둔다.

/// 모델에 보내는 스크린샷의 긴 변 최대 크기.
pub const SCREENSHOT_LONG_SIDE: u32 = 1280;

/// 화면 픽셀 사각형(가상 화면 좌표, 오른쪽·아래는 포함하지 않는다). 다중 모니터에서는 음수일 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(self) -> u32 {
        u32::try_from(self.right.saturating_sub(self.left)).unwrap_or(0)
    }

    pub fn height(self) -> u32 {
        u32::try_from(self.bottom.saturating_sub(self.top)).unwrap_or(0)
    }

    pub fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    pub fn center(self) -> (i32, i32) {
        (
            self.left + (self.right - self.left) / 2,
            self.top + (self.bottom - self.top) / 2,
        )
    }

    /// 두 사각형이 겹치는 부분. 겹치지 않으면 `None`.
    pub fn intersect(self, other: Self) -> Option<Self> {
        let rect = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (!rect.is_empty()).then_some(rect)
    }

    /// 이 영역을 찍은 스크린샷의 이미지 크기.
    pub fn image_size(self) -> (u32, u32) {
        fit(self.width(), self.height(), SCREENSHOT_LONG_SIDE)
    }

    /// 스크린샷 이미지 좌표를 화면 좌표로 바꾼다. 이미지 밖이면 에러 메시지.
    pub fn to_screen(self, x: u32, y: u32) -> Result<(i32, i32), String> {
        let (width, height) = self.image_size();
        if x >= width || y >= height {
            return Err(format!(
                "({x}, {y}) is outside the {width}x{height} screenshot."
            ));
        }
        let x = scale(x, width, self.width());
        let y = scale(y, height, self.height());
        Ok((
            self.left.saturating_add_unsigned(x),
            self.top.saturating_add_unsigned(y),
        ))
    }

    /// 화면 좌표를 스크린샷 이미지 좌표로 바꾼다. 영역 밖이면 `None`.
    pub fn to_image(self, x: i32, y: i32) -> Option<(u32, u32)> {
        if x < self.left || y < self.top || x >= self.right || y >= self.bottom {
            return None;
        }
        let (width, height) = self.image_size();
        let dx = x.abs_diff(self.left);
        let dy = y.abs_diff(self.top);
        Some((
            scale(dx, self.width(), width),
            scale(dy, self.height(), height),
        ))
    }
}

/// 창 메시지의 lParam에 넣는 좌표: 아래 16비트에 x, 위 16비트에 y(각각 부호 있는 16비트).
pub fn pack_point(x: i32, y: i32) -> isize {
    let low = u32::from(x as i16 as u16);
    let high = u32::from(y as i16 as u16);
    (low | (high << 16)) as i32 as isize
}

/// 크기가 다른 두 좌표계 사이의 비례 변환. 픽셀 중심을 기준으로 바꾼다.
fn scale(value: u32, from: u32, to: u32) -> u32 {
    if from == 0 || to == 0 {
        return value;
    }
    let scaled = (u64::from(value) * 2 + 1) * u64::from(to) / (u64::from(from) * 2);
    u32::try_from(scaled).unwrap_or(u32::MAX).min(to - 1)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };

    #[test]
    fn fits_the_long_side() {
        assert_eq!(fit(2560, 1440, 1280), (1280, 720));
        assert_eq!(fit(800, 600, 1280), (800, 600));
        assert_eq!(fit(1000, 3000, 1280), (427, 1280));
    }

    #[test]
    fn maps_image_pixels_to_the_screen_and_back() {
        assert_eq!(SCREEN.image_size(), (1280, 720));
        assert_eq!(SCREEN.to_screen(0, 0), Ok((1, 1)));
        assert_eq!(SCREEN.to_screen(640, 360), Ok((1281, 721)));
        assert_eq!(SCREEN.to_image(1281, 721), Some((640, 360)));
        assert!(SCREEN.to_screen(1280, 0).is_err());
    }

    #[test]
    fn handles_negative_origins() {
        let left_monitor = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(left_monitor.to_screen(640, 360), Ok((-960, 540)));
        assert_eq!(left_monitor.to_image(-960, 540), Some((640, 360)));
        assert_eq!(left_monitor.to_image(10, 10), None);
    }

    #[test]
    fn maps_a_virtual_screen_spanning_a_left_monitor() {
        // 주 모니터 2560x1440 왼쪽에 아래로 139 내려간 보조 모니터 2560x1440.
        let virtual_screen = Rect {
            left: -2560,
            top: 0,
            right: 2560,
            bottom: 1579,
        };
        assert_eq!(virtual_screen.image_size(), (1280, 395));
        assert_eq!(virtual_screen.to_image(-2560, 0), Some((0, 0)));
        assert_eq!(virtual_screen.to_image(-1, 700), Some((639, 175)));
        assert_eq!(virtual_screen.to_image(0, 700), Some((640, 175)));
        let (x, y) = virtual_screen.to_screen(320, 200).unwrap_or_default();
        assert!(
            (-1283..=-1277).contains(&x) && (799..=803).contains(&y),
            "({x}, {y})"
        );

        // 보조 모니터의 창. 창 기준 좌표는 축소 없이 그대로 이어진다.
        let window = Rect {
            left: -2400,
            top: 200,
            right: -1400,
            bottom: 1000,
        };
        let window = virtual_screen.intersect(window).unwrap_or(SCREEN);
        assert_eq!(window.image_size(), (1000, 800));
        assert_eq!(window.to_image(-1900, 600), Some((500, 400)));
        assert_eq!(window.to_screen(500, 400), Ok((-1900, 600)));
        assert_eq!(window.to_image(100, 600), None);
    }

    #[test]
    fn packs_points_for_window_messages() {
        assert_eq!(pack_point(10, 20), 0x0014_000A);
        // 보조 모니터의 음수 화면 좌표도 16비트 부호 그대로 들어간다.
        assert_eq!(pack_point(-2, 5), 0x0005_FFFE);
        assert_eq!(pack_point(3, -1), 0xFFFF_0003_u32 as i32 as isize);
    }

    #[test]
    fn intersects() {
        let window = Rect {
            left: -100,
            top: 50,
            right: 300,
            bottom: 200,
        };
        assert_eq!(
            SCREEN.intersect(window),
            Some(Rect {
                left: 0,
                top: 50,
                right: 300,
                bottom: 200
            })
        );
        assert_eq!(
            SCREEN.intersect(Rect {
                left: 3000,
                top: 0,
                right: 3100,
                bottom: 10
            }),
            None
        );
    }
}
