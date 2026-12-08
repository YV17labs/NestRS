use std::borrow::Cow;

use nest_rs_config::FromSetting;

/// What an `s3://` store's requests are signed with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StorageCredentials {
    /// The pair the namespace holds, with its session token when it has one.
    #[default]
    Static,
    /// What the AWS default chain resolves from the deployment.
    Chain,
}

impl StorageCredentials {
    /// The word the deployment sets it with.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Chain => "chain",
        }
    }
}

/// `static` or `chain`, as written.
impl FromSetting for StorageCredentials {
    fn from_setting(text: &str) -> Result<Self, Cow<'static, str>> {
        match text {
            "static" => Ok(Self::Static),
            "chain" => Ok(Self::Chain),
            _ => Err("is neither `static` nor `chain`".into()),
        }
    }
}
