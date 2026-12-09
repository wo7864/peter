//! 실제 Chrome(또는 Edge)을 띄워 도구를 끝까지 돌려 보는 확인. 네트워크 없이 `data:` 페이지만 쓴다.
//! 브라우저가 설치된 PC에서만 의미가 있어 기본으로는 건너뛴다: `cargo test -p device-browser -- --ignored`
#![allow(clippy::unwrap_used)]

use std::{sync::Arc, time::Duration};

use device_browser::{Browser, BrowserConfig};
use domain::{
    device::{CaptureOptions, Device, ImageFormat},
    event::{AgentEvent, EventSink},
    message::ToolResultContent,
    tool::{ToolContext, ToolOutput, Toolset},
};
use futures_util::StreamExt;
use serde_json::{Value, json};

const PAGE: &str = "<title>폼</title>\
<label>이름 <input id=name></label>\
<button onclick=\"document.getElementById('out').textContent='결과: '+document.getElementById('name').value\">확인</button>\
<button onclick=\"alert('안내')\">알림</button>\
<p id=out></p>";

struct NoSink;

impl EventSink for NoSink {
    fn emit(&self, _event: AgentEvent) {}
}

async fn call(toolset: &Toolset, name: &str, input: Value) -> ToolOutput {
    let tool = toolset
        .tools
        .iter()
        .find(|tool| tool.spec().name == name)
        .unwrap();
    tool.call(
        input,
        &ToolContext {
            sink: &NoSink,
            session_id: None,
        },
    )
    .await
}

fn text(output: &ToolOutput) -> String {
    output.summary()
}

/// 페이지 트리에서 `needle`이 든 줄의 요소 번호.
fn element_id(tree: &str, needle: &str) -> u64 {
    let line = tree
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("`{needle}` is not in the tree:\n{tree}"));
    let start = line.find('[').unwrap() + 1;
    let end = line.find(']').unwrap();
    line[start..end].parse().unwrap()
}

#[tokio::test]
#[ignore = "needs Chrome or Edge"]
async fn drives_a_real_browser() {
    let root = std::env::temp_dir().join(format!("agent-browser-test-{}", std::process::id()));
    let browser = Arc::new(Browser::new(BrowserConfig {
        program: None,
        headless: true,
        profile: root.join("profile"),
        downloads: root.join("downloads"),
        webview: None,
    }));
    let tools = device_browser::toolset(Arc::clone(&browser));

    let url = format!("data:text/html;charset=utf-8,{PAGE}");
    let opened = call(&tools, "browser_navigate", json!({ "url": url })).await;
    assert!(!opened.is_error, "{}", text(&opened));
    assert!(matches!(
        opened.content.last(),
        Some(ToolResultContent::Image { .. })
    ));

    let tree = call(&tools, "browser_get_page_tree", json!({})).await;
    let tree = text(&tree);
    assert!(tree.starts_with("Page \"폼\""), "{tree}");
    let field = element_id(&tree, "textbox \"이름\"");
    let confirm = element_id(&tree, "button \"확인\"");

    let typed = call(
        &tools,
        "browser_type_text",
        json!({ "element_id": field, "text": "안녕하세요", "screenshot": false }),
    )
    .await;
    assert!(!typed.is_error, "{}", text(&typed));
    let clicked = call(
        &tools,
        "browser_click",
        json!({ "element_id": confirm, "screenshot": false }),
    )
    .await;
    assert!(!clicked.is_error, "{}", text(&clicked));
    let found = call(
        &tools,
        "browser_wait_for",
        json!({ "text": "결과: 안녕하세요" }),
    )
    .await;
    assert!(!found.is_error, "{}", text(&found));

    // 대화상자는 다음 결과에 알리고 처리할 때까지 다른 도구를 막는다.
    // `browser_wait_for`가 트리를 새로 읽었으므로 번호도 새 트리에서 찾는다.
    let tree = text(&call(&tools, "browser_get_page_tree", json!({})).await);
    let alert = element_id(&tree, "button \"알림\"");
    let clicked = call(&tools, "browser_click", json!({ "element_id": alert })).await;
    assert!(
        text(&clicked).contains("alert \"안내\""),
        "{}",
        text(&clicked)
    );
    let blocked = call(&tools, "browser_get_page_tree", json!({})).await;
    assert!(blocked.is_error);
    let handled = call(
        &tools,
        "browser_handle_dialog",
        json!({ "accept": true, "screenshot": false }),
    )
    .await;
    assert!(!handled.is_error, "{}", text(&handled));

    // 사람 조작용 포트와 스크린캐스트.
    let frame = browser
        .capture(CaptureOptions {
            max_long_side: Some(640),
            format: ImageFormat::Jpeg,
        })
        .await
        .unwrap();
    assert_eq!((frame.width, frame.height), (640, 400));
    assert_eq!((frame.device_width, frame.device_height), (1280, 800));
    let mut frames = browser.screencast(1280).await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(10), frames.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(!first.bytes.is_empty());
    drop(frames);

    // 탭.
    let value = call(
        &tools,
        "browser_evaluate",
        json!({ "expression": "console.log('hello', 1); await fetch('data:text/plain,x'); 6 * 7" }),
    )
    .await;
    assert_eq!(text(&value), "42");
    let console = text(&call(&tools, "browser_console", json!({})).await);
    assert!(console.contains("log: hello 1"), "{console}");

    let opened = call(&tools, "browser_new_tab", json!({ "screenshot": false })).await;
    assert!(!opened.is_error, "{}", text(&opened));
    let tabs = text(&call(&tools, "browser_list_tabs", json!({})).await);
    assert_eq!(tabs.lines().count(), 2, "{tabs}");
    assert!(
        tabs.lines().nth(1).unwrap().ends_with("(current)"),
        "{tabs}"
    );
    let closed = call(
        &tools,
        "browser_close_tab",
        json!({ "tab": 2, "screenshot": false }),
    )
    .await;
    assert!(!closed.is_error, "{}", text(&closed));

    drop(tools);
    drop(browser);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let _ = std::fs::remove_dir_all(root);
}
