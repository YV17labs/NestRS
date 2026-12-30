//! A `t!` call, read one way by every macro meeting one: `t!` itself, `#[mail]` and
//! `#[validate(…)]`.

use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::{Expr, ExprMacro, Ident, LitStr, Token};

/// `t!("orders.confirmed", id = order.id, locale = reader)`.
pub struct SentenceCall {
    /// The sentence's key.
    pub key: LitStr,
    /// Each value it says, by name.
    pub values: Vec<(Ident, Expr)>,
    /// The language it names.
    pub locale: Option<Expr>,
}

impl SentenceCall {
    /// What `call` says, where it is a `t!`.
    pub fn of(call: &ExprMacro) -> Option<syn::Result<Self>> {
        let name = call.mac.path.segments.last()?;
        (name.ident == "t").then(|| call.mac.parse_body())
    }
}

impl Parse for SentenceCall {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let key = input.parse::<LitStr>().map_err(|error| {
            syn::Error::new(
                error.span(),
                "t! takes the key of a sentence, written here, then the values it says, \
                 e.g. `t!(\"orders.confirmed\", id = order.id)`: a sentence chosen while \
                 running is a `match`, one `t!` an arm",
            )
        })?;
        let mut call = Self {
            key,
            values: Vec::new(),
            locale: None,
        };
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let name = input.call(Ident::parse_any)?;
            let value = match input.parse::<Option<Token![=]>>()? {
                Some(_) => input.parse::<Expr>()?,
                None => syn::parse_quote!(#name),
            };
            let is_locale = name == "locale";
            let twice = call.values.iter().any(|(given, _)| *given == name)
                || (is_locale && call.locale.is_some());
            if twice {
                return Err(syn::Error::new(
                    name.span(),
                    format!("t! is given `{name}` twice"),
                ));
            }
            if is_locale {
                call.locale = Some(value);
            } else {
                call.values.push((name, value));
            }
        }
        Ok(call)
    }
}
