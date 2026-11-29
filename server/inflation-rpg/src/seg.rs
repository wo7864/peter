//! 게임의 7-세그먼트 숫자 글꼴(레벨, BATTLE POINT, 능력치 값)을 픽셀로 읽는다.
//! Windows OCR은 이 글꼴의 2를 `근`으로 읽는 등 믿을 수 없다.

use image::RgbaImage;

/// 사각형 영역(원본 픽셀) 안의 숫자를 왼쪽부터 읽는다. 숫자가 아닌 글자(`L`, `(`, `/`)에서 멈춘다.
pub fn read(image: &RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<u64> {
    read_with(image, (x0, y0, x1, y1), |r, g, b| {
        ((u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b)) / 10) as u8
    })
}

/// 빨간 글자만 읽는다(능력치 화면에서 OK 전의 `-N` 같은 대기 값).
pub fn read_red(image: &RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<u64> {
    read_with(image, (x0, y0, x1, y1), |r, g, _| r.saturating_sub(g))
}

fn read_with(
    image: &RgbaImage,
    (x0, y0, x1, y1): (u32, u32, u32, u32),
    value: impl Fn(u8, u8, u8) -> u8,
) -> Option<u64> {
    let x1 = x1.min(image.width());
    let y1 = y1.min(image.height());
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let width = (x1 - x0) as usize;
    let height = (y1 - y0) as usize;
    let luma: Vec<u8> = (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (y, x)))
        .map(|(y, x)| {
            let [r, g, b, _] = image.get_pixel(x, y).0;
            value(r, g, b)
        })
        .collect();
    let digits = decode(&luma, width, height);
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// 밝기 배열(행 우선)에서 숫자 문자열을 읽는다.
fn decode(luma: &[u8], width: usize, height: usize) -> String {
    let mut sorted = luma.to_vec();
    sorted.sort_unstable();
    let median = u32::from(sorted[sorted.len() / 2]);
    let max = u32::from(sorted[sorted.len() - 1]);
    let threshold = (median + max) / 2;
    if max < median + 30 {
        return String::new();
    }
    let on: Vec<bool> = luma.iter().map(|v| u32::from(*v) > threshold).collect();
    let at = |x: usize, y: usize| on[y * width + x];

    // 글자가 있는 가장 긴 연속 행 묶음 = 숫자 줄.
    let rows: Vec<bool> = (0..height).map(|y| (0..width).any(|x| at(x, y))).collect();
    let (y0, y1) = longest_run(&rows);
    if y1 <= y0 {
        return String::new();
    }
    let line_height = y1 - y0;
    let cols: Vec<bool> = (0..width).map(|x| (y0..y1).any(|y| at(x, y))).collect();

    let mut out = String::new();
    for (gx0, gx1) in runs(&cols) {
        let ys: Vec<usize> = (y0..y1).filter(|y| (gx0..gx1).any(|x| at(x, *y))).collect();
        let (Some(&gy0), Some(&last)) = (ys.first(), ys.last()) else {
            break;
        };
        let gy1 = last + 1;
        let (gw, gh) = (gx1 - gx0, gy1 - gy0);
        if (gh as f32) < line_height as f32 * 0.8 {
            // 앞에 붙은 부호(`-`, `+`)는 건너뛰고, 숫자 뒤의 작은 글자에서는 멈춘다.
            if out.is_empty() {
                continue;
            }
            break;
        }
        let frac = |xa: f32, xb: f32, ya: f32, yb: f32| -> f32 {
            let xa_ = gx0 + (xa * gw as f32) as usize;
            let xb_ = (gx0 + (xb * gw as f32) as usize).max(xa_ + 1);
            let ya_ = gy0 + (ya * gh as f32) as usize;
            let yb_ = (gy0 + (yb * gh as f32) as usize).max(ya_ + 1);
            let total = (xb_ - xa_) * (yb_ - ya_);
            let count = (ya_..yb_)
                .flat_map(|y| (xa_..xb_).map(move |x| (x, y)))
                .filter(|(x, y)| *x < width && *y < height && at(*x, *y))
                .count();
            count as f32 / total as f32
        };
        if (gw as f32) < gh as f32 * 0.35 {
            // 좁은 글자: `1` 또는 `(`. `(`는 위쪽 끝이 가운데보다 오른쪽으로 뻗는다.
            let right = |ya: f32, yb: f32| {
                let from = gy0 + (ya * gh as f32) as usize;
                let to = (gy0 + (yb * gh as f32) as usize).min(gy1 - 1);
                (from..=to)
                    .flat_map(|y| (gx0..gx1).filter(move |x| at(*x, y)))
                    .max()
            };
            if right(0.0, 0.1) > right(0.45, 0.55).map(|x| x + 1) {
                break;
            }
            out.push('1');
            continue;
        }
        let mut segments = String::new();
        for (name, on) in [
            ('a', frac(0.3, 0.7, 0.0, 0.12) > 0.5),
            ('b', frac(0.75, 1.0, 0.3, 0.45) > 0.4),
            ('c', frac(0.75, 1.0, 0.6, 0.8) > 0.4),
            ('d', frac(0.3, 0.7, 0.88, 1.0) > 0.5),
            // 9는 왼쪽 아래 끝에 짧은 꼬리가 있어 e를 가운데 바로 아래에서 본다.
            ('e', frac(0.0, 0.25, 0.55, 0.7) > 0.4),
            ('f', frac(0.0, 0.25, 0.3, 0.45) > 0.4),
            ('g', frac(0.3, 0.7, 0.42, 0.58) > 0.3),
        ] {
            if on {
                segments.push(name);
            }
        }
        let digit = match segments.as_str() {
            "abcdef" => '0',
            "bc" => '1',
            "abdeg" => '2',
            "abcdg" => '3',
            "bcfg" => '4',
            "acdfg" => '5',
            "acdefg" => '6',
            "abc" | "abcf" => '7',
            "abcdefg" => '8',
            "abcdfg" | "abcfg" => '9',
            _ => break,
        };
        out.push(digit);
    }
    out
}

fn runs(flags: &[bool]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, flag) in flags.iter().chain(std::iter::once(&false)).enumerate() {
        match (start, *flag) {
            (None, true) => start = Some(index),
            (Some(from), false) => {
                out.push((from, index));
                start = None;
            }
            _ => {}
        }
    }
    out
}

fn longest_run(flags: &[bool]) -> (usize, usize) {
    runs(flags)
        .into_iter()
        .max_by_key(|(from, to)| to - from)
        .unwrap_or((0, 0))
}

#[cfg(test)]
mod tests {
    use super::decode;

    /// `#`이 켜진 픽셀인 그림을 숫자로 읽는다.
    fn read(art: &[&str]) -> String {
        // 실제 글자 크기에 가깝게 3배로 늘린다.
        let width = art[0].len() * 3;
        let luma: Vec<u8> = art
            .iter()
            .flat_map(|row| std::iter::repeat_n(*row, 3))
            .flat_map(|row| {
                row.bytes()
                    .flat_map(|b| std::iter::repeat_n(if b == b'#' { 230 } else { 40 }, 3))
            })
            .collect();
        decode(&luma, width, art.len() * 3)
    }

    #[test]
    fn reads_segment_digits_and_stops_at_letters() {
        let art = [
            "...............................",
            ".######...##...######..#.......",
            "......#...##...#....#..#.......",
            "......#...##...#....#..#.......",
            "......#...##...#....#..#.......",
            ".######...##...######..#.......",
            ".#........##...#....#..#.......",
            ".#........##...#....#..#.......",
            ".#........##...#....#..#.......",
            ".######...##...######..#####...",
            "...............................",
        ];
        assert_eq!(read(&art), "218");
    }
}
