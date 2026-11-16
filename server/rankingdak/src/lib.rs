//! `rankingdak` 툴셋: 랭킹닭컴 앱의 닭가슴살 구매를 한 번의 도구 호출로 처리한다.
//!
//! 화면 탐색을 모델에 맡기지 않고 정해진 순서로 진행해서, 약관 동의 같은 단계를 빠뜨리지 않게 한다.

mod flow;
mod parse;
mod screen;

use std::sync::Arc;

use async_trait::async_trait;
use device_android::AndroidCatalog;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolKind, ToolOutput, Toolset},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::flow::{Order, Outcome, Receipt};

const MAX_QUANTITY: u32 = 10;

const INSTRUCTIONS: &str = "\
- Use `rankingdak_buy` to buy a chicken breast product on 랭킹닭컴 instead of tapping through checkout yourself. It restarts the app, finds the product in the 닭가슴살 ranking, picks options, agrees to the required purchase terms, and pays once.
- Call it only after the user explicitly asked to buy a specific product; that request is the approval to pay.
- Pass the product name exactly as shown in the ranking. Pass flavors or pack sizes the user asked for in `options`.
- If it reports that the user must authenticate or that the result is unknown, do not call it again; tell the user what to check on the device.";

pub fn toolset(catalog: Arc<AndroidCatalog>) -> Toolset {
    Toolset::new(
        "rankingdak",
        "랭킹닭컴",
        "Shopping automation for the 랭킹닭컴 app on Android.",
    )
    .instructions(INSTRUCTIONS)
    .with(BuyTool { catalog })
}

struct BuyTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct Input {
    device: Option<String>,
    product: String,
    #[serde(default)]
    options: Vec<String>,
    quantity: Option<u32>,
    max_total: Option<u32>,
    #[serde(default)]
    dry_run: bool,
}

#[async_trait]
impl Tool for BuyTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "rankingdak_buy".into(),
            description: "Buy a product from the 랭킹닭컴 닭가슴살 ranking: options → 바로구매 → agree to terms → pay once. Returns the amount and the order result.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Device serial. Omit when only one device is connected." },
                    "product": { "type": "string", "description": "Product name as shown in the ranking, e.g. \"[랭커] 스팀 닭가슴살 6종\"." },
                    "options": {
                        "type": "array", "items": { "type": "string" },
                        "description": "Preferred option texts (flavor, pack size). Unspecified steps pick a 혼합 option, otherwise the first one."
                    },
                    "quantity": { "type": "integer", "minimum": 1, "maximum": MAX_QUANTITY, "description": "Default 1." },
                    "max_total": { "type": "integer", "minimum": 1, "description": "Stop without paying if the amount exceeds this (원)." },
                    "dry_run": { "type": "boolean", "description": "Stop on the order sheet after agreeing to the terms, without paying. Default false." }
                },
                "required": ["product"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value) -> ToolOutput {
        let input: Input = match serde_json::from_value(input) {
            Ok(input) => input,
            Err(error) => return ToolOutput::error(format!("Invalid input: {error}")),
        };
        let quantity = input.quantity.unwrap_or(1);
        if !(1..=MAX_QUANTITY).contains(&quantity) || input.product.trim().is_empty() {
            return ToolOutput::error(format!(
                "`product` must not be empty and `quantity` must be 1..={MAX_QUANTITY}."
            ));
        }
        let device = match self.catalog.resolve(input.device.as_deref()).await {
            Ok(device) => device,
            Err(error) => return ToolOutput::error(error.to_string()),
        };
        let order = Order {
            product: input.product,
            preferences: input.options,
            quantity,
            max_total: input.max_total,
            pay: !input.dry_run,
        };
        match flow::buy(&device, &order).await {
            Ok(receipt) => report(&receipt),
            Err(error) => ToolOutput::error(format!("Stopped while {error}")),
        }
    }
}

fn report(receipt: &Receipt) -> ToolOutput {
    let options = if receipt.options.is_empty() {
        "none".to_owned()
    } else {
        receipt.options.join(" / ")
    };
    let summary = format!(
        "Product: {}\nOptions: {options}\nQuantity: {}\nOption total: {}원\nAmount to pay: {}원",
        receipt.product, receipt.quantity, receipt.option_total, receipt.final_total
    );
    match &receipt.outcome {
        Outcome::ReadyToPay => ToolOutput::text(format!(
            "{summary}\nDry run: agreed to the terms and stopped on the order sheet without paying."
        )),
        Outcome::Completed { order_number } => ToolOutput::text(format!(
            "{summary}\nPaid. Order number: {}",
            order_number.as_deref().unwrap_or("not shown")
        )),
        Outcome::NeedsUser(reason) => ToolOutput::error(format!(
            "{summary}\nThe pay button was pressed, but {reason}. Do not retry; ask the user."
        )),
        Outcome::Unknown(reason) => ToolOutput::error(format!(
            "{summary}\n{reason}. Do not press pay again; ask the user to check the order on the device."
        )),
    }
}
