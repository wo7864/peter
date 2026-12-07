//! 여러 크레이트가 같이 쓰는 작은 시스템 헬퍼: 뮤텍스 잠금, 현재 시각, 콘솔 창 숨기기.

use std::{
    process::Command,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

/// 뮤텍스를 잠근다. 다른 스레드가 패닉해 오염됐어도 안의 값을 그대로 쓴다.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Unix 시각(밀리초). 시계가 1970년 이전이면 0.
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Unix 시각(초).
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Windows `CREATE_NO_WINDOW`. 트레이 앱에서 자식 프로세스의 콘솔 창이 깜빡이지 않게 한다.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 자식 프로세스가 콘솔 창을 띄우지 않게 한다. Windows가 아니면 아무것도 하지 않는다.
/// tokio 명령은 `command.as_std_mut()`로 넘긴다.
pub fn hide_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}
