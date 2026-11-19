//! 화면 패널에 보여줄 디바이스 목록: Android 디바이스와 (켰다면) 내장 브라우저.

use std::sync::Arc;

use async_trait::async_trait;
use device_android::AndroidCatalog;
use device_browser::Browser;
use domain::device::{Device, DeviceCatalog, DeviceError};

pub struct Devices {
    pub android: Arc<AndroidCatalog>,
    pub browser: Option<Arc<Browser>>,
}

#[async_trait]
impl DeviceCatalog for Devices {
    async fn devices(&self) -> Result<Vec<Arc<dyn Device>>, DeviceError> {
        let Some(browser) = &self.browser else {
            return self.android.devices().await;
        };
        // adb가 없어도 브라우저는 쓸 수 있게 한다.
        let mut devices = self.android.devices().await.unwrap_or_else(|error| {
            tracing::debug!(%error, "android devices unavailable");
            Vec::new()
        });
        devices.push(Arc::clone(browser) as Arc<dyn Device>);
        Ok(devices)
    }
}
