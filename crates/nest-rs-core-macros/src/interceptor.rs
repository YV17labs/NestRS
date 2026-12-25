use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use syn::spanned::Spanned;
use syn::{Expr, Type};

use nest_rs_codegen::__private::{
    key_as_written, parse_provider_host, takes_value, type_label, unknown_value,
};

use crate::injectable::{InjectableScope, provider};

pub(crate) fn interceptor(args: TokenStream, input: TokenStream) -> TokenStream {
    let expanded = parse_view(args.into()).and_then(|view| {
        let item = parse_provider_host(input.into())?;
        let view = view.map_or_else(|| quote!(::nest_rs_core::EveryEdge), |view| quote!(#view));
        let registered = quote! {
            ::nest_rs_core::__private::register_interceptor::<#view, Self>(builder)
        };
        provider(item, InjectableScope::Singleton, registered)
    });
    match expanded {
        Ok(expanded) => expanded.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

const INTERCEPTOR: nest_rs_codegen::Grammar =
    nest_rs_codegen::Grammar::new("interceptor", &["stage", "view"]).elsewhere(known_elsewhere);

/// The refusal of the stage the attribute does not declare, bare or spelled:
/// both ways an interceptor is declared for more than one host, each naming the
/// `view` written.
fn handler_stage(view: Option<&Type>) -> String {
    let (keyed, listed) = match view.map(type_label) {
        Some(view) => (format!(", view = {view}"), format!(", {view}")),
        None => (String::new(), String::new()),
    };
    format!(
        "#[interceptor] declares what a module brings around the guards: write \
         `#[interceptor(stage = unit{keyed})]`. An app-wide interceptor at the handler stage is \
         the root's: write `#[injectable]` on the struct and list it in \
         `GlobalInterceptors<(…){listed}>`, in the providers of the module the app boots"
    )
}

/// `priority` is the old HTTP attribute's key: here an interceptor orders
/// itself through `#[derive(Layer)]`'s `#[layer(priority = …)]`.
fn known_elsewhere(key: &str) -> Option<String> {
    (key == "priority").then(|| {
        "#[interceptor] takes no `priority`: an interceptor orders itself within its stage \
         through `Layer::priority` — derive `Layer` with `#[layer(priority = …)]`"
            .to_owned()
    })
}

/// What `#[interceptor(…)]` takes: `stage = unit`, always, and the `view` of
/// the one edge whose units it runs around, every edge's where it is absent.
fn parse_view(args: TokenStream2) -> syn::Result<Option<Type>> {
    let mut view = None;
    // Where the attribute says no `stage = unit`, refused once its view is read.
    let mut unstaged = Some(Span::call_site());
    INTERCEPTOR.parse2(args, |arg| {
        if arg.key() == "view" {
            view = Some(arg.value()?.parse::<Type>().map_err(|stopped| {
                syn::Error::new(
                    stopped.span(),
                    takes_value(
                        "interceptor",
                        Some("view"),
                        "the view its `impl` names, e.g. `view = HttpView`",
                    ),
                )
            })?);
            return Ok(());
        }
        let value = arg.expr()?;
        let refused = |written: &str| {
            syn::Error::new_spanned(
                &value,
                unknown_value("interceptor", "stage", written, &["unit"]),
            )
        };
        let Expr::Path(path) = &value else {
            return Err(refused(&quote!(#value).to_string()));
        };
        unstaged = match key_as_written(&path.path).as_str() {
            "unit" => None,
            "handler" => Some(value.span()),
            other => return Err(refused(other)),
        };
        Ok(())
    })?;
    match unstaged {
        Some(at) => Err(syn::Error::new(at, handler_stage(view.as_ref()))),
        None => Ok(view),
    }
}
