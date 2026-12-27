use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use syn::{
    Data, DeriveInput, Expr, ExprLit, Field, Fields, GenericArgument, Lit, Meta,
    PathArguments, PathSegment, Token, Type, parse_macro_input, punctuated::Punctuated,
};

#[proc_macro_derive(Schema)]
pub fn derive_schema(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match impl_schema(&input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn impl_schema(input: &DeriveInput) -> Result<TokenStream2, syn::Error> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "Schema derive only supports non-generic structs",
        ));
    }
    let fields = match &input.data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(named) => &named.named,
            _ => {
                return Err(syn::Error::new_spanned(
                    &input.ident,
                    "Schema derive only supports named structs",
                ));
            }
        },
        _ => {
            return Err(syn::Error::new_spanned(
                &input.ident,
                "Schema derive only supports named structs",
            ));
        }
    };
    let mut names = Vec::new();
    let mut schemas = Vec::new();
    let mut required = Vec::new();
    for field in fields {
        let Some(ident) = &field.ident else {
            return Err(syn::Error::new_spanned(
                field,
                "Schema derive only supports named fields",
            ));
        };
        let name = serde_rename(field).unwrap_or_else(|| ident.to_string());
        let (schema, optional) = schema_for_type(&field.ty)?;
        let schema = match doc_description(field) {
            Some(description) => {
                let description = syn::LitStr::new(&description, Span::call_site());
                quote! {
                    {
                        let mut schema = #schema;
                        schema["description"] = serde_json::json!(#description);
                        schema
                    }
                }
            }
            None => schema,
        };
        let name = syn::LitStr::new(&name, Span::call_site());
        names.push(name.clone());
        schemas.push(schema);
        if !optional {
            required.push(name);
        }
    }
    let ident = &input.ident;
    Ok(quote! {
        impl #ident {
            pub(crate) fn parameters() -> serde_json::Value {
                let mut properties = serde_json::Map::new();
                #(
                    properties.insert(#names.to_string(), #schemas);
                )*
                serde_json::json!({
                    "type": "object",
                    "properties": serde_json::Value::Object(properties),
                    "required": [#(#required),*],
                })
            }
        }
    })
}

fn serde_rename(field: &Field) -> Option<String> {
    for attr in &field.attrs {
        if !attr.path().is_ident("serde") {
            continue;
        }
        let metas = attr
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .ok()?;
        for meta in metas {
            if let Meta::NameValue(name_value) = meta
                && name_value.path.is_ident("rename")
                && let Expr::Lit(ExprLit {
                    lit: Lit::Str(value),
                    ..
                }) = &name_value.value
            {
                return Some(value.value());
            }
        }
    }
    None
}

fn doc_description(field: &Field) -> Option<String> {
    let lines: Vec<_> = field
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .filter_map(|attr| {
            let Meta::NameValue(name_value) = &attr.meta else {
                return None;
            };
            let Expr::Lit(ExprLit {
                lit: Lit::Str(text),
                ..
            }) = &name_value.value
            else {
                return None;
            };
            let text = text.value();
            let line = text.trim();
            (!line.is_empty()).then(|| line.to_string())
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join(" "))
}

fn schema_for_type(ty: &Type) -> Result<(TokenStream2, bool), syn::Error> {
    let Type::Path(path) = ty else {
        return Err(syn::Error::new_spanned(ty, "unsupported Schema field type"));
    };
    let Some(segment) = path.path.segments.last() else {
        return Err(syn::Error::new_spanned(path, "unsupported Schema field type"));
    };
    match segment.ident.to_string().as_str() {
        "Option" => {
            let Some(inner) = inner_type(segment) else {
                return Err(syn::Error::new_spanned(
                    segment,
                    "Option fields need one inner type",
                ));
            };
            let (schema, _) = schema_for_type(inner)?;
            Ok((schema, true))
        }
        "Vec" => {
            let Some(inner) = inner_type(segment) else {
                return Err(syn::Error::new_spanned(
                    segment,
                    "Vec fields need one inner type",
                ));
            };
            let (inner, _) = schema_for_type(inner)?;
            Ok((
                quote! {
                    serde_json::json!({ "type": "array", "items": #inner })
                },
                false,
            ))
        }
        "String" | "str" | "PathBuf" => Ok((typed("string"), false)),
        "bool" => Ok((typed("boolean"), false)),
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64"
        | "u128" | "usize" => Ok((typed("integer"), false)),
        "f32" | "f64" => Ok((typed("number"), false)),
        other => Err(syn::Error::new_spanned(
            segment,
            format!("unsupported Schema field type: {other}"),
        )),
    }
}

fn typed(ty: &'static str) -> TokenStream2 {
    quote! { serde_json::json!({ "type": #ty }) }
}

fn inner_type(segment: &PathSegment) -> Option<&Type> {
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    match args.args.first() {
        Some(GenericArgument::Type(ty)) if args.args.len() == 1 => Some(ty),
        _ => None,
    }
}
