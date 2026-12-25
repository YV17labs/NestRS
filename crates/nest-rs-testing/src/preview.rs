//! A mail a test draws for a browser (feature `mail`).

use std::path::PathBuf;

use nest_rs_mail::MailMessage;

/// Draw `mail` on a page a browser opens, and answer where: `mail/WelcomeMail.html` in the target
/// folder, or `mail/WelcomeMail.fr.html` where its HTML says its language.
///
/// The page shows the mail at the width of a computer and of a telephone, its text and its files,
/// and reads itself again every two seconds: a test run at each save shows what its template
/// says now. Nothing is sent, and nothing the mail holds runs on the page.
///
/// ```no_run
/// use nest_rs_mail::mail;
/// use nest_rs_testing::preview;
///
/// #[mail(subject = "Welcome", text = "Hello {name}")]
/// struct WelcomeMail {
///     name: &'static str,
/// }
///
/// let mail = WelcomeMail { name: "Ada" }.to("ada@acme.test")?;
/// assert!(preview(&mail).ends_with("mail/WelcomeMail.html"));
/// # Ok::<(), nest_rs_mail::MailError>(())
/// ```
pub fn preview(mail: &MailMessage) -> PathBuf {
    nest_rs_mail::__private::preview(mail).expect("a mail is drawn in the target folder")
}
