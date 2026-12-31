//! `#[messages]` — bind a `#[gateway]` impl block's `#[subscribe_message]`
//! methods to WebSocket events; emit the `Gateway` dispatcher and the
//! `Discoverable` impl that self-mounts on the HTTP transport. Each event's
//! guard chain is composed once at mount.

use nest_rs_codegen::__private::pair;
use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{FnArg, ImplItem, ImplItemFn, LitStr, Path, ReturnType, Type};

use nest_rs_codegen::__private::layers::{LayerScope, Layers, take_layers};
use nest_rs_codegen::__private::{
    Conditional, DispatchKeys, HandlerDeclaration, HandlerSite, HostBorrow, HostFns, HostMeta,
    HostMount, PostureGate, PostureRules, SiteGuards, SiteItems, SitePosture, TailParam,
    ambient_type_ids, await_if_async, cfg_attrs, concrete_signature, declared_handler,
    force_guard_typeids, guard_capability_bounds, handler_const, handler_ref, host_runtime_entry,
    impl_self_ident, injected_methods_with_layers, last_segment_ident, layer_deps, no_row_answered,
    no_tail_decoded, one_role_per_method, piped_input, reject_meta_on_operations, return_type,
    returns_unit, scoped_specs, shared_receiver, site_items, site_ref, tail_param, takes_value,
    ungrouped_expr, ungrouped_type, validate_argument,
};
use nest_rs_codegen::{Refusals, take_flag_attr};

/// WS's half of the shared posture grammar: optional per message, the guards at
/// the upgrade deciding one that states none.
const POSTURE: PostureRules = PostureRules {
    transport: "WebSockets",
    bind_unsupported_because: Some(
        "a message takes one payload value, not the named id argument the binding reads. Keep \
         the posture naming its entity and load the row in the body with the service's \
         `access`",
    ),
};

/// `#[subscribe_message("chat")]`'s one argument, the event name, read as a
/// string literal.
#[expect(
    clippy::map_err_ignore,
    reason = "the refusal names the grammar the decorator accepts; syn's own message would name a token"
)]
fn event_name(attr: &syn::Attribute) -> syn::Result<LitStr> {
    let refused = |at: &dyn quote::ToTokens| {
        syn::Error::new_spanned(
            at,
            takes_value(
                "subscribe_message",
                None,
                "the event's name as a string literal, e.g. `#[subscribe_message(\"chat\")]`",
            ),
        )
    };
    let written: syn::Expr = attr.parse_args().map_err(|_| refused(attr))?;
    match ungrouped_expr(&written) {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(event),
            ..
        }) => Ok(event.clone()),
        other => Err(refused(other)),
    }
}

/// The reference a `#[messages]` method's parameter `ty` is and the type it
/// borrows, each through the parentheses and the invisible group a
/// `macro_rules!` fragment wraps a type in.
fn reference_parameter(ty: &Type) -> Option<(&syn::TypeReference, &Type)> {
    let Type::Reference(reference) = ungrouped_type(ty) else {
        return None;
    };
    Some((reference, ungrouped_type(&reference.elem)))
}

/// The handle as the method's reference parameter `ty` takes it, through `lend`, so
/// one that is not this gateway's `&WsClient<Self>` is refused at the type the
/// developer wrote.
fn lent_client(ty: &Type) -> TokenStream2 {
    let at = match reference_parameter(ty) {
        Some((_, Type::Path(borrowed))) => last_segment_ident(&borrowed.path).span(),
        Some((_, other)) => other.span(),
        None => ty.span(),
    };
    // `__client` keeps the call site's span, where the wrapper declares it.
    let client = quote!(__client);
    quote_spanned! {at=> ::nest_rs_ws::__private::lend(#client) }
}

/// Split a `#[subscribe_message]` payload argument into the wire type and,
/// for a `Piped<P>`, the carrier as the handler spells it.
fn ws_pipe_binding(ty: &Type) -> (Type, Option<&Type>) {
    match piped_input(ty) {
        Some(input) => (input, Some(ty)),
        None => (ty.clone(), None),
    }
}

/// The sentence a bare `WsClient` is refused with, `LentClient`'s for the one
/// spelling rustc cannot hand its bound.
const BARE_CLIENT: &str = "a `#[messages]` method's reference parameter is its own gateway's connection handle, `&WsClient<Self>`: a bare `WsClient` names no gateway — a connection's handle is lent to the gateway serving it and to no other, so write `&WsClient<Self>`, and reach another gateway's sockets by injecting `Arc<WsServer<ThatGateway>>`";

/// The word to refuse `ty` at where it borrows a bare `WsClient`, the handle the
/// block goes on as and the path the developer wrote. Only the reference's lifetime
/// is kept, unless `'static`: `mut`, `'static` and the path are dropped, since each,
/// kept, would earn a second error.
fn own_gateway_named(ty: &Type) -> Option<(Span, Type, Path)> {
    let (reference, Type::Path(borrowed)) = reference_parameter(ty)? else {
        return None;
    };
    let word = borrowed.path.segments.last()?;
    if borrowed.qself.is_some() || word.ident != "WsClient" || !word.arguments.is_empty() {
        return None;
    }
    let at = word.ident.span();
    let mut written = borrowed.path.clone();
    written.segments.last_mut()?.arguments = syn::PathArguments::None;
    let lifetime = reference
        .lifetime
        .as_ref()
        .filter(|lifetime| lifetime.ident != "static");
    Some((
        at,
        syn::parse_quote_spanned!(at=> &#lifetime ::nest_rs_ws::WsClient<Self>),
        written,
    ))
}

/// A `use` of the path a refused parameter wrote, so the import naming it is not
/// reported unused once the parameter reads the framework's handle; a path no
/// `use` can name (generic arguments before the word, `Self` at its head) gets none.
fn keep_used(written: &Path) -> Option<TokenStream2> {
    let importable = written
        .segments
        .first()
        .is_some_and(|head| head.ident != "Self")
        && written
            .segments
            .iter()
            .all(|segment| segment.arguments.is_none());
    importable.then(|| quote! { const _: () = { #[expect(unused_imports)] use #written as _; }; })
}

/// A bare `WsClient` is no type for `lend`'s bound to refuse, so it is refused here
/// by its spelling and written `&WsClient<Self>` in what the block goes on as, which
/// keeps the refusal its one error. The second value is the refusal and what keeps
/// the written names used.
fn name_own_gateway(input: TokenStream2) -> (TokenStream2, Option<TokenStream2>) {
    let Ok(mut item) = syn::parse2::<syn::ItemImpl>(input.clone()) else {
        return (input, None);
    };
    let mut refusals = Refusals::default();
    let mut kept_used = Vec::new();
    for impl_item in &mut item.items {
        let ImplItem::Fn(method) = impl_item else {
            continue;
        };
        if !method
            .attrs
            .iter()
            .any(|attr| HELPERS.iter().any(|role| attr.path().is_ident(role)))
        {
            continue;
        }
        for arg in &mut method.sig.inputs {
            let FnArg::Typed(typed) = arg else { continue };
            let Some((at, named, written)) = own_gateway_named(&typed.ty) else {
                continue;
            };
            refusals.push(syn::Error::new(at, BARE_CLIENT));
            kept_used.extend(keep_used(&written));
            *typed.ty = named;
        }
    }
    match refusals.finish() {
        Ok(()) => (input, None),
        Err(refused) => {
            let refused = refused.to_compile_error();
            (
                item.into_token_stream(),
                Some(quote!(#refused #(#kept_used)*)),
            )
        }
    }
}

pub(crate) fn messages(args: TokenStream, input: TokenStream) -> TokenStream {
    let (written, bare_clients) = name_own_gateway(input.into());
    let expansion = expand(args, written.clone().into()).into();
    let kept = pair::WS.keep_item_on_refusal(written, expansion, &HELPERS, |item| {
        let self_ty = &item.self_ty;
        quote! {
            impl ::nest_rs_core::Discoverable for #self_ty {
                fn register(
                    builder: ::nest_rs_core::ContainerBuilder,
                ) -> ::nest_rs_core::ContainerBuilder {
                    builder
                }
            }
        }
    });
    quote!(#kept #bare_clients).into()
}

/// What `#[messages]` consumes off a method beside the layers and the posture.
const HELPERS: [&str; 3] = ["subscribe_message", "on_connect", "on_disconnect"];

fn expand(args: TokenStream, input: TokenStream) -> TokenStream {
    if let Err(err) = pair::WS.reject_args(
        &TokenStream2::from(args),
        "a gateway's `path` and `version` are declared by",
    ) {
        return err.to_compile_error().into();
    }
    let mut item = match pair::WS.parse_operations(input.into()) {
        Ok(item) => item,
        Err(err) => return err.to_compile_error().into(),
    };
    if let Err(err) = pair::WS
        .reject_host_layers(&item.attrs)
        .and_then(|()| reject_meta_on_operations(&pair::WS, &item.attrs))
    {
        return err.to_compile_error().into();
    }
    let self_ty = item.self_ty.clone();
    let host_fns = HostFns::Own(quote!(<#self_ty>));

    let host = match impl_self_ident(&self_ty, "#[messages]") {
        Ok(name) => name,
        Err(err) => return err.to_compile_error().into(),
    };
    let gateway_name = LitStr::new(&host.to_string(), host.span());

    let mut arms: Vec<TokenStream2> = Vec::new();
    // The class gate of each `#[authorize]` message, for `Gateway::dispatch`.
    let mut gate_arms: Vec<TokenStream2> = Vec::new();
    let mut mounted_logs: Vec<TokenStream2> = Vec::new();
    let mut message_mounts: Vec<TokenStream2> = Vec::new();
    let mut declared_messages: Vec<TokenStream2> = Vec::new();
    let mut message_guards: Vec<(Vec<TokenStream2>, Path)> = Vec::new();
    let mut message_layers: Vec<(Vec<TokenStream2>, Path)> = Vec::new();
    let mut message_params: Vec<(Vec<TokenStream2>, Type)> = Vec::new();
    // Every hook override is emitted under its method's `#[cfg]`; two compiled in
    // are two definitions of one trait method, which rustc refuses.
    let mut hooks: Vec<TokenStream2> = Vec::new();
    let mut sites: Vec<TokenStream2> = Vec::new();
    // A second declaration is refused by the macro without `#[cfg]`, and under
    // both `#[cfg]`s when either has one.
    let mut declared = DispatchKeys::new(
        "#[messages]",
        "a gateway dispatches each event, and each connection hook, to one method, so the \
         second would never run — fold the two bodies into one",
    );

    for impl_item in item.items.iter_mut() {
        let ImplItem::Fn(method) = impl_item else {
            continue;
        };

        let index = match one_role_per_method(
            "role",
            &method.attrs,
            &["subscribe_message", "on_connect", "on_disconnect"],
            "",
        ) {
            Ok(Some(index)) => index,
            Ok(None) => continue,
            Err(err) => return err.to_compile_error().into(),
        };
        if let Err(err) = shared_receiver(method, "#[messages]", &host, HostBorrow::Host)
            .and_then(|()| concrete_signature(method, "#[messages]"))
        {
            return err.to_compile_error().into();
        }
        let cfgs = cfg_attrs(&method.attrs);
        let hook = ["on_connect", "on_disconnect"]
            .into_iter()
            .find(|name| method.attrs[index].path().is_ident(name));
        let role_attr = method.attrs[index].clone();
        let role_span = role_attr.path().span();
        let (kind, identity, key) = match hook {
            Some(hook) => ("hook", hook.to_owned(), format!("#[{hook}]")),
            None => match event_name(&method.attrs[index]) {
                Ok(event) => (
                    "event",
                    event.value(),
                    format!("#[subscribe_message({:?})]", event.value()),
                ),
                Err(err) => return err.to_compile_error().into(),
            },
        };
        let refused = declared.declare(kind, &identity, &key, &method.sig.ident, &cfgs, &role_attr);
        if let Err(err) = refused {
            return err.to_compile_error().into();
        }
        if let Some(hook) = hook {
            if let Some(posture) = method
                .attrs
                .iter()
                .find(|attr| attr.path().is_ident("authorize") || attr.path().is_ident("public"))
            {
                return syn::Error::new_spanned(
                    posture,
                    format!(
                        "`#[{hook}]` takes no posture: no gate stands before a connection hook, \
                         so it reads nothing a grant guards. Read what the client should see in \
                         a `#[subscribe_message]` whose posture names it"
                    ),
                )
                .to_compile_error()
                .into();
            }
            if let Err(err) = take_layers(&pair::WS, LayerScope::Hook, &mut method.attrs) {
                return err.to_compile_error().into();
            }
            if let Err(err) = take_flag_attr(&mut method.attrs, hook) {
                return err.to_compile_error().into();
            }
            match hook_override(hook, method, role_span) {
                Ok(tokens) => hooks.push(quote! { #(#cfgs)* #tokens }),
                Err(err) => return err.to_compile_error().into(),
            }
            continue;
        }

        let attr = method.attrs.remove(index);
        let event = match event_name(&attr) {
            Ok(event) => event,
            Err(err) => return err.to_compile_error().into(),
        };
        let method_label = method.sig.ident.unraw().to_string();
        mounted_logs.push(quote! {
            #(#cfgs)*
            ::nest_rs_ws::tracing::info!(
                target: ::nest_rs_ws::__private::target::ROUTES,
                host = #gateway_name,
                method = #method_label,
                path = __path.as_str(),
                event = #event,
                "mounted",
            );
        });

        let Layers {
            guards,
            force_guards,
            pipes,
            interceptors,
            exception_filters,
            meta: metas,
        } = match take_layers(&pair::WS, LayerScope::Method, &mut method.attrs) {
            Ok(layers) => layers,
            Err(err) => return err.to_compile_error().into(),
        };
        let posture = match POSTURE.take(method) {
            Ok(posture) => posture,
            Err(err) => return err.to_compile_error().into(),
        };
        sites.push(handler_const(&HandlerSite {
            unit: quote!(::nest_rs_ws::unit::MESSAGE),
            self_ty: &self_ty,
            host_name: &host,
            method: &method.sig.ident,
            address: quote!(#identity),
            posture: posture.site_posture(),
            host_meta: HostMeta::Struct(&host_fns),
            method_meta: &metas,
            cfgs: &cfgs,
        }));
        sites.push(no_row_answered(
            &method.sig.ident,
            &cfgs,
            return_type(&method.sig.output).as_slice(),
            &quote!(::nest_rs_ws::WsView),
        ));
        sites.push(no_tail_decoded(
            &method.sig.ident,
            &cfgs,
            &method.sig.inputs,
        ));
        message_guards.extend(guards.iter().map(|guard| (cfgs.clone(), guard.clone())));
        message_layers.extend(
            [&guards, &interceptors, &exception_filters, &pipes]
                .into_iter()
                .flatten()
                .map(|layer| (cfgs.clone(), layer.clone())),
        );

        let method_name = method.sig.ident.clone();
        let gate = match posture.gate() {
            Some(PostureGate { action, entity, .. }) => {
                let class_gate = quote! {
                    ::nest_rs_authz::class_gate::<#action, #entity>
                        as ::nest_rs_core::__private::ClassGate
                };
                let handler = handler_ref(&self_ty, &method_name);
                gate_arms.push(quote! {
                    #(#cfgs)*
                    #event => ::core::option::Option::Some((#handler, #class_gate)),
                });
                quote! { ::core::option::Option::Some(#class_gate) }
            }
            None => quote! { ::core::option::Option::None },
        };
        let site = message_site(&MessageSite {
            self_ty: &self_ty,
            method: &method_name,
            interceptors: &interceptors,
            exception_filters: &exception_filters,
            guards: &guards,
            force_guards: &force_guards,
            gate,
            withheld: posture.withheld(),
            ambient: ambient_type_ids(method.sig.inputs.iter().skip(1).filter_map(|arg| {
                let FnArg::Typed(pt) = arg else { return None };
                Some(pt.ty.as_ref())
            })),
            cfgs: &cfgs,
        });
        sites.push(site);
        let site_ref = site_ref(&self_ty, &method_name);
        let method_pipe_specs =
            scoped_specs(&pipes, quote!(dyn ::nest_rs_ws::__private::GlobalPipe));
        message_mounts.push(quote! {
            #(#cfgs)*
            __messages.mount(
                __container,
                #event,
                #site_ref,
                &__host_pipes,
                &#method_pipe_specs,
            );
        });
        declared_messages.push(quote! {
            #(#cfgs)*
            __messages.push(::nest_rs_ws::__private::DeclaredMessage {
                site: #site_ref,
                pipes: #method_pipe_specs,
            });
        });

        let mut payload_ty: Option<&Type> = None;
        let mut takes_client = false;
        let mut tail: Vec<TokenStream2> = Vec::new();
        let mut call_args: Vec<TokenStream2> = Vec::new();
        let mut arity_error: Option<syn::Error> = None;
        for arg in method.sig.inputs.iter().skip(1) {
            let FnArg::Typed(pt) = arg else { continue };
            message_params.push((cfgs.clone(), pt.ty.as_ref().clone()));
            if reference_parameter(pt.ty.as_ref()).is_some() {
                if takes_client {
                    arity_error = Some(syn::Error::new_spanned(
                        &pt.ty,
                        "a #[subscribe_message] handler takes at most one `&WsClient<Self>` parameter",
                    ));
                    break;
                }
                takes_client = true;
                call_args.push(lent_client(pt.ty.as_ref()));
            } else if let Some(kind) = tail_param(pt.ty.as_ref()) {
                // Read by spelling, so each resolves through a function
                // returning the framework's own type: a namesake does not compile.
                let resolved = match kind {
                    TailParam::Scoped => quote!(::nest_rs_ws::__private::scoped_parameter()),
                    TailParam::Ambient => {
                        quote!(::nest_rs_ws::__private::ambient_parameter(#event))
                    }
                };
                let ty = pt.ty.as_ref();
                let ident = format_ident!("__tail_{}", tail.len());
                tail.push(quote! {
                    let #ident: #ty = match #resolved {
                        ::core::result::Result::Ok(__resolved) => __resolved,
                        ::core::result::Result::Err(__missing) => {
                            return ::core::result::Result::Ok(__missing);
                        }
                    };
                });
                call_args.push(quote! { #ident });
            } else {
                if payload_ty.is_some() {
                    arity_error = Some(syn::Error::new_spanned(
                        &pt.ty,
                        "a #[subscribe_message] handler takes at most one payload parameter \
                         (deserialized from the message's `data`) beside its `Scoped<T>` and \
                         `Ambient<T>` parameters",
                    ));
                    break;
                }
                payload_ty = Some(pt.ty.as_ref());
                call_args.push(quote! { __payload });
            }
        }
        if let Some(err) = arity_error {
            return err.to_compile_error().into();
        }

        let return_kind = classify_return(&method.sig.output);

        let deser = match payload_ty {
            Some(ty) => {
                let (deser_ty, carrier) = ws_pipe_binding(ty);
                let wrap = match carrier {
                    None => quote! { let __payload = __deser; },
                    Some(carrier) => quote! {
                        let __payload = match <#carrier>::apply(__deser) {
                            ::core::result::Result::Ok(__p) => __p,
                            ::core::result::Result::Err(__e) => {
                                return ::core::result::Result::Ok(
                                    ::nest_rs_ws::WsReply::pipe_error(#event, "payload", __e),
                                );
                            }
                        };
                    },
                };
                // The decoded payload, before a pipe runs over it.
                let validated =
                    validate_argument(&quote!(::nest_rs_ws), &deser_ty, &quote!(&__deser));
                quote! {
                    let __deser: #deser_ty = match ::nest_rs_ws::__private::decode_payload::<#deser_ty>(#event, &__data) {
                        ::core::result::Result::Ok(__p) => __p,
                        ::core::result::Result::Err(__refused) => {
                            return ::core::result::Result::Ok(__refused);
                        }
                    };
                    if let ::core::result::Result::Err(__e) = #validated {
                        return ::core::result::Result::Ok(
                            ::nest_rs_ws::WsReply::pipe_error(#event, "payload", __e),
                        );
                    }
                    #wrap
                }
            }
            None => quote! {},
        };

        let invoke = await_if_async(
            &method.sig,
            quote!(<#self_ty>::#method_name(self, #(#call_args),*)),
        );
        // The class gate ran before any of this: in the message's guard stage
        // on a socket, ahead of this call in `Gateway::dispatch`.
        let call = quote! {
            #(#tail)*
            #deser
            #invoke
        };

        // Each wire row the reply carries was judged where it was built, so the
        // reply ships as it serializes, a refusal filed at this message.
        let at = handler_ref(&self_ty, &method_name);
        let reply = quote! {
            ::core::result::Result::Ok(::nest_rs_ws::__private::reply_at(
                &__ret,
                ::core::option::Option::Some((#at, #event)),
            ))
        };

        // The report is built in library code, never by a call here: on an
        // `Infallible` error that call would be unreachable code. Its tiers
        // reach the last two through a borrow, so the binding is `mut`.
        let report = quote! {
            {
                #[allow(unused_imports)]
                use ::nest_rs_ws::__private::{
                    ErrorReportChain as _, ErrorReportFallback as _, ErrorReportLocal as _,
                };
                #[allow(unused_mut)]
                let mut __report = __report;
                ::core::result::Result::Err(__report.into_failure())
            }
        };
        // Split by type through `ReplyValue`: an alias hides a `Result` from the
        // macro, not from method resolution.
        let split_then_reply = quote! {
            {
                #[allow(unused_imports)]
                use ::nest_rs_ws::__private::ReplyValueFallback as _;
                match ::nest_rs_ws::__private::ReplyValue(__ret).into_outcome() {
                    ::nest_rs_ws::__private::ReplyOutcome::Value(__ret) => { #reply }
                    ::nest_rs_ws::__private::ReplyOutcome::Failed(__report) => #report,
                }
            }
        };

        let arm_body = match return_kind {
            ReturnKind::Unit => quote! {
                { #call };
                ::core::result::Result::Ok(::nest_rs_ws::WsReply::None)
            },
            // Through `ReplyValue`, so an aliased `Result` never serializes its `Err`
            // into a success frame.
            ReturnKind::Value => quote! {
                let __ret = { #call };
                {
                    #[allow(unused_imports)]
                    use ::nest_rs_ws::__private::ReplyValueFallback as _;
                    match ::nest_rs_ws::__private::ReplyValue(__ret).into_outcome() {
                        ::nest_rs_ws::__private::ReplyOutcome::Value(__ret) => #split_then_reply,
                        ::nest_rs_ws::__private::ReplyOutcome::Failed(__report) => #report,
                    }
                }
            },
            ReturnKind::ResultUnit => quote! {
                match ::core::result::Result::map_err({ #call }, ::nest_rs_ws::__private::ErrorReport::new) {
                    ::core::result::Result::Ok(()) => {
                        ::core::result::Result::Ok(::nest_rs_ws::WsReply::None)
                    }
                    ::core::result::Result::Err(__report) => #report,
                }
            },
            ReturnKind::Result => quote! {
                match ::core::result::Result::map_err({ #call }, ::nest_rs_ws::__private::ErrorReport::new) {
                    ::core::result::Result::Ok(__ret) => #split_then_reply,
                    ::core::result::Result::Err(__report) => #report,
                }
            },
        };

        arms.push(quote! { #(#cfgs)* #event => { #arm_body } });
    }

    let capability_bounds = guard_capability_bounds(
        conditional(&message_guards),
        quote!(::nest_rs_guards::GuardFor<::nest_rs_ws::WsView>),
    );
    let host_name = host.unraw().to_string();
    let upgrade_handler = declared_handler(&HandlerDeclaration {
        unit: quote!(::nest_rs_ws::__private::nest_rs_http::unit::REQUEST),
        host: quote!(#self_ty),
        host_name: &host_name,
        method: "",
        address: quote!(<#self_ty>::PATH),
        posture: SitePosture::Gated,
        meta: quote!(<#self_ty>::__nestrs_upgrade_meta),
    });
    let layers = layer_deps(conditional(&message_layers));
    // A provider a parameter resolves per message is checked like an `#[inject]`
    // one: an unimported `Scoped<T>` target fails the boot.
    let injected_methods = injected_methods_with_layers(
        &host_fns,
        &layers,
        conditional(&message_params),
        std::iter::empty(),
    );
    let crossings = declared.crossings();
    let gate_lookup = if gate_arms.is_empty() {
        quote! {
            let _ = __event;
            ::core::option::Option::None
        }
    } else {
        quote! {
            #[allow(unreachable_patterns)]
            match __event {
                #(#gate_arms)*
                _ => ::core::option::Option::None,
            }
        }
    };
    let host_runtime = host_runtime_entry(
        &self_ty,
        &quote!(::nest_rs_ws::__private::RUNTIME),
        HostMount::Attached,
        &[],
    );

    quote! {
        #item

        impl #self_ty {
            #(#sites)*

            /// The upgrade's metadata: the gateway's own, read by its guards.
            #[doc(hidden)]
            fn __nestrs_upgrade_meta() -> ::nest_rs_core::__private::MetaLevels {
                ::nest_rs_core::__private::MetaLevels {
                    host: <#self_ty>::__nestrs_host_meta(),
                    method: ::std::vec::Vec::new(),
                }
            }

            /// The site the gateway's upgrade runs as: an HTTP `GET` the gateway's
            /// guards gate, before any message.
            #[doc(hidden)]
            pub const __NESTRS_UPGRADE: &'static ::nest_rs_core::Handler = #upgrade_handler;

            /// The gateway's boot check, on the kernel's wiring step: its upgrade's
            /// guards, and each message's site and pipes, compose.
            #[doc(hidden)]
            fn __nestrs_wire(
                __container: &::nest_rs_core::Container,
            ) -> ::nest_rs_core::anyhow::Result<()> {
                let mut __messages: ::std::vec::Vec<::nest_rs_ws::__private::DeclaredMessage> =
                    ::std::vec::Vec::new();
                #(#declared_messages)*
                ::nest_rs_ws::__private::wire_gateway(
                    __container,
                    &<#self_ty>::__nestrs_mount_path(),
                    &<#self_ty>::__nestrs_edge_guard_specs(),
                    &<#self_ty>::__nestrs_gateway_pipe_specs(),
                    &__messages,
                )
            }
        }

        #capability_bounds

        #crossings

        #[::nest_rs_core::async_trait]
        impl ::nest_rs_ws::Gateway for #self_ty {
            async fn __nestrs_handle(
                &self,
                __client: &::nest_rs_ws::WsClient<Self>,
                __event: &str,
                __data: ::nest_rs_ws::serde_json::Value,
            ) -> ::core::result::Result<::nest_rs_ws::WsReply, ::nest_rs_ws::__private::HandlerFailed> {
                let _ = &__data;
                let _ = __client;
                // Two arms for one event are refused — by the macro, or under both
                // arms' `#[cfg]`s — so the lint would only repeat that refusal.
                #[allow(unreachable_patterns)]
                match __event {
                    #(#arms)*
                    _ => ::core::result::Result::Ok(::nest_rs_ws::WsReply::unknown()),
                }
            }

            fn __nestrs_gate(
                &self,
                __event: &str,
            ) -> ::core::option::Option<(
                &'static ::nest_rs_core::Handler,
                ::nest_rs_core::__private::ClassGate,
            )> {
                #gate_lookup
            }

            #(#hooks)*
        }

        #host_runtime

        // Submitted to the registry `WsRegistries` drains, so `WsModule` owns every
        // `WsServer<G>` and the access graph can name it.
        ::nest_rs_core::inventory::submit! {
            ::nest_rs_ws::__private::WsRegistryEntry {
                key: || ::core::any::TypeId::of::<::nest_rs_ws::WsServer<#self_ty>>(),
                label: <#self_ty>::__NESTRS_REGISTRY_LABEL,
                provide: |__builder| ::nest_rs_core::ContainerBuilder::provide(
                    __builder,
                    <::nest_rs_ws::WsServer<#self_ty> as ::core::default::Default>::default(),
                ),
            }
        }

        impl ::nest_rs_core::Discoverable for #self_ty {
            #injected_methods

            fn register(
                builder: ::nest_rs_core::ContainerBuilder,
            ) -> ::nest_rs_core::ContainerBuilder {
                // An upgraded socket outlives its HTTP connection: the `DetachedWork`
                // lets the transport tell each socket at shutdown and bound its window.
                let __sockets = ::nest_rs_ws::__private::nest_rs_http::DetachedWork::new();
                let __carried = __sockets.clone();
                builder.attach_meta::<#self_ty, ::nest_rs_ws::__private::nest_rs_http::HttpEndpointMeta>(
                    ::nest_rs_ws::__private::nest_rs_http::__private::checks_origin(
                    ::nest_rs_ws::__private::nest_rs_http::__private::decided_per_unit(
                    ::nest_rs_ws::__private::nest_rs_http::__private::guarded_by(
                    ::nest_rs_ws::__private::nest_rs_http::HttpEndpointMeta::new(
                        <#self_ty>::__NESTRS_UPGRADE,
                        <#self_ty>::__nestrs_mount_path(),
                        ::nest_rs_ws::__private::GATEWAY_LABEL,
                        move |__container, __routes| {
                            let __declared = <#self_ty>::__nestrs_mount_path();
                            // What a client connects to, under the global prefix: every
                            // line naming the gateway names it so.
                            let __path = __routes.served(&__declared);
                            #(#mounted_logs)*
                            let __gw = ::std::sync::Arc::new(
                                <#self_ty>::__nestrs_from_container(__container),
                            );
                            let __server = <#self_ty>::__nestrs_registry(__container);
                            let __host_pipes = <#self_ty>::__nestrs_gateway_pipe_specs();
                            let mut __messages = ::nest_rs_ws::__private::MessageTable::new(__container);
                            #(#message_mounts)*
                            let __ep = ::nest_rs_ws::__private::gateway_endpoint(
                                __gw,
                                __server,
                                __messages,
                                __container,
                                ::core::clone::Clone::clone(&__carried),
                                #gateway_name,
                                &__path,
                            );
                            __routes.route(
                                ::nest_rs_ws::__private::nest_rs_http::Method::GET,
                                &__declared,
                                __ep,
                            );
                        },
                    )
                    .owned_by(#gateway_name)
                    .runs_detached(__sockets),
                    <#self_ty>::__nestrs_edge_guard_specs(),
                    )),
                    ::nest_rs_ws::__private::nest_rs_http::__private::OriginCheck::Upgrades,
                    ::nest_rs_ws::__private::refused_origin,
                ))
                // Every app importing the gateway checks it, whatever it serves.
                .provide_wiring("nest_rs::ws::gateways", <#self_ty>::__nestrs_wire)
            }
        }
    }
    .into()
}

/// One message's site, as `#[messages]` declares it.
struct MessageSite<'a> {
    self_ty: &'a Type,
    method: &'a syn::Ident,
    interceptors: &'a [Path],
    exception_filters: &'a [Path],
    guards: &'a [Path],
    force_guards: &'a [Path],
    /// The class gate's expression, an `Option<ClassGate>`.
    gate: TokenStream2,
    /// Whether the posture withholds the ability from the message's reads, a
    /// `bool` expression.
    withheld: TokenStream2,
    /// What the message's `Ambient<T>` parameters read, a `Vec<TypeId>`
    /// expression.
    ambient: TokenStream2,
    cfgs: &'a [TokenStream2],
}

/// The hidden associated items declaring `site` in the gateway's inherent
/// `impl`, as `site_items` writes every site's, its guard stage included. The
/// class gate rides the guard stage's declaration, so the site declares none;
/// every app-wide layer runs around a message: it is accepted on its own,
/// nested in none.
fn message_site(site: &MessageSite<'_>) -> TokenStream2 {
    let MessageSite {
        self_ty,
        method,
        interceptors,
        exception_filters,
        guards,
        force_guards,
        gate,
        withheld,
        ambient,
        cfgs,
    } = site;
    let method_guard_specs = scoped_specs(guards, quote!(dyn ::nest_rs_guards::Guard));
    let force_typeids = force_guard_typeids(force_guards);
    site_items(&SiteItems {
        self_ty,
        method,
        view: quote!(::nest_rs_ws::WsView),
        cfgs,
        host_interceptors: quote!(<#self_ty>::__nestrs_gateway_interceptor_specs()),
        host_exception_filters: quote!(<#self_ty>::__nestrs_gateway_exception_filter_specs()),
        interceptors,
        exception_filters,
        global: quote!(::nest_rs_core::__private::GlobalLayers::ALL),
        guards: Some(SiteGuards {
            build: quote!(::nest_rs_ws::__private::message_guard_stage),
            declaration: quote! {
                ::nest_rs_ws::__private::MessageGuards {
                    upgrade: <#self_ty>::__nestrs_edge_guard_specs(),
                    host: <#self_ty>::__nestrs_gateway_guard_specs(),
                    method: #method_guard_specs,
                    force: #force_typeids,
                    gate: #gate,
                    withheld: #withheld,
                    ambient: #ambient,
                }
            },
        }),
        class_gate: None,
    })
}

/// Each item collected across the methods, under the `#[cfg]`s of the method
/// declaring it.
fn conditional<T>(items: &[(Vec<TokenStream2>, T)]) -> impl Iterator<Item = Conditional<'_, T>> {
    items.iter().map(|(cfgs, item)| Conditional { cfgs, item })
}

enum ReturnKind {
    Unit,
    Value,
    ResultUnit,
    Result,
}

fn classify_return(output: &ReturnType) -> ReturnKind {
    let ty = match output {
        ReturnType::Default => return ReturnKind::Unit,
        ReturnType::Type(_, ty) => ty.as_ref(),
    };
    if let Type::Tuple(t) = ty
        && t.elems.is_empty()
    {
        return ReturnKind::Unit;
    }
    let Type::Path(tp) = ty else {
        return ReturnKind::Value;
    };
    let Some(last) = tp.path.segments.last() else {
        return ReturnKind::Value;
    };
    if last.ident != "Result" {
        return ReturnKind::Value;
    }
    if let syn::PathArguments::AngleBracketed(args) = &last.arguments
        && let Some(syn::GenericArgument::Type(Type::Tuple(t))) = args.args.first()
        && t.elems.is_empty()
    {
        return ReturnKind::ResultUnit;
    }
    ReturnKind::Result
}

/// Emit the `Gateway` override for `on_connect` / `on_disconnect` delegating
/// to the user method, spanned at `at` so rustc refuses two there.
fn hook_override(hook: &str, method: &ImplItemFn, at: Span) -> syn::Result<TokenStream2> {
    let hook_ident = syn::Ident::new(hook, at);
    let method_name = method.sig.ident.clone();
    if !returns_unit(&method.sig.output) {
        return Err(syn::Error::new_spanned(
            &method.sig.output,
            format!(
                "a #[{hook}] hook returns `()`, written out or left out: the gateway calls it \
                 and moves on, so a future it returned would be dropped without ever being \
                 polled and an error would be discarded — write `async fn`, and handle a \
                 failure inside the method"
            ),
        ));
    }

    let mut client_ty: Option<&Type> = None;
    for arg in method.sig.inputs.iter().skip(1) {
        let FnArg::Typed(pt) = arg else { continue };
        if reference_parameter(pt.ty.as_ref()).is_none() {
            return Err(syn::Error::new_spanned(
                &pt.ty,
                format!("a #[{hook}] hook takes only an optional `&WsClient<Self>` parameter"),
            ));
        }
        if client_ty.is_some() {
            return Err(syn::Error::new_spanned(
                &pt.ty,
                format!("a #[{hook}] hook takes at most one `&WsClient<Self>` parameter"),
            ));
        }
        client_ty = Some(pt.ty.as_ref());
    }

    let body = match client_ty {
        Some(ty) => {
            let lent = lent_client(ty);
            let call = await_if_async(&method.sig, quote!(Self::#method_name(self, #lent)));
            quote! { #call; }
        }
        None => {
            let call = await_if_async(&method.sig, quote!(Self::#method_name(self)));
            quote! {
                let _ = __client;
                #call;
            }
        }
    };
    // The receiver and the client take the call site's span, where the body reads
    // them: at `at` they do not resolve when `tt` fragments wrote the hook.
    let inputs = quote!(&self, __client: &::nest_rs_ws::WsClient<Self>);
    Ok(quote_spanned! {at=>
        async fn #hook_ident(#inputs) {
            #body
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tokens` as a `ty` fragment hands them: inside an invisible group.
    fn fragment(tokens: TokenStream2) -> TokenStream2 {
        proc_macro2::TokenTree::Group(proc_macro2::Group::new(
            proc_macro2::Delimiter::None,
            tokens,
        ))
        .into()
    }

    fn ty(tokens: TokenStream2) -> Type {
        syn::parse2(tokens).expect("a type")
    }

    fn named(tokens: TokenStream2) -> Option<String> {
        own_gateway_named(&ty(tokens)).map(|(_, named, _)| named.to_token_stream().to_string())
    }

    fn written(tokens: TokenStream2) -> String {
        ty(tokens).to_token_stream().to_string()
    }

    #[test]
    fn a_reference_parameter_is_read_through_whatever_wraps_it() {
        for reference in [
            quote!(&WsClient<Self>),
            fragment(quote!(&WsClient<Self>)),
            quote!((&WsClient<Self>)),
            quote!(&'a mut Lobby),
        ] {
            assert!(
                reference_parameter(&ty(reference.clone())).is_some(),
                "`{reference}` is a reference",
            );
        }
        for other in [
            quote!(WsClient<Self>),
            quote!(Piped<Trim>),
            quote!((u8, &str)),
        ] {
            assert!(
                reference_parameter(&ty(other.clone())).is_none(),
                "`{other}` is no reference",
            );
        }
        let handle = fragment(quote!(WsClient<Self>));
        for reference in [quote!(&#handle), quote!(&(WsClient<Self>))] {
            assert!(
                matches!(
                    reference_parameter(&ty(reference.clone())),
                    Some((_, Type::Path(_)))
                ),
                "`{reference}` borrows a path",
            );
        }
    }

    #[test]
    fn a_bare_handle_names_its_gateway_through_whatever_wraps_it() {
        let handle = fragment(quote!(WsClient));
        let lent = fragment(quote!(&WsClient));
        for bare in [
            quote!(&WsClient),
            quote!(&#handle),
            quote!(#lent),
            quote!(&(WsClient)),
            quote!((&WsClient)),
            "&WsClient<>".parse::<TokenStream2>().expect("tokens"),
            "&WsClient::<>".parse::<TokenStream2>().expect("tokens"),
        ] {
            assert_eq!(
                named(bare.clone()),
                Some(written(quote!(&::nest_rs_ws::WsClient<Self>))),
                "`{bare}` names its own gateway",
            );
        }
    }

    #[test]
    fn a_bare_handle_keeps_its_lifetime_unless_static_and_nothing_else() {
        for (goes_on_as, bares) in [
            (
                quote!(&'a ::nest_rs_ws::WsClient<Self>),
                vec![
                    quote!(&'a WsClient),
                    quote!(&'a mut nest_rs::ws::WsClient),
                    quote!((&'a WsClient)),
                    quote!(&'a (WsClient)),
                ],
            ),
            (
                quote!(&'_ ::nest_rs_ws::WsClient<Self>),
                vec![quote!(&'_ WsClient)],
            ),
            (
                quote!(&::nest_rs_ws::WsClient<Self>),
                vec![
                    quote!(&'static WsClient),
                    quote!(&'static mut WsClient),
                    quote!(&mut WsClient),
                    quote!(&crate::owned::WsClient),
                ],
            ),
        ] {
            for bare in bares {
                assert_eq!(
                    named(bare.clone()),
                    Some(written(goes_on_as.clone())),
                    "`{bare}` goes on as `{goes_on_as}`",
                );
            }
        }
    }

    #[test]
    fn a_use_is_kept_only_for_a_path_an_import_can_name() {
        let path = |tokens: TokenStream2| syn::parse2::<Path>(tokens).expect("a path");
        for importable in [
            quote!(WsClient),
            quote!(nest_rs::ws::WsClient),
            quote!(crate::ws::WsClient),
            quote!(::nest_rs::ws::WsClient),
        ] {
            assert!(
                keep_used(&path(importable.clone())).is_some(),
                "`{importable}` is kept used",
            );
        }
        for unimportable in [quote!(Self::WsClient), quote!(Outer<u8>::WsClient)] {
            assert!(
                keep_used(&path(unimportable.clone())).is_none(),
                "`{unimportable}` names no import",
            );
        }
    }

    #[test]
    fn a_handle_naming_a_gateway_is_left_to_its_type() {
        let gateway = fragment(quote!(WsClient<LobbyGateway>));
        for left in [
            quote!(&WsClient<Self>),
            quote!(&#gateway),
            quote!(&Handle),
            quote!(&<Lobby as Served>::WsClient),
            quote!(WsClient),
        ] {
            assert_eq!(named(left.clone()), None, "`{left}` is left to its type");
        }
    }
}
