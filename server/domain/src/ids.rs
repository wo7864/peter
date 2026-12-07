//! 문자열 ID를 서로 섞어 쓰지 않도록 newtype으로 감싼다.

use std::fmt;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        // serde는 newtype 구조체를 안쪽 값(문자열)으로 직렬화한다.
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
        #[ts(export, type = "string")]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_id!(
    /// 대화 세션 ID.
    SessionId
);
string_id!(
    /// 모델이 낸 도구 호출 ID. `tool_use`와 `tool_result`를 짝짓는 데 쓴다.
    ToolCallId
);
string_id!(
    /// 디바이스 ID. Android는 adb 시리얼(`emulator-5554` 등)이다.
    DeviceId
);
string_id!(
    /// 예약 실행 ID.
    ScheduleId
);
string_id!(
    /// 캘린더 ID.
    CalendarId
);
string_id!(
    /// 저장된 일정(단일 일정, 반복 원본, 반복 예외) ID.
    EventId
);
string_id!(
    /// 에이전트 일정 작업 하나를 되돌리는 기록 ID.
    UndoId
);
string_id!(
    /// 보낸 일정 알림 ID.
    ReminderId
);
string_id!(
    /// 프로젝트 ID.
    ProjectId
);
string_id!(
    /// 아티팩트 ID.
    ArtifactId
);
