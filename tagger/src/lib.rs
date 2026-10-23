//! The structure tagger's view of a parse, shared by the product and the grader: the parser's lines
//! labels carried onto a candidate, and decoding of labels back into units with parents by the
pub mod alignment;
pub mod graph;
pub mod labels;
#[cfg(feature = "onnx")]
pub mod onnx;
pub mod rows;
pub mod state;
pub mod text_diff;
