//! 마우스·키보드 입력(`Input.*`).

use std::time::Duration;

use domain::device::{DeviceError, Point};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::{instance::Instance, keys::Key};

/// 드래그를 나눠 보내는 마우스 이동 횟수.
const DRAG_STEPS: u32 = 10;

impl Instance {
    /// 입력 명령을 보낸다. 입력이 JS 대화상자를 열면 Chrome은 대화상자가 닫힐 때까지 응답하지 않으므로,
    /// 같은 탭에서 대화상자가 열리면 응답을 기다리지 않고 끝낸다.
    async fn input(&self, session: &str, method: &str, params: Value) -> Result<(), DeviceError> {
        let mut events = self.cdp().subscribe();
        let opened = async {
            loop {
                match events.recv().await {
                    Ok(event)
                        if event.method == "Page.javascriptDialogOpening"
                            && event.session.as_deref() == Some(session) =>
                    {
                        // 이벤트 감시 작업보다 먼저 기록해야 바로 다음 결과에 알릴 수 있다.
                        self.record_dialog(session, &event.params);
                        return;
                    }
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
                }
            }
        };
        tokio::select! {
            result = self.cdp().call(Some(session), method, params) => result.map(drop),
            () = opened => Ok(()),
        }
    }

    pub async fn click(
        &self,
        session: &str,
        at: Point,
        button: &str,
        count: u32,
    ) -> Result<(), DeviceError> {
        self.mouse(session, "mouseMoved", at, "none", 0, 0).await?;
        for click in 1..=count {
            self.mouse(session, "mousePressed", at, button, click, buttons(button))
                .await?;
            self.mouse(session, "mouseReleased", at, button, click, 0)
                .await?;
        }
        Ok(())
    }

    pub async fn drag(
        &self,
        session: &str,
        from: Point,
        to: Point,
        duration_ms: u32,
    ) -> Result<(), DeviceError> {
        self.mouse(session, "mouseMoved", from, "none", 0, 0)
            .await?;
        self.mouse(session, "mousePressed", from, "left", 1, 1)
            .await?;
        let pause = Duration::from_millis(u64::from(duration_ms / DRAG_STEPS));
        for step in 1..=DRAG_STEPS {
            let lerp = |a: u32, b: u32| {
                let value = f64::from(a)
                    + (f64::from(b) - f64::from(a)) * f64::from(step) / f64::from(DRAG_STEPS);
                value.round() as u32
            };
            let at = Point {
                x: lerp(from.x, to.x),
                y: lerp(from.y, to.y),
            };
            self.mouse(session, "mouseMoved", at, "left", 0, 1).await?;
            tokio::time::sleep(pause).await;
        }
        self.mouse(session, "mouseReleased", to, "left", 1, 0).await
    }

    pub async fn wheel(
        &self,
        session: &str,
        at: Point,
        dx: i32,
        dy: i32,
    ) -> Result<(), DeviceError> {
        self.input(
            session,
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseWheel", "x": at.x, "y": at.y, "deltaX": dx, "deltaY": dy }),
        )
        .await
        .map(drop)
    }

    async fn mouse(
        &self,
        session: &str,
        kind: &str,
        at: Point,
        button: &str,
        click_count: u32,
        buttons: u32,
    ) -> Result<(), DeviceError> {
        self.input(
            session,
            "Input.dispatchMouseEvent",
            json!({
                "type": kind, "x": at.x, "y": at.y, "button": button,
                "buttons": buttons, "clickCount": click_count,
            }),
        )
        .await
        .map(drop)
    }

    pub async fn key(&self, session: &str, key: &Key) -> Result<(), DeviceError> {
        let mut down = json!({
            "type": if key.text.is_some() { "keyDown" } else { "rawKeyDown" },
            "key": key.key, "code": key.code, "modifiers": key.modifiers,
            "windowsVirtualKeyCode": key.key_code,
        });
        if let Some(text) = &key.text {
            down["text"] = text.clone().into();
            down["unmodifiedText"] = text.clone().into();
        }
        self.input(session, "Input.dispatchKeyEvent", down).await?;
        self.input(
            session,
            "Input.dispatchKeyEvent",
            json!({
                "type": "keyUp", "key": key.key, "code": key.code,
                "modifiers": key.modifiers, "windowsVirtualKeyCode": key.key_code,
            }),
        )
        .await
        .map(drop)
    }

    /// 포커스된 곳에 글자를 넣는다. IME를 거치지 않아 한글 등 유니코드도 그대로 들어간다.
    pub async fn insert_text(&self, session: &str, text: &str) -> Result<(), DeviceError> {
        self.input(session, "Input.insertText", json!({ "text": text }))
            .await
            .map(drop)
    }
}

fn buttons(button: &str) -> u32 {
    match button {
        "right" => 2,
        "middle" => 4,
        _ => 1,
    }
}
