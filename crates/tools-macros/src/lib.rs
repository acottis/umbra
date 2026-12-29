use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use syn::{
    Attribute, Data, DeriveInput, Expr, ExprLit, Field, Fields, GenericArgument, Lit, Meta,
    PathArguments, PathSegment, Token, Type, parse_macro_input, punctuated::Punctuated,
};

/// Derive macro for tools.
///
/// `#[derive(Tool)]` on a struct whose fields are the tool's inputs generates
/// the `tools::Tool` impl: the name (snake_case of the struct name),
/// the description (from the struct doc comment), the approval flag, and the
/// JSON Schema for the arguments. The spec's `run` parses the JSON arguments
/// into the struct and delegates to an inherent
/// `async fn run(self, ctx: &Self::Ctx) -> Result<ToolResult, String>` you
/// write yourself, where `Ctx` is the dependency type named by
/// `#[tool(ctx = D)]` (default `()`). The struct must also derive
/// `serde::Deserialize` for argument parsing.
///
/// ```rust,ignore
/// use tools::{Tool, ToolResult};
///
/// /// Open a file when given a full path and return its contents.
/// #[derive(Deserialize, Tool)]
/// struct OpenFile {
///     /// Full path of the file to open.
///     path: String,
/// }
///
/// impl OpenFile {
///     async fn run(self, _ctx: &()) -> Result<ToolResult, String> {
///         read_capped(&self.path)
///             .await
///             .map(ToolResult::text)
///             .map_err(|e| e.to_string())
///     }
/// }
/// ```
///
/// Field doc comments become the argument descriptions, and
/// `#[serde(rename = "...")]` overrides an argument's name.
///
/// ## Attributes
///
/// ### `#[tool(ctx = D)]`
///
/// Names the dependency type passed to `run` as its first argument.
/// `spec()` takes an `Arc<D>` at registration time and captures it in the
/// `run` closure, so register such tools with
/// `ToolRegistry::builder().add_with_ctx::<T>(Arc::new(ctx))`. Defaults to
/// `()`; tools that do not use it still take it, as `_ctx`.
///
/// ### `#[tool(approval)]`
///
/// Marks the tool as requiring user approval, so the agent asks the user
/// before running the tool. Default is `false` without the attribute.
///
/// ```rust,ignore
/// /// Create a file, or replace the whole contents of an existing one.
/// #[derive(Deserialize, Tool)]
/// #[tool(approval, ctx = reqwest::Client)]
/// struct WriteFile {
///     path: String,
///     content: String,
/// }
/// ```
///
/// Register each derived tool with `.add::<Name>()` on
/// `ToolRegistry::builder()`.
#[proc_macro_derive(Tool, attributes(tool))]
pub fn derive_tool(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    impl_tool(&input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn impl_tool(input: &DeriveInput) -> Result<TokenStream2, syn::Error> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "Tool derive only supports non-generic structs",
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "Tool derive only supports named structs",
        ));
    };
    let Fields::Named(named) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "Tool derive only supports named structs",
        ));
    };
    let mut names = Vec::new();
    let mut schemas = Vec::new();
    let mut required = Vec::new();
    for field in &named.named {
        let Some(ident) = &field.ident else {
            return Err(syn::Error::new_spanned(
                field,
                "Tool derive only supports named fields",
            ));
        };
        let name = serde_rename(field).unwrap_or_else(|| ident.to_string());
        let (schema, optional) = schema_for_type(&field.ty)?;
        let schema = match doc_description(&field.attrs) {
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
    let name = syn::LitStr::new(&snake_case(&ident.to_string()), Span::call_site());
    let description = match doc_description(&input.attrs) {
        Some(description) => {
            let description = syn::LitStr::new(&description, Span::call_site());
            quote! { Some(#description) }
        }
        None => quote! { None },
    };
    let (requires_approval, ctx) = tool_attrs(input)?;
    Ok(quote! {
        impl ::tools::Tool for #ident {
            type Ctx = #ctx;
            fn spec(ctx: std::sync::Arc<#ctx>) -> ::tools::ToolSpec {
                ::tools::ToolSpec {
                    name: #name,
                    description: #description,
                    requires_approval: #requires_approval,
                    parameters: {
                        let mut properties = serde_json::Map::new();
                        #(
                            properties.insert(#names.to_string(), #schemas);
                        )*
                        serde_json::json!({
                            "type": "object",
                            "properties": properties,
                            "required": [#(#required),*],
                        })
                    },
                    run: Box::new(move |arguments: &str| {
                        let input: #ident = match serde_json::from_str(arguments) {
                            Ok(input) => input,
                            Err(e) => {
                                return Box::pin(std::future::ready(Err(
                                    ::tools::ToolError::InvalidArguments(e),
                                )));
                            }
                        };
                        let ctx = std::sync::Arc::clone(&ctx);
                        Box::pin(async move {
                            input
                                .run(&ctx)
                                .await
                                .map_err(::tools::ToolError::Failed)
                        })
                    }),
                }
            }
        }
    })
}

fn snake_case(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    for (index, ch) in name.chars().enumerate() {
        if ch.is_uppercase() {
            if index != 0 {
                result.push('_');
            }
            result.extend(ch.to_lowercase());
        } else {
            result.push(ch);
        }
    }
    result
}

fn tool_attrs(input: &DeriveInput) -> Result<(bool, TokenStream2), syn::Error> {
    let mut approval = false;
    let mut ctx = None;
    for attr in &input.attrs {
        if !attr.path().is_ident("tool") {
            continue;
        }
        let metas = attr
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .map_err(|e| syn::Error::new_spanned(attr, e.to_string()))?;
        for meta in metas {
            match meta {
                Meta::Path(path) if path.is_ident("approval") => approval = true,
                Meta::NameValue(name_value) if name_value.path.is_ident("ctx") => {
                    if ctx.is_some() {
                        return Err(syn::Error::new_spanned(
                            &name_value.path,
                            "duplicate #[tool(ctx = ...)]",
                        ));
                    }
                    match name_value.value {
                        Expr::Path(expr_path) => ctx = Some(quote! { #expr_path }),
                        _ => {
                            return Err(syn::Error::new_spanned(
                                &name_value.path,
                                "`#[tool(ctx = ...)]` expects a type path",
                            ));
                        }
                    }
                }
                other => {
                    return Err(syn::Error::new_spanned(
                        &other,
                        "unknown #[tool(...)] attribute; only `approval` and `ctx = Type` are supported",
                    ));
                }
            }
        }
    }
    Ok((approval, ctx.unwrap_or_else(|| quote! { () })))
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

fn schema_for_type(ty: &Type) -> Result<(TokenStream2, bool), syn::Error> {
    let Type::Path(path) = ty else {
        return Err(syn::Error::new_spanned(ty, "unsupported Tool field type"));
    };
    let Some(segment) = path.path.segments.last() else {
        return Err(syn::Error::new_spanned(path, "unsupported Tool field type"));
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
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128"
        | "usize" => Ok((typed("integer"), false)),
        "f32" | "f64" => Ok((typed("number"), false)),
        other => Err(syn::Error::new_spanned(
            segment,
            format!("unsupported Tool field type: {other}"),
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
