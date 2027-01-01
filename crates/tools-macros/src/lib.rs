use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use syn::{
    Attribute, Data, DataStruct, DeriveInput, Expr, ExprLit, Field, Fields, GenericArgument, Lit,
    LitStr, Meta, PathArguments, PathSegment, Token, Type, parse_macro_input,
    punctuated::Punctuated,
};

/// Derives `tools::ToolSchema` for a struct whose fields are a tool's inputs.
///
/// The name is the snake_case struct name, the description is the struct doc
/// comment (required), and each field becomes a JSON Schema property described by its
/// doc comment. `Option` fields are not required. `#[serde(rename = "...")]`
/// on a field renames its property; other serde attributes that change the
/// accepted input are rejected.
///
/// `#[tool(reason)]` adds a required `reason` property, which the model fills
/// in for the user and `tools::reason` reads back out of the arguments.
///
/// ```rust,ignore
/// /// Create a file, or replace the whole contents of an existing one.
/// #[derive(Deserialize, ToolSchema)]
/// #[tool(reason)]
/// struct WriteFile {
///     /// Full path of the file to write.
///     path: String,
///     content: String,
/// }
///
/// impl Tool for WriteFile {
///     type Ctx = ();
///     type Output = String;
///
///     async fn run(self, _ctx: &()) -> Result<String, String> {
///         ...
///     }
/// }
/// ```
#[proc_macro_derive(ToolSchema, attributes(tool))]
pub fn derive_tool_schema(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    impl_tool_schema(&input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn impl_tool_schema(input: &DeriveInput) -> syn::Result<TokenStream2> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "ToolSchema derive only supports non-generic structs",
        ));
    }
    let Data::Struct(DataStruct {
        fields: Fields::Named(fields),
        ..
    }) = &input.data
    else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "ToolSchema derive only supports structs with named fields",
        ));
    };
    reject_container_serde(&input.attrs)?;

    let mut names = Vec::new();
    let mut schemas = Vec::new();
    let mut required = Vec::new();
    for field in &fields.named {
        let name = match serde_rename(field)? {
            Some(name) => name,
            None => field
                .ident
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
        };
        let name = LitStr::new(&name, Span::call_site());
        let (schema, optional) = schema_for_type(&field.ty)?;
        schemas.push(match doc_description(&field.attrs) {
            Some(description) => quote! { { #schema, "description": #description } },
            None => quote! { { #schema } },
        });
        if !optional {
            required.push(name.clone());
        }
        names.push(name);
    }

    let ident = &input.ident;
    let name = snake_case(&ident.to_string());
    let Some(description) = doc_description(&input.attrs) else {
        return Err(syn::Error::new_spanned(
            ident,
            "tools need a doc comment; it is the description shown to the model",
        ));
    };
    let ToolOptions { reason } = tool_options(&input.attrs)?;
    if reason {
        let reason = LitStr::new("reason", Span::call_site());
        schemas.push(quote! { {
            "type": "string",
            "description": "One short sentence, shown to the user, saying why you are making this call.",
        } });
        required.push(reason.clone());
        names.push(reason);
    }
    Ok(quote! {
        impl ::tools::ToolSchema for #ident {
            const NAME: &'static str = #name;
            const DESCRIPTION: &'static str = #description;

            fn parameters() -> ::tools::serde_json::Value {
                ::tools::serde_json::json!({
                    "type": "object",
                    "properties": { #(#names: #schemas),* },
                    "required": [#(#required),*],
                })
            }
        }
    })
}

fn snake_case(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    let mut previous_upper = true;
    for ch in name.chars() {
        if ch.is_uppercase() {
            if !previous_upper {
                result.push('_');
            }
            result.extend(ch.to_lowercase());
        } else {
            result.push(ch);
        }
        previous_upper = ch.is_uppercase();
    }
    result
}

#[derive(Default)]
struct ToolOptions {
    reason: bool,
}

fn tool_options(attrs: &[Attribute]) -> syn::Result<ToolOptions> {
    let mut options = ToolOptions::default();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("tool")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("reason") {
                options.reason = true;
                Ok(())
            } else {
                Err(meta.error("unknown #[tool(...)] attribute; only `reason` is supported"))
            }
        })?;
    }
    Ok(options)
}

fn reject_container_serde(attrs: &[Attribute]) -> syn::Result<()> {
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("serde")) {
        for meta in attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)? {
            if meta.path().is_ident("rename_all") || meta.path().is_ident("default") {
                return Err(syn::Error::new_spanned(
                    meta,
                    "ToolSchema derive does not support this serde attribute",
                ));
            }
        }
    }
    Ok(())
}

fn serde_rename(field: &Field) -> syn::Result<Option<String>> {
    let mut rename = None;
    for attr in field
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("serde"))
    {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                rename = Some(meta.value()?.parse::<LitStr>()?.value());
                Ok(())
            } else {
                Err(meta.error(
                    "ToolSchema derive only supports `rename = \"...\"` in field serde attributes",
                ))
            }
        })?;
    }
    Ok(rename)
}

fn doc_description(attrs: &[Attribute]) -> Option<String> {
    let lines: Vec<_> = attrs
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
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn schema_for_type(ty: &Type) -> syn::Result<(TokenStream2, bool)> {
    let Type::Path(path) = ty else {
        return Err(syn::Error::new_spanned(ty, "unsupported tool field type"));
    };
    let Some(segment) = path.path.segments.last() else {
        return Err(syn::Error::new_spanned(path, "unsupported tool field type"));
    };
    match segment.ident.to_string().as_str() {
        "Option" => {
            let (schema, _) = schema_for_type(inner_type(segment)?)?;
            Ok((schema, true))
        }
        "Vec" => {
            let (items, _) = schema_for_type(inner_type(segment)?)?;
            Ok((quote! { "type": "array", "items": { #items } }, false))
        }
        "String" | "PathBuf" => Ok((quote! { "type": "string" }, false)),
        "bool" => Ok((quote! { "type": "boolean" }, false)),
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128"
        | "usize" => Ok((quote! { "type": "integer" }, false)),
        "f32" | "f64" => Ok((quote! { "type": "number" }, false)),
        other => Err(syn::Error::new_spanned(
            segment,
            format!("unsupported tool field type: {other}"),
        )),
    }
}

fn inner_type(segment: &PathSegment) -> syn::Result<&Type> {
    if let PathArguments::AngleBracketed(args) = &segment.arguments
        && args.args.len() == 1
        && let Some(GenericArgument::Type(ty)) = args.args.first()
    {
        return Ok(ty);
    }
    Err(syn::Error::new_spanned(
        segment,
        format!("{} fields need one inner type", segment.ident),
    ))
}
