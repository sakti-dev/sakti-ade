#![allow(
    dead_code,
    reason = "Wave 1 workspace tool bindings; wired by Wave 2 Code Mode supervisor"
)]

pub(crate) mod apply_patch;
pub(crate) mod bash;
pub(crate) mod fs;
pub(crate) mod git;
pub(crate) mod paths;
pub(crate) mod scan;
pub(crate) mod web_fetch;

use serde_json::{Value, json};
use std::io;

#[derive(Debug)]
pub(crate) struct ToolError(pub Value);

impl From<String> for ToolError {
    fn from(message: String) -> Self {
        Self(json!({"code":"tool_error","message":message}))
    }
}

impl From<&str> for ToolError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl From<io::Error> for ToolError {
    fn from(e: io::Error) -> Self {
        format!("filesystem operation failed: {}", e.kind()).into()
    }
}

pub(crate) type Result<T> = std::result::Result<T, ToolError>;
