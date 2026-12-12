use std::borrow::Cow;

use nest_rs_config::FromSetting;

/// What an `s3://` store's requests are signed with, as
/// `<PREFIX>_STORAGE__CREDENTIALS` says it: `static` or `chain`. No credential
/// is chosen for the deployment: an unset pair under `static` refuses the
/// boot, and a static credential set beside `chain` does too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StorageCredentials {
    /// The pair the namespace holds, with its session token when it has one.
    #[default]
    Static,
    /// What the AWS default chain resolves from the deployment's own
    /// variables, never a `.env` file's: the first source they name, in the
    /// order of AWS's SDKs — the `AWS_ACCESS_KEY_ID` pair, a web identity, a
    /// container's role, the EC2 instance's over IMDSv2 — a source named by
    /// half refused naming the variable missing.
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
