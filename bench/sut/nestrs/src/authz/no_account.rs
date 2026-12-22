use nest_rs::core::AmbientValue;

/// Who signs in: nobody, since the contract holds no account and every caller is a visitor.
#[derive(Clone)]
pub enum NoAccount {}

impl AmbientValue for NoAccount {}
