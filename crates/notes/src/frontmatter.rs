//! Properties at the top of the note: a tolerant subset of YAML, read-only.
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    /// Dates stay as text; whoever uses them decides.
    Text(String),
    List(Vec<Value>),
    Map(BTreeMap<String, Value>),
}

/// Parses a YAML document (also used for `.base` files and embedded base blocks).
pub fn yaml(_text: &str) -> Result<Value, String> {
    Err("not implemented yet".into())
}

/// Splits `---` properties from the text: the YAML and the byte offset where the text begins.
pub fn split(_body: &str) -> (Option<&str>, usize) {
    (None, 0)
}
