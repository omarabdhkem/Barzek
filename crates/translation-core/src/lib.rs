//! Translation cache, x86_64 primitives, ARM64 reference interpretation and
//! lowering, W^X executable memory, and bounded guest execution.

#![warn(missing_docs)]

pub mod arm64;
pub mod backend;
pub mod code_cache;
pub mod code_map;
pub mod discovery;
pub mod error;
pub mod exec_mem;
pub mod guest;
pub mod interpreter;
pub mod memory;
pub mod runtime;
pub mod simd_bridge;
pub mod state;
mod translator;
mod x86_64;

pub use backend::{
    CachedTranslatorBackend, DynamicBackend, HybridBackend, InterpreterBackend, ReferenceBackend,
    TranslatedBlock, TranslationBackend, TranslationRequest, TranslationUnit, TranslatorBackend,
    TranslatorInterpreterBackend, UnitBody,
};
pub use code_map::{CodeMap, CodeMapError};
pub use error::TranslationError;
pub use exec_mem::{ExecutableCode, WritableCode};
pub use interpreter::{
    ExecutionPlan, ExecutionState, MAX_EXECUTION_STEPS, Nzcv, ReferenceInterpreter,
};
pub use memory::GuestMemory;
pub use runtime::{CALL_TARGET_FAULT, EngineError, Outcome, TranslationRuntime};
pub use translator::{
    GUEST_MEMORY_FAULT, GuestContext, Options, STEP_BUDGET_FAULT, TRANSLATOR_CACHE_VERSION,
    unsigned_saturating_shift,
};
