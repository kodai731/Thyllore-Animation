mod policy;

use proc_macro::TokenStream;
use syn::{parse_macro_input, DeriveInput, Error};

#[proc_macro_derive(Recorded)]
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
