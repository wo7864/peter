use std::{collections::HashSet, sync::Arc};

use domain::{
    provider::ToolSpec,
    tool::{Tool, Toolset},
};

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("toolset `{0}` is registered twice")]
    DuplicateToolset(String),
    #[error("tool `{tool}` in toolset `{toolset}` clashes with another tool of the same name")]
    DuplicateTool { toolset: String, tool: String },
}

/// 에이전트가 쓸 수 있는 도구 목록. 도구는 툴셋 단위로 등록한다.
#[derive(Clone, Default)]
pub struct ToolRegistry {
    toolsets: Vec<Toolset>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 툴셋을 추가한다. 툴셋 id나 도구 이름이 겹치면 실패한다.
    pub fn with_toolset(mut self, toolset: Toolset) -> Result<Self, RegistryError> {
        if self
            .toolsets
            .iter()
            .any(|existing| existing.id == toolset.id)
        {
            return Err(RegistryError::DuplicateToolset(toolset.id));
        }
        let mut names: HashSet<String> = self.tools().map(|tool| tool.spec().name).collect();
        for tool in &toolset.tools {
            let name = tool.spec().name;
            if !names.insert(name.clone()) {
                return Err(RegistryError::DuplicateTool {
                    toolset: toolset.id,
                    tool: name,
                });
            }
        }
        self.toolsets.push(toolset);
        Ok(self)
    }

    pub fn toolsets(&self) -> &[Toolset] {
        &self.toolsets
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools().map(|tool| tool.spec()).collect()
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools().find(|tool| tool.spec().name == name)
    }

    fn tools(&self) -> impl Iterator<Item = &Arc<dyn Tool>> {
        self.toolsets.iter().flat_map(|toolset| &toolset.tools)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{EchoTool, SleepTool};

    #[test]
    fn rejects_duplicate_tool_names_across_toolsets() {
        let registry = ToolRegistry::new()
            .with_toolset(Toolset::new("a", "A", "").with(EchoTool))
            .unwrap();
        let error = registry
            .with_toolset(Toolset::new("b", "B", "").with(SleepTool).with(EchoTool))
            .err()
            .unwrap();
        assert!(matches!(error, RegistryError::DuplicateTool { tool, .. } if tool == "echo"));
    }

    #[test]
    fn finds_tools_from_every_toolset() {
        let registry = ToolRegistry::new()
            .with_toolset(Toolset::new("a", "A", "").with(EchoTool))
            .and_then(|registry| registry.with_toolset(Toolset::new("b", "B", "").with(SleepTool)))
            .unwrap();
        assert_eq!(registry.specs().len(), 2);
        assert!(registry.get("sleep").is_some());
        assert!(registry.get("missing").is_none());
    }
}
