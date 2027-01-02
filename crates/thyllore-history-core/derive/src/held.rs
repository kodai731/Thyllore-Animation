use proc_macro2::TokenStream;
use quote::{format_ident, quote, ToTokens};
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Error, Expr, Field, Fields, Index, LitStr, Result};

/// How a field enters the sum; `#[held(with = path)]` and `#[held(skip = "reason")]` replace its own `HeldMemory`.
enum Measure {
    Itself,
    With(Expr),
    Skipped,
}

pub(crate) fn expand_held_memory(input: &DeriveInput) -> Result<TokenStream> {
    let name = &input.ident;
    let (impl_generics, type_generics, _) = input.generics.split_for_impl();
    let where_clause = measured_field_bounds(input)?;

    let total = match &input.data {
        Data::Struct(data) => {
            let terms = data
                .fields
                .iter()
                .enumerate()
                .map(|(position, field)| {
                    let member = match &field.ident {
                        Some(ident) => quote! { #ident },
                        None => {
                            let index = Index::from(position);
                            quote! { #index }
                        }
                    };
                    held_term(field, quote! { &self.#member })
                })
                .collect::<Result<Vec<_>>>()?;

            quote! { ::thyllore_history_core::HeldBytes::default() #(#terms)* }
        }
        Data::Enum(data) => {
            let arms = data
                .variants
                .iter()
                .map(|variant| {
                    let variant_name = &variant.ident;
                    let bindings: Vec<_> = (0..variant.fields.len())
                        .map(|position| format_ident!("field_{position}"))
                        .collect();
                    let terms = variant
                        .fields
                        .iter()
                        .zip(&bindings)
                        .map(|(field, binding)| held_term(field, quote! { #binding }))
                        .collect::<Result<Vec<_>>>()?;
                    let pattern = match &variant.fields {
                        Fields::Named(fields) => {
                            let names = fields.named.iter().map(|field| &field.ident);
                            quote! { { #(#names: #bindings,)* } }
                        }
                        Fields::Unnamed(_) => quote! { (#(#bindings,)*) },
                        Fields::Unit => quote! {},
                    };

                    Ok(quote! {
                        Self::#variant_name #pattern => {
                            #(let _ = #bindings;)*
                            ::thyllore_history_core::HeldBytes::default() #(#terms)*
                        }
                    })
                })
                .collect::<Result<Vec<_>>>()?;

            quote! { match self { #(#arms)* } }
        }
        Data::Union(_) => {
            return Err(Error::new(
                name.span(),
                "derive(HeldMemory) adds up the fields of a struct or of an enum variant",
            ));
        }
    };

    Ok(quote! {
        impl #impl_generics ::thyllore_history_core::HeldMemory for #name #type_generics #where_clause {
            fn held_bytes(&self) -> ::thyllore_history_core::HeldBytes {
                #total
            }
        }
    })
}

fn held_term(field: &Field, value: TokenStream) -> Result<TokenStream> {
    Ok(match measure_of(field)? {
        Measure::Itself => quote! { + ::thyllore_history_core::HeldMemory::held_bytes(#value) },
        Measure::With(measure) => quote! { + #measure(#value) },
        Measure::Skipped => quote! {},
    })
}

fn measure_of(field: &Field) -> Result<Measure> {
    let Some(attribute) = field
        .attrs
        .iter()
        .find(|attribute| attribute.path().is_ident("held"))
    else {
        return Ok(Measure::Itself);
    };

    let setting: syn::MetaNameValue = attribute.parse_args()?;
    if setting.path.is_ident("with") {
        return Ok(Measure::With(setting.value));
    }
    if setting.path.is_ident("skip") {
        let reason: LitStr = syn::parse2(setting.value.to_token_stream())?;
        if reason.value().trim().is_empty() {
            return Err(Error::new(
                reason.span(),
                "skip states why the history does not hold the field's memory",
            ));
        }
        return Ok(Measure::Skipped);
    }

    Err(Error::new(
        setting.path.span(),
        "a field is measured by #[held(with = path::to::function)] or left out by #[held(skip = \"reason\")]",
    ))
}

/// A generic type holds memory when its measured fields do, whatever its parameters are.
fn measured_field_bounds(input: &DeriveInput) -> Result<TokenStream> {
    let predicates = input
        .generics
        .where_clause
        .as_ref()
        .map(|clause| &clause.predicates);
    if input.generics.params.is_empty() {
        return Ok(quote! { where #predicates });
    }

    let fields: Vec<&Field> = match &input.data {
        Data::Struct(data) => data.fields.iter().collect(),
        Data::Enum(data) => data
            .variants
            .iter()
            .flat_map(|variant| variant.fields.iter())
            .collect(),
        Data::Union(_) => Vec::new(),
    };
    let mut measured_types = Vec::new();
    for field in fields {
        if matches!(measure_of(field)?, Measure::Itself) {
            measured_types.push(&field.ty);
        }
    }

    Ok(quote! {
        where
            #(#measured_types: ::thyllore_history_core::HeldMemory,)*
            #predicates
    })
}
