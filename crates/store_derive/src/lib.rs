//! The `Store` derive for [floem_store](https://docs.rs/floem_store). Apps take it from there,
//! as `floem_store::Store`.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use syn::DeriveInput;

/// Gives every handle to a value of the struct one method per field, returning that field's
/// handle.
///
/// ```
/// use floem_reactive::{SignalGet, SignalUpdate};
/// use floem_store::Store;
///
/// #[derive(Store)]
/// struct User {
///     name: String,
///     address: Option<Address>,
///     #[store(rename = user_id)]
///     id: u64,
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
/// A method of a trait in scope that is implemented for handles, or for every type, takes
/// precedence over a field's method of the same name. Reach the field with
/// `(*handle).name()`, or rename it.
///
/// # Attributes
///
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
/// A `store` attribute or argument other than the two above:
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
///     #[store(key)]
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

fn expand(_input: DeriveInput) -> syn::Result<TokenStream2> {
    Ok(TokenStream2::new())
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
        const ON_FIELD: &str = "the one known on a field is `#[store(rename = name)]`";
        for (src, message, at) in [
            (
                "#[store(rename = t)]\nstruct S {\n    a: u8,\n}",
                format!("unknown `store` argument `rename`; {ON_STRUCT}"),
                (1, 8),
            ),
            (
                "struct S {\n    #[store(key)]\n    a: u8,\n}",
                format!("unknown `store` argument `key`; {ON_FIELD}"),
                (2, 12),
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
