//! `#[upload]` — a `multipart/form-data` body declared by one struct: its text
//! fields, then the file.

use nest_rs_codegen::__private::{cfg_attrs, missing_argument, nth_generic_type};
use nest_rs_codegen::Grammar;
use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned as _;
use syn::{Attribute, Field, Fields, ItemStruct, parse_quote};

const FILE: Grammar = Grammar::new("file", &["max_bytes", "accept"]);

/// What the hidden `#[input]` reads of a text field.
const READ_BY_INPUT: [&str; 4] = ["pipe", "schemars", "serde", "validate"];

pub(crate) fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    if !args.is_empty() {
        return Err(syn::Error::new_spanned(
            args,
            "#[upload] takes no arguments",
        ));
    }
    let mut item: ItemStruct = syn::parse2(input)?;
    let (file, declared) = declared_file(&mut item)?;
    let (name, file_name) = (item.ident.clone(), file.ident);
    let part = file_name.as_ref().map(|ident| ident.unraw().to_string());
    let (max_bytes, accept) = file_arguments(&declared)?;
    let declaration = quote_spanned! {declared.span()=>
        ::nest_rs_core::FileDeclaration::new(#part, #max_bytes, &#accept)
    };
    let optional = nth_generic_type(&file.ty, "Option", 0).is_some();
    let sent = match optional {
        true => quote!(file),
        false => quote! {
            file.ok_or_else(|| ::nest_rs_http::__private::missing_file(__UPLOAD_FILE))?
        },
    };

    // The form as an `#[input]`: what decodes its texts and documents it whole, the file a text
    // left empty.
    let mut form = item.clone();
    form.vis = syn::Visibility::Inherited;
    form.ident = parse_quote!(__UploadForm);
    form.attrs.retain(|attr| attr.path().is_ident("doc"));
    let schema_name = name.unraw().to_string();
    form.attrs
        .push(parse_quote!(#[schemars(rename = #schema_name)]));
    if let Some(file) = form.fields.iter_mut().next_back() {
        file.ty = match optional {
            true => parse_quote!(::core::option::Option<::std::string::String>),
            false => parse_quote!(::std::string::String),
        };
        file.attrs.push(parse_quote!(#[schemars(extend(
            "type" = "string",
            "format" = "binary",
            "maxLength" = __UPLOAD_FILE.max_bytes()
        ))]));
    }

    let texts = item.fields.iter().take(item.fields.len() - 1).map(|field| {
        let (cfgs, ident) = (cfg_attrs(&field.attrs), &field.ident);
        quote!(#(#cfgs)* #ident: form.#ident,)
    });
    let texts: TokenStream = texts.collect();
    for field in &mut item.fields {
        field
            .attrs
            .retain(|attr| !READ_BY_INPUT.iter().any(|word| attr.path().is_ident(word)));
    }

    Ok(quote! {
        #item

        const _: () = {
            #[::nest_rs_core::input]
            #form

            // On its own, for `cargo check` to refuse what it refuses.
            const __UPLOAD_FILE: ::nest_rs_core::FileDeclaration = #declaration;

            impl ::nest_rs_core::Upload for #name {
                const FILE: ::nest_rs_core::FileDeclaration = __UPLOAD_FILE;
            }

            impl<'a> ::nest_rs_http::FromRequest<'a> for #name {
                async fn from_request(
                    request: &'a ::nest_rs_http::Request,
                    body: &mut ::nest_rs_http::RequestBody,
                ) -> ::nest_rs_http::Result<Self> {
                    let (form, file) = ::nest_rs_http::__private::read_upload::<__UploadForm>(
                        request, body, __UPLOAD_FILE,
                    )
                    .await?;
                    ::core::result::Result::Ok(Self { #texts #file_name: #sent })
                }
            }

            impl ::nest_rs_http::__private::DocumentedBody for #name {
                fn request_body() -> ::nest_rs_http::RequestBodyMeta {
                    ::nest_rs_http::RequestBodyMeta::Upload(
                        ::nest_rs_http::__private::schema_of::<__UploadForm>,
                        __UPLOAD_FILE,
                    )
                }
            }
        };
    })
}

/// The file of an upload, its last field and the one `#[file(…)]` is on, and that attribute, taken
/// off it.
fn declared_file(item: &mut ItemStruct) -> syn::Result<(Field, Attribute)> {
    let is_file = |attr: &Attribute| attr.path().is_ident("file");
    let declared = item.fields.iter().flat_map(|field| &field.attrs);
    let one = declared.filter(|attr| is_file(attr)).count() == 1;
    let last = match &mut item.fields {
        Fields::Named(fields) if one => fields.named.last_mut(),
        _ => None,
    };
    let Some((field, at)) = last.and_then(|field| {
        let at = field.attrs.iter().position(is_file)?;
        Some((field, at))
    }) else {
        return Err(syn::Error::new_spanned(
            &item.ident,
            "#[upload] takes a struct whose last field, and no other, is its `#[file(…)]`: the \
             texts before it are held to their rules before the file is read, and with two the \
             first would be stored before the second is judged",
        ));
    };
    let declared = field.attrs.remove(at);
    match field.attrs.iter().find(|attr| !attr.path().is_ident("doc")) {
        Some(other) => Err(syn::Error::new_spanned(
            other,
            "#[file] stands alone on its field: the file is held to what it declares, under the \
             field's own name",
        )),
        None => Ok((field.clone(), declared)),
    }
}

/// `#[file(max_bytes = …, accept = […])]`, both of them.
fn file_arguments(declared: &Attribute) -> syn::Result<(syn::Expr, syn::Expr)> {
    let (mut max_bytes, mut accept) = (None, None);
    declared.parse_args_with(|input: syn::parse::ParseStream<'_>| {
        FILE.parse(input, |arg| {
            match arg.key() {
                "max_bytes" => max_bytes = Some(arg.expr()?),
                _ => accept = Some(arg.expr()?),
            }
            Ok(())
        })
    })?;
    let missing =
        |key, example| syn::Error::new_spanned(declared, missing_argument("file", key, example));
    Ok((
        max_bytes.ok_or_else(|| missing("max_bytes", "5 * 1024 * 1024"))?,
        accept.ok_or_else(|| missing("accept", "[\"image/png\"]"))?,
    ))
}
