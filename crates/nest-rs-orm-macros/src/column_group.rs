//! `#[column_group]` — one value over several columns.

use nest_rs_codegen::__private::{item_shape, parse_each};
use nest_rs_codegen::{Grammar, Refusals};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::{Fields, Item, ItemStruct};

use crate::column_size::ColumnSize;
use crate::entity::{self, quiet, taken, unconditional, underived};

/// Every key `#[column]` takes on a member.
const COLUMN: Grammar =
    Grammar::new("column", &["length", "precision", "scale"]).elsewhere(of_a_field);

/// The refusal of what an entity's field alone says.
fn of_a_field(key: &str) -> Option<String> {
    entity::COLUMN.keys().contains(&key).then(|| {
        "#[column] applies to a field of an entity: a group's member is named by its field".into()
    })
}

pub(crate) fn column_group(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let mut item = declared(syn::parse2(input)?)?;
    let mut refusals = Refusals::default();
    if !args.is_empty() {
        let why = "#[column_group] takes no arguments: the field holding it names its columns";
        refusals.push(syn::Error::new_spanned(args, why));
    }
    let derived = ["Clone", "Debug"];
    underived("column_group", &derived, &item.attrs, &mut refusals);
    let mut sizes = Vec::with_capacity(item.fields.len());
    for field in &mut item.fields {
        unconditional("column_group", "a field", &field.attrs, &mut refusals);
        let mut size = ColumnSize::default();
        for attr in taken(&mut field.attrs, "column", &mut refusals) {
            refusals.handle(attr.parse_args_with(|input: ParseStream<'_>| {
                parse_each(&COLUMN, input, &mut true, |arg| size.read(&arg))
            }));
        }
        sizes.push(size.of(&field.ty, &mut refusals));
    }
    refusals.finish()?;

    // No type of an app's is named as a parameter here is, or a member's would be read as it.
    let (mut members, mut named, mut infos) = (vec![], vec![], vec![]);
    let (mut reads, mut writes, mut columns_of, mut held) = (vec![], vec![], vec![], vec![]);
    for (field, size) in item.fields.iter().zip(sizes) {
        let Some(ident) = &field.ident else {
            continue;
        };
        let (member, name) = (quiet(ident), ident.unraw().to_string());
        let (ty, vis) = (&field.ty, &field.vis);
        let at = Span::call_site().located_at(ty.span());
        let sized = size.map(|size| quote_spanned!(at=> .sized(#size)));
        infos.push(quote_spanned! {at=>
            ::nest_rs_database::__private::MemberInfo::of::<#ty>(
                ::core::option::Option::Some(#name)
            )#sized
        });
        reads.push(quote_spanned!(at=> #member: row.read::<#ty>()?));
        writes.push(quote_spanned!(at=> changes.member::<#ty>(column, #name, self.#member)));
        named.push(quote!(#member: ::nest_rs_database::__private::member(group, #name)));
        let column = quote_spanned! {at=>
            ::nest_rs_database::__private::Column<
                __E,
                <__N as ::nest_rs_database::__private::Nulls>::Member<#ty>,
            >
        };
        // Asked by each item below, which takes it as given: said once, at the type.
        held.push(quote_spanned! {at=>
            #ty: ::nest_rs_database::__private::ColumnType<
                Scalar: ::nest_rs_database::__private::Equal,
            >
        });
        let doc = format!("The `{name}` column.");
        columns_of.push(quote!(#[doc = #doc] #vis #member: #column));
        members.push(member);
    }

    let (group, vis) = (&item.ident, &item.vis);
    let any = members.first();
    let columns = quiet(&format_ident!("{group}Columns"));
    let doc = format!("The columns of a `{}`.", group.unraw());
    Ok(quote! {
        #[derive(::core::clone::Clone, ::core::fmt::Debug)]
        #item

        impl ::nest_rs_database::__private::Members for #group
        where
            #(#held),*
        {
            const MEMBERS: &'static [::nest_rs_database::__private::MemberInfo] = &[#(#infos),*];
            type Columns<__E, __N: ::nest_rs_database::__private::Nulls> = #columns<__E, __N>;

            fn read(
                row: &mut ::nest_rs_database::__private::RowReader<'_>,
            ) -> ::core::result::Result<Self, ::nest_rs_database::__private::EngineError> {
                ::core::result::Result::Ok(Self { #(#reads),* })
            }

            fn write(
                self,
                column: &'static str,
                changes: &mut ::nest_rs_database::__private::Changeset,
            ) {
                #(#writes;)*
            }
        }

        impl ::nest_rs_database::__private::WireType for #group {
            type Wire = Self;

            fn wire(self) -> Self {
                self
            }
        }

        #[doc = #doc]
        #vis struct #columns<
            __E,
            __N: ::nest_rs_database::__private::Nulls = ::nest_rs_database::__private::Said,
        >
        where
            #(#held),*
        {
            #(#columns_of),*
        }

        impl<__E, __N: ::nest_rs_database::__private::Nulls> ::core::clone::Clone for #columns<__E, __N>
        where
            #(#held),*
        {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl<__E, __N: ::nest_rs_database::__private::Nulls> ::core::marker::Copy for #columns<__E, __N>
        where
            #(#held),*
        {
        }

        impl<__E, __N: ::nest_rs_database::__private::Nulls> #columns<__E, __N>
        where
            #(#held),*
        {
            #[doc(hidden)]
            pub const fn __nestrs_named(group: &'static str) -> Self {
                Self { #(#named),* }
            }

            /// Each of them holds what `value` does, a null being one.
            pub fn eq(
                self,
                value: impl ::core::borrow::Borrow<#group>,
            ) -> ::nest_rs_database::__private::Condition<__E> {
                let value: &#group = ::core::borrow::Borrow::borrow(&value);
                #(::nest_rs_database::__private::holds(
                    self.#members,
                    ::core::clone::Clone::clone(&value.#members),
                ))&*
            }

            #[doc(hidden)]
            pub fn ne<__V>(self, _: __V) -> ::nest_rs_database::__private::Condition<__E>
            where
                Self: ::nest_rs_database::__private::Unequal<__E>,
            {
                ::nest_rs_database::__private::Unequal::unequal(self)
            }
        }

        #[diagnostic::do_not_recommend]
        impl<__E, __N> ::nest_rs_database::__private::ColumnList<__E> for #columns<__E, __N>
        where
            __N: ::nest_rs_database::__private::Nulls,
            #(#held),*
        {
            fn name(
                self,
                columns: &mut ::std::vec::Vec<::nest_rs_database::__private::ColumnName>,
            ) {
                #(::nest_rs_database::__private::ColumnList::<__E>::name(self.#members, columns);)*
            }
        }

        #[diagnostic::do_not_recommend]
        impl<__E, __R, __N> ::nest_rs_database::__private::Settable<__E, __R, #group, ()>
            for #columns<__E, __N>
        where
            __N: ::nest_rs_database::__private::Nulls,
            #(#held),*
        {
            fn set(self, value: #group, changes: &mut ::nest_rs_database::__private::Changeset) {
                changes.group(self.#any, value);
            }
        }

        #[diagnostic::do_not_recommend]
        impl<__E, __R>
            ::nest_rs_database::__private::Settable<__E, __R, ::core::option::Option<#group>, ()>
            for #columns<__E, ::nest_rs_database::__private::Unsaid>
        where
            #(#held),*
        {
            fn set(
                self,
                value: ::core::option::Option<#group>,
                changes: &mut ::nest_rs_database::__private::Changeset,
            ) {
                changes.group(self.#any, value);
            }
        }

        impl<__E> #columns<__E, ::nest_rs_database::__private::Unsaid>
        where
            #(#held),*
        {
            /// None stands there.
            pub fn is_null(self) -> ::nest_rs_database::__private::Condition<__E> {
                #(self.#members.is_null())&*
            }

            /// One stands there.
            pub fn is_not_null(self) -> ::nest_rs_database::__private::Condition<__E> {
                !self.is_null()
            }
        }
    })
}

/// The struct a group is declared by, or the refusal naming what was written.
fn declared(item: Item) -> syn::Result<ItemStruct> {
    let shape = match &item {
        Item::Struct(item) if !item.generics.params.is_empty() => "a generic struct",
        Item::Struct(item) => match &item.fields {
            Fields::Named(fields) if !fields.named.is_empty() => return Ok(item.clone()),
            Fields::Named(_) => "a struct of no field",
            Fields::Unnamed(_) => "a tuple struct",
            Fields::Unit => "a unit struct",
        },
        other => item_shape(other).unwrap_or("not a struct"),
    };
    Err(syn::Error::new_spanned(
        &item,
        format!(
            "#[column_group] applies to a struct with named fields, and this is {shape} (e.g. \
             `#[column_group] pub struct Address {{ pub street: String, pub city: String }}`)"
        ),
    ))
}
