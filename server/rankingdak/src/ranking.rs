//! 닭가슴살 일간 랭킹 상위 상품 읽기.
//!
//! 카드는 트리에 `순위 번호 → 상품명 → 할인율 % → 판매가 원 → 정가 원 → 별점(리뷰 수)` 순서로 잡힌다.
//! 화면 아래로 잘린 요소는 트리에서 빠지므로, 상위 카드를 다 읽을 때까지 스크롤한다.

use std::collections::BTreeMap;

use device_android::{AndroidDevice, UiElement, UiSnapshot};

use crate::{
    flow,
    parse,
    screen::{Screen, StepError, label},
};

pub const MAX_COUNT: u32 = 5;
/// 잘려서 일부만 보이는 요소는 읽지 않는다.
const MIN_HEIGHT: u32 = 20;
const MAX_SCROLLS: usize = 6;

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub rank: u32,
    pub name: String,
    pub discount: Option<u32>,
    pub price: u32,
    pub original_price: Option<u32>,
    /// (별점, 리뷰 수)
    pub rating: Option<(String, u32)>,
}

pub struct Ranking {
    /// 화면의 기준 시각(예: "2026.11.17 03시").
    pub as_of: Option<String>,
    pub cards: Vec<Card>,
}

pub async fn top(device: &AndroidDevice, count: u32) -> Result<Ranking, StepError> {
    let screen = Screen { device };
    flow::open_ranking(&screen)
        .await
        .map_err(|e| format!("opening the ranking: {e}"))?;
    let mut found: BTreeMap<u32, Card> = BTreeMap::new();
    let mut as_of = None;
    for scroll in 0..=MAX_SCROLLS {
        if scroll > 0 {
            screen.scroll_down(600).await?;
        }
        let snapshot = screen.snapshot().await?;
        as_of = as_of.or_else(|| timestamp(&snapshot));
        for card in cards(&snapshot) {
            if card.rank <= count {
                found.entry(card.rank).or_insert(card);
            }
        }
        if (1..=count).all(|rank| found.contains_key(&rank)) {
            break;
        }
    }
    if found.is_empty() {
        return Err("reading the ranking: no ranked products were found".into());
    }
    Ok(Ranking {
        as_of,
        cards: found.into_values().collect(),
    })
}

/// "기준" 바로 앞의 시각 글자.
fn timestamp(snapshot: &UiSnapshot) -> Option<String> {
    let labels = labels(snapshot);
    labels
        .windows(2)
        .find(|pair| pair[1] == "기준")
        .map(|pair| pair[0].to_owned())
}

fn labels(snapshot: &UiSnapshot) -> Vec<&str> {
    snapshot
        .elements
        .iter()
        .filter(|e| e.bounds.bottom >= e.bounds.top + MIN_HEIGHT)
        .map(|e| label(e).trim())
        .filter(|text| !text.is_empty())
        .collect()
}

/// 화면에서 끝까지(별점까지) 읽힌 카드들.
pub fn cards(snapshot: &UiSnapshot) -> Vec<Card> {
    let elements: Vec<&UiElement> = snapshot
        .elements
        .iter()
        .filter(|e| e.bounds.bottom >= e.bounds.top + MIN_HEIGHT && !label(e).trim().is_empty())
        .collect();
    let starts: Vec<usize> = (0..elements.len())
        .filter(|&i| is_rank(&elements, i))
        .collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(n, &start)| {
            let end = starts.get(n + 1).copied().unwrap_or(elements.len());
            let texts: Vec<&str> = elements[start..end]
                .iter()
                .map(|e| label(e).trim())
                .collect();
            card(&texts)
        })
        .collect()
}

/// 순위 번호: 카드 왼쪽 위의 좁은 숫자이고, 바로 뒤가 상품명이다(할인율 숫자 뒤에는 "%"가 온다).
fn is_rank(elements: &[&UiElement], index: usize) -> bool {
    let element = elements[index];
    let text = label(element).trim();
    let narrow = element.bounds.right.saturating_sub(element.bounds.left) <= 60;
    let column = element.bounds.left < 120 || (540..640).contains(&element.bounds.left);
    let followed_by_name = elements
        .get(index + 1)
        .map(|next| label(next).trim())
        .is_some_and(|next| next.chars().count() > 3 && parse::won(next).is_none());
    narrow
        && column
        && !text.is_empty()
        && text.chars().all(|c| c.is_ascii_digit())
        && followed_by_name
}

/// 한 카드의 글자들(순위 번호부터). 판매가와 별점이 없으면 아직 덜 보인 카드다.
fn card(texts: &[&str]) -> Option<Card> {
    let rank = texts.first()?.parse().ok()?;
    let name = texts.get(1)?.trim().to_owned();
    let mut discount = None;
    let mut prices = Vec::new();
    let mut rating = None;
    for (i, text) in texts.iter().enumerate().skip(2) {
        let next = texts.get(i + 1).copied().unwrap_or("");
        if next == "%" {
            discount = text.parse().ok();
        } else if next == "원" {
            if let Some(price) = parse::won(text) {
                prices.push(price);
            }
        } else if rating.is_none() {
            rating = parse_rating(text);
        }
    }
    let price = *prices.first()?;
    let rating = Some(rating?);
    Some(Card {
        rank,
        name,
        discount,
        price,
        original_price: prices.get(1).copied().filter(|original| *original > price),
        rating,
    })
}

/// "4.8(15,025)" → ("4.8", 15025)
fn parse_rating(text: &str) -> Option<(String, u32)> {
    let (score, rest) = text.trim().split_once('(')?;
    let count = parse::won(rest.trim().strip_suffix(')')?)?;
    let valid = !score.is_empty() && score.chars().all(|c| c.is_ascii_digit() || c == '.');
    valid.then(|| (score.to_owned(), count))
}

#[cfg(test)]
mod tests {
    use device_android::{Bounds, UiElement, UiSnapshot};

    use super::*;

    fn element(text: &str, [left, top, right, bottom]: [u32; 4]) -> UiElement {
        UiElement {
            id: 0,
            depth: 0,
            class: "View".into(),
            text: text.into(),
            description: String::new(),
            resource_id: String::new(),
            bounds: Bounds {
                left,
                top,
                right,
                bottom,
            },
            clickable: false,
            long_clickable: false,
            scrollable: false,
            checkable: false,
            checked: false,
            editable: false,
            focused: false,
            selected: false,
            enabled: true,
        }
    }

    fn snapshot(elements: Vec<UiElement>) -> UiSnapshot {
        UiSnapshot {
            elements,
            ..UiSnapshot::default()
        }
    }

    #[test]
    fn reads_complete_cards_and_skips_cut_off_ones() {
        let snapshot = snapshot(vec![
            element("1", [1013, 146, 1063, 199]),
            element("랭킹", [49, 277, 220, 388]),
            element("2026.11.17 03시", [682, 695, 918, 734]),
            element("기준", [924, 695, 987, 734]),
            element(" 추천", [36, 800, 525, 878]),
            element("[잇메이트] 크리스피 닭가슴살 6종", [36, 873, 525, 1364]),
            element("1", [57, 808, 81, 852]),
            element("[랭커] 스팀 닭가슴살 6종 ", [36, 873, 525, 1364]),
            element("[랭커] 스팀 닭가슴살 6종", [36, 1380, 525, 1435]),
            element("11", [36, 1440, 86, 1490]),
            element("%", [84, 1445, 110, 1490]),
            element("15,000", [118, 1440, 244, 1490]),
            element("원", [241, 1445, 275, 1490]),
            element("16,740", [283, 1448, 372, 1485]),
            element("원", [370, 1448, 399, 1485]),
            element("4.8(15,025)\n", [36, 1498, 525, 1537]),
            element("자세히 보기", [36, 873, 525, 1558]),
            element("3", [57, 1700, 81, 1742]),
            element("[맛있닭] 닭가슴살 스테이크 4종", [36, 1766, 525, 2254]),
            element("[맛있닭] 닭가슴살 스테이크 4종", [36, 2272, 525, 2327]),
            element("27", [36, 2330, 86, 2337]),
        ]);
        assert_eq!(timestamp(&snapshot).as_deref(), Some("2026.11.17 03시"));
        assert_eq!(
            cards(&snapshot),
            vec![Card {
                rank: 1,
                name: "[랭커] 스팀 닭가슴살 6종".into(),
                discount: Some(11),
                price: 15_000,
                original_price: Some(16_740),
                rating: Some(("4.8".into(), 15_025)),
            }]
        );
    }
}
