use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{Expr, ItemStruct};

use nest_rs_codegen::__private::{
    InjectableBody, Residency, build_injectable_body, dependencies_method, dependency_names_method,
    from_container_method, from_scope_method, injected_method, injected_names_method,
    injected_optional_method, injected_optional_names_method, injected_remedies_method,
    key_as_written, optional_dependencies_method, optional_dependency_names_method,
    parse_provider_host, provider_residency, unknown_value,
};

pub(crate) fn injectable(args: TokenStream, input: TokenStream) -> TokenStream {
    let expanded = parse_injectable_scope(args.into()).and_then(|scope| {
        let item = parse_provider_host(input.into())?;
        provider(item, scope, quote!(builder))
    });
    match expanded {
        Ok(expanded) => expanded.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// `item` as a provider of `scope`; a singleton's registration ends with
/// `then`, an expression of the `builder` it was provided into.
pub(crate) fn provider(
    mut item: ItemStruct,
    scope: InjectableScope,
    then: TokenStream2,
) -> syn::Result<TokenStream2> {
    let InjectableBody {
        ctor,
        dep_keys,
        dep_names,
        opt_keys,
        opt_names,
        remedies,
    } = build_injectable_body(&mut item)?;

    let name = item.ident.clone();
    let (impl_generics, ty_generics, where_clause) = item.generics.split_for_impl();
    // One constructor holds `ctor`, so what it refuses is said once. A scoped host
    // keeps the container's for `as dyn Trait`, which refuses it before any call.
    let (from_container, from_scope) = match scope {
        InjectableScope::Singleton => (from_container_method(&ctor), TokenStream2::new()),
        InjectableScope::Request | InjectableScope::Transient => (
            from_container_method(&quote!(::core::unreachable!("built from a scope alone"))),
            from_scope_method(&ctor),
        ),
    };
    let injected = injected_method(&dep_keys);
    // Every scope, so the access graph names a lazily-built provider's missing dependency.
    let injected_names = injected_names_method(&dep_names);
    let injected_optional = injected_optional_method(&opt_keys);
    let injected_optional_names = injected_optional_names_method(&opt_names);
    let injected_remedies = injected_remedies_method(&remedies);

    // Every scope: a missing impl could be written by hand and lie about residency.
    let singleton_marker = provider_residency(
        &name,
        &item.generics,
        match scope {
            InjectableScope::Singleton => Residency::Singleton,
            InjectableScope::Request => Residency::Request,
            InjectableScope::Transient => Residency::Transient,
        },
    );

    let (scope_variant, then_overridden) = match scope {
        InjectableScope::Singleton => (quote!(Singleton), then.clone()),
        InjectableScope::Request => (quote!(Request), quote!(builder)),
        InjectableScope::Transient => (quote!(Transient), quote!(builder)),
    };
    // A test's override stands in: claimed, nothing built, and what `then`
    // attaches by type alone still attached.
    let register_overridden = quote! {
        fn __nestrs_register_overridden(
            builder: ::nest_rs_core::ContainerBuilder,
        ) -> ::nest_rs_core::ContainerBuilder {
            let builder = ::nest_rs_core::__private::claim_own_override::<Self>(
                builder,
                ::nest_rs_core::ProviderScope::#scope_variant,
            );
            #then_overridden
        }
    };

    let (
        dependencies,
        dependency_names,
        optional_dependencies,
        optional_dependency_names,
        register_fn,
    ) = match scope {
        InjectableScope::Singleton => (
            dependencies_method(&dep_keys),
            dependency_names_method(&dep_names),
            optional_dependencies_method(&opt_keys),
            optional_dependency_names_method(&opt_names),
            quote! {
                fn register(
                    builder: ::nest_rs_core::ContainerBuilder,
                ) -> ::nest_rs_core::ContainerBuilder {
                    let __snapshot = builder.snapshot();
                    let __value = Self::__nestrs_from_container(&__snapshot);
                    let builder = builder.provide(__value);
                    #then
                }
            },
        ),
        InjectableScope::Request => (
            dependencies_method(&[]),
            dependency_names_method(&[]),
            optional_dependencies_method(&[]),
            optional_dependency_names_method(&[]),
            quote! {
                fn register(
                    builder: ::nest_rs_core::ContainerBuilder,
                ) -> ::nest_rs_core::ContainerBuilder {
                    builder.provide_scoped::<Self, _>(|__scope| {
                        Self::__nestrs_from_scope(__scope)
                    })
                }
            },
        ),
        InjectableScope::Transient => (
            dependencies_method(&[]),
            dependency_names_method(&[]),
            optional_dependencies_method(&[]),
            optional_dependency_names_method(&[]),
            quote! {
                fn register(
                    builder: ::nest_rs_core::ContainerBuilder,
                ) -> ::nest_rs_core::ContainerBuilder {
                    builder.provide_transient::<Self, _>(|__scope| {
                        Self::__nestrs_from_scope(__scope)
                    })
                }
            },
        ),
    };

    Ok(quote! {
        #item

        impl #impl_generics #name #ty_generics #where_clause {
            #from_container
            #from_scope
        }

        impl #impl_generics ::nest_rs_core::Discoverable for #name #ty_generics #where_clause {
            #dependencies
            #dependency_names
            #optional_dependencies
            #optional_dependency_names
            #injected
            #injected_names
            #injected_optional
            #injected_optional_names
            #injected_remedies

            #register_fn

            #register_overridden
        }

        #singleton_marker
    })
}

#[derive(Clone, Copy)]
pub(crate) enum InjectableScope {
    Singleton,
    Request,
    Transient,
}

const INJECTABLE: nest_rs_codegen::Grammar =
    nest_rs_codegen::Grammar::new("injectable", &["scope"]);

const SCOPES: [&str; 3] = ["singleton", "request", "transient"];

fn parse_injectable_scope(args: TokenStream2) -> syn::Result<InjectableScope> {
    if args.is_empty() {
        return Ok(InjectableScope::Singleton);
    }
    let mut scope: Option<InjectableScope> = None;
    INJECTABLE.parse2(args, |arg| {
        let value = arg.expr()?;
        let Expr::Path(path) = &value else {
            return Err(syn::Error::new_spanned(
                &value,
                unknown_value("injectable", "scope", &quote!(#value).to_string(), &SCOPES),
            ));
        };
        let written = key_as_written(&path.path);
        scope = Some(match written.as_str() {
            "singleton" => InjectableScope::Singleton,
            "request" => InjectableScope::Request,
            "transient" => InjectableScope::Transient,
            other => {
                return Err(syn::Error::new_spanned(
                    &value,
                    unknown_value("injectable", "scope", other, &SCOPES),
                ));
            }
        });
        Ok(())
    })?;
    Ok(scope.unwrap_or(InjectableScope::Singleton))
}
