//! OCR 글을 화면 종류와 전투 결과로 바꾼다. OCR이 자주 헷갈리는 글자(I/l/1, O/0)를 흡수한다.

/// 비교용 글: 소문자, 영숫자만, 0→o, 1/i→l.
pub fn key(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| match c.to_ascii_lowercase() {
            '0' => 'o',
            '1' | 'i' | '|' => 'l',
            other => other,
        })
        .collect()
}

/// 줄 안의 숫자들. 숫자 옆의 O/o는 0, I/l/|는 1로 본다. 숫자 사이 쉼표는 무시한다.
pub fn numbers(text: &str) -> Vec<u64> {
    let chars: Vec<char> = text.chars().collect();
    let digit = |index: usize| -> Option<char> {
        match chars.get(index)? {
            c if c.is_ascii_digit() => Some(*c),
            _ => None,
        }
    };
    let lookalike = |c: char| match c {
        'O' | 'o' => Some('0'),
        'I' | 'l' | '|' => Some('1'),
        _ => None,
    };
    let mut out = Vec::new();
    let mut current = String::new();
    for index in 0..chars.len() {
        let c = chars[index];
        let next_is_digit = index + 1 < chars.len() && digit(index + 1).is_some();
        // 닮은 글자는 숫자에 붙어 있거나(예: "2O0") 홀로 있을 때(예: "LV:I")만 숫자로 본다.
        // "LeveI", "tO" 같은 단어 끝 글자는 글자로 둔다.
        let prev_alpha = index > 0 && chars[index - 1].is_ascii_alphabetic();
        let next_alpha = chars.get(index + 1).is_some_and(char::is_ascii_alphabetic);
        let as_digit = if c.is_ascii_digit() {
            Some(c)
        } else if !current.is_empty() || next_is_digit || (!prev_alpha && !next_alpha) {
            lookalike(c)
        } else {
            None
        };
        match as_digit {
            Some(d) => current.push(d),
            None if c == ',' && !current.is_empty() && next_is_digit => {}
            None => {
                if let Ok(value) = current.parse() {
                    out.push(value);
                }
                current.clear();
            }
        }
    }
    if let Ok(value) = current.parse() {
        out.push(value);
    }
    out
}

/// 바로 뒤에 `suffix`가 붙은 첫 숫자(예: "200G"의 200). 숫자 사이 쉼표는 무시한다.
pub fn amount_before(text: &str, suffix: char) -> Option<u64> {
    let chars: Vec<char> = text.chars().collect();
    (1..chars.len())
        .filter(|&index| chars[index] == suffix && chars[index - 1].is_ascii_digit())
        .find_map(|index| {
            let mut start = index;
            while start > 0 && (chars[start - 1].is_ascii_digit() || chars[start - 1] == ',') {
                start -= 1;
            }
            chars[start..index]
                .iter()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .ok()
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Title,
    Map,
    Encounter,
    Battle,
    Paused,
    Result,
    GameOver,
    Menu,
    Stats,
    Unknown,
}

impl Screen {
    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Map => "map",
            Self::Encounter => "encounter (touch to begin the battle)",
            Self::Battle => "battle in progress",
            Self::Paused => "battle paused",
            Self::Result => "battle result",
            Self::GameOver => "game over",
            Self::Menu => "main menu",
            Self::Stats => "stats",
            Self::Unknown => "unknown",
        }
    }
}

/// OCR 줄들로 화면 종류를 정한다. 지도 아래 정보칸은 전투 중에도 보이므로 순서가 중요하다.
pub fn screen(lines: &[String]) -> Screen {
    let keys: Vec<String> = lines.iter().map(|line| key(line)).collect();
    let any = |needle: &str| keys.iter().any(|k| k.contains(needle));
    if any("gameover") {
        Screen::GameOver
    } else if any("tobeglnthebattle") || any("anenemyappears") {
        Screen::Encounter
    } else if any("reopenbattle") || any("hprecovery") {
        Screen::Paused
    } else if is_result(&keys) {
        Screen::Result
    } else if any("statpolntscanbegalned") || keys.iter().filter(|k| *k == "half").count() >= 3 {
        Screen::Stats
    } else if any("malnmenu") || any("malnmanu") {
        Screen::Menu
    } else if any("startgame") {
        Screen::Title
    } else if any("damage") {
        Screen::Battle
    } else if any("maplnformatlon") || any("encountergauge") || any("thehlgherthegauge") {
        Screen::Map
    } else {
        Screen::Unknown
    }
}

/// 결과 화면(글이 아직 나오는 중일 수 있다).
fn is_result(keys: &[String]) -> bool {
    result_done_keys(keys)
        || keys.iter().any(|k| {
            k.contains("youwonthebattle")
                || k.contains("youlostthebattle")
                || k == "galnedmoney"
                || k == "galnedexp"
        })
}

/// 결과 글이 끝까지 나왔는지. 마지막 줄(BP)이 보이면 끝난 것이다.
pub fn result_done(lines: &[String]) -> bool {
    let keys: Vec<String> = lines.iter().map(|line| key(line)).collect();
    result_done_keys(&keys)
}

fn result_done_keys(keys: &[String]) -> bool {
    keys.iter().any(|k| {
        k.starts_with("battlepolnts")
            || k.contains("polntsarenow")
            || k.contains("thescreentoret")
            || k.contains("opentheganeresults")
            || k.contains("openthegameresults")
    })
}

/// 전투 결과 글에서 읽은 값.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub lost: bool,
    pub gold: Option<u64>,
    pub exp: Option<u64>,
    pub level: Option<u64>,
    pub levels_gained: Option<u64>,
    pub stat_points: Option<u64>,
    pub battle_points: Option<u64>,
    /// BP가 0이 되어 다음 터치가 게임 결과로 간다.
    pub game_over: bool,
    /// 숫자 줄 말고 남은 글(아이템 획득 등).
    pub notes: Vec<String>,
}

pub fn outcome(lines: &[String]) -> Outcome {
    let mut out = Outcome::default();
    for line in lines {
        let k = key(line);
        let n = numbers(line);
        if k.contains("galned") && k.contains("and") && n.len() >= 2 {
            out.gold = amount_before(line, 'G').or(Some(n[n.len() - 2]));
            out.exp = amount_before(line, 'E').or(Some(n[n.len() - 1]));
        } else if k.contains("leveledupto") {
            out.level = n.last().copied();
            out.levels_gained = n.first().copied().filter(|_| n.len() >= 2);
        } else if k.contains("galned") && k.contains("statpo") {
            out.stat_points = n.first().copied();
        } else if k.starts_with("battlepolnts") || k.contains("polntsarenow") {
            out.battle_points = n.last().copied().or(out.battle_points);
        } else if k.contains("becauseyoulost") || k.contains("youlostthebattle") {
            out.lost = true;
        } else if k.contains("openthegameresults") || k.contains("opentheganeresults") {
            out.game_over = true;
        } else if k.contains("obtalned") || k.contains("acqulred") || k.contains("lncrease") {
            out.notes.push(line.trim().to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn reads_numbers_through_ocr_confusions() {
        assert_eq!(numbers("Gained 200G and 250EⅹP!"), vec![200, 250]);
        assert_eq!(numbers("8 LeveI Up! Leveled up tO 31LV."), vec![8, 31]);
        assert_eq!(numbers("AREA LV:I , Bonus:+Comb0&Crit(I)"), vec![1, 0, 1]);
        assert_eq!(numbers("Gained 1,234,567G"), vec![1_234_567]);
        assert_eq!(numbers("4006 +06"), vec![4006, 6]);
        assert_eq!(amount_before("Gained I 200G and 1,250EⅹP!", 'G'), Some(200));
        assert_eq!(
            amount_before("Gained I 200G and 1,250EⅹP!", 'E'),
            Some(1250)
        );
        assert_eq!(amount_before("Money 400G", 'G'), Some(400));
    }

    #[test]
    fn parses_a_won_battle() {
        let text = lines(
            "ResuIt\nGained 200G and 250EⅹP!\n8 LeveI Up! Leveled up tO 31LV.\nGained 32 Stat Points\nBattle Points: 19\nTouch the screen to reCUrnt0 the 015卜:;\nCurrent map information\nBATTLE POINT",
        );
        assert_eq!(screen(&text), Screen::Result);
        let o = outcome(&text);
        assert_eq!(
            (
                o.lost,
                o.gold,
                o.exp,
                o.level,
                o.levels_gained,
                o.stat_points,
                o.battle_points
            ),
            (
                false,
                Some(200),
                Some(250),
                Some(31),
                Some(8),
                Some(32),
                Some(19)
            )
        );
    }

    #[test]
    fn parses_a_lost_battle() {
        let text = lines(
            "Because you lost the battle,\nyour Battle Points are now 21.\nTouch the screen to return to the map.",
        );
        let o = outcome(&text);
        assert!(o.lost);
        assert_eq!(o.battle_points, Some(21));
    }

    #[test]
    fn tells_screens_apart() {
        let map = lines(
            "Current map information\nAREA LV:I , Bonus:+Comb0&Crit(I)\nEncounterGauge\nBATTLE POINT",
        );
        assert_eq!(screen(&map), Screen::Map);
        // 빛줄기가 덮어 "Current"와 게이지 제목이 안 읽히는 지역.
        let streaked =
            lines("AREAIV: 25\nmap information\nAREA LⅥ72\nThe higher the gauge, the more likely");
        assert_eq!(screen(&streaked), Screen::Map);
        let battle = lines("Enemy's attack 0 Damage\nAttack 123 Damage!\nCurrent map information");
        assert_eq!(screen(&battle), Screen::Battle);
        let paused = lines("HP recovery\nReopen battle\nCurrent map information");
        assert_eq!(screen(&paused), Screen::Paused);
        let menu = lines("Main Manu\nStats\nEquipment\nCurrent map information");
        assert_eq!(screen(&menu), Screen::Menu);
        let stats =
            lines("HP\nHalf\nHalf\nHalf\nAII\nStat Points can be gained when you level up.");
        assert_eq!(screen(&stats), Screen::Stats);
    }
}
