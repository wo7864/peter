//! CLI 자식 프로세스를 서버와 함께 끝나게 한다.
//!
//! Windows: 서버 프로세스가 쥔 Job Object(`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)에 CLI를 넣는다.
//! 서버가 어떻게 끝나든(강제 종료 포함) OS가 Job 핸들을 닫으면서 안의 프로세스를 모두 끝낸다.
//! CLI가 그 뒤에 띄운 명령(셸, node 등)도 같은 Job에 들어간다. 서버 자체나 다른 자식(에뮬레이터 등)은 넣지 않는다.
#![allow(unsafe_code)]

#[cfg(windows)]
mod imp {
    use std::{ffi::c_void, sync::OnceLock};

    use windows::{
        Win32::{
            Foundation::HANDLE,
            System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
        },
        core::PCWSTR,
    };

    /// 프로세스가 끝날 때까지 닫지 않는 Job 핸들(주소 값). 만들지 못했으면 `None`.
    static JOB: OnceLock<Option<usize>> = OnceLock::new();

    fn job() -> Option<HANDLE> {
        JOB.get_or_init(create)
            .map(|raw| HANDLE(raw as *mut c_void))
    }

    fn create() -> Option<usize> {
        // SAFETY: 보안 속성·이름 없이 새 Job을 만든다. 넘기는 포인터가 없다.
        let job = match unsafe { CreateJobObjectW(None, PCWSTR::null()) } {
            Ok(job) => job,
            Err(error) => {
                tracing::warn!(%error, "cannot create a job object for cli processes");
                return None;
            }
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).ok()?;
        // SAFETY: `info`는 이 호출 동안 살아 있고, 크기는 정보 종류에 맞는 구조체 크기다.
        let set = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast::<c_void>(),
                size,
            )
        };
        if let Err(error) = set {
            tracing::warn!(%error, "cannot set kill-on-close on the cli job object");
            return None;
        }
        // 핸들은 일부러 닫지 않는다. 서버 프로세스가 끝날 때 OS가 닫으며 안의 프로세스를 끝낸다.
        Some(job.0 as usize)
    }

    pub fn adopt(child: &tokio::process::Child) {
        let (Some(job), Some(process)) = (job(), child.raw_handle()) else {
            return;
        };
        // SAFETY: 두 핸들 모두 이 호출 동안 유효하다(Job은 닫지 않고, 프로세스 핸들은 `child`가 쥐고 있다).
        if let Err(error) = unsafe { AssignProcessToJobObject(job, HANDLE(process)) } {
            tracing::warn!(%error, "cannot put the cli process into the job object");
        }
    }
}

#[cfg(windows)]
pub use imp::adopt;

/// Windows가 아니면 아무것도 하지 않는다(`kill_on_drop`만 쓴다).
#[cfg(not(windows))]
pub fn adopt(_child: &tokio::process::Child) {}
