//! [`Grammar`] — the one reader of a decorator's `key = value` arguments.
//!
//! It refuses a key it does not take ([`unknown_argument`]) and a key written
//! twice ([`duplicate_argument`]) before the closure handed to
//! [`Grammar::parse`] sees a key. The closure reads the value through [`Arg`],
//! which refuses a key written bare ([`needs_a_value`]) when the closure asks
//! for its value. A key whose value the closure leaves unread takes none, and is
//! refused where it is given one.
//!
//! The root `clippy.toml` refuses `syn::meta::parser`,
//! `syn::Attribute::parse_nested_meta` and `syn::MetaList::parse_nested_meta`
//! in its favour.

use proc_macro2::{TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::parse::discouraged::Speculative as _;
use syn::parse::{ParseStream, Parser};
use syn::{Expr, Ident, LitStr, Token};

use crate::args::{duplicate_argument, needs_a_value, require_str_lit, site, unknown_argument};
use crate::refusals::Refusals;

/// One decorator's argument grammar: its name and the keys it takes, in the
/// order its refusals list them.
///
/// A key it does not take and a key written twice are refused before the
/// closure handed to [`parse`](Self::parse) sees a key; a key written bare is
/// refused when the closure reads its value through [`Arg`], and one given a
/// value the closure does not read as taking none. Each refusal is the
/// sentence every framework decorator words it with.
///
/// ```
/// use nest_rs_codegen::{Grammar, duration_millis};
/// use quote::quote;
///
/// const CACHED: Grammar = Grammar::new("cached", &["ttl", "key"]);
///
/// let mut ttl = None;
/// CACHED.parse2(quote!(ttl = "30s"), |arg| {
///     match arg.key() {
///         "ttl" => ttl = Some(duration_millis("cached", Some("ttl"), &arg.expr()?)?),
///         _ => drop(arg.str_lit("users")?),
///     }
///     Ok(())
/// })?;
/// assert_eq!(ttl, Some(30_000));
///
/// let refused = CACHED.parse2(quote!(ttl = "30s", ttl = "1m"), |arg| arg.expr().map(drop));
/// assert_eq!(refused.unwrap_err().to_string(), "#[cached] takes at most one `ttl`");
///
/// let bare = CACHED.parse2(quote!(ttl), |arg| arg.expr().map(drop));
/// assert_eq!(bare.unwrap_err().to_string(), "#[cached] `ttl` needs a value — write `ttl = ...`");
/// # Ok::<(), syn::Error>(())
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Grammar {
    attr: &'static str,
    keys: &'static [&'static str],
    /// The key whose own list these keys are written in — `throttle` for
    /// `throttle(limit = …, window = …)` — named in every sentence as
    /// `parent(key)`, the way the developer wrote it.
    parent: Option<&'static str>,
    /// What a repeat of a key is told beside the shared sentence, where the
    /// grammar has a remedy for it.
    remedies: &'static [(&'static str, &'static str)],
    /// The refusal of a key this grammar does not take but the framework knows
    /// elsewhere — another job member's, the MCP server's own identity — which
    /// is meaningless here rather than misspelled, so it is told whose it is.
    elsewhere: fn(&str) -> Option<String>,
    /// The sentence for a key written bare, given the decorator and the key as
    /// spelled.
    bare: fn(&str, &str) -> String,
    /// The keys that may be written again.
    repeated: &'static [&'static str],
}

/// `grammar`, each of `keys` one it lets be written again.
pub const fn repeating(grammar: Grammar, keys: &'static [&'static str]) -> Grammar {
    Grammar {
        repeated: keys,
        ..grammar
    }
}

/// [`Grammar::parse`], a refused key ending nothing: the reading goes on at the next one,
/// and every refusal is in the error. `whole` is `false` once it cannot: a key that may
/// stand in what is left is unread, never absent.
pub fn parse_each(
    grammar: &Grammar,
    input: ParseStream<'_>,
    whole: &mut bool,
    mut each: impl FnMut(Arg<'_>) -> syn::Result<()>,
) -> syn::Result<()> {
    let (mut written, mut refusals) = (Vec::new(), Refusals::default());
    while !input.is_empty() {
        let ahead = input.fork();
        let read = grammar.argument(input, &mut written, &mut each);
        if refusals.handle(read).is_some() {
            continue;
        }
        // From the key itself, wherever in its value the reading stopped.
        if ahead.parse::<TokenTree>().is_err() || !resumes(&ahead) {
            *whole = false;
            break;
        }
        input.advance_to(&ahead);
    }
    refusals.finish()
}

/// Whether the list reads on past the key just refused, `input` then standing
/// at the next one: over what is written there as a key's value, when a comma
/// or the list's end follows it. A value that reads as no expression, and
/// anything else before that comma, ends the reading.
///
/// The next comma is no boundary by itself: `pick::<A, B>` holds one outside
/// every group, and a key read from `B` would be refused though no one wrote it.
pub fn resumes(input: ParseStream<'_>) -> bool {
    let ahead = input.fork();
    if !skip_value(&ahead) || !(ahead.is_empty() || ahead.parse::<Token![,]>().is_ok()) {
        return false;
    }
    input.advance_to(&ahead);
    true
}

/// Reads past what follows a key's name as its value, `= expression` or
/// `(…)`, or nothing: whether what is there reads as one.
pub fn skip_value(input: ParseStream<'_>) -> bool {
    if input.peek(Token![=]) {
        input
            .parse::<Token![=]>()
            .and_then(|_| input.parse::<Expr>())
            .is_ok()
    } else if input.peek(syn::token::Paren) {
        input.parse::<TokenTree>().is_ok()
    } else {
        true
    }
}

/// No key is known elsewhere.
fn nowhere(_: &str) -> Option<String> {
    None
}

impl Grammar {
    /// `#[attr(…)]`, taking `keys`.
    pub const fn new(attr: &'static str, keys: &'static [&'static str]) -> Self {
        Self {
            attr,
            keys,
            parent: None,
            remedies: &[],
            elsewhere: nowhere,
            bare: needs_a_value,
            repeated: &[],
        }
    }

    /// The same grammar read inside `parent(…)`, so its sentences name a key
    /// as `parent(key)`.
    pub const fn under(self, parent: &'static str) -> Self {
        Self {
            parent: Some(parent),
            ..self
        }
    }

    /// Append each `(key, remedy)` to the repeat sentence of that key —
    /// `version`'s "write one `version = [\"1\", \"2\"]`" — so the refusal stays
    /// the shared one and the grammar's own advice follows it.
    pub const fn with_remedies(self, remedies: &'static [(&'static str, &'static str)]) -> Self {
        Self { remedies, ..self }
    }

    /// Refuse a key outside this grammar with `elsewhere`'s sentence when it
    /// has one, rather than as unknown.
    pub const fn elsewhere(self, elsewhere: fn(&str) -> Option<String>) -> Self {
        Self { elsewhere, ..self }
    }

    /// Word a bare key with `bare(attr, key)` instead of the shared
    /// needs-a-value sentence.
    pub const fn bare(self, bare: fn(&str, &str) -> String) -> Self {
        Self { bare, ..self }
    }

    /// The keys this grammar takes, in declaration order.
    pub const fn keys(&self) -> &'static [&'static str] {
        self.keys
    }

    /// Read `key [= value | (list)], …` off `input` to its end, handing each key
    /// to `each` after refusing it if it is unknown, or written before where the grammar
    /// does not let it repeat.
    ///
    /// After `each` returns, the next token must be a `,` or the end: a value `each` left
    /// unread is refused, the key taking none.
    pub fn parse(
        &self,
        input: ParseStream<'_>,
        mut each: impl FnMut(Arg<'_>) -> syn::Result<()>,
    ) -> syn::Result<()> {
        let mut written: Vec<&'static str> = Vec::new();
        while !input.is_empty() {
            self.argument(input, &mut written, &mut each)?;
        }
        Ok(())
    }

    /// One key, what `each` reads of it, and the comma after it.
    fn argument(
        &self,
        input: ParseStream<'_>,
        written: &mut Vec<&'static str>,
        each: &mut impl FnMut(Arg<'_>) -> syn::Result<()>,
    ) -> syn::Result<()> {
        let ident = self.key_at(input)?;
        let key = self.take(written, &ident)?;
        let (at, value) = (ident.span(), input.cursor());
        each(Arg {
            grammar: *self,
            key,
            ident,
            input,
        })?;
        let given = input.peek(Token![=]) || input.peek(syn::token::Paren);
        if given && input.cursor() == value {
            let site = site(self.attr, Some(&self.spelled(key)));
            return Err(syn::Error::new(at, format!("{site} takes no value")));
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
        Ok(())
    }

    /// [`parse`](Self::parse) over a whole argument token stream — a
    /// decorator's `args`.
    pub fn parse2(
        &self,
        tokens: TokenStream,
        each: impl FnMut(Arg<'_>) -> syn::Result<()>,
    ) -> syn::Result<()> {
        (|input: ParseStream<'_>| self.parse(input, each)).parse2(tokens)
    }

    /// [`parse`](Self::parse) over an attribute's parenthesised arguments —
    /// a marker such as `#[api(…)]` that a decorator reads off a method.
    pub fn parse_attr(
        &self,
        attr: &syn::Attribute,
        each: impl FnMut(Arg<'_>) -> syn::Result<()>,
    ) -> syn::Result<()> {
        attr.parse_args_with(|input: ParseStream<'_>| self.parse(input, each))
    }

    /// Refuse each key in `written` as [`parse`](Self::parse) would — unknown,
    /// or written twice — for a grammar that mixes positional arguments with
    /// keys and so reads its own list: `#[authorize(Update, bind = Service)]`.
    pub fn take_all<'k>(&self, written: impl IntoIterator<Item = &'k Ident>) -> syn::Result<()> {
        let mut taken = Vec::new();
        for ident in written {
            self.take(&mut taken, ident)?;
        }
        Ok(())
    }

    /// The key at the head of `input`, any identifier keywords included —
    /// anything else is refused as an argument this grammar does not take,
    /// named as written.
    fn key_at(&self, input: ParseStream<'_>) -> syn::Result<Ident> {
        if input.peek(Ident::peek_any) {
            return input.call(Ident::parse_any);
        }
        let written: TokenTree = input.parse()?;
        Err(syn::Error::new_spanned(
            &written,
            unknown_argument(self.attr, &written.to_string(), self.keys),
        ))
    }

    /// `ident` as one of this grammar's keys, refused when it is not one or
    /// was written before.
    fn take(&self, written: &mut Vec<&'static str>, ident: &Ident) -> syn::Result<&'static str> {
        let name = ident.unraw().to_string();
        let spelled = self.spelled(&name);
        let Some(key) = self.keys.iter().copied().find(|key| *key == name) else {
            let refusal = (self.elsewhere)(&name)
                .unwrap_or_else(|| unknown_argument(self.attr, &spelled, self.keys));
            return Err(syn::Error::new_spanned(ident, refusal));
        };
        if written.contains(&key) && !self.repeated.contains(&key) {
            let sentence = duplicate_argument(self.attr, &spelled);
            let sentence = match self.remedies.iter().find(|(remedied, _)| *remedied == key) {
                Some((_, remedy)) => format!("{sentence} — {remedy}"),
                None => sentence,
            };
            return Err(syn::Error::new_spanned(ident, sentence));
        }
        written.push(key);
        Ok(key)
    }

    /// `key`, or `parent(key)` inside a parent's list.
    fn spelled(&self, key: &str) -> String {
        match self.parent {
            Some(parent) => format!("{parent}({key})"),
            None => key.to_owned(),
        }
    }

    fn needs_a_value(&self, key: &str) -> String {
        (self.bare)(self.attr, &self.spelled(key))
    }
}

/// One key of a [`Grammar`], handed to the decorator with the stream still at
/// what follows it.
///
/// ```
/// use nest_rs_codegen::Grammar;
///
/// const AUDITED: Grammar = Grammar::new("audited", &["topic"]);
///
/// let refused = AUDITED.parse2(quote::quote!(topic = 7), |arg| arg.str_lit("billing").map(drop));
/// assert_eq!(
///     refused.unwrap_err().to_string(),
///     "#[audited] `topic` takes a string literal, e.g. `topic = \"billing\"`",
/// );
/// ```
pub struct Arg<'a> {
    grammar: Grammar,
    key: &'static str,
    ident: Ident,
    input: ParseStream<'a>,
}

impl<'a> Arg<'a> {
    /// The key, as the grammar declares it — match on it.
    pub fn key(&self) -> &'static str {
        self.key
    }

    /// The key as written, for a span.
    pub fn ident(&self) -> &Ident {
        &self.ident
    }

    /// The stream at what follows the key, for a key that takes a list or
    /// nothing at all.
    pub fn input(&self) -> ParseStream<'a> {
        self.input
    }

    /// The stream past the key's `=`, refused with the shared needs-a-value
    /// sentence when the key was written bare.
    pub fn value(&self) -> syn::Result<ParseStream<'a>> {
        if !self.input.peek(Token![=]) {
            return Err(syn::Error::new(
                self.ident.span(),
                self.grammar.needs_a_value(self.key),
            ));
        }
        self.input.parse::<Token![=]>()?;
        Ok(self.input)
    }

    /// The key's value as an expression.
    pub fn expr(&self) -> syn::Result<Expr> {
        self.value()?.parse()
    }

    /// The key's value as a string literal, refused naming the decorator, the
    /// key and `example`, a value the key takes.
    pub fn str_lit(&self, example: &str) -> syn::Result<LitStr> {
        let value = self.expr()?;
        require_str_lit(
            &value,
            self.grammar.attr,
            &self.grammar.spelled(self.key),
            example,
        )
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    const PROBE: Grammar =
        Grammar::new("probe", &["path", "version"]).with_remedies(&[("version", "write one list")]);

    /// What `PROBE` reads off `tokens`: each key with its value as written, or
    /// the refusal.
    fn read(grammar: Grammar, tokens: TokenStream) -> Result<Vec<(&'static str, String)>, String> {
        let mut read = Vec::new();
        grammar
            .parse2(tokens, |arg| {
                let value = arg.expr()?;
                read.push((arg.key(), quote!(#value).to_string()));
                Ok(())
            })
            .map(|()| read)
            .map_err(|refusal| refusal.to_string())
    }

    #[test]
    fn every_key_is_handed_over_in_order_with_its_value() {
        assert_eq!(
            read(PROBE, quote!(version = "1", path = "/users",)),
            Ok(vec![
                ("version", "\"1\"".to_owned()),
                ("path", "\"/users\"".to_owned())
            ]),
        );
        assert_eq!(read(PROBE, quote!()), Ok(vec![]));
    }

    #[test]
    fn an_unknown_key_is_refused_listing_the_grammar() {
        assert_eq!(
            read(PROBE, quote!(path = "/", pth = "/")),
            Err("unknown #[probe] argument `pth`; expected `path` or `version`".to_owned()),
        );
        assert_eq!(
            read(PROBE, quote!("/users")),
            Err("unknown #[probe] argument `\"/users\"`; expected `path` or `version`".to_owned()),
        );
    }

    #[test]
    fn a_repeated_key_is_refused_with_its_remedy() {
        assert_eq!(
            read(PROBE, quote!(path = "/a", path = "/b")),
            Err("#[probe] takes at most one `path`".to_owned()),
        );
        assert_eq!(
            read(PROBE, quote!(version = "1", version = "2")),
            Err("#[probe] takes at most one `version` — write one list".to_owned()),
        );
    }

    #[test]
    fn a_key_its_grammar_lets_repeat_is_handed_over_each_time() {
        let grammar = repeating(PROBE, &["version"]);
        assert_eq!(
            read(grammar, quote!(version = 1, version = 2)),
            Ok(vec![
                ("version", "1".to_owned()),
                ("version", "2".to_owned())
            ]),
        );
        assert_eq!(
            read(grammar, quote!(path = 1, path = 2)),
            Err("#[probe] takes at most one `path`".to_owned()),
        );
    }

    #[test]
    fn every_refusal_of_one_list_is_said_and_what_stands_beside_it_read() {
        let (mut read, mut whole) = (Vec::new(), true);
        let list = quote!(
            pth = "/a",
            path,
            version = "1",
            version = "2",
            "/b",
            path = "/c"
        );
        let refused = (|input: ParseStream<'_>| {
            parse_each(&PROBE, input, &mut whole, |arg| {
                let value = arg.expr()?;
                read.push((arg.key(), quote!(#value).to_string()));
                Ok(())
            })
        })
        .parse2(list);
        assert!(whole);
        let refused = refused.expect_err("five of them are refused").into_iter();
        let refused: Vec<String> = refused.map(|refusal| refusal.to_string()).collect();
        assert_eq!(read, [("version", "\"1\"".to_owned())]);
        assert_eq!(
            refused,
            [
                "unknown #[probe] argument `pth`; expected `path` or `version`",
                "#[probe] `path` needs a value — write `path = ...`",
                "#[probe] takes at most one `version` — write one list",
                "unknown #[probe] argument `\"/b\"`; expected `path` or `version`",
                "#[probe] takes at most one `path`",
            ]
        );
    }

    #[test]
    fn a_list_that_reads_as_none_past_a_refusal_ends_there_and_says_so() {
        let mut whole = true;
        let list = quote!(path = pick::<A, B> or, version = "1");
        let refused = (|input: ParseStream<'_>| {
            parse_each(&PROBE, input, &mut whole, |arg| arg.expr().map(drop))
        })
        .parse2(list);
        assert_eq!(refused.expect_err("no value").into_iter().count(), 1);
        assert!(!whole);
    }

    #[test]
    fn a_bare_key_needs_a_value() {
        assert_eq!(
            read(PROBE, quote!(path)),
            Err("#[probe] `path` needs a value — write `path = ...`".to_owned()),
        );
    }

    #[test]
    fn keys_a_mixed_grammar_read_itself_are_taken_the_same_way() {
        let keys: Vec<Ident> = vec![syn::parse_quote!(path), syn::parse_quote!(version)];
        assert!(PROBE.take_all(&keys).is_ok());
        let repeated: Vec<Ident> = vec![syn::parse_quote!(path), syn::parse_quote!(path)];
        assert_eq!(
            PROBE
                .take_all(&repeated)
                .map_err(|refusal| refusal.to_string()),
            Err("#[probe] takes at most one `path`".to_owned()),
        );
        let unknown: Vec<Ident> = vec![syn::parse_quote!(via)];
        assert_eq!(
            PROBE
                .take_all(&unknown)
                .map_err(|refusal| refusal.to_string()),
            Err("unknown #[probe] argument `via`; expected `path` or `version`".to_owned()),
        );
    }

    #[test]
    fn a_nested_grammar_names_its_keys_inside_the_parent() {
        let nested = Grammar::new("process", &["limit"]).under("throttle");
        assert_eq!(
            read(nested, quote!(limit)),
            Err(
                "#[process] `throttle(limit)` needs a value — write `throttle(limit = ...)`"
                    .to_owned()
            ),
        );
        assert_eq!(
            read(nested, quote!(limit = 1, limit = 2)),
            Err("#[process] takes at most one `throttle(limit)`".to_owned()),
        );
        assert_eq!(
            read(nested, quote!(limt = 1)),
            Err("unknown #[process] argument `throttle(limt)`; expected `limit`".to_owned()),
        );
    }

    #[test]
    fn an_attributes_arguments_are_read_the_same_way() {
        let attr: syn::Attribute = syn::parse_quote!(#[probe(path = "/a", path = "/b")]);
        let refusal = PROBE
            .parse_attr(&attr, |arg| arg.expr().map(drop))
            .map_err(|refusal| refusal.to_string());
        assert_eq!(refusal, Err("#[probe] takes at most one `path`".to_owned()));
    }

    #[test]
    fn a_key_that_takes_no_value_says_so_where_one_is_given() {
        let nested = PROBE.under("asked");
        for (grammar, list, refused) in [
            (PROBE, quote!(path = "/"), "#[probe] `path` takes no value"),
            (PROBE, quote!(path("/")), "#[probe] `path` takes no value"),
            (
                nested,
                quote!(path = 1),
                "#[probe] `asked(path)` takes no value",
            ),
            (PROBE, quote!(path "/"), "expected `,`"),
        ] {
            let refusal = grammar.parse2(list, |_| Ok(())).expect_err(refused);
            assert_eq!(refusal.to_string(), refused);
        }
    }

    #[test]
    fn what_a_value_leaves_unread_is_refused_rather_than_skipped() {
        let refusal = PROBE.parse2(quote!(path = pick::<A, B> = 1), |arg| {
            arg.value()?.parse::<Ident>().map(drop)
        });
        assert_eq!(refusal.expect_err("unread").to_string(), "expected `,`");
    }

    #[test]
    fn a_job_member_names_another_members_key_and_its_bare_transactional() {
        let every = crate::job::JobDecorator::Every.grammar();
        assert_eq!(
            read(every, quote!(retries = 3)),
            Err("#[every] takes no `retries`: a tick's retry is the next occurrence".to_owned()),
        );
        let bare = read(every, quote!(transactional)).expect_err("bare");
        assert!(
            bare.starts_with(
                "#[every] `transactional` needs a value — write `transactional = true`"
            ),
            "{bare}"
        );
    }
}
