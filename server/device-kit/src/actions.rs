//! 동작 하나에 도구 하나를 두는 툴셋을 만드는 틀.
//!
//! 디바이스 크레이트는 동작 열거형에 [`ActionSet`]을, 조작 대상(브라우저·데스크톱·카탈로그)에 [`ActionHost`]를
//! 구현하면 된다. 도구 구조체, `Tool` 구현, 툴셋 조립은 여기서 한 번만 한다.

use std::sync::Arc;

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset},
};
use serde_json::Value;

/// 도구 하나에 대응하는 동작들의 집합(보통 `Copy` 열거형).
pub trait ActionSet: Copy + Send + Sync + 'static {
    /// 모든 동작. 이 순서대로 도구가 등록된다.
    const ALL: &'static [Self];
    /// 도구 이름·설명·입력 스키마.
    fn spec(self) -> ToolSpec;
    /// 관찰인지 조작인지.
    fn kind(self) -> ToolKind;
}

/// 동작을 실제로 실행하는 쪽.
#[async_trait]
pub trait ActionHost: Send + Sync + 'static {
    type Action: ActionSet;

    /// 실패도 `ToolOutput::error`로 돌려준다. 모델이 결과를 보고 스스로 복구하게 하기 위해서다.
    async fn run(&self, action: Self::Action, input: Value) -> ToolOutput;
}

struct ActionTool<H: ActionHost> {
    host: Arc<H>,
    action: H::Action,
}

#[async_trait]
impl<H: ActionHost> Tool for ActionTool<H> {
    fn spec(&self) -> ToolSpec {
        self.action.spec()
    }

    fn kind(&self) -> ToolKind {
        self.action.kind()
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        self.host.run(self.action, input).await
    }
}

/// `host`의 모든 동작을 도구로 등록한 툴셋.
pub fn action_toolset<H: ActionHost>(
    id: &str,
    title: &str,
    description: &str,
    instructions: &str,
    host: &Arc<H>,
) -> Toolset {
    let mut toolset = Toolset::new(id, title, description).instructions(instructions);
    for &action in <H::Action as ActionSet>::ALL {
        toolset = toolset.with(ActionTool {
            host: Arc::clone(host),
            action,
        });
    }
    toolset
}

/// 툴셋의 도구가 모두 `<id>_` 접두사를 갖고 이름이 겹치지 않으며 동작 수와 같은지 확인한다. 테스트용.
pub fn check_toolset<A: ActionSet>(toolset: &Toolset) -> Result<(), String> {
    let names: Vec<String> = toolset.tools.iter().map(|tool| tool.spec().name).collect();
    if names.len() != A::ALL.len() {
        return Err(format!(
            "{} tools for {} actions",
            names.len(),
            A::ALL.len()
        ));
    }
    let prefix = format!("{}_", toolset.id);
    if let Some(name) = names.iter().find(|name| !name.starts_with(&prefix)) {
        return Err(format!("`{name}` does not start with `{prefix}`"));
    }
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    if unique.len() != names.len() {
        return Err("duplicate tool names".into());
    }
    Ok(())
}
