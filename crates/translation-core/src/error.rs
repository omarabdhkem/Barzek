use thiserror::Error;

/// Errors produced while translating or executing ARM64 code.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum TranslationError {
    /// The input contained an ARM64 instruction outside the documented
    /// supported subset.
    #[error("unsupported ARM64 instruction 0x{word:08x} at code offset {offset}")]
    UnsupportedInstruction { word: u32, offset: usize },
    /// The instruction is supported, but uses a register outside the
    /// documented subset.
    #[error("unsupported ARM64 register X{register} at code offset {offset}")]
    UnsupportedRegister { register: u8, offset: usize },
    /// The input ends in the middle of an instruction.
    #[error("truncated ARM64 instruction at code offset {offset}: {remaining} trailing byte(s)")]
    TruncatedInstruction { offset: usize, remaining: usize },
    /// The function has no terminating `RET` within the supplied bytes.
    #[error("ARM64 function has no terminating RET instruction")]
    MissingReturn,
    /// The input was empty.
    #[error("ARM64 input is empty")]
    EmptyInput,
    /// No translation backend could be loaded.
    #[error("translation backend unavailable: {reason}")]
    BackendUnavailable { reason: String },
    /// An external backend rejected the request.
    #[error("translation backend rejected the request with status {status}")]
    BackendRejected { status: i32 },
    /// An external backend misbehaved or returned an invalid result.
    #[error("translation backend failure: {reason}")]
    BackendFailure { reason: String },
}
