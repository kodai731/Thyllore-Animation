use proc_macro2::TokenStream;
use quote::quote;
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Error, Field, Fields, Generics, Result, Type};

use crate::held::expand_held_memory;

const INTERIOR_MUTABLE_TYPES: [&str; 6] =
    ["Cell", "RefCell", "Mutex", "RwLock", "OnceCell", "OnceLock"];

const UNRECORDED_REASONS: [(&str, &str); 5] = [
    ("view", "View"),
    ("derived", "Derived"),
    ("transient", "Transient"),
    ("asset", "Asset"),
    ("structure", "Structure"),
];

pub(crate) fn expand_recorded(input: &DeriveInput) -> Result<TokenStream> {
    for field in all_fields(&input.data) {
        reject_interior_mutability(field)?;
    }

    let name = &input.ident;
    let (impl_generics, type_generics, where_clause) = static_generics(&input.generics);
    let held_memory = expand_held_memory(input)?;

    Ok(quote! {
        #held_memory

        impl #impl_generics ::thyllore_history_core::HistoryPolicy for #name #type_generics #where_clause {
            const RECORDING: ::thyllore_history_core::Recording =
                ::thyllore_history_core::Recording::Recorded;

            fn snapshot_for_history(&self) -> ::core::option::Option<Self> {
                ::core::option::Option::Some(::core::clone::Clone::clone(self))
            }

            fn is_unchanged_since(&self, before: &Self) -> bool {
                ::core::cmp::PartialEq::eq(self, before)
            }

            fn snapshot_held_bytes(snapshot: &Self) -> ::thyllore_history_core::HeldBytes {
                ::thyllore_history_core::HeldMemory::held_bytes(snapshot)
            }
        }

        impl #impl_generics ::thyllore_history_core::Recorded for #name #type_generics #where_clause {}

        impl #impl_generics ::thyllore_history_core::Persisted for #name #type_generics #where_clause {}
    })
}

pub(crate) fn expand_unrecorded(input: &DeriveInput) -> Result<TokenStream> {
    let reason = unrecorded_reason(input)?;
    let name = &input.ident;
    let (impl_generics, type_generics, where_clause) = static_generics(&input.generics);
    let persisted = (reason == "View").then(|| {
        quote! {
            impl #impl_generics ::thyllore_history_core::Persisted for #name #type_generics #where_clause {}
        }
    });

    Ok(quote! {
        #persisted

        impl #impl_generics ::thyllore_history_core::HistoryPolicy for #name #type_generics #where_clause {
            const RECORDING: ::thyllore_history_core::Recording =
                ::thyllore_history_core::Recording::Unrecorded(
                    ::thyllore_history_core::UnrecordedReason::#reason,
                );

            fn snapshot_for_history(&self) -> ::core::option::Option<Self> {
                ::core::option::Option::None
            }

            fn is_unchanged_since(&self, _: &Self) -> bool {
                true
            }

            fn snapshot_held_bytes(_: &Self) -> ::thyllore_history_core::HeldBytes {
                ::thyllore_history_core::HeldBytes::default()
            }
        }
    })
}

fn unrecorded_reason(input: &DeriveInput) -> Result<syn::Ident> {
    let attribute = input
        .attrs
        .iter()
        .find(|attribute| attribute.path().is_ident("unrecorded"))
        .ok_or_else(|| {
            Error::new(
                input.ident.span(),
                "derive(Unrecorded) needs #[unrecorded(view | derived | transient | asset | structure)]",
            )
        })?;

    let written: syn::Ident = attribute.parse_args()?;
    UNRECORDED_REASONS
        .iter()
        .find(|(keyword, _)| written == keyword)
        .map(|(_, variant)| syn::Ident::new(variant, written.span()))
        .ok_or_else(|| {
            Error::new(
                written.span(),
                "the reason is one of view, derived, transient, asset, structure",
            )
        })
}

fn static_generics(
    generics: &Generics,
) -> (syn::ImplGenerics<'_>, syn::TypeGenerics<'_>, TokenStream) {
    let (impl_generics, type_generics, where_clause) = generics.split_for_impl();
    let predicates = where_clause.map(|clause| &clause.predicates);

    (
        impl_generics,
        type_generics,
        quote! { where Self: 'static, #predicates },
    )
}

fn all_fields(data: &Data) -> Vec<&Field> {
    match data {
        Data::Struct(data) => fields_of(&data.fields),
        Data::Enum(data) => data
            .variants
            .iter()
            .flat_map(|variant| fields_of(&variant.fields))
            .collect(),
        Data::Union(data) => data.fields.named.iter().collect(),
    }
}

fn fields_of(fields: &Fields) -> Vec<&Field> {
    fields.iter().collect()
}

fn reject_interior_mutability(field: &Field) -> Result<()> {
    let Type::Path(path) = &field.ty else {
        return Ok(());
    };
    let Some(last) = path.path.segments.last() else {
        return Ok(());
    };

    if INTERIOR_MUTABLE_TYPES
        .iter()
        .any(|interior| last.ident == interior)
    {
        return Err(Error::new(
            field.ty.span(),
            "a Recorded type is written through &mut only: a field with interior mutability escapes the history",
        ));
    }
    Ok(())
}
