//! OCR 글을 화면 종류와 전투 결과로 바꾼다. OCR이 자주 헷갈리는 글자(I/l/1, O/0)를 흡수한다.

/// 비교용 글: 영숫자와 한글만 남기고 공백·문장부호는 뺀다. 영문은 소문자, 0→o, 1/i→l.
pub fn key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || ('가'..='힣').contains(c))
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

/// 바로 뒤에 `suffix`가 붙은 첫 숫자(예: "200G", "1,250,000G", "3O0000G", "1.5MG").
/// 숫자 사이 쉼표·공백과 OCR 닮은 글자(`O/o→0`, `I/l/|→1`), 약어 단위(`K/M/B/만/억`)를 흡수한다.
pub fn amount_before(text: &str, suffix: char) -> Option<u64> {
    let chars: Vec<char> = text.chars().collect();
    let suffix_lower = suffix.to_ascii_lowercase();
    (1..chars.len())
        .filter(|&index| chars[index].to_ascii_lowercase() == suffix_lower)
        .find_map(|index| parse_scaled_before(&chars, index))
}

/// `chars[..end]` 끝부분의 숫자(소수·약어 단위 `K/M/B/만/억` 포함)를 정수로 읽는다.
fn parse_scaled_before(chars: &[char], end: usize) -> Option<u64> {
    let mut i = end;
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    // 선택적 단위 접미사(K, M, B, 만, 억)
    let (scale, num_end) = match chars[i - 1] {
        'K' | 'k' => (1_000.0_f64, i - 1),
        'M' | 'm' => (1_000_000.0_f64, i - 1),
        'B' | 'b' => (1_000_000_000.0_f64, i - 1),
        '만' => (10_000.0_f64, i - 1),
        '억' => (100_000_000.0_f64, i - 1),
        _ => (1.0_f64, i),
    };
    if num_end == 0 {
        return None;
    }
    let to_digit = |c: char| match c {
        '0'..='9' => Some(c),
        'O' | 'o' => Some('0'),
        'I' | 'l' | '|' => Some('1'),
        _ => None,
    };
    // 끝 글자가 숫자(또는 닮은 글자)가 아니면 패스.
    to_digit(chars[num_end - 1])?;
    let mut start = num_end;
    let mut saw_real_digit = false;
    let mut dot_count = 0usize;
    while start > 0 {
        let c = chars[start - 1];
        if c.is_ascii_digit() {
            saw_real_digit = true;
            start -= 1;
        } else if matches!(c, 'O' | 'o' | 'I' | 'l' | '|' | ',') {
            start -= 1;
        } else if c == '.' && scale > 1.0 && dot_count == 0 {
            dot_count += 1;
            start -= 1;
        } else {
            break;
        }
    }
    let slice = &chars[start..num_end];
    // 단독 `O`/`o`/`I`/`l`만으로 된 단어가 잘못 잡히지 않게, 단위 없이 2글자 이상이거나 실제 숫자가 하나 이상 있어야 한다.
    if !saw_real_digit && slice.len() > 1 {
        return None;
    }
    if !saw_real_digit && slice.len() == 1 && !matches!(slice[0], 'O' | 'o') {
        return None;
    }
    let cleaned: String = slice
        .iter()
        .filter_map(|&c| {
            if c == ',' {
                None
            } else if c == '.' {
                Some('.')
            } else {
                to_digit(c)
            }
        })
        .collect();
    if scale == 1.0 {
        cleaned.parse::<u64>().ok()
    } else {
        let val = cleaned.parse::<f64>().ok()?;
        let scaled = (val * scale).round();
        if scaled.is_finite() && scaled >= 0.0 && scaled <= u64::MAX as f64 {
            Some(scaled as u64)
        } else {
            None
        }
    }
}

/// `8450G`, `4,796,721G`, `3.5MG`. 도트 글꼴의 `G`를 OCR이 `6`으로(`Money 84506`), `0G`를 `OG`/`06`으로 읽는 경우를 흡수한다.
pub fn money_amount(text: &str) -> Option<u64> {
    amount_before(text, 'G').or_else(|| {
        let trimmed = text.trim();
        if matches!(trimmed, "OG" | "oG" | "06" | "O6") {
            return Some(0);
        }
        let digits = trimmed.strip_suffix('6')?;
        let digits: String = digits
            .chars()
            .rev()
            .take_while(|c| {
                c.is_ascii_digit() || *c == ',' || matches!(c, 'O' | 'o' | 'I' | 'l' | '|')
            })
            .filter_map(|c| match c {
                '0'..='9' => Some(c),
                'O' | 'o' => Some('0'),
                'I' | 'l' | '|' => Some('1'),
                _ => None,
            })
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        digits.parse().ok()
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
    CharacterSelect,
    Equipment,
    ItemList,
    ItemDialog,
    /// 산 직후 `[이름]을 장비하시겠습니까? 예 / 아니요` 확인창.
    ItemConfirm,
    /// 잠긴 액세서리 칸을 누르면 뜨는 `…G로 슬롯의 락을 해제합니다 / 현재 소지금은 …G / 예 / 아니요` 확인창.
    SlotConfirm,
    /// 진행 중인 판이 있을 때 게임 스타트를 누르면 나오는 `다시 하기 / 계속 하기`.
    RunChoice,
    /// 지도 위에 뜨는 알림창(베이스 레벨 상승, 해금 알림 등 `예` 단추 하나짜리 창).
    Notice,
    /// 상단 `보너스` 버튼을 눌렀을 때 뜨는 지도 보너스·골드 보너스 창.
    Bonus,
    /// 캐릭터 선택 뒤(베이스 레벨 해금 후) 뜨는 `난이도 선택(일반 / 하드 모드)` 화면.
    DifficultySelect,
    Unknown,
}

impl Screen {
    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "타이틀",
            Self::Map => "지도",
            Self::Encounter => "적 출현(화면을 누르면 전투 시작)",
            Self::Battle => "전투 중",
            Self::Paused => "전투 일시정지",
            Self::Result => "전투 결과",
            Self::GameOver => "게임 오버",
            Self::Menu => "메인 메뉴",
            Self::Stats => "스테이터스",
            Self::CharacterSelect => "캐릭터 선택",
            Self::Equipment => "장비",
            Self::ItemList => "아이템 목록(상점)",
            Self::ItemDialog => "아이템 대화창(구입·장비)",
            Self::ItemConfirm => "장비할지 묻는 확인창",
            Self::SlotConfirm => "슬롯 잠금 해제 확인창",
            Self::RunChoice => "다시 하기 / 계속 하기",
            Self::Notice => "알림창",
            Self::Bonus => "보너스 창",
            Self::DifficultySelect => "난이도 선택",
            Self::Unknown => "알 수 없음",
        }
    }
}

pub const VALID_SCREEN_IDS: &[&str] = &[
    "Title",
    "Map",
    "Encounter",
    "Battle",
    "Paused",
    "Result",
    "GameOver",
    "Menu",
    "Stats",
    "CharacterSelect",
    "Equipment",
    "ItemList",
    "ItemDialog",
    "ItemConfirm",
    "SlotConfirm",
    "RunChoice",
    "Notice",
    "Bonus",
    "DifficultySelect",
    "Unknown",
];

pub fn screen_from_id(id: &str) -> Option<Screen> {
    Some(match id {
        "Title" => Screen::Title,
        "Map" => Screen::Map,
        "Encounter" => Screen::Encounter,
        "Battle" => Screen::Battle,
        "Paused" => Screen::Paused,
        "Result" => Screen::Result,
        "GameOver" => Screen::GameOver,
        "Menu" => Screen::Menu,
        "Stats" => Screen::Stats,
        "CharacterSelect" => Screen::CharacterSelect,
        "Equipment" => Screen::Equipment,
        "ItemList" => Screen::ItemList,
        "ItemDialog" => Screen::ItemDialog,
        "ItemConfirm" => Screen::ItemConfirm,
        "SlotConfirm" => Screen::SlotConfirm,
        "RunChoice" => Screen::RunChoice,
        "Notice" => Screen::Notice,
        "Bonus" => Screen::Bonus,
        "DifficultySelect" => Screen::DifficultySelect,
        "Unknown" => Screen::Unknown,
        _ => return None,
    })
}

/// OCR 줄들로 화면 종류를 정한다(게임 언어: 한국어). 외부 규칙 오버라이드를 함께 반영한다.
pub fn screen(lines: &[String]) -> Screen {
    let rules = crate::rules::current();
    screen_with_rules(lines, &rules)
}

/// 지정한 규칙 설정을 적용해 화면 종류를 정한다.
/// `priority >= 0` 규칙은 내장 휴리스틱보다 먼저, `priority < 0` 규칙은 내장 판별이 `Unknown`일 때 평가한다.
pub fn screen_with_rules(lines: &[String], rules: &crate::rules::RulesConfig) -> Screen {
    let keys: Vec<String> = lines.iter().map(|line| key(line)).collect();
    if !rules.screen_rules.is_empty() {
        let mut high: Vec<&crate::rules::ScreenRule> = rules
            .screen_rules
            .iter()
            .filter(|r| r.priority >= 0)
            .collect();
        high.sort_by_key(|r| std::cmp::Reverse(r.priority));
        for rule in high {
            if rule.matches(&keys)
                && let Some(screen) = rule.parsed_screen()
            {
                return screen;
            }
        }
    }
    let builtin = builtin_screen(lines, &keys);
    if builtin != Screen::Unknown {
        return builtin;
    }
    if !rules.screen_rules.is_empty() {
        let mut low: Vec<&crate::rules::ScreenRule> = rules
            .screen_rules
            .iter()
            .filter(|r| r.priority < 0)
            .collect();
        low.sort_by_key(|r| std::cmp::Reverse(r.priority));
        for rule in low {
            if rule.matches(&keys)
                && let Some(screen) = rule.parsed_screen()
            {
                return screen;
            }
        }
    }
    Screen::Unknown
}

fn builtin_screen(lines: &[String], keys: &[String]) -> Screen {
    let any = |needle: &str| keys.iter().any(|k| k.contains(needle));
    // 상단 `보너스` 창은 지도 위에 뜨므로 지도보다 먼저 판별한다.
    if any("현재위치한지도전체에보너스") || any("금화를랜덤으로획득할수있습니다")
    {
        return Screen::Bonus;
    }
    // 캐릭터 선택 뒤 난이도 선택(일반 / 하드 모드) 화면.
    if any("난이도선택") || (any("하드모드") && any("일반")) {
        return Screen::DifficultySelect;
    }
    // 장비·상점 창은 게임오버 화면 위에도 뜨므로 먼저 본다. 대화창은 목록 위에 뜬다.
    // 가진 물건의 대화창에도 `장비하시겠습니까` 줄이 있다. 확인창에만 `아니요` 단추가 있다.
    // OCR이 끝 글자를 자주 자른다(`…을 장비하시겠습니`).
    if any("장비하시겠습니") && any("아니요") {
        Screen::ItemConfirm
    } else if any("현재소지금은") && any("아니요") {
        // 장비 화면 위에 뜨므로 장비 화면보다 먼저 본다.
        Screen::SlotConfirm
    } else if any("장비후의")
        || any("소지하고")
        || any("돈이부족")
        || any("품절")
        || any("장비중입니다")
        || any("장비하고있")
        // 대화창에만 있는 두 단추. 목록 행에는 없다.
        || (keys.iter().any(|k| k == "buy") && keys.iter().any(|k| k == "equlp"))
    {
        Screen::ItemDialog
    } else if any("아이템을선택하면")
        || lines
            .iter()
            .filter(|line| {
                list_number(line).is_some() || matches!(line.trim(), "No" | "NO" | "N0" | "N。")
            })
            .count()
            >= 3
    {
        Screen::ItemList
    } else if any("슬롯의락을해제") || any("구입하는것이나장비") {
        Screen::Equipment
    } else if any("캐릭터선택") || any("캐릭터를선택") {
        Screen::CharacterSelect
    } else if any("계속하기") && any("다시하기") {
        Screen::RunChoice
    } else if any("gameover") || any("최고레벨을경신") || any("총획득금액") {
        Screen::GameOver
    } else if any("적이나타났다") || any("터치하고전투시작") {
        Screen::Encounter
    } else if any("전투로돌아가기") || any("hp돌아가기") || any("전투다시시작") {
        Screen::Paused
    } else if any("획득하였습니다")
        && !any("exp")
        && !any("battlepolnt")
        && !any("전투에서")
        && (any("적정lv") || any("현재지도"))
    {
        // 상단 보너스 골드 수령 직후 지도 위에 뜨는 `…G를 획득하였습니다.` 팝업.
        Screen::Notice
    } else if is_result(keys) {
        Screen::Result
    } else if any("레벨업하면획득")
        || any("강화할스테이터스")
        || keys.iter().filter(|k| *k == "half").count() >= 3
    {
        Screen::Stats
    } else if any("메인메뉴") {
        Screen::Menu
    } else if any("게임스타트") {
        Screen::Title
    } else if any("damage") {
        Screen::Battle
    } else if any("베이스능력")
        || any("배율보너스가가산")
        || any("최종보스를")
        || (keys.iter().any(|k| k == "예") && (any("현재지도") || any("적정lv")))
    {
        // 보스 첫 격파(베이스 레벨 상승) 등 지도 위 `예` 알림창. 지도 정보칸이 함께 보여 Map보다 먼저 본다.
        Screen::Notice
    } else if any("현재지도") || any("적정lv") || any("게이지가높을") || any("encountergauge")
    {
        Screen::Map
    } else {
        Screen::Unknown
    }
}

/// 결과 화면(글이 아직 나오는 중일 수 있다).
fn is_result(keys: &[String]) -> bool {
    result_done_keys(keys)
        || keys.iter().any(|k| {
            k.contains("전투에서우승")
                || k.contains("전투에서졌")
                || k.contains("획득하였습니다")
                || k.contains("레벨업되")
        })
}

/// 결과 글이 끝까지 나왔는지. 마지막 줄(BP)이 보이면 끝난 것이다.
pub fn result_done(lines: &[String]) -> bool {
    let keys: Vec<String> = lines.iter().map(|line| key(line)).collect();
    result_done_keys(&keys)
}

fn result_done_keys(keys: &[String]) -> bool {
    keys.iter().any(|k| {
        k.contains("로됩니다") || k.contains("맵으로돌아갑니다") || k.contains("최종포인트를")
    })
}

/// 상점 목록의 한 행.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRow {
    /// 목록 번호(`12No`).
    pub number: u64,
    /// OCR이 읽은 이름. 첫 글자가 빠지는 일이 많다. 아직 모르는 물건은 `None`.
    pub name: Option<String>,
    /// 목록의 가격. 자릿수를 잘못 읽을 수 있어 정확한 값은 대화창에서 본다.
    pub cost: Option<u64>,
    /// 가진 개수 글(`x1(1)`: 1개, 괄호는 장착 수).
    pub owned: Option<String>,
}

/// 목록 행 높이(1080×2400 기준, 게임 화면이 꽉 찰 때). 위에 광고 띠가 있으면 게임 화면이
/// 줄어 행이 더 촘촘하다(약 152). 그래서 읽은 행 번호들로 실제 높이를 다시 잰다.
pub const LIST_ROW: f32 = 169.0;

/// 목록 한 화면의 행 배치: 번호 n인 행의 번호 글 y = n×`row` − `offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListGeometry {
    pub row: f32,
    pub offset: f32,
}

impl ListGeometry {
    /// 번호 n인 행의 번호 글 y.
    pub fn number_y(self, number: u64) -> f32 {
        number as f32 * self.row - self.offset
    }

    /// 1080×2400 기준 길이를 이 화면 배율로 바꾼다.
    pub fn scaled(self, length: f32) -> f32 {
        length * self.row / LIST_ROW
    }

    /// 번호 글 y가 보이는 범위 안인지.
    pub fn visible(self, number: u64) -> bool {
        (LIST_TOP..=LIST_BOTTOM).contains(&self.number_y(number))
    }

    /// 읽은 (번호, y)들로 행 높이와 offset을 잰다. 잘못 읽은 번호를 피하려고 중앙값을 쓴다.
    fn measure(anchors: &[(u64, f32)]) -> Self {
        let mut slopes: Vec<f32> = anchors
            .iter()
            .enumerate()
            .flat_map(|(i, (n1, y1))| {
                anchors[i + 1..]
                    .iter()
                    .filter(move |(n2, _)| n1 != n2)
                    .map(move |(n2, y2)| (y2 - y1) / (*n2 as f32 - *n1 as f32))
            })
            .filter(|slope| (100.0..=220.0).contains(slope))
            .collect();
        slopes.sort_by(f32::total_cmp);
        let row = slopes.get(slopes.len() / 2).copied().unwrap_or(LIST_ROW);
        let mut offsets: Vec<f32> = anchors.iter().map(|(n, y)| *n as f32 * row - y).collect();
        offsets.sort_by(f32::total_cmp);
        Self {
            row,
            offset: offsets[offsets.len() / 2],
        }
    }
}
/// 행 번호 글의 y로 쓸 수 있는 범위. 이 밖의 행은 잘려 있다.
pub const LIST_TOP: f32 = 380.0;
pub const LIST_BOTTOM: f32 = 1880.0;

/// 목록 번호 글(`12No`, `1 6N0`)의 번호.
/// 일반 문장(`적정 LV:300 , Bonus: ...`, `A1counter Gauge`)을 번호로 오인하지 않게 앞뒤 글자를 확인한다.
fn list_number(text: &str) -> Option<u64> {
    let (head, tail) = text.split_once(['N', 'n'])?;
    if !head
        .chars()
        .all(|c| c.is_ascii_digit() || c.is_whitespace())
    {
        return None;
    }
    let tail = tail.trim_start();
    if let Some(first) = tail.chars().next()
        && first.is_ascii_alphabetic()
        && !matches!(first, 'o' | 'O')
    {
        return None;
    }
    let digits: String = head.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() || digits.len() > 3 {
        return None;
    }
    digits.parse().ok()
}

/// 목록 화면의 OCR 줄(글, x, y — 1080×2400 기준)을 행으로 묶는다.
/// 번호 글을 기준으로 행 위치를 맞추고, 이름·가격·개수 줄은 위치로 그 행에 붙인다.
pub fn list_rows(lines: &[(String, f32, f32)]) -> (Vec<ListRow>, Option<ListGeometry>) {
    let anchors: Vec<(u64, f32)> = lines
        .iter()
        .filter(|(_, x, y)| *x < 170.0 && *y >= LIST_TOP - 100.0)
        .filter_map(|(text, _, y)| Some((list_number(text)?, *y)))
        .collect();
    if anchors.is_empty() {
        return (Vec::new(), None);
    }
    let geometry = ListGeometry::measure(&anchors);
    let row_of = |y: f32| -> Option<u64> {
        let row = ((y + geometry.offset) / geometry.row).round();
        (row >= 1.0 && geometry.visible(row as u64)).then_some(row as u64)
    };
    let (name_gap, cost_gap, owned_gap) = (
        geometry.scaled(39.0),
        geometry.scaled(40.0),
        geometry.scaled(32.0),
    );
    let mut rows: std::collections::BTreeMap<u64, ListRow> = std::collections::BTreeMap::new();
    fn row(rows: &mut std::collections::BTreeMap<u64, ListRow>, number: u64) -> &mut ListRow {
        rows.entry(number).or_insert_with(|| ListRow {
            number,
            name: None,
            cost: None,
            owned: None,
        })
    }
    for (_, y) in &anchors {
        if let Some(number) = row_of(*y) {
            row(&mut rows, number);
        }
    }
    for (text, x, y) in lines {
        let k = key(text);
        if k.is_empty() {
            continue;
        }
        if (170.0..300.0).contains(x) && !k.chars().all(|c| c.is_ascii_digit()) {
            // 이름은 번호 글보다 약 40 위에 있다. 모르는 물건의 `?` 그림은 숫자로 읽힌다.
            if let Some(number) = row_of(y + name_gap) {
                row(&mut rows, number)
                    .name
                    .get_or_insert_with(|| text.trim().to_owned());
            }
        } else if *x > 550.0 && (k.contains("cos") || k.contains("가격")) {
            if let Some(number) = row_of(y + cost_gap) {
                row(&mut rows, number).cost =
                    amount_before(text, 'G').or_else(|| numbers(text).last().copied());
            }
        } else if *x > 750.0
            && text.trim_start().starts_with(['x', 'X', '×'])
            && let Some(number) = row_of(y - owned_gap)
        {
            row(&mut rows, number).owned = Some(text.trim().replace(['O', 'o'], "0"));
        }
    }
    (rows.into_values().collect(), Some(geometry))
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
        if k.contains("획득") && k.contains("와") && n.len() >= 2 {
            // `400G와6402EXP를 획득 하였습니다!`
            out.gold = amount_before(line, 'G').or(Some(n[n.len() - 2]));
            out.exp = amount_before(line, 'E').or(Some(n[n.len() - 1]));
        } else if k.contains("레벨업되") {
            // `11 Level Up! 레벨업되어140LV이 되었습니다.` 새 레벨은 자주 잘못 읽혀 지도 숫자로 다시 본다.
            out.levels_gained = n.first().copied().filter(|_| n.len() >= 2);
            out.level = n.last().copied().filter(|_| n.len() >= 2);
        } else if k.contains("스테이터스포인트를획득") {
            out.stat_points = n.first().copied();
        } else if k.contains("로됩니다") {
            // `BATTLE POINT24로 됩니다.` 진 경우 `전투에서 졌기때문에 BATTLE POINT21로 됩니다.`
            out.battle_points = n.last().copied().or(out.battle_points);
            if k.contains("졌") {
                out.lost = true;
            }
        } else if k.contains("전투에서졌") {
            out.lost = true;
        } else if k.contains("최종포인트를") {
            out.game_over = true;
        } else if k.contains("입수") || k.contains("획득") || k.contains("증가") {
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
        // 실제 OCR. 새 레벨 140이 `레벨업되에40LV`로 읽혔다.
        let text = lines(
            "400G와6402EⅹP를 획득 하였습니다!
11 Level Up! 레벨업되에40LV이 되었습니다.
44의스테이터스 포인트를 획득하였습니다.
BATTLE POINT24로 됩니다.
화면 터치로 맵으로 돌아갑니다.",
        );
        assert_eq!(screen(&text), Screen::Result);
        assert!(result_done(&text));
        let o = outcome(&text);
        assert_eq!(
            (
                o.lost,
                o.gold,
                o.exp,
                o.levels_gained,
                o.stat_points,
                o.battle_points
            ),
            (false, Some(400), Some(6402), Some(11), Some(44), Some(24))
        );
    }

    #[test]
    fn parses_a_lost_battle() {
        let text = lines(
            "전투에서 졌습니다
전투에서 졌기때문에 BATTLE POINT21로 됩니다.
화면 터치로 맵으로 돌아갑니다.",
        );
        let o = outcome(&text);
        assert!(o.lost);
        assert_eq!(o.battle_points, Some(21));
    }

    #[test]
    fn tells_screens_apart() {
        // 모두 한국어 화면의 실제 OCR 줄.
        let map = lines(
            "현재 지도 점보
적정 LV : 72
EncounterGauge
게이지가 높을 수록 적과 만날 가능성이 높습니다
BAITLE POINT",
        );
        assert_eq!(screen(&map), Screen::Map);
        let battle = lines(
            "공격하는 891 Damage!
현재 지도 점보
적정 LV : 72",
        );
        assert_eq!(screen(&battle), Screen::Battle);
        let paused = lines(
            "HP돌아가기
전투로 돌아가기
공격하는 891 Damage!
현재 지도 점보",
        );
        assert_eq!(screen(&paused), Screen::Paused);
        let menu = lines(
            "메인 메뉴
스테이터스
장비
현재 지도 점보",
        );
        assert_eq!(screen(&menu), Screen::Menu);
        let stats = lines(
            "HP
Half
Half
Half
AII
스테이터스 포인트는 레벨업하면 획득할 수 있습니다",
        );
        assert_eq!(screen(&stats), Screen::Stats);
        let dialog = lines(
            "lron Sword
가격 6000G
돈이 부족합니다
장비 후의 ATK:1480
3N0
6N0
8N0",
        );
        assert_eq!(screen(&dialog), Screen::ItemDialog);
        let list = lines(
            "Money
3N0
6N0
8N0
OWie Knife",
        );
        assert_eq!(screen(&list), Screen::ItemList);
        // 게임 오버 상점에서 실제로 읽힌 글.
        let confirm =
            lines("Money 83926\nSteel Sword\n[lron Sword]을 장비하시겠습니까\n아니요\nNO\nNO");
        assert_eq!(screen(&confirm), Screen::ItemConfirm);
        // 목록 위의 장비 확인창. `까`가 잘려 읽혔다(실제로 읽힌 글).
        let cut = lines(
            "2506\n50N。 77 되\n가격 170000G\n43N。 0,\n[Encounter lncrease Ring]을 장비하시겠습니\n45N\n46N\n아니요\n47N\n48N。\nEncounter Reduction Ring\n49N0",
        );
        assert_eq!(screen(&cut), Screen::ItemConfirm);
        let sold_out = lines(
            "Leather Armor\n[lron Armor]은 품절입니다\nBuy\n[lron Armor]은 장비 중입니다\nEquip\nNO",
        );
        assert_eq!(screen(&sold_out), Screen::ItemDialog);
        // 가진 물건의 대화창. `장비하시겠습니까` 줄이 있어도 확인창이 아니다.
        let owned = lines(
            "[lron Armor]은 품절입니다\n[lron Armor]을 장비하시겠습니까\n장비 후의 DEF:1606\nEquip\n닫는다",
        );
        assert_eq!(screen(&owned), Screen::ItemDialog);
        // 장착 중인 액세서리의 대화창. 뒤의 목록 번호가 같이 읽혀도 대화창이다(실제로 읽힌 글).
        let equipped = lines(
            "Money 96506
HP Gem
HP Gem
가격 2000G
3N
Buy
가격 2000G
00G
00G
[HP Gem]은 선택 중의 슬롯에 장비하고 있습니다
4N
Equip
5N
닫는다
No
ATK Gem
ATK가 200 증가
ATK Gem+1
9N0
10N。 (되
가격 3000G",
        );
        assert_eq!(screen(&equipped), Screen::ItemDialog);
        let accessories =
            lines("Money 14350G\nP가 400 증가\n가격 2000G\nNo\nNo\n10N。\n9N0 4)\nxO");
        assert_eq!(screen(&accessories), Screen::ItemList);
        let equipment = lines(
            "구입하는 것이나 장비 액세서리 슬롯의 락을 해제합니다
HP Gem
현재 지도 점보",
        );
        assert_eq!(screen(&equipment), Screen::Equipment);
        // 장비 화면 위의 슬롯 잠금 해제 확인창(실제로 읽힌 글).
        let slot = lines(
            "구입하는 것이나 장비, 액세서리 슬롯의 락을 해제합니다
—무기
lron Sword
Bronze Armor
250000G로 슬롯의 락을 해제합니다
ㅣ액k• 현재 소지금은 7650G
아니요
돌아가기",
        );
        assert_eq!(screen(&slot), Screen::SlotConfirm);
        let title = lines(
            "게임 스타트
게임 정보
랭 킹",
        );
        assert_eq!(screen(&title), Screen::Title);
        let choice = lines(
            "다시 하기
계속 하기
돌아가기",
        );
        assert_eq!(screen(&choice), Screen::RunChoice);
        let select = lines(
            "캐릭터 선택
캐릭터를 선택하십시오.",
        );
        assert_eq!(screen(&select), Screen::CharacterSelect);
    }

    #[test]
    fn groups_shop_rows() {
        // 스크롤한 무기 목록의 실제 OCR(1080×2400 좌표). 11번 행 번호는 `No`로만 읽혔다.
        let ocr = [
            ("ranc?sca", 220, 390),
            ("10N。", 45, 429),
            ("Cost 144000G", 647, 385),
            ("xO", 801, 458),
            ("No", 133, 632),
            ("cimitar", 220, 550),
            ("Cost 228000G", 647, 555),
            ("12N0", 45, 766),
            ("42", 223, 778),
            ("la?ve", 228, 887),
            ("13N。 \\", 45, 935),
            ("1 6N0", 45, 1442),
            ("xO", 801, 1474),
        ];
        let lines: Vec<(String, f32, f32)> = ocr
            .iter()
            .map(|(t, x, y)| ((*t).to_owned(), *x as f32, *y as f32))
            .collect();
        let (rows, _) = list_rows(&lines);
        let numbers: Vec<u64> = rows.iter().map(|r| r.number).collect();
        assert_eq!(numbers, vec![10, 11, 12, 13, 16]);
        assert_eq!(rows[0].name.as_deref(), Some("ranc?sca"));
        assert_eq!(rows[0].cost, Some(144_000));
        assert_eq!(rows[0].owned.as_deref(), Some("x0"));
        assert_eq!(rows[1].name.as_deref(), Some("cimitar"));
        assert_eq!(rows[1].cost, Some(228_000));
        assert_eq!(rows[2].name, None);
        assert_eq!(rows[3].name.as_deref(), Some("la?ve"));
    }

    /// 위에 광고 띠가 있어 게임 화면이 줄면 행이 약 152마다 온다(실제 화면에서 잰 값).
    #[test]
    fn measures_a_shrunk_list() {
        let placed = |text: &str, x: f32, y: f32| (text.to_owned(), x, y);
        let lines = vec![
            placed("15No", 50.0, 486.0),
            placed("16No", 50.0, 638.0),
            placed("19No", 50.0, 1094.0),
            placed("2No", 50.0, 1246.0), // `20No`를 잘못 읽었다.
            placed("22No", 50.0, 1550.0),
            placed("24No", 50.0, 1854.0),
            placed("AGI Gem", 200.0, 1094.0 - 35.0),
        ];
        let (rows, geometry) = list_rows(&lines);
        let geometry = geometry.unwrap();
        assert!((geometry.row - 152.0).abs() < 1.0, "{geometry:?}");
        assert!((geometry.number_y(20) - 1246.0).abs() < 2.0);
        assert!((geometry.number_y(31) - 2918.0).abs() < 5.0);
        assert!(!geometry.visible(31));
        let agi = rows.iter().find(|row| row.number == 19).unwrap();
        assert_eq!(agi.name.as_deref(), Some("AGI Gem"));
    }

    #[test]
    fn does_not_mistake_map_bonus_for_item_list() {
        // 판 26 실제 OCR: `Bonus`, `Enemy`, `A1counter`의 `n` 앞 숫자 때문에 목록으로 오인됐었다.
        let map = lines(
            "적지 LV: 300
1화L!유스辱: Enemy十IP xO.5(3).
현재 지도 정보
적정 LV:300 , Bonus: EnemyHPxO.5(3)
A1counter Gauge
게이지가 높을 수록 적과 만날 가능성이 높습니다
BAITLE POINT
Level
Money
331LV
EXP
12450G",
        );
        assert_eq!(screen(&map), Screen::Map);
    }

    #[test]
    fn recognizes_base_level_up_notice_over_map() {
        // 판 30 보스 0 첫 격파 직후 실제 화면.
        let notice = lines(
            "베이스 능력가 1레벨이 되었습니다!
베이스 능력와 캐릭터 능력의 합계가 높을 수록
스테이터스 수치에 배율 보너스가 가산됩니다
예
현재 지도 정보
적정 LV : 710 , Bonus : Money x7(2)
Encounter Gauge",
        );
        assert_eq!(screen(&notice), Screen::Notice);
    }

    #[test]
    fn recognizes_base_level_character_select_and_difficulty_rule() {
        // 판 30 보스 0 격파 후 베이스 능력 1LV 해금 상태의 실제 캐릭터 선택 OCR.
        let char_select = lines(
            "캐릭터 선택
캐릭터를 선택하십시오.
베이스 능력: ILV
베이스 능력와 캐릭터 능력의 합계가 높을
수록 스테이터스 수치에 배율 보너스가 가산됩니다
ATK
캐릭터 능력:OLV
돌아가기",
        );
        assert_eq!(screen(&char_select), Screen::CharacterSelect);

        // 베이스 능력 해금 후 새로 등장한 난이도 선택 화면의 실제 OCR + 외부 규칙 매칭.
        let diff_select = lines(
            "난이도 선택
일반
하諸偘방bt급 돌파!
- 전투 회수가 30부터 10으로 변경!
돌아가기",
        );
        let cfg = crate::rules::parse_and_validate(
            r#"{
                "schema_version": 1,
                "new_run_actions": [{
                    "id": "difficulty_select_normal",
                    "match_screen": "Unknown",
                    "any_keywords": ["난이도선택", "하드모드"],
                    "steps": [{
                        "button_keywords": ["일반"],
                        "exact": true,
                        "center_x": true,
                        "point": [540, 780],
                        "wait_ms": 2500
                    }]
                }]
            }"#,
        )
        .unwrap();
        let keys: Vec<String> = diff_select.iter().map(|l| key(l)).collect();
        assert_eq!(
            screen_with_rules(&diff_select, &cfg),
            Screen::DifficultySelect
        );
        assert!(cfg.new_run_actions[0].matches(Screen::Unknown, &keys));
    }

    #[test]
    fn recognizes_bonus_screen_over_map() {
        let bonus = lines(
            "현재 위치한 지도 전체에 보너스를 추가합니다.
남은 사용 횟수 5회
이 게임에 사용할 수 있는 횟수 1회
사용
금화를 랜덤으로 획득할 수 있습니다.
남은 사용 횟수 1회
사용
닫는다
현재 지도 정보
적정 LV : 1 , Bonus : + Combo & Crit(5)",
        );
        assert_eq!(screen(&bonus), Screen::Bonus);

        // 보너스 골드 수령 직후 지도 위 보상 팝업은 전투 결과가 아니라 Notice로 분류된다.
        let gold_popup = lines(
            "4630G를 획득하였습니다.
예
현재 지도 정보
적정 LV: 300 , Bonus: Moneyx4(3)",
        );
        assert_eq!(screen(&gold_popup), Screen::Notice);
    }

    #[test]
    fn reads_big_numbers_and_late_game_amounts() {
        assert_eq!(money_amount("Money 4796721G"), Some(4_796_721));
        assert_eq!(money_amount("Money 3O00000G"), Some(3_000_000));
        assert_eq!(money_amount("12,500,000 G"), Some(12_500_000));
        assert_eq!(money_amount("1.5MG"), Some(1_500_000));
        assert_eq!(money_amount("3.5만G"), Some(35_000));
        assert_eq!(amount_before("368480792EXP", 'E'), Some(368_480_792));
        assert_eq!(amount_before("5.88억E", 'E'), Some(588_000_000));
        assert_eq!(numbers("적정 LV : 450000"), vec![450_000]);
        assert_eq!(
            numbers("HP 588,000,000 ATK 5,510,000"),
            vec![588_000_000, 5_510_000]
        );
    }

    #[test]
    fn reads_money_even_when_g_looks_like_6() {
        assert_eq!(money_amount("Money 8450G"), Some(8450));
        assert_eq!(money_amount("8450G"), Some(8450));
        assert_eq!(money_amount("Money 84506"), Some(8450));
        assert_eq!(money_amount("Money 96506"), Some(9650));
        assert_eq!(money_amount("OG"), Some(0));
        assert_eq!(money_amount("06"), Some(0));
        assert_eq!(money_amount("Money"), None);
    }
}
