//! Derive macros of `everyrust_api`. Use them from there.

use everyrust_api_names as names;
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::{
    Data, DeriveInput, Error, Fields, GenericArgument, Ident, LitStr, Path, PathArguments, Result,
    Token, Type, parse::Parse, parse::ParseStream, parse_macro_input, spanned::Spanned,
};

/// Makes a struct a row of a table. See `everyrust_api::orm`.
#[proc_macro_derive(Model, attributes(model, belongs_to, has_many))]
pub fn model(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand_model(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Makes a struct a set of changes to a model, for `create` and `update`.
#[proc_macro_derive(Changes, attributes(changes))]
pub fn changes(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand_changes(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// `posts: Post`, or `posts: Post = AUTHOR_ID`.
struct HasMany {
    name: Ident,
    model: Path,
    column: Option<Ident>,
}

impl Parse for HasMany {
    fn parse(input: ParseStream) -> Result<Self> {
        let name = input.parse()?;
        input.parse::<Token![:]>()?;
        let model = input.parse()?;
        let column = if input.parse::<Option<Token![=]>>()?.is_some() {
            Some(input.parse()?)
        } else {
            None
        };
        Ok(Self {
            name,
            model,
            column,
        })
    }
}

fn fields(input: &DeriveInput) -> Result<&syn::punctuated::Punctuated<syn::Field, Token![,]>> {
    match &input.data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(fields) => Ok(&fields.named),
            _ => Err(Error::new(
                input.span(),
                "the struct needs fields with names",
            )),
        },
        _ => Err(Error::new(input.span(), "this has to be a struct")),
    }
}

/// The `T` of `Option<T>`.
fn optional(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = ty else { return None };
    let last = path.path.segments.last()?;
    let PathArguments::AngleBracketed(arguments) = &last.arguments else {
        return None;
    };
    match arguments.args.first()? {
        GenericArgument::Type(inner) if last.ident == "Option" => Some(inner),
        _ => None,
    }
}

fn plain(ident: &Ident) -> String {
    let name = ident.to_string();
    name.strip_prefix("r#").unwrap_or(&name).to_owned()
}

fn constant(ident: &Ident) -> Ident {
    format_ident!("{}", plain(ident).to_uppercase(), span = ident.span())
}

// One part for each thing that is generated.
#[allow(clippy::too_many_lines)]
fn expand_model(input: &DeriveInput) -> Result<Tokens> {
    let api = quote!(::everyrust_api);
    let name = &input.ident;
    let fields = fields(input)?;

    let mut table = names::table(&name.to_string());
    let mut relations = Vec::new();
    for attribute in &input.attrs {
        if attribute.path().is_ident("model") {
            attribute.parse_nested_meta(|meta| {
                if !meta.path.is_ident("table") {
                    return Err(meta.error("only `table = \"…\"` is known here"));
                }
                table = meta.value()?.parse::<LitStr>()?.value();
                Ok(())
            })?;
        } else if attribute.path().is_ident("has_many") {
            let HasMany {
                name: method,
                model,
                column,
            } = attribute.parse_args()?;
            let column = column.unwrap_or_else(|| {
                format_ident!("{}_ID", names::snake(&name.to_string()).to_uppercase())
            });
            let doc = format!("The `{method}` that belong to this.");
            relations.push(quote! {
                #[doc = #doc]
                pub fn #method(&self) -> #api::orm::Query<#model> {
                    <#model as #api::orm::Model>::query().filter(#model::#column.eq(self.id))
                }
            });
        }
    }

    let mut constants = Vec::new();
    let mut columns = Vec::new();
    let mut reads = Vec::new();
    let mut has_id = false;
    let mut has_updated_at = false;
    for field in fields {
        let ident = field.ident.as_ref().expect("the fields have names");
        let column = plain(ident);
        let constant = constant(ident);
        has_id |= column == "id";
        has_updated_at |= column == "updated_at";
        let doc = format!("The column `{column}`.");
        let (ty, null) = optional(&field.ty).map_or_else(
            || (&field.ty, quote!(#api::orm::Required)),
            |inner| (inner, quote!(#api::orm::Optional)),
        );
        constants.push(quote! {
            #[doc = #doc]
            pub const #constant: #api::orm::Column<Self, #ty, #null> =
                #api::orm::Column::new(#column);
        });
        reads.push(quote!(#ident: #api::sqlx::Row::try_get(row, #column)?));

        for attribute in &field.attrs {
            if !attribute.path().is_ident("belongs_to") {
                continue;
            }
            let model: Path = attribute.parse_args()?;
            let Some(method) = column.strip_suffix("_id") else {
                return Err(Error::new(ident.span(), "the name has to end in `_id`"));
            };
            let doc = format!("The `{method}` that this belongs to.");
            let method = format_ident!("{method}", span = ident.span());
            relations.push(if optional(&field.ty).is_some() {
                quote! {
                    #[doc = #doc]
                    pub async fn #method<'e>(
                        &self,
                        db: impl #api::orm::Executor<'e>,
                    ) -> #api::Result<::core::option::Option<#model>> {
                        match self.#ident {
                            Some(id) => <#model as #api::orm::Model>::find(db, id).await.map(Some),
                            None => Ok(None),
                        }
                    }
                }
            } else {
                quote! {
                    #[doc = #doc]
                    pub async fn #method<'e>(
                        &self,
                        db: impl #api::orm::Executor<'e>,
                    ) -> #api::Result<#model> {
                        <#model as #api::orm::Model>::find(db, self.#ident).await
                    }
                }
            });
        }
        columns.push(column);
    }
    if !has_id {
        return Err(Error::new(
            name.span(),
            "a model needs the field `id: Uuid`",
        ));
    }

    Ok(quote! {
        #[automatically_derived]
        impl #name {
            #(#constants)*
            #(#relations)*
        }

        #[automatically_derived]
        impl<'r> #api::sqlx::FromRow<'r, #api::sqlx::postgres::PgRow> for #name {
            fn from_row(
                row: &'r #api::sqlx::postgres::PgRow,
            ) -> ::core::result::Result<Self, #api::sqlx::Error> {
                Ok(Self { #(#reads),* })
            }
        }

        #[automatically_derived]
        impl #api::orm::Model for #name {
            const TABLE: &'static str = #table;
            const COLUMNS: &'static [&'static str] = &[#(#columns),*];
            const HAS_UPDATED_AT: bool = #has_updated_at;

            fn id(&self) -> #api::uuid::Uuid {
                self.id
            }
        }
    })
}

fn expand_changes(input: &DeriveInput) -> Result<Tokens> {
    let api = quote!(::everyrust_api);
    let name = &input.ident;
    let model: Path = input
        .attrs
        .iter()
        .find(|a| a.path().is_ident("changes"))
        .ok_or_else(|| {
            Error::new(
                name.span(),
                "say what it changes, such as `#[changes(Post)]`",
            )
        })?
        .parse_args()?;
    let sets = fields(input)?.iter().map(|field| {
        let ident = field.ident.as_ref().expect("the fields have names");
        let constant = constant(ident);
        quote!(sets.push(#model::#constant.set(self.#ident));)
    });
    Ok(quote! {
        #[automatically_derived]
        impl #api::orm::Changes<#model> for #name {
            fn add_to(self, sets: &mut ::std::vec::Vec<#api::orm::Set<#model>>) {
                #(#sets)*
            }
        }
    })
}
