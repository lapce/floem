//! The `Store` derive for [floem_store](https://docs.rs/floem_store). Apps take it from there,
//! as `floem_store::Store`.

use std::collections::HashMap;

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{ToTokens, quote};
use syn::spanned::Spanned;
use syn::{
    Attribute, Data, DeriveInput, Error, Fields, Ident, Meta, Path, Result, Type, Visibility,
    ext::IdentExt, meta::ParseNestedMeta, visit_mut::VisitMut,
};

/// Gives every handle to a value of the struct one method per field, returning that field's
/// handle.
///
/// ```
/// use floem_reactive::{SignalGet, SignalUpdate};
/// use floem_store::Store;
///
/// #[derive(Store)]
/// struct User {
///     #[store(key, rename = user_id)]
///     id: u64,
///     name: String,
///     address: Option<Address>,
/// }
///
/// #[derive(Store)]
/// struct Address {
///     city: String,
/// }
///
/// let user = Store::new(User { name: "Ada".into(), address: None, id: 7 });
/// user.address().set(Some(Address { city: "London".into() }));
/// assert_eq!(user.address().inner().city().get(), "London");
/// assert_eq!(user.user_id().get(), 7);
/// ```
///
/// A handle of any kind derefs to the methods, so they need no import, and a parent's field
/// of a derived type needs no attribute. A field's method has the field's visibility. A field
/// of a derived type gives a handle with that type's methods; an `Option` or `Vec` field gives
/// a handle with `inner`, `at` and the collection operations; a field of any other type is a
/// leaf.
///
/// The struct's handles also gain `patch`, which compares the struct field by field; see
/// floem_store's crate docs.
///
/// A method of a trait in scope that is implemented for handles, or for every type, takes
/// precedence over a field's method of the same name. Reach the field with
/// `(*handle).name()`, or rename it.
///
/// # Attributes
///
/// - `#[store(key)]` on one field makes it the struct's key, so a `Vec` of the struct gains
///   `by_key`, `keys`, `contains_key` and `remove_by_key`. The key's type is `Clone + Eq + Hash`.
/// - `#[store(rename = name)]` on a field names its method.
/// - `#[store(crate = path)]` on the struct names floem_store in the generated code, for an app
///   that depends on it under another name.
///
/// # Refused
///
/// Each of these is one compile error at the item, naming it and the way out.
///
/// A field whose method would have the name of a method every handle has. These are the signal
/// traits' `id`, `get`, `get_untracked`, `try_get`, `try_get_untracked`, `with`,
/// `with_untracked`, `try_with`, `try_with_untracked`, `track`, `try_track`, `set`, `update` and
/// `try_update`; the prelude's `clone`, `clone_from`, `to_owned`, `clone_into`, `into` and
/// `try_into`; and the store's `to_field`, `to_rc_field`, `subfield` and `patch`. `id` is the
/// one met most; rename it as in the example above.
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// struct User {
///     id: u64,
/// }
/// ```
///
/// Two fields whose methods would have one name:
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// struct User {
///     #[store(rename = name)]
///     full_name: String,
///     name: String,
/// }
/// ```
///
/// Any shape but a struct with named fields and no generic parameters:
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// struct Wrapper<T> {
///     value: T,
/// }
/// ```
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// struct Point(f64, f64);
/// ```
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// struct Marker;
/// ```
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// enum Mode {
///     Light,
///     Dark,
/// }
/// ```
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// union Bits {
///     int: u32,
///     float: f32,
/// }
/// ```
///
/// Two key fields, and a key whose type is not `Hash`:
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// struct User {
///     #[store(key)]
///     user_id: u64,
///     #[store(key)]
///     email: String,
/// }
/// ```
///
/// ```compile_fail,E0277
/// # use floem_store::Store;
/// #[derive(Store)]
/// struct Point {
///     #[store(key)]
///     x: f64,
/// }
/// ```
///
/// A `store` attribute or argument other than the three above:
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// #[store(rename = person)]
/// struct User {
///     name: String,
/// }
/// ```
///
/// ```compile_fail
/// # use floem_store::Store;
/// #[derive(Store)]
/// struct User {
///     #[store(keyed)]
///     email: String,
/// }
/// ```
///
/// A private field's method is private to the struct's module:
///
/// ```compile_fail,E0624
/// mod model {
///     #[derive(floem_store::Store)]
///     pub struct User {
///         pub name: String,
///         password: String,
///     }
///
///     pub fn user() -> User {
///         User { name: "Ada".into(), password: "x".into() }
///     }
/// }
///
/// let user = floem_store::Store::new(model::user());
/// let _ = user.name();
/// let _ = user.password();
/// ```
#[proc_macro_derive(Store, attributes(store))]
pub fn derive_store(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as DeriveInput);
    expand(input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// The names of methods every handle has, which a field's method would be hidden behind.
const RESERVED: &[&str] = &[
    "id",
    "get",
    "get_untracked",
    "try_get",
    "try_get_untracked",
    "with",
    "with_untracked",
    "try_with",
    "try_with_untracked",
    "track",
    "try_track",
    "set",
    "update",
    "try_update",
    "clone",
    "clone_from",
    "to_owned",
    "clone_into",
    "into",
    "try_into",
    "to_field",
    "to_rc_field",
    "subfield",
    "patch",
];

const SHAPE: &str = "`#[derive(Store)]` takes a struct with named fields and no generic parameters";
const ON_STRUCT: &str = "the one known on a struct is `#[store(crate = path)]`";
const ON_FIELD: &str =
    "the ones known on a field are `#[store(key)]` and `#[store(rename = name)]`";

struct Field {
    ident: Ident,
    method: Ident,
    vis: Visibility,
    ty: Type,
}

fn expand(input: DeriveInput) -> Result<TokenStream2> {
    let named = match &input.data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(named) => named,
            Fields::Unnamed(fields) => return Err(shape(fields, "this is a tuple struct")),
            Fields::Unit => return Err(shape(&input.ident, "this is a unit struct")),
        },
        Data::Enum(data) => return Err(shape(data.enum_token, "this is an enum")),
        Data::Union(data) => return Err(shape(data.union_token, "this is a union")),
    };
    if !input.generics.params.is_empty() {
        return Err(shape(&input.generics, "this struct has generic parameters"));
    }
    let krate = crate_path(&input.attrs)?;

    let mut fields = Vec::new();
    let mut methods: HashMap<String, Ident> = HashMap::new();
    let mut key: Option<(usize, Ident)> = None;
    for (index, field) in named.named.iter().enumerate() {
        let ident = field.ident.clone().expect("a named field");
        let args = field_args(&field.attrs)?;
        if let Some(at) = args.key {
            if let Some((_, first)) = &key {
                return Err(Error::new(
                    at,
                    format!(
                        "fields `{}` and `{}` are both marked `#[store(key)]`; a struct has one key",
                        first.unraw(),
                        ident.unraw()
                    ),
                ));
            }
            key = Some((index, ident.clone()));
        }
        let method = args.rename.unwrap_or_else(|| ident.clone());
        let name = method.unraw().to_string();
        if RESERVED.contains(&name.as_str()) {
            return Err(Error::new(
                method.span(),
                format!(
                    "field `{}` would make the method `{name}`, which every handle already \
                     has; give it another name with `#[store(rename = name)]`",
                    ident.unraw()
                ),
            ));
        }
        if let Some(first) = methods.get(&name) {
            return Err(Error::new(
                method.span(),
                format!(
                    "fields `{}` and `{}` would both make the method `{name}`; give one another \
                     name with `#[store(rename = name)]`",
                    first.unraw(),
                    ident.unraw()
                ),
            ));
        }
        methods.insert(name, ident.clone());
        fields.push(Field {
            ident,
            method,
            vis: field.vis.clone(),
            ty: without_self(&field.ty, &input.ident),
        });
    }

    let name = &input.ident;
    let by_key = key.as_ref().map(|_| {
        quote! {
            fn patch_vec<__S, __P>(
                h: &#krate::Handle<__S, __P>,
                new: ::std::vec::Vec<Self>,
                at: &'static ::core::panic::Location<'static>,
            ) where
                __S: #krate::Source,
                __P: #krate::Path<
                    Root = <__S as #krate::Source>::Root,
                    Value = ::std::vec::Vec<Self>,
                >,
            {
                #krate::__private::by_key(h, new, at);
            }
        }
    });
    let bound: Vec<Ident> = (0..fields.len())
        .map(|index| quote::format_ident!("__field{index}"))
        .collect();
    let patches = fields
        .iter()
        .zip(&bound)
        .enumerate()
        .map(|(index, (field, bound))| {
            let Field { ident, ty, .. } = field;
            let index = index as u32;
            quote! {
                (&&&#krate::__private::Tier::<#ty>(::core::marker::PhantomData)).patch_field(
                    &h.subfield(#index, |v: &#name| &v.#ident, |v: &mut #name| &mut v.#ident),
                    #bound,
                    at,
                );
            }
        });
    let idents = fields.iter().map(|f| &f.ident);
    let patch = quote! {
        impl #krate::__private::Patch for #name {
            fn patch_at<__S, __P>(
                h: &#krate::Handle<__S, __P>,
                new: Self,
                at: &'static ::core::panic::Location<'static>,
            ) where
                __S: #krate::Source,
                __P: #krate::Path<Root = <__S as #krate::Source>::Root, Value = Self>,
            {
                use #krate::__private::{ByEq as _, ByPatch as _, ByWrite as _};
                let #name { #(#idents: #bound),* } = new;
                #(#patches)*
            }

            #by_key
        }
    };
    let keyed = key.map(|(index, ident)| {
        let ty = &fields[index].ty;
        let index = index as u32;
        quote! {
            impl #krate::__private::Keyed for #name {
                type Key = #ty;
                const KEY_FIELD: u32 = #index;

                fn key(&self) -> &#ty {
                    &self.#ident
                }
            }
        }
    });
    let methods = fields.iter().enumerate().map(|(index, field)| {
        let Field {
            ident,
            method,
            vis,
            ty,
        } = field;
        let index = index as u32;
        quote! {
            #vis fn #method(&self) -> #krate::Handle<__S, #krate::FieldStep<__P, #ty>> {
                self.0.subfield(#index, |v: &#name| &v.#ident, |v: &mut #name| &mut v.#ident)
            }
        }
    });
    Ok(quote! {
        const _: () = {
            #[repr(transparent)]
            pub struct __StoreFields<__H>(__H);

            unsafe impl #krate::__private::HasFields for #name {
                type Fields<__H> = __StoreFields<__H>;
            }

            impl<__S, __P> __StoreFields<#krate::Handle<__S, __P>>
            where
                __S: #krate::Source,
                __P: #krate::Path<Root = <__S as #krate::Source>::Root, Value = #name>,
            {
                #(#methods)*
            }

            #keyed

            #patch
        };
    })
}

/// `ty` with `Self` replaced by `name`: in the generated impl, `Self` is the fields struct.
fn without_self(ty: &Type, name: &Ident) -> Type {
    struct Replace<'a>(&'a Ident);
    impl VisitMut for Replace<'_> {
        fn visit_path_mut(&mut self, path: &mut Path) {
            if let Some(first) = path.segments.first_mut()
                && first.ident == "Self"
            {
                let mut name = self.0.clone();
                name.set_span(first.ident.span());
                first.ident = name;
            }
            syn::visit_mut::visit_path_mut(self, path);
        }
    }
    let mut ty = ty.clone();
    Replace(name).visit_type_mut(&mut ty);
    ty
}

fn shape(at: impl ToTokens, what: &str) -> Error {
    Error::new_spanned(at, format!("{SHAPE}; {what}"))
}

/// Runs `arg` on each argument of the `store` attributes in `attrs`. `arg` returns whether it
/// knew the argument.
fn store_args(
    attrs: &[Attribute],
    known: &str,
    mut arg: impl FnMut(&ParseNestedMeta) -> Result<bool>,
) -> Result<()> {
    for attr in attrs.iter().filter(|a| a.path().is_ident("store")) {
        let Meta::List(_) = attr.meta else {
            return Err(Error::new_spanned(
                attr.path(),
                format!("unknown `store` attribute; {known}"),
            ));
        };
        attr.parse_nested_meta(|meta| {
            if arg(&meta)? {
                return Ok(());
            }
            let path = meta.path.to_token_stream().to_string().replace(' ', "");
            Err(meta.error(format!("unknown `store` argument `{path}`; {known}")))
        })?;
    }
    Ok(())
}

fn crate_path(attrs: &[Attribute]) -> Result<Path> {
    let mut krate = None;
    store_args(attrs, ON_STRUCT, |meta| {
        if !meta.path.is_ident("crate") {
            return Ok(false);
        }
        if krate.is_some() {
            return Err(meta.error(format!("`crate` is given twice; {ON_STRUCT}")));
        }
        krate = Some(meta.value()?.parse::<Path>()?);
        Ok(true)
    })?;
    Ok(krate.unwrap_or_else(|| syn::parse_quote!(::floem_store)))
}

/// A field's `store` arguments.
#[derive(Default)]
struct FieldArgs {
    rename: Option<Ident>,
    /// Where `key` was given.
    key: Option<proc_macro2::Span>,
}

fn field_args(attrs: &[Attribute]) -> Result<FieldArgs> {
    let mut args = FieldArgs::default();
    store_args(attrs, ON_FIELD, |meta| {
        if meta.path.is_ident("rename") {
            if args.rename.is_some() {
                return Err(meta.error(format!("`rename` is given twice; {ON_FIELD}")));
            }
            args.rename = Some(meta.value()?.parse::<Ident>()?);
            return Ok(true);
        }
        if meta.path.is_ident("key") {
            if args.key.is_some() {
                return Err(meta.error(format!("`key` is given twice; {ON_FIELD}")));
            }
            args.key = Some(meta.path.span());
            return Ok(true);
        }
        Ok(false)
    })?;
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::expand;

    /// The derive's error on `src`: its message, and the line and column where its span starts.
    fn refusal(src: &str) -> (String, (usize, usize)) {
        let err = expand(syn::parse_str(src).expect("parses")).expect_err("refused");
        assert_eq!(err.clone().into_iter().count(), 1, "one error for {src}");
        let start = err.span().start();
        (err.to_string(), (start.line, start.column))
    }

    fn expansion(src: &str) -> String {
        expand(syn::parse_str(src).expect("parses"))
            .expect("expands")
            .to_string()
    }

    const RENAME: &str = "give it another name with `#[store(rename = name)]`";

    #[test]
    fn a_field_named_as_a_handle_method_is_refused_at_the_field() {
        for name in [
            "id",
            "get",
            "get_untracked",
            "try_get",
            "try_get_untracked",
            "with",
            "with_untracked",
            "try_with",
            "try_with_untracked",
            "track",
            "try_track",
            "set",
            "update",
            "try_update",
            "clone",
            "clone_from",
            "to_owned",
            "clone_into",
            "into",
            "try_into",
            "to_field",
            "to_rc_field",
            "subfield",
            "patch",
        ] {
            let src = format!("struct S {{\n    a: u8,\n    {name}: u8,\n}}");
            assert_eq!(
                refusal(&src),
                (
                    format!(
                        "field `{name}` would make the method `{name}`, which every handle \
                         already has; {RENAME}"
                    ),
                    (3, 4)
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn a_rename_to_a_handle_method_is_refused_at_the_new_name() {
        let src = "struct S {\n    #[store(rename = get)]\n    a: u8,\n}";
        assert_eq!(
            refusal(src),
            (
                format!(
                    "field `a` would make the method `get`, which every handle already has; \
                     {RENAME}"
                ),
                (2, 21)
            )
        );
    }

    #[test]
    fn two_fields_with_one_method_name_are_refused_at_the_second() {
        let src = "struct S {\n    #[store(rename = b)]\n    a: u8,\n    b: u8,\n}";
        assert_eq!(
            refusal(src),
            (
                "fields `a` and `b` would both make the method `b`; give one another name with \
                 `#[store(rename = name)]`"
                    .to_string(),
                (4, 4)
            )
        );
        let src = "struct S {\n    a: u8,\n    #[store(rename = a)]\n    b: u8,\n}";
        assert_eq!(refusal(src).1, (3, 21), "at the second's rename");
    }

    #[test]
    fn shapes_other_than_a_plain_named_struct_are_refused_naming_the_supported_shape() {
        const SHAPE: &str =
            "`#[derive(Store)]` takes a struct with named fields and no generic parameters";
        for (src, what, at) in [
            (
                "struct S<T> {\n    a: T,\n}",
                "this struct has generic parameters",
                (1, 8),
            ),
            (
                "struct S<'a> {\n    a: &'a u8,\n}",
                "this struct has generic parameters",
                (1, 8),
            ),
            ("struct S(u8, u8);", "this is a tuple struct", (1, 8)),
            ("struct S;", "this is a unit struct", (1, 7)),
            ("enum S {\n    A,\n}", "this is an enum", (1, 0)),
            ("union S {\n    a: u8,\n}", "this is a union", (1, 0)),
        ] {
            assert_eq!(refusal(src), (format!("{SHAPE}; {what}"), at), "{src}");
        }
    }

    #[test]
    fn unknown_store_arguments_and_attributes_are_refused_naming_the_known_ones() {
        const ON_STRUCT: &str = "the one known on a struct is `#[store(crate = path)]`";
        const ON_FIELD: &str =
            "the ones known on a field are `#[store(key)]` and `#[store(rename = name)]`";
        for (src, message, at) in [
            (
                "#[store(rename = t)]\nstruct S {\n    a: u8,\n}",
                format!("unknown `store` argument `rename`; {ON_STRUCT}"),
                (1, 8),
            ),
            (
                "struct S {\n    #[store(keyed)]\n    a: u8,\n}",
                format!("unknown `store` argument `keyed`; {ON_FIELD}"),
                (2, 12),
            ),
            (
                "#[store(key)]\nstruct S {\n    a: u8,\n}",
                format!("unknown `store` argument `key`; {ON_STRUCT}"),
                (1, 8),
            ),
            (
                "struct S {\n    #[store(key, key)]\n    a: u8,\n}",
                format!("`key` is given twice; {ON_FIELD}"),
                (2, 17),
            ),
            (
                "struct S {\n    #[store(crate = x)]\n    a: u8,\n}",
                format!("unknown `store` argument `crate`; {ON_FIELD}"),
                (2, 12),
            ),
            (
                "struct S {\n    #[store]\n    a: u8,\n}",
                format!("unknown `store` attribute; {ON_FIELD}"),
                (2, 6),
            ),
            (
                "#[store = \"x\"]\nstruct S {\n    a: u8,\n}",
                format!("unknown `store` attribute; {ON_STRUCT}"),
                (1, 2),
            ),
            (
                "struct S {\n    #[store(rename = b, rename = c)]\n    a: u8,\n}",
                format!("`rename` is given twice; {ON_FIELD}"),
                (2, 24),
            ),
        ] {
            assert_eq!(refusal(src), (message, at), "{src}");
        }
    }

    #[test]
    fn a_second_key_field_is_refused_at_its_attribute() {
        let src = "struct S {\n    #[store(key)]\n    a: u8,\n    #[store(rename = c, key)]\n    b: u8,\n}";
        assert_eq!(
            refusal(src),
            (
                "fields `a` and `b` are both marked `#[store(key)]`; a struct has one key"
                    .to_string(),
                (4, 24)
            )
        );
    }

    #[test]
    fn a_key_field_makes_the_struct_keyed_by_it() {
        let out =
            expansion("struct S {\n    a: u8,\n    #[store(key, rename = k)]\n    id: u32,\n}");
        assert!(
            out.contains(":: floem_store :: __private :: Keyed for S"),
            "{out}"
        );
        assert!(out.contains("type Key = u32"), "{out}");
        assert!(out.contains("const KEY_FIELD : u32 = 1u32"), "{out}");
        assert!(out.contains("& self . id"), "{out}");
        assert!(
            out.contains("fn k (& self)"),
            "the rename names the method: {out}"
        );
        let out = expansion("struct S {\n    a: u8,\n}");
        assert!(!out.contains("Keyed"), "no key, no Keyed: {out}");
    }

    #[test]
    fn generated_code_names_the_crate_path_and_allows_nothing() {
        let out = expansion("struct S {\n    a: u8,\n}");
        assert!(out.contains(":: floem_store :: Handle"), "{out}");
        assert!(!out.contains("allow"), "{out}");
        assert_eq!(out.matches("unsafe").count(), 1, "{out}");

        let out = expansion("#[store(crate = app::store)]\nstruct S {\n    a: u8,\n}");
        assert!(out.contains("app :: store :: Handle"), "{out}");
        assert!(!out.contains("floem_store"), "{out}");
    }
}
