//! [`I18nConfig`] — the language of whom asks for none.

use nest_rs_config::config;

/// Which language an app speaks to a reader asking for none of its own, settable via
/// `<PREFIX>_I18N__DEFAULT_LOCALE` or pinned through
/// [`I18nModule::for_root`](crate::I18nModule::for_root).
#[config(namespace = "i18n")]
#[derive(Clone, Debug, Default)]
pub struct I18nConfig {
    /// One of the app's languages, as its file is named, `fr`. Unset, it is `en` where the
    /// app speaks it, else its only language; the boot refuses an app speaking several
    /// others.
    pub default_locale: Option<String>,
}
