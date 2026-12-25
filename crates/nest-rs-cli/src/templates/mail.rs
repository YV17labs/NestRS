//! **Mail** templates — what `g mail` writes: the mail, the HTML it is written in beside it and a
//! test that draws it; and with `--layout`, what stands around each of them.
//!
//! What a mail's HTML reads keeps its spaces, `{{ name }}`, which no placeholder of a renderer has.

pub(crate) const MAIL: &str = r#"use nest_rs::mail::mail;

#[mail(subject = "{{subject}}", html)]
pub struct {{pascal}}Mail {
    pub name: String,
    pub link: String,
}

#[cfg(test)]
mod tests {
    use nest_rs::testing::preview;

    use super::*;

    #[test]
    fn its_button_leads_to_the_link() {
        let link = "https://example.com/";
        let mail = {{pascal}}Mail {
            name: "Ada".into(),
            link: link.into(),
        };
        let mail = mail.to("ada@example.com").expect("a mail");
        preview(&mail);
        assert_eq!(mail.link("Open it").as_deref(), Some(link));
    }
}
"#;

pub(crate) const HTML: &str = r#"<h1>{{subject}}</h1>
<p>Hello {{ name }},</p>
<p>What this mail says.</p>
<p><a class="button" href="{{ link }}">Open it</a></p>
"#;

pub(crate) const LAYOUT: &str = r#"<style>
  :root { --brand: #2563eb; }
  .head { padding: 0 0 24px; font-size: 20px; }
  .head a { font-weight: 600; text-decoration: none; }
</style>
<div class="head">
  <a href="https://example.com">{{product}}</a>
</div>
<div class="card">
{{ content }}
</div>
"#;
