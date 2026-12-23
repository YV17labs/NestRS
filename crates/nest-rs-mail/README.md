# nest-rs-mail

Mail for NestRS: a mail is a struct under `#[mail(subject = "…", text = "…")]`, whose placeholders are its fields, checked at compile time. An injectable `Mailer` sends it at once by SMTP over verified TLS — STARTTLS or implicit TLS — and answers whether a failure is permanent; pushed on the queue from a unit of work, it commits with that unit, survives a crash and is retried by the queue, at least once. No address, subject, text or credential reaches a log line, an error or a span.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features mail
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path — a decorator's expansion roots itself at `nest_rs::…`.

[Documentation](https://nestrs.dev/7.x/mail/) · [GitHub](https://github.com/YV17labs/NestRS)
