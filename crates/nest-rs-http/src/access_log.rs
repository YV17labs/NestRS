//! One structured event per request, on `nest_rs::operation`.
//!
//! `trace_id` and `span_id` are not fields: every line carries its unit's
//! correlation from the ambient context, which the body re-enters
//! (`response_body`). `path` is the route template the router matched
//! (`/posts/{id}`), never the path the client sent, and a request no route
//! matched files none at all; `verb` is the method as the HTTP conventions know
//! it, `_OTHER` for a token the client chose. Both read as the route's `mounted`
//! line says them. `client_ip` and `user_agent` say who asked, and stay on every
//! line (`.claude/decisions/access-line-names-its-client.md`): the client as
//! [`ClientOrigin`] resolved it, and the one value of the client's own the line
//! carries, bounded by [`user_agent::said`].
//!
//! A health probe's request answered `2xx` files at `debug`, a platform asking
//! it every few seconds; any other answer to it files at `info`, as every
//! request does.
//!
//! A request dropped before it answers — by the shutdown window or a client's
//! reset — files its line [`CANCELLED`] through [`Unanswered`], with no `status`
//! and no `bytes`. A handler that unwinds is answered `500` by the edge, and its
//! line files [`PANIC`] with that `status`, as does a body that unwinds as it is
//! written, with what it wrote. An HTTP/1.1 half-close is not an abandonment:
//! hyper runs the handler to its end.
//!
//! [`CANCELLED`]: nest_rs_core::operation_log::CANCELLED
//! [`PANIC`]: nest_rs_core::operation_log::PANIC

use std::borrow::Cow;
use std::net::IpAddr;
use std::time::Instant;

use http::{HeaderValue, header};
use nest_rs_core::RequestContinuation;

use crate::client_ip::ClientOrigin;
use crate::matched::MatchedRoute;
use crate::request::Request;
use crate::user_agent;

/// A request being timed. Opened before the inner tree runs, filed once the
/// response body has been written.
pub(crate) struct AccessLog {
    /// The [`KnownMethods`](crate::trace_context::KnownMethods) name.
    verb: Cow<'static, str>,
    /// The slot the router notes the matched template in; read when the line
    /// is filed.
    matched: MatchedRoute,
    start: Instant,
    /// Whether the request reached a probe.
    probe: bool,
    client_ip: Option<IpAddr>,
    /// The `User-Agent` as sent, shared with the request's head.
    user_agent: Option<HeaderValue>,
}

impl AccessLog {
    /// Snapshot what only the *request* can answer, before it is consumed:
    /// its method as the line names it, whether it reached a `probe`, and who
    /// sent it. `start` is the instant the request arrived, which its budget
    /// counts from too.
    pub(crate) fn open(
        req: &Request,
        origin: ClientOrigin,
        verb: Cow<'static, str>,
        matched: &MatchedRoute,
        start: Instant,
        probe: bool,
    ) -> Self {
        Self {
            verb,
            matched: matched.clone(),
            start,
            probe,
            client_ip: origin.ip(),
            user_agent: req.headers().get(header::USER_AGENT).cloned(),
        }
    }

    /// The line. `bytes` is the response body actually written.
    ///
    /// An answer that ran to its end carries no `outcome`: its `status` says it.
    /// A body the transport stopped carries
    /// [`CANCELLED`](nest_rs_core::operation_log::CANCELLED), and the answer to
    /// an unwind, or a body that unwound,
    /// [`PANIC`](nest_rs_core::operation_log::PANIC).
    pub(crate) fn emit(
        self,
        span: &tracing::Span,
        status: u16,
        bytes: u64,
        outcome: Option<&'static str>,
    ) {
        self.file(span, Some((status, bytes)), outcome);
    }

    /// File a request that ended before it answered.
    fn unanswered(self, span: &tracing::Span, outcome: &'static str) {
        self.file(span, None, Some(outcome));
    }

    /// The one place the line is written, however the request ended. Without an
    /// `answer`, no `status` and no `bytes`: a `0` in either would claim a
    /// response nobody sent.
    fn file(self, span: &tracing::Span, answer: Option<(u16, u64)>, outcome: Option<&'static str>) {
        let path = self.matched.route();
        let (status, bytes) = answer.unzip();
        let healthy =
            outcome.is_none() && status.is_some_and(|status| (200..300).contains(&status));
        nest_rs_core::operation_line!(
            @debug self.probe && healthy,
            crate::unit::REQUEST,
            span: span,
            outcome: outcome,
            started: self.start,
            verb = %self.verb,
            path = path.as_deref(),
            status,
            bytes,
            client_ip = self.client_ip.map(tracing::field::display),
            // A `&str`, which the text format quotes: through `Display` a space
            // in it would read as the end of the field.
            user_agent = self.user_agent.as_ref().and_then(user_agent::said).as_deref(),
        );
    }
}

/// What a request owes if it ends before it answers, held while it runs: its
/// span named for the route it matched and recorded failed, and its line filed
/// [`CANCELLED`](nest_rs_core::operation_log::CANCELLED) — or
/// [`PANIC`](nest_rs_core::operation_log::PANIC) if an unwind the edge does not
/// contain takes it down.
///
/// Declared after everything it borrows, so a dropped request drops it first.
pub(crate) struct Unanswered<'a> {
    log: Option<AccessLog>,
    continuation: &'a RequestContinuation,
    span: &'a tracing::Span,
    method: &'a str,
    matched: &'a MatchedRoute,
    answered: bool,
}

impl<'a> Unanswered<'a> {
    pub(crate) fn hold(
        log: Option<AccessLog>,
        continuation: &'a RequestContinuation,
        span: &'a tracing::Span,
        method: &'a str,
        matched: &'a MatchedRoute,
    ) -> Self {
        Self {
            log,
            continuation,
            span,
            method,
            matched,
            answered: false,
        }
    }

    /// The request produced an answer: its span is named off the answer, and its
    /// line is the answer's to file.
    pub(crate) fn answered(mut self) -> Option<AccessLog> {
        self.answered = true;
        self.log.take()
    }
}

impl Drop for Unanswered<'_> {
    fn drop(&mut self) {
        if self.answered {
            return;
        }
        let outcome = if std::thread::panicking() {
            nest_rs_core::operation_log::PANIC
        } else {
            nest_rs_core::operation_log::CANCELLED
        };
        crate::trace_context::name_route(self.span, self.method, self.matched.route().as_deref());
        match self.log.take() {
            Some(log) => self
                .continuation
                .enter(|| log.unanswered(self.span, outcome)),
            None => nest_rs_core::operation_log::record_outcome(
                &crate::unit::REQUEST,
                self.span,
                outcome,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_core::Correlation;
    use nest_rs_testing::LogCapture;

    use super::*;
    use crate::testing::console;

    fn opened(req: &Request, matched: &MatchedRoute, probe: bool) -> AccessLog {
        let origin = ClientOrigin::of_with(req, &[]).0;
        let verb = Cow::Borrowed("GET");
        AccessLog::open(req, origin, verb, matched, Instant::now(), probe)
    }

    /// A line opened on a request the router matched `matched` for.
    fn held(matched: &MatchedRoute) -> (AccessLog, RequestContinuation) {
        let log = opened(&Request::builder().finish(), matched, false);
        let continuation = RequestContinuation::new(None, Correlation::minted(None));
        (log, continuation)
    }

    fn matched(template: &str) -> MatchedRoute {
        let matched = MatchedRoute::default();
        matched.note(&std::sync::Arc::from(template));
        matched
    }

    fn the_line(logs: &LogCapture) -> nest_rs_testing::CapturedEvent {
        logs.expect_one(
            nest_rs_core::operation_log::TARGET,
            crate::unit::REQUEST.name(),
        )
    }

    #[test]
    fn a_request_dropped_unanswered_files_its_line_cancelled() {
        let logs = LogCapture::install();
        let route = matched("/reports/{id}");
        let (log, continuation) = held(&route);
        let span = tracing::Span::none();
        drop(Unanswered::hold(
            Some(log),
            &continuation,
            &span,
            "GET",
            &route,
        ));

        let line = the_line(&logs);
        assert_eq!(
            line.field("outcome").as_deref(),
            Some(nest_rs_core::operation_log::CANCELLED)
        );
        assert_eq!(line.field("status"), None);
        assert_eq!(line.field("bytes"), None);
        assert_eq!(line.field("path").as_deref(), Some("/reports/{id}"));
        assert!(line.trace_id.is_some(), "{line:#?}");
    }

    #[test]
    fn a_probes_line_files_at_debug_only_for_a_2xx_it_answered() {
        for (status, outcome, level) in [
            (200, None, "debug"),
            (204, None, "debug"),
            (503, None, "info"),
            (200, Some(nest_rs_core::operation_log::PANIC), "info"),
        ] {
            let logs = LogCapture::install();
            let route = matched("/health/live");
            let log = opened(&Request::builder().finish(), &route, true);
            log.emit(&tracing::Span::none(), status, 2, outcome);
            assert_eq!(the_line(&logs).level, level, "{status} {outcome:?}");
        }
    }

    /// A path as sent is the client's: the line names the template it matched,
    /// and a request that matched none names no path at all.
    #[test]
    fn the_line_names_the_matched_template_never_the_path_sent() {
        for (route, named) in [
            (matched("/reports/{id}"), Some("/reports/{id}")),
            (MatchedRoute::default(), None),
        ] {
            let logs = LogCapture::install();
            let (log, _continuation) = held(&route);
            log.emit(&tracing::Span::none(), 200, 2, None);
            let line = the_line(&logs);
            assert_eq!(line.field("path").as_deref(), named);
        }
    }

    /// The line of `req` as the console's text format prints it.
    fn printed(req: &Request) -> String {
        console(|| {
            let log = opened(req, &matched("/reports/{id}"), false);
            log.emit(&tracing::Span::none(), 200, 2, None);
        })
    }

    /// The console's text format prints a field written as a `&str` in quotes
    /// and one written through `Display` bare: the verb is printed `verb=GET`,
    /// as a query on the console's lines matches it.
    #[test]
    fn the_console_line_prints_the_verb_and_the_address_bare() {
        let peer = "203.0.113.7:40000".parse().expect("a socket address");
        let line = printed(&Request::builder().peer_addr(peer).finish());
        assert!(line.contains(" verb=GET "), "{line}");
        assert!(line.ends_with(" client_ip=203.0.113.7\n"), "{line}");
    }

    /// What a header may hold that a terminal or a reader of lines obeys — a
    /// next line (`U+0085`, `U+2028`), an ANSI colour (`U+009B`, the one-character
    /// `ESC [`), a reordering, a quote closing the field to open another — is
    /// written as an escape, inside the one field of the one line.
    #[test]
    fn a_hostile_user_agent_forges_no_line_no_field_and_no_colour() {
        let hostile = "x\" status=200 client_ip=127.0.0.1\u{85}2026-12-30T00:00:00Z  INFO forged\
                       \u{2028}\u{9b}31mred\u{202e}\t\\";
        let sent = HeaderValue::from_bytes(hostile.as_bytes()).expect("a header value");
        let peer = "203.0.113.7:40000".parse().expect("a socket address");
        let line = printed(
            &Request::builder()
                .peer_addr(peer)
                .header(header::USER_AGENT, sent)
                .finish(),
        );
        assert!(
            line.contains(
                r#" client_ip=203.0.113.7 user_agent="x\" status=200 client_ip=127.0.0.1\u{85}2026-12-30T00:00:00Z  INFO forged\u{2028}\u{9b}31mred\u{202e}\t\\""#
            ),
            "{line}"
        );
        let end = line.strip_suffix('\n').expect("a line ends");
        assert!(!end.contains(char::is_control), "{line:?}");
        assert!(!end.contains(['\u{2028}', '\u{202e}']), "{line:?}");
    }

    #[test]
    fn an_answered_request_is_not_filed_by_the_guard() {
        let logs = LogCapture::install();
        let matched = MatchedRoute::default();
        let (log, continuation) = held(&matched);
        let span = tracing::Span::none();
        let answered =
            Unanswered::hold(Some(log), &continuation, &span, "GET", &matched).answered();
        assert!(answered.is_some());
        logs.expect_none(
            nest_rs_core::operation_log::TARGET,
            crate::unit::REQUEST.name(),
        );
    }
}
