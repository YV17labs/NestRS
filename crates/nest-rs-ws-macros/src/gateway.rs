//! `#[gateway]` — struct decorator: construction, `PATH`/`VERSION` and the layers
//! `#[messages]` reads, the guards of its upgrade and of its messages among them.

use nest_rs_codegen::__private::pair;
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::LitStr;

use nest_rs_codegen::__private::layers::{LayerScope, Layers, take_layers};
use nest_rs_codegen::__private::versioning;
use nest_rs_codegen::__private::{
    InjectableBody, MountPath, build_injectable_body, exception_filter_specs,
    from_container_method, guard_capability_bounds, host_meta_fn, injected_keys_with_layers,
    injected_names_with_layers, injected_optional_fns, injected_remedies_fn, interceptor_specs,
    layer_deps, missing_argument, reject_path, scoped_specs, takes_value,
};

pub(crate) fn gateway(args: TokenStream, input: TokenStream) -> TokenStream {
    let GatewayArgs { path, version } = match parse_gateway_args(args.into()) {
        Ok(parsed) => parsed,
        Err(err) => return err.to_compile_error().into(),
    };
    let path_lit = path;
    let version_opt = match &version {
        Some(v) => quote! { ::core::option::Option::Some(#v) },
        None => quote! { ::core::option::Option::None },
    };
    let mut item = match pair::WS.parse_host(input.into()) {
        Ok(item) => item,
        Err(err) => return err.to_compile_error().into(),
    };

    let Layers {
        guards,
        pipes,
        interceptors,
        exception_filters,
        meta,
        ..
    } = match take_layers(&pair::WS, LayerScope::Host, &mut item.attrs) {
        Ok(layers) => layers,
        Err(err) => return err.to_compile_error().into(),
    };
    let host_meta = host_meta_fn(&meta);

    let InjectableBody {
        ctor,
        dep_keys,
        dep_names,
        opt_keys,
        opt_names,
        remedies,
    } = match build_injectable_body(&mut item) {
        Ok(body) => body,
        Err(err) => return err.to_compile_error().into(),
    };

    let name = item.ident.clone();
    let (impl_generics, ty_generics, where_clause) = item.generics.split_for_impl();
    let from_container = from_container_method(&ctor);
    // A layer is resolved at mount, so it joins the access graph like a field.
    let layers = layer_deps(
        [&guards, &interceptors, &exception_filters, &pipes]
            .into_iter()
            .flatten(),
    );
    let injected_keys = injected_keys_with_layers(&dep_keys, &layers);
    let injected_names = injected_names_with_layers(&dep_names, &layers);
    let injected_optional = injected_optional_fns(&opt_keys, &opt_names);
    let injected_remedies = injected_remedies_fn(&remedies);

    let edge_guard_specs = scoped_specs(&guards, quote!(dyn ::nest_rs_guards::Guard));
    // They run around each message, never around the upgrade.
    let view = quote!(::nest_rs_ws::WsView);
    let interceptor_specs = interceptor_specs(&interceptors, &view);
    let exception_filter_specs = exception_filter_specs(&exception_filters, &view);
    let pipe_specs = scoped_specs(&pipes, quote!(dyn ::nest_rs_ws::__private::GlobalPipe));
    let message_guard_specs = quote! {{
        #[allow(
            unused_imports,
            reason = "the probe's fallback answers for a guard declaring no message, which no lint sees"
        )]
        use ::nest_rs_ws::__private::UndeclaredGuard as _;
        #[allow(unused_mut, reason = "a gateway may bind no guard")]
        let mut __specs = ::std::vec::Vec::new();
        #(__specs.extend(<::nest_rs_ws::__private::GuardProbe<#guards>>::__nestrs_spec());)*
        __specs
    }};
    // The upgrade is an HTTP `GET`, so every one of them owes `GuardFor<HttpView>`; the
    // probe above asks which decide a message too.
    let capability_bounds = guard_capability_bounds(
        guards.iter(),
        quote!(::nest_rs_guards::GuardFor<::nest_rs_ws::__private::nest_rs_http::HttpView>),
    );

    // No field injects the registry: declaring it here builds the gateway after it.
    let registry_key = quote! { ::core::any::TypeId::of::<::nest_rs_ws::WsServer<Self>>() };
    let registry_label = format!("WsServer<{name}>");

    let residency = pair::WS.host_residency(&name, &item.generics);

    quote! {
        #item

        #capability_bounds

        #residency

        impl #impl_generics #name #ty_generics #where_clause {
            pub const PATH: &'static str = #path_lit;

            /// How the gateway's registry reads in a boot error.
            #[doc(hidden)]
            pub const __NESTRS_REGISTRY_LABEL: &'static str = #registry_label;

            /// The URI version segment from `#[gateway(version = "…")]`, if any.
            pub const VERSION: ::core::option::Option<&'static str> = #version_opt;

            /// The address a client connects to — `PATH` with the version folded in.
            #[doc(hidden)]
            pub fn __nestrs_mount_path() -> ::std::string::String {
                ::nest_rs_ws::__private::nest_rs_http::__private::version_path(Self::VERSION, Self::PATH)
            }

            /// The upgrade-scope guards, as the specs the boot check reads.
            #[doc(hidden)]
            pub fn __nestrs_edge_guard_specs()
                -> ::std::vec::Vec<::nest_rs_guards::__private::GuardSpec>
            {
                #edge_guard_specs
            }

            /// Those of them that declare they check a message, run on each of its
            /// messages.
            #[doc(hidden)]
            pub fn __nestrs_gateway_guard_specs()
                -> ::std::vec::Vec<::nest_rs_guards::__private::GuardSpec>
            {
                #message_guard_specs
            }

            /// The gateway's `#[use_interceptors(...)]`, around each of its messages.
            #[doc(hidden)]
            pub fn __nestrs_gateway_interceptor_specs()
                -> ::std::vec::Vec<::nest_rs_core::__private::InterceptorSpec>
            {
                #interceptor_specs
            }

            /// The gateway's `#[use_exception_filters(...)]`, around each of its
            /// messages.
            #[doc(hidden)]
            pub fn __nestrs_gateway_exception_filter_specs()
                -> ::std::vec::Vec<::nest_rs_core::__private::ExceptionFilterSpec>
            {
                #exception_filter_specs
            }

            /// The gateway's `#[use_pipes(...)]`, over each of its messages' `data`.
            #[doc(hidden)]
            pub fn __nestrs_gateway_pipe_specs()
                -> ::std::vec::Vec<::nest_rs_ws::__private::PipeSpec>
            {
                #pipe_specs
            }

            #from_container

            #host_meta

            #[doc(hidden)]
            pub fn __nestrs_injected() -> ::std::vec::Vec<::core::any::TypeId> {
                let mut __keys = #injected_keys;
                __keys.push(#registry_key);
                __keys
            }

            #[doc(hidden)]
            pub fn __nestrs_injected_names() -> ::std::vec::Vec<&'static str> {
                let mut __names = #injected_names;
                __names.push(Self::__NESTRS_REGISTRY_LABEL);
                __names
            }

            #injected_optional

            #injected_remedies

            #[doc(hidden)]
            pub fn __nestrs_registry(
                __container: &::nest_rs_core::Container,
            ) -> ::std::sync::Arc<::nest_rs_ws::WsServer<Self>> {
                // The access graph refuses a missing registry before this, but for a gateway a
                // module registers by hand, which it does not see.
                ::nest_rs_core::Container::get::<::nest_rs_ws::WsServer<Self>>(__container).expect(
                    "WebSocket gateway requires its connection registry — add `WsModule` to a \
                     module's `imports`; it provides each gateway's",
                )
            }
        }
    }
    .into()
}

struct GatewayArgs {
    path: LitStr,
    version: Option<LitStr>,
}

const GATEWAY: nest_rs_codegen::Grammar =
    nest_rs_codegen::Grammar::new("gateway", &["path", "version"])
        .with_remedies(&[(
            "version",
            "a gateway owns one mount, so it carries one version",
        )])
        .elsewhere(retired);

/// A key `#[gateway]` took once is not misspelled: it is told what replaced it.
fn retired(key: &str) -> Option<String> {
    (key == "namespace").then(|| {
        "#[gateway] `namespace` is gone: a gateway's sockets sit in a registry of its own, \
         which no other gateway's push reaches — drop the key, and inject \
         `Arc<WsServer<TheGateway>>` where a provider pushes to them"
            .to_owned()
    })
}

/// Parse `#[gateway(path = "/ws", version = "1")]`; `path` is required.
fn parse_gateway_args(args: TokenStream2) -> syn::Result<GatewayArgs> {
    let mut path = None;
    let mut version = None;
    GATEWAY.parse2(args, |arg| {
        match arg.key() {
            "path" => path = Some(arg.str_lit("/ws")?),
            // `#[controller]`'s parser, so the version grammar is one.
            "version" => {
                let value = arg.expr()?;
                let declared = versioning::parse_version_list(&value, "#[gateway]")?;
                if declared.len() > 1 {
                    return Err(syn::Error::new_spanned(
                        &value,
                        takes_value(
                            "gateway",
                            Some("version"),
                            "one version: a gateway owns its mount outright, so there is no \
                             second path for a second version to answer at — declare one \
                             gateway per version; each holds its own sockets, and a provider \
                             injecting each `Arc<WsServer<TheGateway>>` pushes across them",
                        ),
                    ));
                }
                version = declared.into_iter().next();
            }
            // The grammar hands over only its own keys.
            _ => {}
        }
        Ok(())
    })?;
    let path = path.ok_or_else(|| {
        syn::Error::new(
            proc_macro2::Span::call_site(),
            missing_argument("gateway", "path", "\"/ws\""),
        )
    })?;
    reject_path("gateway", &path, MountPath::Literal)?;
    Ok(GatewayArgs { path, version })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: proc_macro2::TokenStream) -> syn::Result<GatewayArgs> {
        parse_gateway_args(args)
    }

    /// `GatewayArgs` holds `syn` types with no `Debug`, so `expect_err` is out.
    fn refusal(args: proc_macro2::TokenStream) -> String {
        match parse_gateway_args(args) {
            Ok(args) => panic!(
                "expected a refusal, parsed `path = {:?}`",
                args.path.value()
            ),
            Err(err) => err.to_string(),
        }
    }

    #[test]
    fn version_is_optional_and_absent_by_default() {
        let args = parse(quote! { path = "/ws" }).expect("path alone is the minimal form");
        assert_eq!(args.path.value(), "/ws");
        assert!(
            args.version.is_none(),
            "an undeclared version stays `None`, so `version_path` leaves the mount alone",
        );
    }

    #[test]
    fn both_keys_parse_in_any_order() {
        let args = parse(quote! { version = "1", path = "/ws" })
            .expect("the keys are order-independent, like #[controller]'s");
        assert_eq!(args.path.value(), "/ws");
        assert_eq!(args.version.map(|v| v.value()).as_deref(), Some("1"));
    }

    #[test]
    fn a_version_is_any_string_token() {
        let args = parse(quote! { path = "/ws", version = "2024-08-11" }).expect("a date version");
        assert_eq!(
            args.version.map(|v| v.value()).as_deref(),
            Some("2024-08-11"),
        );
    }

    #[test]
    fn an_unknown_key_names_every_accepted_one() {
        let message = refusal(quote! { path = "/ws", prefix = "/v1" });
        for key in ["path", "version"] {
            assert!(
                message.contains(key),
                "the diagnostic must name `{key}`, so a developer learns the whole grammar from \
                 one error: {message}",
            );
        }
    }

    #[test]
    fn the_retired_namespace_key_says_what_replaces_it() {
        let message = refusal(quote! { path = "/ws", namespace = ChatNs });
        assert!(message.contains("`namespace` is gone"), "{message}");
        assert!(message.contains("WsServer<"), "{message}");
        assert!(!message.contains("unknown"), "{message}");
    }

    #[test]
    fn a_version_list_says_each_version_holds_its_own_sockets() {
        let message = refusal(quote! { path = "/ws", version = ["1", "2"] });
        assert!(
            message.contains("declare one gateway per version"),
            "{message}"
        );
        assert!(message.contains("each holds its own sockets"), "{message}");
        assert!(message.contains("Arc<WsServer<TheGateway>>"), "{message}");
    }

    #[test]
    fn a_version_without_a_path_is_still_refused() {
        let message = refusal(quote! { version = "1" });
        assert!(
            message.contains("path"),
            "a version is an optional refinement of an address, never the address: {message}",
        );
    }
}
