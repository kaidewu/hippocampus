use uuid::Uuid;

use crate::domain::ErrorCode;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldError {
    pub path: String,
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolError {
    Invalid(Vec<FieldError>),
    Internal { error_ref: Uuid },
}
