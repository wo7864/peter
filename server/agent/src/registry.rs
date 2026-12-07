use std::{collections::HashSet, sync::Arc};

use domain::{
    provider::ToolSpec,
    tool::{DynamicToolSource, Tool, Toolset, ToolsetInfo},
};

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("toolset `{0}` is registered twice")]
    DuplicateToolset(String),
    #[error("tool `{tool}` in toolset `{toolset}` clashes with another tool of the same name")]
    DuplicateTool { toolset: String, tool: String },
}

/// 에이전트가 쓸 수 있는 도구 목록. 정적 툴셋과 핫 리로드 동적 도구 소스를 함께 묶는다.
#[derive(Clone, Default)]
pub struct ToolRegistry {
    toolsets: Vec<Toolset>,
    dynamic_sources: Vec<Arc<dyn DynamicToolSource>>,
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

    /// 재시작 없이 핫 리로드되는 동적 도구 소스를 등록한다.
    pub fn with_dynamic_source(mut self, source: Arc<dyn DynamicToolSource>) -> Self {
        self.dynamic_sources.push(source);
        self
    }

    pub fn toolsets(&self) -> &[Toolset] {
        &self.toolsets
    }

    pub fn dynamic_sources(&self) -> &[Arc<dyn DynamicToolSource>] {
        &self.dynamic_sources
    }

    pub fn all_toolset_infos(&self) -> Vec<ToolsetInfo> {
        let mut out: Vec<ToolsetInfo> = self.toolsets.iter().map(Toolset::info).collect();
        for source in &self.dynamic_sources {
            out.push(source.toolset_info());
        }
        out
    }

    pub fn all_tools(&self) -> Vec<Arc<dyn Tool>> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out: Vec<Arc<dyn Tool>> = Vec::new();
        for tool in self.tools() {
            seen.insert(tool.spec().name);
            out.push(Arc::clone(tool));
        }
        for source in &self.dynamic_sources {
            for tool in source.tools() {
                if seen.insert(tool.spec().name) {
                    out.push(tool);
                }
            }
        }
        out
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.all_tools()
            .into_iter()
            .map(|tool| tool.spec())
            .collect()
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        if let Some(tool) = self.tools().find(|tool| tool.spec().name == name) {
            return Some(Arc::clone(tool));
        }
        for source in &self.dynamic_sources {
            if let Some(tool) = source.get(name) {
                return Some(tool);
            }
        }
        None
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
