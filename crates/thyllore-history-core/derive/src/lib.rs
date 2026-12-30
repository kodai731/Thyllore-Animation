mod held;
mod label;
mod policy;

use proc_macro::TokenStream;
use syn::{parse_macro_input, DeriveInput, Error};

#[proc_macro_derive(Recorded, attributes(held))]
pub fn derive_recorded(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    policy::expand_recorded(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

#[proc_macro_derive(Unrecorded, attributes(unrecorded))]
pub fn derive_unrecorded(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    policy::expand_unrecorded(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

#[proc_macro_derive(EditLabel, attributes(edit_label))]
pub fn derive_edit_label(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    label::expand_edit_label(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

#[proc_macro_derive(HeldMemory, attributes(held))]
pub fn derive_held_memory(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    held::expand_held_memory(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}
