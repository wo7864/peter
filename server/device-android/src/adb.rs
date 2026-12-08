//! `adb` 프로세스 호출.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use domain::device::DeviceError;
use tokio::process::{Child, Command};

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct Adb {
    program: PathBuf,
}

impl Adb {
    pub fn new(program: PathBuf) -> Self {
        Self { program }
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    /// 출력이 끝나지 않는 `exec-out` 명령을 띄운다. 표준 출력을 직접 읽어야 한다.
    pub fn spawn_exec_out(&self, serial: &str, command: &str) -> Result<Child, DeviceError> {
        let mut cmd = Command::new(&self.program);
        domain::sys::hide_window(cmd.as_std_mut());
        cmd.args(["-s", serial, "exec-out", command])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| DeviceError::Failed(format!("failed to run adb: {error}")))
    }

    /// `adb <args>`를 실행하고 표준 출력을 돌려준다. 실패하면 표준 에러를 담아 돌려준다.
    pub async fn run(&self, args: &[&str]) -> Result<Vec<u8>, DeviceError> {
        let mut command = Command::new(&self.program);
        domain::sys::hide_window(command.as_std_mut());
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let output = tokio::time::timeout(TIMEOUT, command.output())
            .await
            .map_err(|_| DeviceError::Failed(format!("adb {} timed out", args.join(" "))))?
            .map_err(|error| {
                DeviceError::Failed(format!(
                    "failed to run adb ({}): {error}. Install the Android SDK platform-tools or set ANDROID_HOME.",
                    self.program.display()
                ))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(DeviceError::Failed(format!(
                "adb {} failed: {}",
                args.join(" "),
                stderr.trim()
            )));
        }
        Ok(output.stdout)
    }

    pub async fn run_text(&self, args: &[&str]) -> Result<String, DeviceError> {
        let stdout = self.run(args).await?;
        Ok(String::from_utf8_lossy(&stdout).into_owned())
    }

    /// 디바이스 셸 명령. `command`는 디바이스의 sh가 해석한다.
    pub async fn shell(&self, serial: &str, command: &str) -> Result<String, DeviceError> {
        self.run_text(&["-s", serial, "shell", command]).await
    }

    /// 바이너리 출력이 깨지지 않는 `exec-out`.
    pub async fn exec_out(&self, serial: &str, command: &str) -> Result<Vec<u8>, DeviceError> {
        self.run(&["-s", serial, "exec-out", command]).await
    }
}
