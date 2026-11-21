//! What a legal document's printed line reads as, on its words alone: the readers the structure inference and the PDF
//! parser's stages share, kept apart from the inference so a stage that reads a line compiles against these alone.

pub mod analysis;
pub mod digits;
pub mod judgment;
pub mod numbered_paragraphs;
pub mod statute;
pub mod transcript;
