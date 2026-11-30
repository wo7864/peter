//! adb 명령 인자 만들기와 출력 해석. 프로세스를 띄우지 않는 순수 함수만 둔다.

/// `adb devices -l` 한 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceLine {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
}

pub fn parse_devices(output: &str) -> Vec<DeviceLine> {
    output
        .lines()
        .filter(|line| !line.starts_with("List of devices") && !line.starts_with('*'))
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?.to_owned();
            let state = parts.next()?.to_owned();
            let model = parts
                .find_map(|part| part.strip_prefix("model:"))
                .map(|model| model.replace('_', " "));
            Some(DeviceLine {
                serial,
                state,
                model,
            })
        })
        .collect()
}

/// `pm list packages` 출력에서 패키지 이름만 뽑아 정렬한다.
pub fn parse_packages(output: &str) -> Vec<String> {
    let mut packages: Vec<String> = output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("package:"))
        .map(str::to_owned)
        .collect();
    packages.sort();
    packages
}

/// `emulator -list-avds` 출력. 경고 같은 잡음 줄(`INFO | ...`)은 버린다.
pub fn parse_avds(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains(' ') && !line.contains('|'))
        .map(str::to_owned)
        .collect()
}

/// `dumpsys window displays`의 `cur=1080x2400`(회전 반영한 현재 해상도).
pub fn parse_display_size(output: &str) -> Option<(u32, u32)> {
    let value = output
        .split_whitespace()
        .find_map(|part| part.strip_prefix("cur="))?;
    let (width, height) = value.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

/// 도구가 받는 키 이름과 Android 키코드.
pub const KEYS: &[(&str, &str)] = &[
    ("back", "KEYCODE_BACK"),
    ("home", "KEYCODE_HOME"),
    ("recents", "KEYCODE_APP_SWITCH"),
    ("enter", "KEYCODE_ENTER"),
    ("delete", "KEYCODE_DEL"),
    ("tab", "KEYCODE_TAB"),
    ("escape", "KEYCODE_ESCAPE"),
    ("up", "KEYCODE_DPAD_UP"),
    ("down", "KEYCODE_DPAD_DOWN"),
    ("left", "KEYCODE_DPAD_LEFT"),
    ("right", "KEYCODE_DPAD_RIGHT"),
    ("forward_delete", "KEYCODE_FORWARD_DEL"),
    ("power", "KEYCODE_POWER"),
    ("volume_up", "KEYCODE_VOLUME_UP"),
    ("volume_down", "KEYCODE_VOLUME_DOWN"),
];

pub fn keycode(key: &str) -> Option<&'static str> {
    KEYS.iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, code)| *code)
}

/// `input text`로 보낼 수 있는 텍스트인지(출력 가능한 ASCII와 공백).
pub fn is_plain_ascii(text: &str) -> bool {
    text.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

/// 한 줄을 `input text` 인자들로 나눈다. 각 인자는 따로 `input text`로 보낸다.
/// `input text`는 `%s`를 공백으로 바꾸고 이를 피할 방법이 없어서, 글자 그대로의 `%s`는
/// `…%`와 `s…` 두 번으로 나눠 보낸다(인자 끝의 `%`는 그대로 입력된다).
pub fn input_text_args(line: &str) -> Vec<String> {
    let parts: Vec<&str> = line.split("%s").collect();
    let last = parts.len() - 1;
    parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let mut text = String::new();
            if index > 0 {
                text.push('s');
            }
            text.push_str(part);
            if index < last {
                text.push('%');
            }
            text
        })
        .filter(|text| !text.is_empty())
        .map(|text| input_text_arg(&text))
        .collect()
}

/// 디바이스 셸에서 `input text`의 인자로 쓸 수 있게 만든다.
/// 공백은 `%s`로 바꾸고(`input text` 규칙), 전체를 작은따옴표로 감싼다.
fn input_text_arg(text: &str) -> String {
    let escaped = text.replace(' ', "%s").replace('\'', r"'\''");
    format!("'{escaped}'")
}

/// 패키지 이름으로 쓸 수 있는 문자만 들어 있는지. 셸에 그대로 넘기기 때문에 검사한다.
pub fn is_package_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
}

/// 이미지 좌표를 디바이스 좌표로 바꾼다. 픽셀 중심 기준으로 비율을 맞추고 화면 안으로 자른다.
pub fn to_device(value: u32, image_size: u32, device_size: u32) -> u32 {
    if image_size == 0 || device_size == 0 {
        return value;
    }
    let scaled = (u64::from(value) * 2 + 1) * u64::from(device_size) / (u64::from(image_size) * 2);
    u32::try_from(scaled)
        .unwrap_or(u32::MAX)
        .min(device_size - 1)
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

    #[test]
    fn parses_device_list() {
        let output = "List of devices attached\nemulator-5554          device product:sdk_gphone64_x86_64 model:sdk_gphone64_x86_64 device:emu64xa transport_id:1\nemulator-5556 offline transport_id:2\n\n";
        let devices = parse_devices(output);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].serial, "emulator-5554");
        assert_eq!(devices[0].state, "device");
        assert_eq!(devices[0].model.as_deref(), Some("sdk gphone64 x86 64"));
        assert_eq!(devices[1].state, "offline");
    }

    #[test]
    fn parses_packages_and_avds() {
        assert_eq!(
            parse_packages("package:com.b\npackage:com.a\n"),
            vec!["com.a", "com.b"]
        );
        assert_eq!(
            parse_avds("INFO    | Storing crashdata\nPixel_8\nMy_AVD\n"),
            vec!["Pixel_8", "My_AVD"]
        );
    }

    #[test]
    fn escapes_text_for_the_device_shell() {
        assert_eq!(input_text_arg("hi there"), "'hi%sthere'");
        assert_eq!(input_text_arg("it's"), r"'it'\''s'");
        assert_eq!(input_text_args("hi there"), vec!["'hi%sthere'"]);
        assert_eq!(input_text_args("100%sale"), vec!["'100%'", "'sale'"]);
        assert_eq!(input_text_args("%s"), vec!["'%'", "'s'"]);
        assert_eq!(input_text_args("50% off"), vec!["'50%%soff'"]);
        assert!(is_plain_ascii("a-b_c!"));
        assert!(!is_plain_ascii("안녕"));
        assert!(!is_plain_ascii("a\nb"));
    }

    #[test]
    fn parses_the_current_display_size() {
        let output = "    init=1080x2400 420dpi mMinSizeOfResizeableTaskDp=220 cur=2400x1080 app=2400x1008 rng=1080x1080-2400x2400\n";
        assert_eq!(parse_display_size(output), Some((2400, 1080)));
        assert_eq!(parse_display_size("nothing"), None);
    }

    #[test]
    fn maps_keys_and_validates_packages() {
        assert_eq!(keycode("Back"), Some("KEYCODE_BACK"));
        assert_eq!(keycode("unknown"), None);
        assert!(is_package_name("com.android.settings"));
        assert!(!is_package_name("com.x; rm -rf /"));
    }

    #[test]
    fn scales_between_image_and_device() {
        assert_eq!(fit(1080, 2400, 1280), (576, 1280));
        assert_eq!(fit(800, 600, 1280), (800, 600));
        assert_eq!(to_device(288, 576, 1080), 540);
        assert_eq!(to_device(575, 576, 1080), 1079);
        assert_eq!(to_device(9999, 576, 1080), 1079);
    }
}
