use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HookEventKind {
    SessionStart,
    PreInvocation,
    PostInvocation,
    PreToolUse,
    PostToolUse,
    Stop,
    Unknown(String),
}

impl HookEventKind {
    pub fn from_name(name: &str) -> Self {
        match name {
            "SessionStart" => Self::SessionStart,
            "PreInvocation" => Self::PreInvocation,
            "PostInvocation" => Self::PostInvocation,
            "PreToolUse" => Self::PreToolUse,
            "PostToolUse" => Self::PostToolUse,
            "Stop" => Self::Stop,
            other => Self::Unknown(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::PreInvocation => "PreInvocation",
            Self::PostInvocation => "PostInvocation",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::Stop => "Stop",
            Self::Unknown(s) => s.as_str(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub args: Value,
}

impl ToolCall {
    pub fn command_line(&self) -> Option<&str> {
        self.args
            .get("CommandLine")
            .or_else(|| self.args.get("commandLine"))
            .or_else(|| self.args.get("command"))
            .and_then(|v| v.as_str())
    }

    pub fn file_path(&self) -> Option<&str> {
        for key in [
            "Path",
            "path",
            "TargetFile",
            "targetFile",
            "AbsolutePath",
            "absolutePath",
            "File",
            "file",
        ] {
            if let Some(s) = self.args.get(key).and_then(|v| v.as_str()) {
                return Some(s);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookPayload {
    #[serde(rename = "hookEventName", default)]
    pub hook_event_name: String,
    #[serde(rename = "conversationId", default)]
    pub conversation_id: String,
    #[serde(rename = "rootConversationId", default)]
    pub root_conversation_id: Option<String>,
    #[serde(rename = "workspacePaths", default)]
    pub workspace_paths: Vec<String>,
    #[serde(rename = "transcriptPath", default)]
    pub transcript_path: Option<String>,
    #[serde(rename = "artifactDirectoryPath", default)]
    pub artifact_directory_path: Option<String>,
    #[serde(rename = "modelName", default)]
    pub model_name: Option<String>,
    #[serde(rename = "lastUserInput", default)]
    pub last_user_input: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(rename = "toolCall", default)]
    pub tool_call: Option<ToolCall>,
    #[serde(rename = "stepIdx", default)]
    pub step_idx: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(rename = "invocationNum", default)]
    pub invocation_num: Option<u32>,
    #[serde(rename = "initialNumSteps", default)]
    pub initial_num_steps: Option<u32>,
    #[serde(rename = "executionNum", default)]
    pub execution_num: Option<u32>,
    #[serde(rename = "terminationReason", default)]
    pub termination_reason: Option<String>,
    #[serde(rename = "fullyIdle", default)]
    pub fully_idle: Option<bool>,
    #[serde(rename = "continuationActive", default)]
    pub continuation_active: Option<bool>,
}

impl HookPayload {
    pub fn kind(&self) -> HookEventKind {
        HookEventKind::from_name(&self.hook_event_name)
    }

    pub fn is_subagent(&self) -> bool {
        self.root_conversation_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|root| !root.is_empty() && root != self.conversation_id.trim())
    }

    pub fn effective_session_id(&self) -> &str {
        if let Some(root) = self.root_conversation_id.as_deref().map(str::trim) {
            if !root.is_empty() {
                return root;
            }
        }
        self.conversation_id.trim()
    }

    pub fn parse_json(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_six_official_hook_events() {
        let samples = [
            (
                r#"{"hookEventName":"SessionStart","conversationId":"c1","workspacePaths":["d:/proj"],"transcriptPath":"t.jsonl","modelName":"auto"}"#,
                HookEventKind::SessionStart,
            ),
            (
                r#"{"hookEventName":"PreInvocation","conversationId":"c1","invocationNum":0,"initialNumSteps":2,"lastUserInput":"fix bug"}"#,
                HookEventKind::PreInvocation,
            ),
            (
                r#"{"hookEventName":"PreToolUse","conversationId":"c1","stepIdx":3,"toolCall":{"id":"t1","name":"run_command","args":{"CommandLine":"cargo test"}}}"#,
                HookEventKind::PreToolUse,
            ),
            (
                r#"{"hookEventName":"PostToolUse","conversationId":"c1","stepIdx":3,"error":"exit status 1","toolCall":{"id":"t1","name":"run_command","args":{"CommandLine":"cargo test"}}}"#,
                HookEventKind::PostToolUse,
            ),
            (
                r#"{"hookEventName":"PostInvocation","conversationId":"c1","invocationNum":1,"initialNumSteps":4}"#,
                HookEventKind::PostInvocation,
            ),
            (
                r#"{"hookEventName":"Stop","conversationId":"c1","executionNum":1,"terminationReason":"NO_TOOL_CALL","fullyIdle":true,"continuationActive":false}"#,
                HookEventKind::Stop,
            ),
        ];

        for (raw, expected) in samples {
            let parsed = HookPayload::parse_json(raw).expect("valid hook json");
            assert_eq!(parsed.kind(), expected);
        }
    }

    #[test]
    fn extracts_tool_call_command_and_file() {
        let p = HookPayload::parse_json(
            r#"{"hookEventName":"PreToolUse","toolCall":{"id":"1","name":"edit_file","args":{"Path":"d:/proj/src/main.rs","CommandLine":"cargo check"}}}"#,
        )
        .unwrap();
        let tc = p.tool_call.unwrap();
        assert_eq!(tc.file_path(), Some("d:/proj/src/main.rs"));
        assert_eq!(tc.command_line(), Some("cargo check"));
    }
}
