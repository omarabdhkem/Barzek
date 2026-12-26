//! The per-function record a blocker report carries.
//!
//! A report that counts blocked functions per cause can say how many there are
//! and cannot say which ones. That matters because the row is not stable: as
//! soon as the decoder accepts a word, the functions it counted stop being
//! counted under that word, and the only measurement of what the word was worth
//! disappears with the row. The record in this module is what survives that.
//!
//! One [`BlockedFunction`] is one function the translator refused, carrying the
//! library it came from, its symbol, the symbol's offset in the library image
//! and the set of causes the report attributes to the refusal. The set is a set,
//! not a single cause: a function with two causes is not unblocked by fixing
//! one of them, and a record that named only the first would invite exactly that
//! reading.
//!
//! The set may be empty. A function can be blocked with no single word
//! explaining it - the report counts it, the word scan finds nothing - and such a
//! function still has an identity worth keeping, so the record keeps the
//! identity and carries an empty set rather than going missing. A record without
//! a library or a symbol is still refused: that one cannot be found again.
//!
//! The JSON here is written by hand, in the same shape as the rest of the
//! report: this crate carries no serializer, and the report has one writer.

use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Why a record could not be built.
///
/// A record that is missing one of these is not a smaller record, it is one
/// that cannot be used to find the function again, so the constructor refuses it
/// instead of writing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordError {
    /// The record named no library.
    MissingLibrary,
    /// The record named no symbol.
    MissingSymbol,
}

impl std::fmt::Display for RecordError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::MissingLibrary => "a blocked-function record needs a library",
            Self::MissingSymbol => "a blocked-function record needs a symbol",
        };
        formatter.write_str(text)
    }
}

impl std::error::Error for RecordError {}

/// One function the translator refused, named so it can be found again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedFunction {
    library: String,
    symbol: String,
    offset: u64,
    causes: BTreeSet<String>,
}

impl BlockedFunction {
    /// Build a record, or say which part of the identity is missing.
    ///
    /// An empty cause set is allowed: it says the report counts this function as
    /// blocked and the word scan cannot say why, which is a real shape in the
    /// corpus and not a reason to lose the function's name.
    ///
    /// `offset` is the symbol's address in the library image, which is the base
    /// the report's cause examples are written against (`symbol+0x…`), so the
    /// record names both the function and the bytes it was measured on.
    pub fn new(
        library: impl Into<String>,
        symbol: impl Into<String>,
        offset: u64,
        causes: BTreeSet<String>,
    ) -> Result<Self, RecordError> {
        let library = library.into();
        let symbol = symbol.into();
        if library.trim().is_empty() {
            return Err(RecordError::MissingLibrary);
        }
        if symbol.trim().is_empty() {
            return Err(RecordError::MissingSymbol);
        }
        Ok(Self {
            library,
            symbol,
            offset,
            causes,
        })
    }

    /// The library the function was read from.
    pub fn library(&self) -> &str {
        &self.library
    }

    /// The function's symbol.
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// The symbol's address in the library image.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Whether the report counted this function without a cause to name.
    pub fn is_unattributed(&self) -> bool {
        self.causes.is_empty()
    }

    /// Every cause the report attributes to this refusal, in sorted order.
    pub fn causes(&self) -> &BTreeSet<String> {
        &self.causes
    }

    /// The record as one JSON object, with its fields in a fixed order.
    pub fn to_json(&self) -> String {
        let causes: Vec<String> = self.causes.iter().map(|cause| quote(cause)).collect();
        format!(
            "{{\"library\": {}, \"symbol\": {}, \"offset\": {}, \"causes\": [{}]}}",
            quote(&self.library),
            quote(&self.symbol),
            self.offset,
            causes.join(", ")
        )
    }
}

/// The records as the JSON array the report carries, one record per line.
pub fn json_array(records: &[BlockedFunction]) -> String {
    let mut out = String::from("[\n");
    for (index, record) in records.iter().enumerate() {
        let _ = writeln!(
            out,
            "    {}{}",
            record.to_json(),
            if index + 1 == records.len() { "" } else { "," }
        );
    }
    out.push_str("  ]");
    out
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", other as u32);
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn causes(values: &[&str]) -> BTreeSet<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn a_record_carries_its_identity_and_its_whole_cause_set() {
        let record = BlockedFunction::new(
            "libc.so.6",
            "memcpy",
            0x1234,
            causes(&["system call (SVC)", "indirect branch or call (BR/BLR)"]),
        )
        .expect("a record with every field");
        assert_eq!(record.library(), "libc.so.6");
        assert_eq!(record.symbol(), "memcpy");
        assert_eq!(record.offset(), 0x1234);
        assert_eq!(
            record.causes().len(),
            2,
            "both causes survive, not only the first"
        );
    }

    #[test]
    fn a_record_without_an_identity_is_refused() {
        assert_eq!(
            BlockedFunction::new("", "memcpy", 0, causes(&["a"])),
            Err(RecordError::MissingLibrary)
        );
        assert_eq!(
            BlockedFunction::new("libc.so.6", "  ", 0, causes(&["a"])),
            Err(RecordError::MissingSymbol)
        );
        assert_eq!(
            RecordError::MissingSymbol.to_string(),
            "a blocked-function record needs a symbol"
        );
    }

    #[test]
    fn a_blocked_function_with_no_cause_keeps_its_identity() {
        // The corpus has functions the report counts as blocked and the word
        // scan cannot explain. They are still functions, so the record keeps
        // their name and carries an empty set.
        let record = BlockedFunction::new("libc.so.6", "cnd_init", 0x1234, causes(&[]))
            .expect("a record with an identity and no cause");
        assert!(record.is_unattributed());
        assert_eq!(
            record.to_json(),
            "{\"library\": \"libc.so.6\", \"symbol\": \"cnd_init\", \"offset\": 4660, \
             \"causes\": []}"
        );
    }

    #[test]
    fn a_record_serializes_with_a_sorted_cause_set_and_escaped_names() {
        let record = BlockedFunction::new(
            "libc.so.6",
            "odd\"name\\",
            16,
            causes(&["z cause", "a cause"]),
        )
        .expect("a record with every field");
        assert_eq!(
            record.to_json(),
            "{\"library\": \"libc.so.6\", \"symbol\": \"odd\\\"name\\\\\", \"offset\": 16, \
             \"causes\": [\"a cause\", \"z cause\"]}"
        );
    }

    #[test]
    fn the_array_is_empty_or_one_record_per_line() {
        assert_eq!(json_array(&[]), "[\n  ]");
        let first = BlockedFunction::new("libc.so.6", "one", 0, causes(&["a"])).unwrap();
        let second = BlockedFunction::new("libz.so.1", "two", 4, causes(&["b"])).unwrap();
        assert_eq!(
            json_array(&[first, second]),
            "[\n    {\"library\": \"libc.so.6\", \"symbol\": \"one\", \"offset\": 0, \
             \"causes\": [\"a\"]},\n    {\"library\": \"libz.so.1\", \"symbol\": \"two\", \
             \"offset\": 4, \"causes\": [\"b\"]}\n  ]"
        );
    }
}
