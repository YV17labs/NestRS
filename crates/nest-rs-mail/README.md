# nest-rs-mail

Mail for NestRS: a mail is a struct under `#[mail(subject = "…", html)]`, written in the HTML file beside it, whose placeholders are its fields, checked at compile time, and whose other fields are the files it carries, made by the app or read from its storage. It is written in each language its readers read, and carries the images it shows. Its styles are written on its elements, its plain text is read off the page, and a value is words wherever it stands. It writes a one-click unsubscribe link, the thread it answers in and any header of the app's. An injectable `Mailer` sends it at once by SMTP over verified TLS — STARTTLS or implicit TLS — or through a transport of the app's own, and answers whether a failure is permanent; pushed on the queue from a unit of work, it commits with that unit, survives a crash and is retried by the queue, at least once. A mail is signed with DKIM where the app sets a key, the server is signed in to with a password or an OAuth token, an app opens several mailers and one takes over from another, and events tell how each mail ended. In development, a folder keeps each mail as a page to open in place of sending it. No address, subject, text or credential reaches a log line, an error or a span.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features mail
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path — a decorator's expansion roots itself at `nest_rs::…`.

[Documentation](https://nestrs.dev/7.x/mail/) · [GitHub](https://github.com/YV17labs/NestRS)
