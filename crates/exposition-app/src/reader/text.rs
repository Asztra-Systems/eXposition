//! The text of a page, which the workspace reads for everybody.

pub use exposition_workspace::tex::text::*;

#[cfg(test)]
pub mod tests {
    pub use exposition_workspace::tex::text::typeset;
}
