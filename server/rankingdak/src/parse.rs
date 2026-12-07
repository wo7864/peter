//! 화면 글자 해석. 디바이스 없이 테스트할 수 있는 순수 함수만 둔다.

/// 비교용 정규화: 공백을 없애고 소문자로 바꾼다.
pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// `needle`이 `text`에 들어 있는지(공백·대소문자 무시).
pub fn contains(text: &str, needle: &str) -> bool {
    let needle = normalize(needle);
    !needle.is_empty() && normalize(text).contains(&needle)
}

/// "23,880원", "23,880" 같은 금액. 숫자와 쉼표, 끝의 "원"만 있어야 한다.
pub fn won(text: &str) -> Option<u32> {
    let digits = text.trim().trim_end_matches('원').trim();
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit() || c == ',') {
        return None;
    }
    digits.replace(',', "").parse().ok()
}

/// 옵션 목록에서 가격 안내 줄("23,880원 (1팩당 1,990원)")은 고를 수 있는 항목이 아니다.
pub fn is_price_line(text: &str) -> bool {
    text.split_whitespace()
        .next()
        .is_some_and(|first| won(first).is_some())
}

/// 고를 항목. `preferences`(사용자 지정, 앞에서부터)에 맞는 첫 항목, 없으면 "혼합"이 든 항목, 없으면 첫 항목.
/// 품절 항목은 고르지 않는다. 사용자가 지정했는데 맞는 항목이 없으면 `Err`로 목록을 돌려준다.
pub fn choose<'a>(choices: &[&'a str], preferences: &[String]) -> Result<&'a str, String> {
    let available: Vec<&str> = choices
        .iter()
        .copied()
        .filter(|choice| !choice.contains("품절"))
        .collect();
    if available.is_empty() {
        return Err(format!("every option is sold out: {}", choices.join(" | ")));
    }
    for preference in preferences {
        if let Some(choice) = available.iter().find(|choice| contains(choice, preference)) {
            return Ok(choice);
        }
    }
    // 이 단계의 항목 중 사용자 지정과 겹치는 게 하나도 없으면, 이 단계는 지정하지 않은 것으로 본다.
    if let Some(choice) = available.iter().find(|choice| choice.contains("혼합")) {
        return Ok(choice);
    }
    Ok(available[0])
}

/// 결제 결과 화면인지. 결제 완료 문구가 보이면 `Some(true)`.
pub fn is_order_complete(texts: &[&str]) -> bool {
    const DONE: [&str; 4] = ["주문완료", "주문이 완료", "결제완료", "결제가 완료"];
    texts
        .iter()
        .any(|text| DONE.iter().any(|done| contains(text, done)))
}

/// 랭킹페이 결제창("랭킹페이 카드결제", 비밀번호입력, 결제진행 버튼)이 떠 있는지.
/// 주문서에도 "공동현관 비밀번호" 같은 글자가 있으므로, 결제창에만 있는 표시로 판단한다.
pub fn is_payment_window(texts: &[&str]) -> bool {
    const WINDOW: [&str; 3] = ["결제진행", "카드결제", "비밀번호입력"];
    texts
        .iter()
        .any(|text| WINDOW.iter().any(|mark| contains(text, mark)))
}

/// 결제 인증 화면 신호. 주문서가 사라진 뒤에만 쓴다(주문서에도 "비밀번호" 글자가 있다).
/// 에이전트는 비밀번호나 인증을 입력하지 않는다.
pub fn needs_user_authentication(texts: &[&str]) -> bool {
    const AUTH: [&str; 7] = [
        "비밀번호",
        "인증번호",
        "본인인증",
        "ARS",
        "지문",
        "생체인증",
        "카드번호",
    ];
    texts
        .iter()
        .any(|text| AUTH.iter().any(|auth| contains(text, auth)))
}

/// "주문번호 2026111612345" 또는 이어지는 줄의 긴 숫자.
pub fn order_number(texts: &[&str]) -> Option<String> {
    let index = texts.iter().position(|text| contains(text, "주문번호"))?;
    texts[index..].iter().take(4).find_map(|text| {
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .find(|token| token.chars().filter(char::is_ascii_digit).count() >= 8)
            .map(str::to_owned)
    })
}

/// 흰색에 가까우면 체크되지 않은 체크박스다.
pub fn is_unchecked_color(rgb: [u8; 3]) -> bool {
    rgb.iter().all(|channel| *channel >= 225)
}

/// 선택된 라디오 버튼의 주황색인지(선택 안 됨은 흰색·회색).
pub fn is_selected_radio_color([r, g, b]: [u8; 3]) -> bool {
    r >= 200 && g <= 170 && b <= 100 && r - b >= 120
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_names_ignoring_spaces_and_case() {
        assert!(contains("[랭커] 스팀 닭가슴살 6종 ", "스팀닭가슴살"));
        assert!(contains("Original", "original"));
        assert!(!contains("anything", " "));
    }

    #[test]
    fn parses_won_amounts() {
        assert_eq!(won("23,880원"), Some(23_880));
        assert_eq!(won(" 24,500 "), Some(24_500));
        assert_eq!(won("-2,380"), None);
        assert_eq!(won("총 "), None);
        assert!(is_price_line("23,880원 (1팩당\u{a0}1,990원)"));
        assert!(!is_price_line("12팩 (4종 각 3팩)  (+3,980)"));
    }

    #[test]
    fn chooses_preference_then_mixed_then_first() {
        let flavors = ["오리지널", "혼합 4종", "고추"];
        assert_eq!(choose(&flavors, &["고추".into()]), Ok("고추"));
        assert_eq!(choose(&flavors, &[]), Ok("혼합 4종"));
        let packs = ["12팩 (4종 각 3팩)", "32팩 (4종 각 8팩)"];
        assert_eq!(choose(&packs, &["고추".into()]), Ok("12팩 (4종 각 3팩)"));
        assert_eq!(choose(&packs, &["32팩".into()]), Ok("32팩 (4종 각 8팩)"));
        assert_eq!(choose(&["오리지널 (품절)", "갈릭"], &[]), Ok("갈릭"));
        assert!(choose(&["오리지널 (품절)"], &[]).is_err());
    }

    #[test]
    fn reads_payment_results() {
        assert!(is_order_complete(&["주문이 완료되었습니다"]));
        assert!(!is_order_complete(&["주문/결제"]));
        assert!(needs_user_authentication(&[
            "결제 비밀번호 6자리를 입력해주세요"
        ]));
        assert!(is_payment_window(&[
            "랭킹페이 카드결제",
            "비밀번호입력",
            "결제진행"
        ]));
        assert!(!is_payment_window(&[
            "주문/결제",
            "공동현관 비밀번호 1234",
            "랭킹페이 / 24,500원",
            "24,500원 결제하기"
        ]));
        assert_eq!(
            order_number(&["주문번호", "2026111600012345"]).as_deref(),
            Some("2026111600012345")
        );
        assert_eq!(
            order_number(&["주문번호 : OD2026111600012345"]).as_deref(),
            Some("OD2026111600012345")
        );
        assert!(is_unchecked_color([255, 255, 255]));
        assert!(!is_unchecked_color([255, 149, 88]));
        assert!(is_selected_radio_color([255, 96, 1]));
        assert!(!is_selected_radio_color([245, 245, 245]));
        assert!(!is_selected_radio_color([255, 255, 255]));
    }
}
