use proc_macro::TokenStream;

#[proc_macro]
pub fn key(_: TokenStream) -> TokenStream {
    format!("{}u8", generator::key()).parse().unwrap()
}
