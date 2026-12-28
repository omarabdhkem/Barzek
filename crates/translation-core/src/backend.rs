//! Pluggable translation backends.
//!
//! A backend turns ARM64 function bytes into a native x86_64 block or an
//! executable reference plan. Two implementations are provided:
//!
//! - [`ReferenceBackend`] decodes and translates the documented minimal
//!   ARM64 subset in-process. It is deterministic and always available.
//! - [`DynamicBackend`] delegates to an external backend through `libloading`
//!   when a compatible library and adapter symbol are present.
//!   It reports [`TranslationError::BackendUnavailable`] otherwise.

use std::path::Path;
use std::sync::Arc;

use crate::arm64;
use crate::code_map::CodeMap;
use crate::error::TranslationError;
use crate::interpreter::ReferenceInterpreter;
use crate::x86_64;

/// The input of a translation request.
#[derive(Debug, Clone, Copy)]
pub struct TranslationRequest<'a> {
    /// ARM64 machine code of one function.
    pub code: &'a [u8],
    /// Guest virtual address the code was loaded at. The reference backend
    /// does not need it (the supported subset has no PC-relative
    /// instructions); external backends may use it for diagnostics.
    pub guest_address: u64,
}

/// A native x86_64 block or a bounded ARM64 execution plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslatedBlock {
    representation: TranslatedRepresentation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TranslatedRepresentation {
    X86_64(Vec<u8>),
    Interpreted(Arc<ReferenceInterpreter>),
}

impl TranslatedBlock {
    /// Wrap raw translated x86_64 bytes.
    pub fn new(code: Vec<u8>) -> Self {
        Self {
            representation: TranslatedRepresentation::X86_64(code),
        }
    }

    /// Wrap an executable reference plan as an interpreted block.
    pub fn interpreted(execution_plan: Arc<ReferenceInterpreter>) -> Self {
        Self {
            representation: TranslatedRepresentation::Interpreted(execution_plan),
        }
    }

    /// Borrow the translated machine code bytes.
    pub fn code(&self) -> Option<&[u8]> {
        match &self.representation {
            TranslatedRepresentation::X86_64(code) => Some(code),
            TranslatedRepresentation::Interpreted(_) => None,
        }
    }

    /// Consume the block and return the owned machine code bytes.
    pub fn into_code(self) -> Option<Vec<u8>> {
        match self.representation {
            TranslatedRepresentation::X86_64(code) => Some(code),
            TranslatedRepresentation::Interpreted(_) => None,
        }
    }

    /// Borrow the executable reference plan, if this block is interpreted.
    pub fn execution_plan(&self) -> Option<&Arc<ReferenceInterpreter>> {
        match &self.representation {
            TranslatedRepresentation::X86_64(_) => None,
            TranslatedRepresentation::Interpreted(plan) => Some(plan),
        }
    }
}

/// One body of a [`TranslationUnit`].
#[derive(Debug, Clone, Copy)]
pub struct UnitBody<'a> {
    /// Guest virtual address the body is loaded at.
    pub address: u64,
    /// ARM64 machine code of the body.
    pub code: &'a [u8],
}

/// A set of bodies that call each other, entered at one of them.
///
/// A unit is what lets a `ret` in one body return to its caller in another:
/// every body's instructions are addressed in one space, so a call can target
/// any body and a return can resolve to any caller. The host enters the unit at
/// [`Self::entry`] through the same entry contract a single body has; a body
/// reached by a call runs on its caller's live register file.
#[derive(Debug, Clone, Copy)]
pub struct TranslationUnit<'a> {
    bodies: &'a [UnitBody<'a>],
    entry: u64,
}

impl<'a> TranslationUnit<'a> {
    /// Build a unit from its bodies and the address it is entered at.
    pub fn new(bodies: &'a [UnitBody<'a>], entry: u64) -> Self {
        Self { bodies, entry }
    }

    /// The bodies, in the order they were given.
    pub fn bodies(&self) -> &'a [UnitBody<'a>] {
        self.bodies
    }

    /// The address the host enters the unit at.
    pub fn entry(&self) -> u64 {
        self.entry
    }

    /// The bodies as the `(address, code)` pairs the backends decode.
    fn pairs(&self) -> Vec<(u64, &'a [u8])> {
        self.bodies
            .iter()
            .map(|body| (body.address, body.code))
            .collect()
    }
}

/// A pluggable ARM64-to-x86_64 execution backend.
///
/// Implementations must be usable from multiple threads at once: the
/// `NativeBridge` may translate trampolines concurrently.
pub trait TranslationBackend: Send + Sync {
    /// Stable identifier of the backend, used in diagnostics and cache keys.
    fn name(&self) -> &str;

    /// Prepare one ARM64 function for native or interpreted execution.
    fn translate(
        &self,
        request: &TranslationRequest<'_>,
    ) -> Result<TranslatedBlock, TranslationError>;
}

/// A translator that keeps the block it produced for each address it was asked
/// for.
///
/// On-demand translation without a cache keyed by address re-translates a callee
/// on every call: correct, and wrong at once, because the same body is lowered
/// again and again and no measure of lowering would see it. A block is cached by
/// the address it was entered at.
///
/// The key is the address alone, so a caller that holds two images in one map
/// must use one backend per image, or the persistent cache's image digest
/// (contract item 8) once that lands. A refusal is not cached: an address the
/// map could not answer is asked again when the map changes.
#[derive(Debug, Default)]
pub struct CachedTranslatorBackend {
    blocks: std::sync::Mutex<std::collections::BTreeMap<u64, TranslatedBlock>>,
    translations: std::sync::atomic::AtomicUsize,
}

impl CachedTranslatorBackend {
    /// Create a backend with an empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// How many times this backend has actually translated a body.
    ///
    /// A cache is only checkable if a hit and a miss are distinguishable from
    /// outside: this counts the misses, so translating the same address twice and
    /// reading one here is the evidence that the second call was served from the
    /// cache rather than lowered again.
    pub fn translations(&self) -> usize {
        self.translations.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The addresses this backend has translated, in order.
    pub fn addresses(&self) -> Vec<u64> {
        let blocks = self
            .blocks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        blocks.keys().copied().collect()
    }

    /// Translate the body at `entry` from `map`, reusing the block already
    /// produced for that address when there is one.
    pub fn translate_from_map(
        &self,
        map: &CodeMap,
        entry: u64,
    ) -> Result<TranslatedBlock, TranslationError> {
        let mut blocks = self
            .blocks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(block) = blocks.get(&entry) {
            return Ok(block.clone());
        }
        let block = TranslatorBackend::new().translate_from_map(map, entry)?;
        self.translations
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        blocks.insert(entry, block.clone());
        Ok(block)
    }
}

/// Deterministic in-process backend for the documented ARM64 subset.
#[derive(Debug, Default, Clone, Copy)]
pub struct ReferenceBackend;

impl ReferenceBackend {
    /// Create a reference backend.
    pub fn new() -> Self {
        Self
    }
}

impl TranslationBackend for ReferenceBackend {
    fn name(&self) -> &str {
        "reference-arm64-subset"
    }

    fn translate(
        &self,
        request: &TranslationRequest<'_>,
    ) -> Result<TranslatedBlock, TranslationError> {
        if request.code.is_empty() {
            return Err(TranslationError::EmptyInput);
        }
        if !request.code.len().is_multiple_of(4) {
            let offset = request.code.len() / 4 * 4;
            return Err(TranslationError::TruncatedInstruction {
                offset,
                remaining: request.code.len() - offset,
            });
        }

        let mut output = Vec::new();
        for (index, chunk) in request.code.as_chunks::<4>().0.iter().enumerate() {
            let offset = index * 4;
            let word = u32::from_le_bytes(*chunk);
            let instruction = arm64::decode(word, offset)?;
            if !can_emit_native(instruction) {
                break;
            }
            x86_64::emit(&mut output, instruction, offset)?;
            if instruction == arm64::Arm64Instruction::Return {
                return Ok(TranslatedBlock::new(output));
            }
        }

        Ok(TranslatedBlock::interpreted(Arc::new(
            ReferenceInterpreter::compile_at(request.code, request.guest_address)?,
        )))
    }
}

/// Backend that executes every supported instruction through the bounded
/// reference interpreter.
#[derive(Debug, Default, Clone, Copy)]
pub struct InterpreterBackend;

impl InterpreterBackend {
    /// Create an interpreter backend.
    pub fn new() -> Self {
        Self
    }
}

impl TranslationBackend for InterpreterBackend {
    fn name(&self) -> &str {
        "reference-interpreter"
    }

    fn translate(
        &self,
        request: &TranslationRequest<'_>,
    ) -> Result<TranslatedBlock, TranslationError> {
        Ok(TranslatedBlock::interpreted(Arc::new(
            ReferenceInterpreter::compile_at(request.code, request.guest_address)?,
        )))
    }
}

impl InterpreterBackend {
    /// Plan a unit of bodies that call each other.
    pub fn translate_unit(
        &self,
        unit: &TranslationUnit<'_>,
    ) -> Result<TranslatedBlock, TranslationError> {
        Ok(TranslatedBlock::interpreted(Arc::new(
            ReferenceInterpreter::compile_unit(&unit.pairs(), unit.entry())?,
        )))
    }
}

impl TranslatorBackend {
    /// Lower a unit with an explicit emission shape.
    pub fn translate_unit_with_options(
        &self,
        unit: &TranslationUnit<'_>,
        options: crate::translator::Options,
    ) -> Result<TranslatedBlock, TranslationError> {
        let bodies: Vec<crate::translator::UnitBody<'_>> = unit
            .bodies()
            .iter()
            .map(|body| crate::translator::UnitBody {
                address: body.address,
                code: body.code,
            })
            .collect();
        Ok(TranslatedBlock::new(
            crate::translator::translate_unit_with_options(&bodies, unit.entry(), options)?,
        ))
    }

    /// Lower a unit of bodies that call each other into one x86_64 image.
    pub fn translate_unit(
        &self,
        unit: &TranslationUnit<'_>,
    ) -> Result<TranslatedBlock, TranslationError> {
        let bodies: Vec<crate::translator::UnitBody<'_>> = unit
            .bodies()
            .iter()
            .map(|body| crate::translator::UnitBody {
                address: body.address,
                code: body.code,
            })
            .collect();
        Ok(TranslatedBlock::new(crate::translator::translate_unit(
            &bodies,
            unit.entry(),
        )?))
    }
}

/// Backend that lowers straight-line ARM64 instructions directly to x86_64.
///
/// Instructions outside the directly lowerable subset are rejected with
/// [`TranslationError::UnsupportedInstruction`]; this backend never falls back
/// to the interpreter.
#[derive(Debug, Default, Clone, Copy)]
pub struct TranslatorBackend;

impl TranslatorBackend {
    /// Create a translator backend.
    pub fn new() -> Self {
        Self
    }

    /// Translate one body with an explicit emission shape.
    ///
    /// The shape changes the bytes and nothing else: what the block proves is
    /// the same, which is why the differential harness can run either one.
    pub fn translate_with_options(
        &self,
        request: &TranslationRequest<'_>,
        options: crate::translator::Options,
    ) -> Result<TranslatedBlock, TranslationError> {
        Ok(TranslatedBlock::new(
            crate::translator::translate_with_options(
                request.code,
                request.guest_address,
                options,
            )?,
        ))
    }

    /// Translate the body at `entry` from a code map.
    ///
    /// The map is what lets a direct call or branch leave the body being
    /// translated: the bodies it reaches are translated with it, and an address
    /// outside every mapped region is refused by name instead of being followed.
    pub fn translate_from_map(
        &self,
        map: &CodeMap,
        entry: u64,
    ) -> Result<TranslatedBlock, TranslationError> {
        Ok(TranslatedBlock::new(crate::translator::translate_from_map(
            map, entry,
        )?))
    }
}

impl TranslationBackend for TranslatorBackend {
    fn name(&self) -> &str {
        "reference-translator"
    }

    fn translate(
        &self,
        request: &TranslationRequest<'_>,
    ) -> Result<TranslatedBlock, TranslationError> {
        Ok(TranslatedBlock::new(crate::translator::translate(
            request.code,
            request.guest_address,
        )?))
    }
}

/// Uses the translator first and falls back to the bounded interpreter only
/// when the translator reports an unsupported instruction, which today means a
/// word the decoder itself refuses. A decoded instruction the translator
/// refuses on other grounds, such as a branch through a register, is reported
/// to the caller rather than retried on the interpreter.
#[derive(Debug, Default, Clone, Copy)]
pub struct TranslatorInterpreterBackend;

impl TranslatorInterpreterBackend {
    /// Create a translator-first backend with interpreter fallback.
    pub fn new() -> Self {
        Self
    }
}

impl TranslationBackend for TranslatorInterpreterBackend {
    fn name(&self) -> &str {
        "translator-interpreter"
    }

    fn translate(
        &self,
        request: &TranslationRequest<'_>,
    ) -> Result<TranslatedBlock, TranslationError> {
        match TranslatorBackend::new().translate(request) {
            Ok(block) => Ok(block),
            Err(TranslationError::UnsupportedInstruction { .. }) => {
                InterpreterBackend::new().translate(request)
            }
            Err(error) => Err(error),
        }
    }
}

fn can_emit_native(instruction: arm64::Arm64Instruction) -> bool {
    match instruction {
        arm64::Arm64Instruction::Add { rd, rn, rm }
        | arm64::Arm64Instruction::Sub { rd, rn, rm } => rd < 6 && rn < 6 && rm < 6,
        arm64::Arm64Instruction::MovRegister { rd, rm } => rd < 6 && rm < 6,
        arm64::Arm64Instruction::MovImmediate { rd, .. } => rd < 6,
        arm64::Arm64Instruction::Return => true,
        _ => false,
    }
}

/// Adapter symbol an external backend must export.
pub const ADAPTER_SYMBOL_NAME: &str = "oem_translate_function_v1";
/// NUL-terminated form of [`ADAPTER_SYMBOL_NAME`], as passed to `dlsym`.
pub const ADAPTER_SYMBOL: &[u8] = b"oem_translate_function_v1\0";

/// Environment variable that selects an explicit external backend library.
pub const BACKEND_ENV_VAR: &str = "OEM_TRANSLATION_BACKEND";

/// Names probed when no explicit backend is configured.
pub const DEFAULT_BACKEND_CANDIDATES: &[&str] = &[
    "libberberis_arm64.so",
    "libdigitalis_arm64.so",
    "libdigitalis.so",
];

/// Upper bound for a single translated function.
pub const MAX_TRANSLATED_LEN: usize = 1 << 20;

/// Adapter ABI v1:
///
/// ```c
/// int32_t oem_translate_function_v1(const uint8_t* arm64_code,
///                                   size_t arm64_len,
///                                   uint64_t guest_address,
///                                   uint8_t* out,
///                                   size_t out_capacity,
///                                   size_t* out_len);
/// ```
///
/// Returns `0` on success, `1` when the input is outside the backend's
/// supported subset, and any other value for an internal failure. On
/// success the backend writes the x86_64 code to `out` and its length to
/// `out_len`.
type AdapterFn = unsafe extern "C" fn(*const u8, usize, u64, *mut u8, usize, *mut usize) -> i32;

/// A backend loaded from an external shared library through `libloading`.
///
/// The backend is selected explicitly via [`BACKEND_ENV_VAR`] or discovered
/// from [`DEFAULT_BACKEND_CANDIDATES`]. It must export [`ADAPTER_SYMBOL_NAME`].
pub struct DynamicBackend {
    name: String,
    adapter: AdapterFn,
    // Kept alive for as long as the adapter function pointer is used.
    _library: libloading::Library,
}

impl std::fmt::Debug for DynamicBackend {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DynamicBackend")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl DynamicBackend {
    /// Load an external backend from `path` and resolve the adapter symbol.
    ///
    /// # Errors
    ///
    /// Returns [`TranslationError::BackendUnavailable`] when the library
    /// cannot be opened or does not export the adapter symbol.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, TranslationError> {
        let path = path.as_ref();
        let name = path.display().to_string();
        // SAFETY: loading an arbitrary shared library runs its initializers.
        // This is an explicit opt-in through an environment variable or a
        // well-known library name, and the library handle is kept alive for
        // the lifetime of the backend.
        let library = unsafe { libloading::Library::new(path) }.map_err(|error| {
            TranslationError::BackendUnavailable {
                reason: format!("failed to load {name}: {error}"),
            }
        })?;
        // SAFETY: the symbol is looked up by its documented NUL-terminated
        // name and only used after checking that it resolved. The caller of
        // the library is responsible for the library actually implementing
        // the adapter ABI.
        let adapter: libloading::Symbol<'_, AdapterFn> = unsafe { library.get(ADAPTER_SYMBOL) }
            .map_err(|error| TranslationError::BackendUnavailable {
                reason: format!("{name} does not export {ADAPTER_SYMBOL_NAME}: {error}"),
            })?;
        Ok(Self {
            name,
            adapter: *adapter,
            _library: library,
        })
    }

    /// Discover an external backend.
    ///
    /// When [`BACKEND_ENV_VAR`] is set, that library is required and errors
    /// are reported instead of falling back. Otherwise the well-known
    /// library names are probed in order; the first loadable one wins.
    pub fn discover() -> Result<Self, TranslationError> {
        if let Some(path) = std::env::var_os(BACKEND_ENV_VAR) {
            return Self::load(path);
        }
        let mut reasons = Vec::new();
        for candidate in DEFAULT_BACKEND_CANDIDATES {
            match Self::load(candidate) {
                Ok(backend) => return Ok(backend),
                Err(error) => reasons.push(error.to_string()),
            }
        }
        Err(TranslationError::BackendUnavailable {
            reason: format!("no external backend found ({})", reasons.join("; ")),
        })
    }
}

/// Reference-first backend that delegates unsupported instructions to an
/// optional external adapter discovered during initialization.
pub struct HybridBackend {
    reference: ReferenceBackend,
    external: Option<Box<dyn TranslationBackend>>,
}

impl std::fmt::Debug for HybridBackend {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HybridBackend")
            .field(
                "external",
                &self.external.as_ref().map(|backend| backend.name()),
            )
            .finish()
    }
}

impl HybridBackend {
    /// Probe the configured or conventional library names once.
    pub fn discover() -> Result<Self, TranslationError> {
        let external = if std::env::var_os(BACKEND_ENV_VAR).is_some() {
            Some(Box::new(DynamicBackend::discover()?) as Box<dyn TranslationBackend>)
        } else {
            DynamicBackend::discover()
                .ok()
                .map(|backend| Box::new(backend) as Box<dyn TranslationBackend>)
        };
        Ok(Self {
            reference: ReferenceBackend::new(),
            external,
        })
    }

    /// Build a hybrid backend with a known optional dynamic backend.
    pub fn with_external(external: Option<Box<dyn TranslationBackend>>) -> Self {
        Self {
            reference: ReferenceBackend::new(),
            external,
        }
    }
}

impl TranslationBackend for HybridBackend {
    fn name(&self) -> &str {
        "hybrid-reference"
    }

    fn translate(
        &self,
        request: &TranslationRequest<'_>,
    ) -> Result<TranslatedBlock, TranslationError> {
        match self.reference.translate(request) {
            Ok(block) => Ok(block),
            Err(reference_error) => {
                let Some(external) = &self.external else {
                    return Err(reference_error);
                };
                match external.translate(request) {
                    Ok(block) => Ok(block),
                    Err(TranslationError::BackendRejected { .. }) => Err(reference_error),
                    Err(error) => Err(error),
                }
            }
        }
    }
}

impl TranslationBackend for DynamicBackend {
    fn name(&self) -> &str {
        &self.name
    }

    fn translate(
        &self,
        request: &TranslationRequest<'_>,
    ) -> Result<TranslatedBlock, TranslationError> {
        let mut output = vec![0u8; MAX_TRANSLATED_LEN];
        let mut output_len = 0usize;
        // SAFETY: the pointers refer to live buffers of the lengths passed
        // for the duration of the call, and the adapter function pointer was
        // resolved from a library kept alive by `self`.
        let status = unsafe {
            (self.adapter)(
                request.code.as_ptr(),
                request.code.len(),
                request.guest_address,
                output.as_mut_ptr(),
                output.len(),
                &mut output_len,
            )
        };
        match status {
            0 => {
                if output_len == 0 || output_len > output.len() {
                    return Err(TranslationError::BackendFailure {
                        reason: format!(
                            "adapter reported a translated length of {output_len} for a {}-byte buffer",
                            output.len()
                        ),
                    });
                }
                output.truncate(output_len);
                Ok(TranslatedBlock::new(output))
            }
            1 => Err(TranslationError::BackendRejected { status }),
            status => Err(TranslationError::BackendFailure {
                reason: format!("adapter returned status {status}"),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec_mem::ExecutableCode;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn reference_result(words: &[u32], arguments: [u64; 6]) -> u64 {
        let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let block = ReferenceBackend::new()
            .translate(&TranslationRequest {
                code: &code,
                guest_address: 0,
            })
            .unwrap();
        assert!(block.execution_plan().is_none());
        let executable = ExecutableCode::from_code(block.code().unwrap()).unwrap();
        let entry: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 = unsafe {
            // SAFETY: the reference backend emits the supported x86_64 subset
            // following the System V ABI for six guest argument registers.
            std::mem::transmute(executable.as_ptr())
        };
        entry(
            arguments[0],
            arguments[1],
            arguments[2],
            arguments[3],
            arguments[4],
            arguments[5],
        )
    }

    struct StubExternal {
        calls: Arc<AtomicUsize>,
        reject: bool,
    }

    impl TranslationBackend for StubExternal {
        fn name(&self) -> &str {
            "stub-external"
        }

        fn translate(
            &self,
            _request: &TranslationRequest<'_>,
        ) -> Result<TranslatedBlock, TranslationError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if self.reject {
                Err(TranslationError::BackendRejected { status: 1 })
            } else {
                Ok(TranslatedBlock::new(vec![0xc3]))
            }
        }
    }

    #[test]
    fn reference_backend_translates_the_subset() {
        let backend = ReferenceBackend::new();
        // add x0, x0, x1; ret
        let block = backend
            .translate(&TranslationRequest {
                code: &[0x00, 0x00, 0x01, 0x8b, 0xc0, 0x03, 0x5f, 0xd6],
                guest_address: 0x1000,
            })
            .unwrap();
        assert!(!block.code().unwrap().is_empty());
        assert_eq!(backend.name(), "reference-arm64-subset");
    }

    #[test]
    fn reference_backend_reports_unsupported_instructions() {
        let backend = ReferenceBackend::new();
        // an SVE word the engine will never support; ret
        let error = backend
            .translate(&TranslationRequest {
                code: &[0xe0, 0xe3, 0xe0, 0x04, 0xc0, 0x03, 0x5f, 0xd6],
                guest_address: 0,
            })
            .unwrap_err();
        assert!(matches!(
            error,
            TranslationError::UnsupportedInstruction { offset: 0, .. }
        ));
    }

    #[test]
    fn reference_backend_defers_a_body_without_return_to_the_interpreter() {
        let backend = ReferenceBackend::new();
        let block = backend
            .translate(&TranslationRequest {
                code: &[0x00, 0x00, 0x01, 0x8b],
                guest_address: 0,
            })
            .unwrap();
        let plan = block
            .execution_plan()
            .expect("missing RET uses interpreter");
        assert_eq!(
            plan.execute(
                [20, 22, 0, 0, 0, 0],
                &mut crate::GuestMemory::new().unwrap(),
                100
            ),
            Err(TranslationError::InvalidBranchTarget { target: 4 })
        );
    }

    #[test]
    fn interpreter_backend_wraps_reference_interpreter() {
        let backend = InterpreterBackend::new();
        let block = backend
            .translate(&TranslationRequest {
                // add x0, x0, x1; ret
                code: &[0x00, 0x00, 0x01, 0x8b, 0xc0, 0x03, 0x5f, 0xd6],
                guest_address: 0,
            })
            .unwrap();
        assert!(block.code().is_none());
        let plan = block.execution_plan().unwrap();
        assert_eq!(
            plan.execute(
                [20, 22, 0, 0, 0, 0],
                &mut crate::GuestMemory::new().unwrap(),
                100
            ),
            Ok(42)
        );
        assert_eq!(backend.name(), "reference-interpreter");
    }

    #[test]
    fn translator_backend_lowers_straight_line_code_without_interpreter_fallback() {
        let backend = TranslatorBackend::new();
        let block = backend
            .translate(&TranslationRequest {
                // add x0, x0, x1; ret
                code: &[0x00, 0x00, 0x01, 0x8b, 0xc0, 0x03, 0x5f, 0xd6],
                guest_address: 0,
            })
            .unwrap();
        assert!(block.code().is_some());
        assert!(block.execution_plan().is_none());
        assert_eq!(backend.name(), "reference-translator");

        // branch-to-self; ret: decoded into a block, though it would loop if
        // executed.
        let branch = backend
            .translate(&TranslationRequest {
                code: &[0x00, 0x00, 0x00, 0x14, 0xc0, 0x03, 0x5f, 0xd6],
                guest_address: 0,
            })
            .unwrap();
        assert!(branch.code().is_some());
        assert!(branch.execution_plan().is_none());

        // br x0; ret: a branch through a register is still refused, and now the
        // refusal names the mnemonic and the register.
        let error = backend
            .translate(&TranslationRequest {
                code: &[0x00, 0x00, 0x1f, 0xd6, 0xc0, 0x03, 0x5f, 0xd6],
                guest_address: 0,
            })
            .unwrap_err();
        assert_eq!(
            error,
            TranslationError::IndirectCall {
                mnemonic: "BR",
                register: 0,
                offset: 0,
            }
        );
    }

    #[test]
    fn the_cached_backend_translates_an_address_once() {
        // The observable the cache is judged by: the second call for the same
        // address is served from the cache, so the count stays at one while the
        // block comes back equal.
        let mut map = CodeMap::new();
        // stp x29, x30, [sp, #-16]!; bl +12 -> the callee; ldp x29, x30, [sp], #16;
        // ret; movz x0, #123; ret
        map.insert(
            0x1000,
            [
                0xa9bf_7bfd_u32,
                0x9400_0003,
                0xa8c1_7bfd,
                0xd65f_03c0,
                0xd280_0f60,
                0xd65f_03c0,
            ]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
        )
        .expect("one region");

        let backend = CachedTranslatorBackend::new();
        let first = backend.translate_from_map(&map, 0x1000).expect("translate");
        assert_eq!(backend.translations(), 1);
        let second = backend.translate_from_map(&map, 0x1000).expect("translate");
        assert_eq!(
            backend.translations(),
            1,
            "the second call for the same address is a cache hit"
        );
        assert_eq!(first, second, "and it returns the same block");
        assert_eq!(backend.addresses(), vec![0x1000]);

        // A different address is a second translation, not a hit.
        backend.translate_from_map(&map, 0x1010).expect("translate");
        assert_eq!(backend.translations(), 2);
        assert_eq!(backend.addresses(), vec![0x1000, 0x1010]);
    }

    #[test]
    fn the_cached_backend_does_not_cache_a_refusal() {
        // A refusal is the map's answer about an address, not a block: caching it
        // would keep the answer after the map changes.
        let mut map = CodeMap::new();
        map.insert(0x1000, vec![0x00, 0x00, 0x00, 0x14, 0xc0, 0x03, 0x5f, 0xd6])
            .expect("one region");
        let backend = CachedTranslatorBackend::new();
        assert!(backend.translate_from_map(&map, 0x9000).is_err());
        assert!(backend.translate_from_map(&map, 0x9000).is_err());
        assert_eq!(backend.translations(), 0, "nothing was translated");
        assert!(backend.addresses().is_empty(), "and nothing was cached");
    }

    #[test]
    fn translator_interpreter_backend_lowers_a_supported_body() {
        let backend = TranslatorInterpreterBackend::new();
        let translated = backend
            .translate(&TranslationRequest {
                // add x0, x0, x1; ret
                code: &[0x00, 0x00, 0x01, 0x8b, 0xc0, 0x03, 0x5f, 0xd6],
                guest_address: 0,
            })
            .unwrap();
        assert!(translated.code().is_some());
        assert!(translated.execution_plan().is_none());
        assert_eq!(backend.name(), "translator-interpreter");
    }

    #[test]
    fn translator_interpreter_backend_reports_a_word_neither_backend_can_decode() {
        // A word the decoder rejects is not a fallback case. The backend does
        // fall back, the interpreter cannot decode it either, and the error has
        // to reach the caller instead of a block that cannot run.
        let backend = TranslatorInterpreterBackend::new();
        let error = backend
            .translate(&TranslationRequest {
                code: &[0xe0, 0xe3, 0xe0, 0x04], // an SVE word the engine will never support
                guest_address: 0,
            })
            .expect_err("an undecodable word must not produce a block");
        assert!(
            matches!(
                error,
                TranslationError::UnsupportedInstruction {
                    word: 0x04e0_e3e0,
                    offset: 0
                }
            ),
            "unexpected error: {error:?}"
        );
    }

    #[test]
    fn translator_interpreter_backend_propagates_the_indirect_call_refusal() {
        // The fallback exists for words the decoder refuses. A decoded branch
        // through a register is a different case: the interpreter can run it,
        // but the body is still refused, so the caller hears the refusal that
        // names the instruction rather than a block the translator never built.
        let backend = TranslatorInterpreterBackend::new();
        let error = backend
            .translate(&TranslationRequest {
                code: &[0x00, 0x00, 0x1f, 0xd6], // br x0
                guest_address: 0,
            })
            .expect_err("a refused indirect call must not become a block");
        assert_eq!(
            error,
            TranslationError::IndirectCall {
                mnemonic: "BR",
                register: 0,
                offset: 0,
            }
        );
    }

    #[test]
    fn dynamic_backend_reports_a_missing_library() {
        let error = DynamicBackend::load("/nonexistent/libberberis_arm64.so").unwrap_err();
        assert!(matches!(error, TranslationError::BackendUnavailable { .. }));
    }

    #[test]
    fn hybrid_executes_the_reference_subset_without_an_external_backend() {
        let backend = HybridBackend::with_external(None);
        let block = backend
            .translate(&TranslationRequest {
                code: &[
                    0x40, 0x05, 0x80, 0xd2, // movz x0, #42
                    0xc0, 0x03, 0x5f, 0xd6, // ret
                ],
                guest_address: 0,
            })
            .unwrap();
        assert!(block.execution_plan().is_none());
        assert_eq!(backend.name(), "hybrid-reference");
    }

    #[test]
    fn hybrid_delegates_reference_rejections_to_external_backend() {
        let calls = Arc::new(AtomicUsize::new(0));
        let external = Box::new(StubExternal {
            calls: Arc::clone(&calls),
            reject: false,
        });
        let backend = HybridBackend::with_external(Some(external));
        let block = backend
            .translate(&TranslationRequest {
                code: &[
                    0xe0, 0xe3, 0xe0, 0x04, // an SVE word the engine will never support
                    0xc0, 0x03, 0x5f, 0xd6, // ret
                ],
                guest_address: 0,
            })
            .unwrap();
        assert_eq!(block.code(), Some(&[0xc3][..]));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn hybrid_returns_the_reference_error_if_external_rejects_too() {
        let backend = HybridBackend::with_external(Some(Box::new(StubExternal {
            calls: Arc::new(AtomicUsize::new(0)),
            reject: true,
        })));
        let error = backend
            .translate(&TranslationRequest {
                code: &[
                    0xe0, 0xe3, 0xe0, 0x04, // an SVE word the engine will never support
                    0xc0, 0x03, 0x5f, 0xd6, // ret
                ],
                guest_address: 0,
            })
            .unwrap_err();
        assert!(matches!(
            error,
            TranslationError::UnsupportedInstruction {
                word: 0x04e0_e3e0,
                offset: 0
            }
        ));
    }

    #[test]
    fn reference_backend_subtracts_when_destination_aliases_the_right_operand() {
        // sub x0, x1, x0; ret: rd == rm, result is X1 - X0.
        let result = reference_result(&[0xcb00_0020, 0xd65f_03c0], [8, 50, 0, 0, 0, 0]);
        assert_eq!(result, 42);
    }

    #[test]
    fn reference_backend_subtracts_when_destination_aliases_the_left_operand() {
        // sub x0, x0, x1; ret: rd == rn, result is X0 - X1.
        let result = reference_result(&[0xcb01_0000, 0xd65f_03c0], [50, 8, 0, 0, 0, 0]);
        assert_eq!(result, 42);
    }

    #[test]
    fn reference_backend_subtracts_when_all_operands_alias() {
        // sub x0, x0, x0; ret: rd == rn == rm.
        let result = reference_result(&[0xcb00_0000, 0xd65f_03c0], [42, 8, 0, 0, 0, 0]);
        assert_eq!(result, 0);
    }
}
