use proc_macro2::TokenStream;
use quote::quote;
use syn::{Attribute, Data, DeriveInput, Error, Fields, Ident, LitStr, Result};

pub(crate) fn expand_edit_label(input: &DeriveInput) -> Result<TokenStream> {
    let name = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();

    let label = match &input.data {
        Data::Struct(_) => {
            let label = label_of(&input.attrs, name)?;
            quote! { #label }
        }
        Data::Enum(data) => {
            let arms = data
                .variants
                .iter()
                .map(|variant| {
                    let variant_name = &variant.ident;
                    let label = label_of(&variant.attrs, variant_name)?;
                    let fields = match &variant.fields {
                        Fields::Named(_) => quote! { { .. } },
                        Fields::Unnamed(_) => quote! { (..) },
                        Fields::Unit => quote! {},
                    };

                    Ok(quote! { Self::#variant_name #fields => #label })
                })
                .collect::<Result<Vec<_>>>()?;

            quote! { match self { #(#arms,)* } }
        }
        Data::Union(_) => {
            return Err(Error::new(
                name.span(),
                "derive(EditLabel) names a struct or the variants of an enum",
            ));
        }
    };

    Ok(quote! {
        impl #impl_generics ::thyllore_history_core::EditLabel for #name #type_generics #where_clause {
            fn edit_label(&self) -> &'static str {
                #label
            }
        }
    })
}

/// `#[edit_label("..")]` when the item carries one, otherwise its name as a sentence.
fn label_of(attributes: &[Attribute], name: &Ident) -> Result<String> {
    let written = attributes
        .iter()
        .find(|attribute| attribute.path().is_ident("edit_label"));

    match written {
        Some(attribute) => Ok(attribute.parse_args::<LitStr>()?.value()),
        None => Ok(sentence_of(&name.to_string())),
    }
}

/// `MoveSelectedKeyframes` reads `Move selected keyframes`.
fn sentence_of(camel_case_name: &str) -> String {
    let mut sentence = String::with_capacity(camel_case_name.len() + 4);

    for (position, letter) in camel_case_name.chars().enumerate() {
        if position == 0 {
            sentence.push(letter);
            continue;
        }
        if letter.is_uppercase() {
            sentence.push(' ');
        }
        sentence.extend(letter.to_lowercase());
    }

    sentence
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camel_case_name_reads_as_a_sentence() {
        assert_eq!(
            sentence_of("MoveSelectedKeyframes"),
            "Move selected keyframes"
        );
        assert_eq!(sentence_of("Bake"), "Bake");
    }
}
