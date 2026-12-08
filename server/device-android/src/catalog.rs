//! 연결된 Android 디바이스 탐색과 에뮬레이터 실행.

use std::{
    collections::HashMap,
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
};

use async_trait::async_trait;
use domain::device::{Device, DeviceCatalog, DeviceError, EmulatorControl};
use tokio::process::Command;

use crate::{
    adb::Adb,
    command::{self, DeviceLine},
    device::AndroidDevice,
    sdk::AndroidSdk,
};

pub struct AndroidCatalog {
    sdk: AndroidSdk,
    adb: Adb,
    /// 시리얼별 디바이스. 해상도 캐시를 유지하려고 같은 인스턴스를 재사용한다.
    devices: Mutex<HashMap<String, Arc<AndroidDevice>>>,
}

impl AndroidCatalog {
    pub fn new(sdk: AndroidSdk) -> Self {
        Self {
            adb: Adb::new(sdk.adb.clone()),
            sdk,
            devices: Mutex::default(),
        }
    }

    /// `adb devices`에 나온 모든 줄(offline, unauthorized 포함).
    pub(crate) async fn device_lines(&self) -> Result<Vec<DeviceLine>, DeviceError> {
        let output = self.adb.run_text(&["devices", "-l"]).await?;
        Ok(command::parse_devices(&output))
    }

    /// 조작할 수 있는(`device` 상태) 디바이스.
    pub async fn android_devices(&self) -> Result<Vec<Arc<AndroidDevice>>, DeviceError> {
        let lines = self.device_lines().await?;
        let mut cache = self.devices.lock().unwrap_or_else(PoisonError::into_inner);
        let online: Vec<Arc<AndroidDevice>> = lines
            .into_iter()
            .filter(|line| line.state == "device")
            .map(|line| {
                Arc::clone(cache.entry(line.serial.clone()).or_insert_with(|| {
                    let name = line.model.unwrap_or_else(|| line.serial.clone());
                    Arc::new(AndroidDevice::new(self.adb.clone(), line.serial, name))
                }))
            })
            .collect();
        cache.retain(|serial, _| online.iter().any(|device| device.serial() == serial));
        Ok(online)
    }

    /// 시리얼로 디바이스를 고른다. 생략하면 연결된 디바이스가 하나일 때만 그것을 쓴다.
    pub async fn resolve(&self, serial: Option<&str>) -> Result<Arc<AndroidDevice>, DeviceError> {
        let devices = self.android_devices().await?;
        match serial {
            Some(serial) => devices
                .into_iter()
                .find(|device| device.serial() == serial)
                .ok_or_else(|| {
                    DeviceError::NotFound(format!(
                        "Android device `{serial}` is not connected. Call android_list_devices."
                    ))
                }),
            None => match devices.as_slice() {
                [device] => Ok(Arc::clone(device)),
                [] => Err(DeviceError::NotFound(
                    "No Android device is connected. Ask the user to start an emulator.".into(),
                )),
                many => {
                    let serials: Vec<&str> = many.iter().map(|device| device.serial()).collect();
                    Err(DeviceError::InvalidInput(format!(
                        "Several Android devices are connected ({}); pass `device`.",
                        serials.join(", ")
                    )))
                }
            },
        }
    }
}

#[async_trait]
impl DeviceCatalog for AndroidCatalog {
    async fn devices(&self) -> Result<Vec<Arc<dyn Device>>, DeviceError> {
        Ok(self
            .android_devices()
            .await?
            .into_iter()
            .map(|device| device as Arc<dyn Device>)
            .collect())
    }
}

#[async_trait]
impl EmulatorControl for AndroidCatalog {
    async fn emulators(&self) -> Result<Vec<String>, DeviceError> {
        let mut cmd = Command::new(&self.sdk.emulator);
        domain::sys::hide_window(cmd.as_std_mut());
        let output = cmd
            .arg("-list-avds")
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|error| {
                DeviceError::Failed(format!(
                    "failed to run the Android emulator ({}): {error}",
                    self.sdk.emulator.display()
                ))
            })?;
        Ok(command::parse_avds(&String::from_utf8_lossy(
            &output.stdout,
        )))
    }

    /// 창 없이 AVD를 띄운다. 서버가 종료되어도 에뮬레이터는 계속 돈다.
    async fn start_emulator(&self, name: &str) -> Result<(), DeviceError> {
        if !self.emulators().await?.iter().any(|avd| avd == name) {
            return Err(DeviceError::NotFound(format!(
                "AVD `{name}` does not exist"
            )));
        }
        let mut command = Command::new(&self.sdk.emulator);
        command
            .args([
                "-avd",
                name,
                "-no-window",
                "-no-audio",
                "-no-boot-anim",
                "-no-snapshot-load",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            // 서버 콘솔의 Ctrl+C가 에뮬레이터까지 끄지 않게 새 프로세스 그룹으로, 콘솔 창 없이 띄운다.
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            command.creation_flags(CREATE_NEW_PROCESS_GROUP | domain::sys::CREATE_NO_WINDOW);
        }
        command.spawn().map_err(|error| {
            DeviceError::Failed(format!("failed to start emulator `{name}`: {error}"))
        })?;
        tracing::info!(avd = name, "started Android emulator");
        Ok(())
    }
}
