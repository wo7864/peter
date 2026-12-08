//! `screenrecord`로 받는 H.264 실시간 영상.

use std::{path::PathBuf, process::Stdio, time::Duration};

use domain::device::{DeviceError, VideoStream};
use futures_util::{StreamExt, stream};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::{Child, ChildStdout},
};

use crate::adb::Adb;

const BIT_RATE: &str = "4M";
/// 녹화 시간 제한(초). 오래된 Android는 0(무제한)을 받지 않아서 최대값을 쓴다.
/// 끝나면 스트림이 닫히고, 호출한 쪽이 다시 시작한다.
const TIME_LIMIT_SECS: u32 = 180;
const START_TIMEOUT: Duration = Duration::from_secs(10);
const READ_SIZE: usize = 64 * 1024;

/// `width`x`height` 크기로 녹화를 시작한다. 크기는 16의 배수여야 인코더가 잘 받는다.
pub async fn start(
    adb: &Adb,
    serial: &str,
    width: u32,
    height: u32,
) -> Result<VideoStream, DeviceError> {
    // 첫 줄로 기기 쪽 PID를 받는다. `exec`라서 셸과 screenrecord의 PID가 같다.
    let command = format!(
        "echo $$; exec screenrecord --output-format=h264 --size {width}x{height} --bit-rate {BIT_RATE} --time-limit {TIME_LIMIT_SECS} -"
    );
    let mut child = adb.spawn_exec_out(serial, &command)?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| DeviceError::Failed("screenrecord stdout is not piped".into()))?;
    let mut reader = BufReader::new(stdout);
    let mut first_line = Vec::new();
    tokio::time::timeout(START_TIMEOUT, reader.read_until(b'\n', &mut first_line))
        .await
        .map_err(|_| DeviceError::Failed("screenrecord did not start".into()))?
        .map_err(|error| DeviceError::Failed(format!("screenrecord failed: {error}")))?;
    let pid: u32 = String::from_utf8_lossy(&first_line)
        .trim()
        .parse()
        .map_err(|_| DeviceError::Unsupported("screenrecord is not available".into()))?;

    let recorder = Recorder {
        adb_program: adb.program().to_path_buf(),
        serial: serial.to_owned(),
        pid,
        _child: child,
    };
    Ok(stream::unfold(Some((reader, recorder)), read_chunk).boxed())
}

type State = Option<(BufReader<ChildStdout>, Recorder)>;

async fn read_chunk(state: State) -> Option<(Result<Vec<u8>, DeviceError>, State)> {
    let (mut reader, recorder) = state?;
    let mut buffer = vec![0u8; READ_SIZE];
    match reader.read(&mut buffer).await {
        Ok(0) => None,
        Ok(read) => {
            buffer.truncate(read);
            Some((Ok(buffer), Some((reader, recorder))))
        }
        // 읽기 오류 뒤에는 스트림을 끝낸다.
        Err(error) => Some((
            Err(DeviceError::Failed(format!(
                "screenrecord stream failed: {error}"
            ))),
            None,
        )),
    }
}

/// 녹화 프로세스. 호스트의 adb를 끊어도 기기 쪽 screenrecord는 계속 남으므로, 놓을 때 직접 끝낸다.
struct Recorder {
    adb_program: PathBuf,
    serial: String,
    pid: u32,
    /// 호스트 쪽 `adb exec-out` 프로세스(`kill_on_drop`).
    _child: Child,
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let mut cmd = std::process::Command::new(&self.adb_program);
        domain::sys::hide_window(&mut cmd);
        let result = cmd
            .args([
                "-s",
                &self.serial,
                "shell",
                &format!("kill -INT {}", self.pid),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(error) = result {
            tracing::warn!(%error, pid = self.pid, "failed to stop screenrecord");
        }
    }
}
