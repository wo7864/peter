//! 랭킹닭컴 구매 흐름: 앱 새로 시작 → 닭가슴살 랭킹 → 상품 → 옵션 → 바로구매 → 약관 동의 → 결제.
//!
//! 결제 버튼은 한 번만 누른다. 약관 미동의 알림이 뜨면 결제가 시작되지 않은 것이므로 동의 후 한 번만 다시 누른다.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use device_android::{AndroidDevice, Bounds, UiElement, UiSnapshot};
use domain::device::Point;
use tokio::time::Instant;

use crate::{
    parse,
    screen::{Screen, StepError, fully_visible, label, label_contains, label_is, texts},
};

pub const PACKAGE: &str = "com.yooic.b8ps.ia9d8";
/// 기본 배송비. 주문서 금액이 옵션 금액 + 배송비를 넘으면 멈춘다.
pub const SHIPPING_FEE: u32 = 3_000;
const CATEGORY: &str = "닭가슴살";
/// 화면 아래 고정 영역(결제·구매 바) 위쪽 경계.
const BOTTOM_BAR_TOP: u32 = 2150;
const PAY_RESULT_TIMEOUT: Duration = Duration::from_secs(90);

pub struct Order {
    pub product: String,
    pub preferences: Vec<String>,
    pub quantity: u32,
    pub max_total: Option<u32>,
    /// `false`면 주문서에서 약관 동의까지 하고 결제 버튼은 누르지 않는다.
    pub pay: bool,
}

#[derive(Debug)]
pub struct Receipt {
    pub product: String,
    pub options: Vec<String>,
    pub quantity: u32,
    pub option_total: u32,
    pub final_total: u32,
    pub outcome: Outcome,
}

#[derive(Debug)]
pub enum Outcome {
    /// 결제 버튼을 누르지 않고 주문서에서 멈췄다(`pay: false`).
    ReadyToPay,
    Completed {
        order_number: Option<String>,
    },
    /// 결제창이 비밀번호 입력에서 기다린다. 비밀번호는 사용자가 직접 넣는다(정상 종료).
    AwaitingPassword,
    /// 외부 앱으로 넘어가는 등 사용자가 직접 해야 하는 단계.
    NeedsUser(String),
    /// 결제 버튼은 눌렀지만 결과를 확인하지 못했다.
    Unknown(String),
}

pub async fn buy(device: &AndroidDevice, order: &Order) -> Result<Receipt, StepError> {
    let screen = Screen { device };
    open_ranking(&screen)
        .await
        .map_err(|e| format!("opening the ranking: {e}"))?;
    let product = open_product(&screen, &order.product)
        .await
        .map_err(|e| format!("finding the product: {e}"))?;
    open_option_sheet(&screen)
        .await
        .map_err(|e| format!("opening the option sheet: {e}"))?;
    let options = select_options(&screen, &order.preferences)
        .await
        .map_err(|e| format!("selecting options: {e}"))?;
    set_quantity(&screen, order.quantity)
        .await
        .map_err(|e| format!("setting the quantity: {e}"))?;
    let option_total = option_total(&screen)
        .await
        .map_err(|e| format!("reading the option total: {e}"))?;
    if let Some(max) = order.max_total
        && option_total > max
    {
        return Err(format!(
            "the selected options cost {option_total}원, more than max_total {max}원. Nothing was ordered."
        ));
    }

    open_order_sheet(&screen)
        .await
        .map_err(|e| format!("opening the order sheet: {e}"))?;
    let final_total = final_total(&screen)
        .await
        .map_err(|e| format!("reading the final amount: {e}"))?;
    if final_total > option_total + SHIPPING_FEE {
        return Err(format!(
            "the order sheet asks {final_total}원, more than the options ({option_total}원) plus shipping ({SHIPPING_FEE}원). Nothing was paid; ask the user."
        ));
    }
    if let Some(max) = order.max_total
        && final_total > max
    {
        return Err(format!(
            "the order sheet asks {final_total}원, more than max_total {max}원. Nothing was paid; ask the user."
        ));
    }
    select_ranking_pay(&screen)
        .await
        .map_err(|e| format!("selecting 랭킹PAY: {e}"))?;
    agree_to_terms(&screen)
        .await
        .map_err(|e| format!("agreeing to the purchase terms: {e}"))?;

    let outcome = if order.pay {
        pay(&screen).await?
    } else {
        Outcome::ReadyToPay
    };
    Ok(Receipt {
        product,
        options,
        quantity: order.quantity,
        option_total,
        final_total,
        outcome,
    })
}

/// 앱을 새로 띄워 닭가슴살 일간 랭킹을 연다. 앱 안의 뒤로 가기는 오류 화면이 나기 쉬워서 쓰지 않는다.
pub(crate) async fn open_ranking(screen: &Screen<'_>) -> Result<(), StepError> {
    let device = screen.device;
    device
        .force_stop(PACKAGE)
        .await
        .map_err(|e| e.to_string())?;
    device
        .launch_app(PACKAGE)
        .await
        .map_err(|e| e.to_string())?;
    let (_, tab) = screen
        .wait_for("the 랭킹 tab", Duration::from_secs(30), |e| {
            e.clickable && label_is(e, "랭킹") && e.bounds.top < 450
        })
        .await?;
    screen.tap(&tab).await?;
    screen
        .wait_for("the ranking page", Duration::from_secs(15), |e| {
            label_contains(e, "오늘의 전체 랭킹")
        })
        .await?;

    let category_button = |e: &UiElement| {
        e.clickable && e.bounds.top >= 480 && e.bounds.top <= 700 && e.bounds.left > 480
    };
    let (_, button) = screen
        .wait_for(
            "the category filter",
            Duration::from_secs(10),
            category_button,
        )
        .await?;
    if !label_is(&button, CATEGORY) {
        screen.tap(&button).await?;
        let (_, option) = screen
            .wait_for("the 닭가슴살 category", Duration::from_secs(10), |e| {
                e.clickable && label_is(e, CATEGORY) && e.bounds.top > 650 && e.bounds.top < 1100
            })
            .await?;
        screen.tap(&option).await?;
        screen
            .wait_for("the 닭가슴살 filter", Duration::from_secs(10), |e| {
                category_button(e) && label_is(e, CATEGORY)
            })
            .await?;
    }
    screen.sleep(1500).await;
    Ok(())
}

/// 랭킹에서 상품을 찾아 상세 화면을 연다. 이름이 정확히 같은 항목을 먼저 고른다.
async fn open_product(screen: &Screen<'_>, needle: &str) -> Result<String, StepError> {
    let wanted = parse::normalize(needle);
    for _ in 0..12 {
        let snapshot = screen.snapshot().await?;
        let visible: Vec<&UiElement> = snapshot
            .elements
            .iter()
            .filter(|e| fully_visible(e.bounds, BOTTOM_BAR_TOP) && label_contains(e, needle))
            .collect();
        let target = visible
            .iter()
            .find(|e| parse::normalize(label(e)) == wanted)
            .or_else(|| visible.first());
        if let Some(element) = target {
            let name = label(element).trim().to_owned();
            screen.tap(element).await?;
            return Ok(name);
        }
        screen.scroll_down(900).await?;
    }
    Err(format!("`{needle}` is not in the {CATEGORY} ranking"))
}

/// 하단 "구매하기"를 눌러 옵션 창을 연다.
/// 접혀 있는 옵션 창의 요소도 화면 밖(높이 0)에 트리로 잡히므로, 보이는 요소만 인정한다.
async fn open_option_sheet(screen: &Screen<'_>) -> Result<(), StepError> {
    let is_buy = |e: &UiElement| e.clickable && label_is(e, "구매하기") && on_screen(e.bounds);
    screen
        .wait_for("the 구매하기 button", Duration::from_secs(25), is_buy)
        .await?;
    // 버튼이 보여도 페이지 스크립트가 준비되기 전에는 눌러도 반응하지 않는다.
    screen.sleep(1500).await;
    for _ in 0..3 {
        let snapshot = screen.snapshot().await?;
        // 잘못 눌러 선물하기 창이 열렸으면 닫는다.
        if snapshot.elements.iter().any(|e| {
            e.clickable && label_is(e, "선물하기") && on_screen(e.bounds) && width(e.bounds) > 900
        }) && let Some(close) = snapshot
            .elements
            .iter()
            .find(|e| e.clickable && label_is(e, "닫기") && e.bounds.top < 700)
        {
            screen.tap(close).await?;
            screen.sleep(1000).await;
            continue;
        }
        let Some(buy) = snapshot.elements.iter().find(|e| is_buy(e)) else {
            screen.sleep(1000).await;
            continue;
        };
        screen.tap(buy).await?;
        let opened = screen
            .wait_for("the option sheet", Duration::from_secs(6), |e| {
                e.clickable && label_contains(e, "바로구매") && on_screen(e.bounds)
            })
            .await;
        if opened.is_ok() {
            screen.sleep(800).await;
            return Ok(());
        }
    }
    Err("the option sheet did not open after tapping 구매하기".into())
}

/// 화면 안에 실제로 그려진 요소인지(접힌 창의 요소는 높이가 0이다).
fn on_screen(bounds: Bounds) -> bool {
    bounds.bottom > bounds.top + 10 && bounds.top < 2330
}

fn width(bounds: Bounds) -> u32 {
    bounds.right.saturating_sub(bounds.left)
}

/// 옵션 드롭다운을 위에서부터 차례로 고른다. 선택이 끝나면 수량 조절 줄이 나타난다.
async fn select_options(
    screen: &Screen<'_>,
    preferences: &[String],
) -> Result<Vec<String>, StepError> {
    let mut chosen = Vec::new();
    // 고른 드롭다운(위에서부터의 순서). 고른 뒤에는 머리 글자가 선택한 값으로 바뀐다.
    let mut handled = HashSet::new();
    // 드롭다운마다 누른 횟수. 눌러도 안 열리면 한 번 더 누른다.
    let mut taps: HashMap<usize, u32> = HashMap::new();
    for _ in 0..12 {
        let snapshot = screen.snapshot().await?;
        if is_option_done(&snapshot) {
            return Ok(chosen);
        }
        let headers = option_headers(&snapshot);
        if let Some((index, choices)) = open_dropdown(&snapshot, &headers) {
            let labels: Vec<&str> = choices.iter().map(|e| label(e).trim()).collect();
            let pick = parse::choose(&labels, preferences)?;
            let Some(element) = choices.iter().find(|e| label(e).trim() == pick) else {
                return Err(format!("option `{pick}` disappeared"));
            };
            handled.insert(index);
            screen.tap(element).await?;
            chosen.push(pick.to_owned());
            // 목록이 닫히기 전에 다시 읽으면 같은 단계를 또 고르므로, 닫힐 때까지 기다린다.
            wait_until(screen, |snapshot| {
                is_option_done(snapshot)
                    || open_dropdown(snapshot, &option_headers(snapshot)).is_none()
            })
            .await;
            continue;
        }
        let Some((index, header)) = headers
            .iter()
            .enumerate()
            .find(|(index, _)| !handled.contains(index))
        else {
            break;
        };
        let count = taps.entry(index).or_default();
        *count += 1;
        if *count > 2 {
            break;
        }
        screen.tap(header).await?;
        wait_until(screen, |snapshot| {
            is_option_done(snapshot) || open_dropdown(snapshot, &option_headers(snapshot)).is_some()
        })
        .await;
    }
    let snapshot = screen.snapshot().await?;
    let headers: Vec<&str> = option_headers(&snapshot)
        .iter()
        .map(|h| label(h).trim())
        .collect();
    Err(format!(
        "the option sheet did not reach the quantity row (dropdowns: {})",
        headers.join(" | ")
    ))
}

/// 옵션을 다 골라 수량 조절 줄이 나타났는지.
fn is_option_done(snapshot: &UiSnapshot) -> bool {
    snapshot.elements.iter().any(|e| label_is(e, "수량더하기"))
}

/// 화면이 조건을 만족할 때까지 잠깐씩 다시 읽는다(최대 4초). 끝내 안 되면 그냥 돌아간다.
async fn wait_until(screen: &Screen<'_>, ready: impl Fn(&UiSnapshot) -> bool) {
    for _ in 0..8 {
        screen.sleep(500).await;
        if let Ok(snapshot) = screen.snapshot().await
            && ready(&snapshot)
        {
            return;
        }
    }
}

/// 옵션 창의 줄(드롭다운 머리와 추가 상품 권유 줄). 화면 양 끝(약 23~1055)까지 닿아서,
/// 뒤에 깔린 상세 화면의 줄(36~1042)과 구분된다.
fn option_rows(snapshot: &UiSnapshot) -> Vec<&UiElement> {
    let mut rows: Vec<&UiElement> = snapshot
        .elements
        .iter()
        .filter(|e| {
            let height = e.bounds.bottom.saturating_sub(e.bounds.top);
            e.clickable
                && e.bounds.left <= 30
                && e.bounds.right >= 1048
                && (80..=160).contains(&height)
                && e.bounds.top >= 550
                && e.bounds.bottom < BOTTOM_BAR_TOP
                && !label_is(e, "닫기")
        })
        .collect();
    rows.sort_by_key(|e| e.bounds.top);
    rows
}

/// 옵션 드롭다운 머리. 추가 상품 권유 줄은 뺀다.
fn option_headers(snapshot: &UiSnapshot) -> Vec<&UiElement> {
    option_rows(snapshot)
        .into_iter()
        .filter(|e| !label_contains(e, "함께 구매"))
        .collect()
}

/// 펼쳐진 드롭다운과 그 항목. 항목은 머리 바로 아래부터 다음 줄 전까지에 있고, 가격 안내 줄은 뺀다.
fn open_dropdown<'a>(
    snapshot: &'a UiSnapshot,
    headers: &[&UiElement],
) -> Option<(usize, Vec<&'a UiElement>)> {
    let rows = option_rows(snapshot);
    headers.iter().enumerate().find_map(|(index, header)| {
        let end = rows
            .iter()
            .map(|row| row.bounds.top)
            .filter(|top| *top >= header.bounds.bottom)
            .min()
            .unwrap_or(2050);
        let choices: Vec<&UiElement> = snapshot
            .elements
            .iter()
            .filter(|e| {
                let text = label(e).trim();
                !e.clickable
                    && !text.is_empty()
                    && (40..=80).contains(&e.bounds.left)
                    && e.bounds.top >= header.bounds.bottom
                    && e.bounds.bottom <= end
                    && !parse::is_price_line(text)
            })
            .collect();
        (!choices.is_empty()).then_some((index, choices))
    })
}

async fn set_quantity(screen: &Screen<'_>, quantity: u32) -> Result<(), StepError> {
    if quantity <= 1 {
        return Ok(());
    }
    let snapshot = screen.snapshot().await?;
    let plus = snapshot
        .elements
        .iter()
        .find(|e| label_is(e, "수량더하기"))
        .cloned()
        .ok_or("the quantity + button is missing")?;
    for _ in 1..quantity {
        screen.tap(&plus).await?;
        screen.sleep(400).await;
    }
    screen.sleep(600).await;
    let snapshot = screen.snapshot().await?;
    let shown = snapshot
        .elements
        .iter()
        .find(|e| e.editable && (e.bounds.top as i64 - plus.bounds.top as i64).abs() < 40)
        .map(|e| e.text.trim().to_owned());
    match shown {
        Some(value) if value == quantity.to_string() => Ok(()),
        other => Err(format!(
            "the quantity shows {other:?} instead of {quantity}"
        )),
    }
}

/// 옵션 창 아래 "총 N원".
async fn option_total(screen: &Screen<'_>) -> Result<u32, StepError> {
    let snapshot = screen.snapshot().await?;
    snapshot
        .elements
        .iter()
        .filter(|e| e.bounds.top >= 2000 && e.bounds.left >= 700 && on_screen(e.bounds))
        .find_map(|e| parse::won(label(e)))
        .ok_or_else(|| "the total amount is not visible".into())
}

async fn open_order_sheet(screen: &Screen<'_>) -> Result<(), StepError> {
    let snapshot = screen.snapshot().await?;
    let buy_now = snapshot
        .elements
        .iter()
        .find(|e| e.clickable && label_contains(e, "바로구매") && on_screen(e.bounds))
        .cloned()
        .ok_or("the 바로구매 button is missing")?;
    screen.tap(&buy_now).await?;
    screen
        .wait_for("the order sheet", Duration::from_secs(30), |e| {
            label_is(e, "주문/결제")
        })
        .await?;
    screen
        .wait_for("the pay button", Duration::from_secs(15), is_pay_button)
        .await?;
    Ok(())
}

fn is_pay_button(element: &UiElement) -> bool {
    element.clickable && label(element).trim().ends_with("결제하기")
}

/// 하단 결제 버튼("24,500원 결제하기")의 금액.
async fn final_total(screen: &Screen<'_>) -> Result<u32, StepError> {
    let snapshot = screen.snapshot().await?;
    let button = snapshot
        .elements
        .iter()
        .find(|e| is_pay_button(e))
        .ok_or("the pay button is missing")?;
    let amount = label(button).trim().trim_end_matches("결제하기").trim();
    parse::won(amount).ok_or_else(|| format!("cannot read the amount in `{}`", label(button)))
}

/// 결제방법을 랭킹PAY(등록 카드로 앱 안에서 결제)로 고른다. 다른 수단은 외부 결제 앱으로 넘어간다.
/// "랭킹PAY" 글자는 그림이라 옆의 "1초 간편결제" 배지로 줄을 찾고, 선택 여부는 라디오 버튼 색(주황 = 선택)으로 본다.
async fn select_ranking_pay(screen: &Screen<'_>) -> Result<(), StepError> {
    let radio = ranking_pay_radio(screen).await?;
    let color = screen
        .device
        .sample_color(radio, 3)
        .await
        .map_err(|e| e.to_string())?;
    if parse::is_selected_radio_color(color) {
        return Ok(());
    }
    screen.tap_point(radio).await?;
    screen.sleep(1000).await;
    let color = screen
        .device
        .sample_color(radio, 3)
        .await
        .map_err(|e| e.to_string())?;
    if !parse::is_selected_radio_color(color) {
        return Err("the 랭킹PAY option did not get selected".into());
    }
    Ok(())
}

/// 랭킹PAY 줄이 결제 버튼에 가리지 않게 스크롤한 뒤, 줄 왼쪽 라디오 버튼 위치를 돌려준다.
async fn ranking_pay_radio(screen: &Screen<'_>) -> Result<Point, StepError> {
    for _ in 0..8 {
        let snapshot = screen.snapshot().await?;
        let pay_top = snapshot
            .elements
            .iter()
            .find(|e| is_pay_button(e))
            .map_or(BOTTOM_BAR_TOP, |e| e.bounds.top);
        let badge = snapshot
            .elements
            .iter()
            .find(|e| label_is(e, "1초 간편결제"));
        if let Some(badge) = badge
            && badge.bounds.bottom + 10 < pay_top
            && badge.bounds.top > 300
        {
            let y = badge.bounds.center().y;
            let left = snapshot
                .elements
                .iter()
                .find(|e| {
                    e.class.ends_with("RadioButton")
                        && e.bounds.top <= y
                        && e.bounds.bottom >= y
                        && e.bounds.left < 100
                })
                .map_or(36, |radio| radio.bounds.left);
            // 라디오 동그라미의 왼쪽 테두리(줄 왼쪽 끝에서 약 10px). 선택되면 테두리가 주황이고 가운데는 흰색이다.
            return Ok(Point { x: left + 10, y });
        }
        screen.scroll_down(500).await?;
    }
    Err("the 랭킹PAY option is not visible in 결제방법".into())
}

/// "상기 필수약관을 확인하였으며, 결제에 동의합니다." 체크박스를 켠다.
/// 체크 상태는 UI 트리에 없어서 체크박스 픽셀 색으로 판단한다(흰색 = 꺼짐).
async fn agree_to_terms(screen: &Screen<'_>) -> Result<(), StepError> {
    let checkbox = agreement_checkbox(screen).await?;
    let color = screen
        .device
        .sample_color(checkbox, 10)
        .await
        .map_err(|e| e.to_string())?;
    if !parse::is_unchecked_color(color) {
        return Ok(());
    }
    screen.tap_point(checkbox).await?;
    screen.sleep(1200).await;
    // 체크하면 결제 요약 팝업이 뜨기도 한다. 팝업이 보이면 체크된 것이다.
    let snapshot = screen.snapshot().await?;
    if snapshot
        .elements
        .iter()
        .any(|e| e.clickable && label_contains(e, "배송지 변경"))
    {
        return Ok(());
    }
    let color = screen
        .device
        .sample_color(checkbox, 10)
        .await
        .map_err(|e| e.to_string())?;
    if parse::is_unchecked_color(color) {
        return Err("the agreement checkbox did not turn on".into());
    }
    Ok(())
}

/// 동의 문구가 결제 버튼에 가리지 않게 스크롤한 뒤, 문구 왼쪽 체크박스 위치를 돌려준다.
async fn agreement_checkbox(screen: &Screen<'_>) -> Result<Point, StepError> {
    for _ in 0..8 {
        let snapshot = screen.snapshot().await?;
        let pay_top = snapshot
            .elements
            .iter()
            .find(|e| is_pay_button(e))
            .map_or(BOTTOM_BAR_TOP, |e| e.bounds.top);
        let agreement = snapshot
            .elements
            .iter()
            .find(|e| label_contains(e, "필수약관을 확인"));
        if let Some(text) = agreement
            && text.bounds.bottom + 10 < pay_top
            && text.bounds.top > 300
        {
            let center = text.bounds.center();
            return Ok(Point {
                x: text.bounds.left.saturating_sub(44),
                y: center.y,
            });
        }
        screen.scroll_down(700).await?;
    }
    Err("the agreement checkbox is not visible".into())
}

/// 결제 버튼을 한 번 누르고 결과를 기다린다.
async fn pay(screen: &Screen<'_>) -> Result<Outcome, StepError> {
    tap_pay_button(screen).await?;
    let started = Instant::now();
    let mut retried = false;
    while started.elapsed() < PAY_RESULT_TIMEOUT {
        screen.sleep(1000).await;
        if let Ok(app) = screen.device.current_app().await
            && !app.starts_with(PACKAGE)
        {
            return Ok(Outcome::NeedsUser(format!(
                "payment moved to another app ({app}); the user must finish it on the device"
            )));
        }
        let Ok(snapshot) = screen.snapshot().await else {
            continue;
        };
        let texts = texts(&snapshot);
        if parse::is_order_complete(&texts) {
            return Ok(Outcome::Completed {
                order_number: parse::order_number(&texts),
            });
        }
        if parse::needs_user_authentication(&texts) {
            return Ok(Outcome::AwaitingPassword);
        }
        if texts
            .iter()
            .any(|text| parse::contains(text, "동의해주세요"))
        {
            // 약관 미동의 알림: 결제가 시작되지 않았으므로 동의하고 한 번만 다시 누른다.
            if retried {
                return Err("paying: the site still asks to agree to the terms".into());
            }
            retried = true;
            if let Some(ok) = snapshot
                .elements
                .iter()
                .find(|e| e.clickable && label_is(e, "확인"))
            {
                screen.tap(ok).await?;
                screen.sleep(800).await;
            }
            agree_to_terms(screen)
                .await
                .map_err(|e| format!("agreeing to the purchase terms: {e}"))?;
            tap_pay_button(screen).await?;
        }
    }
    Ok(Outcome::Unknown(format!(
        "pressed the pay button once but saw no result within {}s",
        PAY_RESULT_TIMEOUT.as_secs()
    )))
}

async fn tap_pay_button(screen: &Screen<'_>) -> Result<(), StepError> {
    let snapshot = screen.snapshot().await?;
    let button = snapshot
        .elements
        .iter()
        .find(|e| is_pay_button(e))
        .cloned()
        .ok_or("paying: the pay button is missing")?;
    screen.tap(&button).await
}

#[cfg(test)]
mod tests {
    use device_android::{Bounds, UiElement, UiSnapshot};

    use super::*;

    fn element(text: &str, clickable: bool, [left, top, right, bottom]: [u32; 4]) -> UiElement {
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
            clickable,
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

    /// 맛을 고른 뒤 수량(팩 구성) 드롭다운을 연 옵션 창. 뒤에는 상세 화면 요소가 깔려 있다.
    fn sheet() -> UiSnapshot {
        UiSnapshot {
            package: None,
            screen: Some((1080, 2400)),
            elements: vec![
                element("적립혜택 99P 적립", true, [36, 1860, 1042, 1947]),
                element("%", false, [78, 1642, 110, 1690]),
                element("혼합 4종", true, [23, 577, 1055, 695]),
                element("수량", true, [26, 708, 1052, 829]),
                element("12팩 (4종 각 3팩)   (+3,980)", false, [52, 850, 490, 918]),
                element("23,880원 (1팩당 1,990원)", false, [52, 913, 425, 968]),
                element(
                    "32팩 (4종 각 8팩)   (+40,580)",
                    false,
                    [52, 1020, 511, 1086],
                ),
                element("60,480원 (1팩당 1,890원)", false, [52, 1083, 425, 1138]),
                element("함께 구매하면 더 좋은 제품", true, [23, 1348, 1055, 1469]),
                element("함께 구매하면 더 좋은 제품", false, [65, 1385, 635, 1430]),
            ],
        }
    }

    #[test]
    fn finds_only_the_open_dropdown_choices() {
        let snapshot = sheet();
        let headers = option_headers(&snapshot);
        let names: Vec<&str> = headers.iter().map(|h| label(h)).collect();
        assert_eq!(
            names,
            ["혼합 4종", "수량"],
            "background rows are not dropdowns"
        );

        let (index, choices) = open_dropdown(&snapshot, &headers).unwrap();
        assert_eq!(index, 1);
        let choices: Vec<&str> = choices.iter().map(|c| label(c)).collect();
        assert_eq!(
            choices,
            [
                "12팩 (4종 각 3팩)   (+3,980)",
                "32팩 (4종 각 8팩)   (+40,580)"
            ]
        );
    }

    #[test]
    fn closed_dropdowns_have_no_choices() {
        let mut snapshot = sheet();
        snapshot.elements.retain(|e| !label(e).contains('팩'));
        let headers = option_headers(&snapshot);
        assert!(open_dropdown(&snapshot, &headers).is_none());
    }
}
