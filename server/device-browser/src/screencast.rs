//! 화면 패널용 스크린캐스트. `Page.startScreencast` 프레임을 받아 구독자 모두에게 나눠 준다.
//! 현재 탭이 바뀌면 새 탭에서 다시 시작하고, 구독자가 없으면 멈춘다.

use std::{
    io::Cursor,
    sync::{Arc, Mutex, PoisonError, Weak},
    time::Duration,
};

use domain::device::{DeviceError, Frame, FrameStream, ImageFormat};
use futures_util::StreamExt;
use serde_json::json;
use tokio::sync::broadcast;

use crate::{chrome::VIEWPORT, instance::Instance};

const QUALITY: u32 = 70;
const FRAME_BUFFER: usize = 4;
/// 구독자가 남아 있는지 확인하는 간격.
const IDLE_CHECK: Duration = Duration::from_secs(2);

/// 돌고 있는 스크린캐스트. 마지막 프레임을 들고 있다가 새 구독자에게 먼저 보낸다.
#[derive(Clone)]
pub struct Hub {
    frames: broadcast::Sender<Frame>,
    last: Arc<Mutex<Option<Frame>>>,
}

/// 스크린캐스트를 구독한다. 돌고 있지 않으면 시작한다.
pub async fn subscribe(instance: &Arc<Instance>, max_long_side: u32) -> FrameStream {
    // 슬롯을 쥔 채로 구독해야 멈추려던 허브가 이 구독자를 놓치지 않는다.
    let mut slot = instance.screencast.lock().await;
    let hub = match slot.as_ref() {
        Some(hub) => hub.clone(),
        None => {
            let (frames, _) = broadcast::channel(FRAME_BUFFER);
            let hub = Hub {
                frames,
                last: Arc::default(),
            };
            *slot = Some(hub.clone());
            tokio::spawn(run(Arc::downgrade(instance), hub.clone(), max_long_side));
            hub
        }
    };
    let receiver = hub.frames.subscribe();
    drop(slot);
    let first = hub
        .last
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let rest = futures_util::stream::unfold(receiver, |mut receiver| async move {
        loop {
            match receiver.recv().await {
                Ok(frame) => return Some((Ok(frame), receiver)),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    futures_util::stream::iter(first.map(Ok))
        .chain(rest)
        .boxed()
}

/// 현재 탭이 바뀔 때마다 스크린캐스트를 다시 시작한다.
async fn run(instance: Weak<Instance>, hub: Hub, max_long_side: u32) {
    loop {
        let Some(strong) = instance.upgrade() else {
            return;
        };
        match cast_current_tab(&strong, &hub, max_long_side).await {
            Ok(Cast::TabChanged) => {}
            Ok(Cast::NoSubscribers) => return,
            Err(error) => {
                tracing::debug!(%error, "screencast stopped");
                // 허브를 내려야 구독 스트림이 끝나고, 다음 구독이 새로 시작한다.
                *strong.screencast.lock().await = None;
                return;
            }
        }
    }
}

enum Cast {
    TabChanged,
    NoSubscribers,
}

async fn cast_current_tab(
    instance: &Instance,
    hub: &Hub,
    max_long_side: u32,
) -> Result<Cast, DeviceError> {
    let mut current = instance.current_watch();
    let (_, session) = instance.current_session().await?;
    current.mark_unchanged();
    let cdp = instance.cdp();
    let mut events = cdp.subscribe();
    cdp.call(
        Some(&session),
        "Page.startScreencast",
        json!({
            "format": "jpeg", "quality": QUALITY,
            "maxWidth": max_long_side, "maxHeight": max_long_side, "everyNthFrame": 1,
        }),
    )
    .await?;
    let mut idle = tokio::time::interval(IDLE_CHECK);
    idle.reset();
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) if event.method == "Page.screencastFrame"
                    && event.session.as_deref() == Some(session.as_str()) =>
                {
                    // 응답을 보내야 다음 프레임이 온다.
                    let ack = json!({ "sessionId": event.params["sessionId"] });
                    let _ = cdp.call(Some(&session), "Page.screencastFrameAck", ack).await;
                    let Some(frame) = to_frame(&event.params) else { continue };
                    *hub.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame.clone());
                    if hub.frames.send(frame).is_err() && retire(instance, hub, &session).await {
                        return Ok(Cast::NoSubscribers);
                    }
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => {
                    return Err(DeviceError::Failed("the browser connection is closed".into()));
                }
            },
            changed = current.changed() => {
                if changed.is_err() {
                    return Err(DeviceError::Failed("the browser is gone".into()));
                }
                let _ = cdp.call(Some(&session), "Page.stopScreencast", json!({})).await;
                return Ok(Cast::TabChanged);
            }
            _ = idle.tick() => {
                if hub.frames.receiver_count() == 0 && retire(instance, hub, &session).await {
                    return Ok(Cast::NoSubscribers);
                }
            }
        }
    }
}

/// 구독자가 정말 없으면 스크린캐스트를 멈추고 허브를 내린다. 그사이 누가 구독했으면 `false`.
async fn retire(instance: &Instance, hub: &Hub, session: &str) -> bool {
    let mut slot = instance.screencast.lock().await;
    if hub.frames.receiver_count() > 0 {
        return false;
    }
    let _ = instance
        .cdp()
        .call(Some(session), "Page.stopScreencast", json!({}))
        .await;
    *slot = None;
    true
}

fn to_frame(params: &serde_json::Value) -> Option<Frame> {
    let bytes = crate::instance::decode_image(&params["data"]).ok()?;
    let (width, height) = dimensions(&bytes)?;
    let metadata = &params["metadata"];
    let size = |key: &str, fallback: u32| {
        metadata[key]
            .as_f64()
            .map_or(fallback, |value| value.round() as u32)
    };
    Some(Frame {
        bytes,
        format: ImageFormat::Jpeg,
        width,
        height,
        device_width: size("deviceWidth", VIEWPORT.0),
        device_height: size("deviceHeight", VIEWPORT.1),
    })
}

/// 이미지 헤더만 읽어 크기를 구한다.
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}
