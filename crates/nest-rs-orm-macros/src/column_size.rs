//! `length`, `precision` and `scale` — how much a column says it holds at most.

use nest_rs_codegen::{Arg, Refusals};
use proc_macro2::{Span, TokenStream};
use quote::quote_spanned;
use syn::{Expr, Type};

/// What the three words of a `#[column]` say.
#[derive(Default)]
pub(crate) struct ColumnSize {
    /// Where the first of them is written.
    at: Option<Span>,
    length: Option<Expr>,
    precision: Option<Expr>,
    scale: Option<Expr>,
}

impl ColumnSize {
    /// Read `arg`, which is one of the three.
    pub(crate) fn read(&mut self, arg: &Arg<'_>) -> syn::Result<()> {
        let said = arg.expr()?;
        self.at.get_or_insert(arg.ident().span());
        let word = match arg.key() {
            "length" => &mut self.length,
            "precision" => &mut self.precision,
            _ => &mut self.scale,
        };
        *word = Some(said);
        Ok(())
    }

    /// The call making a size of them, for a column whose field is a `ty`: a refusal of it stands
    /// where the first is written.
    pub(crate) fn of(self, ty: &Type, refusals: &mut Refusals) -> Option<TokenStream> {
        let written = self.at?;
        let at = Span::call_site().located_at(written);
        let made = match (self.length, self.precision, self.scale) {
            (Some(most), None, None) => quote_spanned!(at=> length::<#ty>(#most)),
            (None, Some(precision), Some(scale)) => {
                quote_spanned!(at=> digits::<#ty>(#precision, #scale))
            }
            _ => {
                let why = "#[column] says the `length` of a text, or the `precision` and the \
                           `scale` of a `Decimal`, together";
                refusals.push(syn::Error::new(written, why));
                return None;
            }
        };
        Some(quote_spanned!(at=> ::nest_rs_database::__private::ColumnSize::#made))
    }
}
