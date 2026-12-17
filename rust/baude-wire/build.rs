use std::{
    env, fs,
    path::{Path, PathBuf},
};

use heck::{ToSnakeCase, ToUpperCamelCase};
use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use serde_json::Value;

fn main() {
    let source = Path::new("../../schema");
    let types = documents(source, "types");
    let mut generated = String::new();
    // (every request's op and type, for the one Request enum a host decodes what it's sent into)
    let mut requests: Vec<(String, proc_macro2::Ident)> = Vec::new();
    // (the requests that take a trace (Trace): a head sends one with them to a host that says it takes them)
    let mut traced: Vec<String> = Vec::new();
    // (each request's req and session fields, as Request's accessors read them)
    let mut req_reads = Vec::new();
    let mut session_reads = Vec::new();
    // (every reply's and event's type, for the one Outgoing enum a host's answers are made as)
    let mut outgoing: Vec<(String, proc_macro2::Ident)> = Vec::new();
    // (every type's Default, if all it holds has one: a reply is built with ..Default::default())
    let mut defaults: Vec<Defaultable> = Vec::new();
    let type_documents: Vec<_> = types
        .iter()
        .map(|(file, _)| {
            let path = format!("/../../schema/types/{file}");
            quote!((#file, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), #path))))
        })
        .collect();
    for (file, schema) in types {
        let parts: Vec<_> = file.trim_end_matches(".json").split('.').collect();
        let name = format_ident!("{}", parts[0]);
        let mut generator = Generator::default();
        let root = generator.shape(&name, &schema);
        assert_eq!(
            root.to_string(),
            name.to_string(),
            "{file}: expected an object definition"
        );
        let op = schema["properties"]["op"]["const"].as_str();
        match (parts.as_slice(), op) {
            ([_, kind], Some(op)) => {
                if matches!(*kind, "reply" | "event") {
                    outgoing.push((op.to_owned(), name.clone()));
                }
                if *kind == "request" {
                    requests.push((op.to_owned(), name.clone()));
                    let props = &schema["properties"];
                    if props.get("trace").is_some() {
                        traced.push(op.to_owned());
                    }
                    let required = |f: &str| schema["required"].as_array().is_some_and(|r| r.iter().any(|x| x == f));
                    req_reads.push(if props.get("req").is_some() {
                        quote!(Request::#name(r) => r.req.as_ref().and_then(Option::as_ref))
                    } else {
                        quote!(Request::#name(_) => None)
                    });
                    session_reads.push(match (&props["session"]["type"], required("session")) {
                        (Value::String(t), true) if t == "string" => quote!(Request::#name(r) => Some(r.session.as_str())),
                        (Value::String(t), false) if t == "string" => quote!(Request::#name(r) => r.session.as_deref()),
                        (Value::Array(_), _) => quote!(Request::#name(r) => r.session.as_ref().and_then(|s| s.as_deref())),
                        _ => quote!(Request::#name(_) => None),
                    });
                }
                let kind = match *kind {
                    "request" => quote!(Request),
                    "reply" => quote!(Reply),
                    "event" => quote!(Event),
                    "frame" => quote!(Frame),
                    _ => panic!("{file}: unknown message kind"),
                };
                assert!(
                    schema["required"]
                        .as_array()
                        .is_some_and(|fields| fields.iter().any(|field| field == "op")),
                    "{file}: op must be required"
                );
                generator.items.extend(quote! {
                    impl crate::Message for #name {
                        const OP: &'static str = #op;
                        const KIND: crate::Kind = crate::Kind::#kind;
                    }
                });
            }
            ([_], None) if schema["properties"].get("op").is_none() => {}
            _ => panic!(
                "{file}: expected Name.json for an entity or Name.kind.json with an op constant"
            ),
        }
        generated.push_str(&generator.items.to_string());
        generated.push('\n');
        defaults.append(&mut generator.defaults);
    }
    generated.push_str(&default_impls(&defaults).to_string());

    let constants = documents(source, "variables")
        .into_iter()
        .map(|(file, schema)| {
            let name = format_ident!("{}", file.trim_end_matches(".json"));
            let doc = description(&schema);
            let value = &schema["const"];
            let (ty, literal) = if let Some(text) = value.as_str() {
                (quote!(&str), quote!(#text))
            } else if let Some(integer) = value.as_i64() {
                (quote!(i64), quote!(#integer))
            } else if let Some(number) = value.as_f64() {
                (quote!(f64), quote!(#number))
            } else {
                panic!("{file}: expected a string or number constant");
            };
            quote!(#doc pub const #name: #ty = #literal;)
        });

    let variants = requests.iter().map(|(_, name)| quote!(#name(types::#name)));
    let decodes = requests.iter().map(|(op, name)| {
        quote!(#op => <types::#name as serde::Deserialize>::deserialize(value).map(Request::#name))
    });
    let ops = requests.iter().map(|(op, name)| quote!(Request::#name(_) => #op));
    let request_enum = quote! {
        /// Every request a host is sent, decoded once by its op into its own generated type.
        #[derive(Clone, Debug, PartialEq)]
        pub enum Request {
            #(#variants,)*
        }

        /// The requests that take a trace (Trace), by op.
        pub const TRACED: &[&str] = &[#(#traced),*];

        /// Why a line isn't a request this version knows.
        #[derive(Debug)]
        pub enum NotARequest {
            /// It has no op, or its op is no request's.
            UnknownOp(String),
            /// Its op is known, but its fields aren't that request's.
            Invalid { op: String, error: serde_json::Error },
        }

        impl std::fmt::Display for NotARequest {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    NotARequest::UnknownOp(op) => write!(f, "no request {op:?}"),
                    NotARequest::Invalid { op, error } => write!(f, "{op}: {error}"),
                }
            }
        }

        impl Request {
            /// The request value is, by its op.
            pub fn decode(value: &serde_json::Value) -> Result<Self, NotARequest> {
                let op = value.get("op").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
                let decoded: Result<Self, serde_json::Error> = match op.as_str() {
                    #(#decodes,)*
                    _ => return Err(NotARequest::UnknownOp(op)),
                };
                decoded.map_err(|error| NotARequest::Invalid { op, error })
            }

            /// Its request number, if it has one: its answers carry it back.
            pub fn req(&self) -> Option<&crate::Integer> {
                match self {
                    #(#req_reads,)*
                }
            }

            /// The chat it's for, if it's a chat's.
            pub fn session(&self) -> Option<&str> {
                match self {
                    #(#session_reads,)*
                }
            }

            /// Its op.
            pub fn op(&self) -> &'static str {
                match self {
                    #(#ops,)*
                }
            }
        }
    };

    let out_variants = outgoing.iter().map(|(_, name)| quote!(#name(types::#name)));
    let out_froms = outgoing.iter().map(|(_, name)| {
        quote!(impl From<types::#name> for Outgoing {
            fn from(m: types::#name) -> Self {
                Outgoing::#name(m)
            }
        })
    });
    let out_ops = outgoing.iter().map(|(op, name)| quote!(Outgoing::#name(_) => #op));
    let outgoing_enum = quote! {
        /// Every reply and event a host sends, each its own generated type: what a host's handlers answer with.
        #[derive(Clone, Debug, PartialEq, serde::Serialize)]
        #[serde(untagged)]
        #[allow(clippy::large_enum_variant)]
        pub enum Outgoing {
            #(#out_variants,)*
        }

        #(#out_froms)*

        impl Outgoing {
            /// Its op.
            pub fn op(&self) -> &'static str {
                match self {
                    #(#out_ops,)*
                }
            }

            /// As it's written on the wire.
            pub fn to_json(&self) -> serde_json::Value {
                serde_json::to_value(self).expect("a wire type encodes")
            }
        }
    };

    let shared_data = quote! {
        #request_enum

        #outgoing_enum

        pub mod constants {
            //! Protocol constants from the shared schema.
            #(#constants)*
        }

        pub const TYPE_DOCUMENTS: &[(&str, &str)] = &[#(#type_documents),*];
    };
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR")).join("schema.rs"),
        format!("/// Messages and entities from the shared wire schema.\npub mod types {{\n{generated}}}\n{shared_data}"),
    )
    .expect("write generated wire definitions");
}

fn documents(root: &Path, folder: &str) -> Vec<(String, Value)> {
    let dir = root.join(folder);
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut docs: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| entry.expect("schema directory entry").path())
        .filter(|file| {
            file.extension().is_some_and(|ext| ext == "json")
                && !file.file_name().unwrap().to_string_lossy().starts_with('.')
        })
        .map(|file| {
            let bytes =
                fs::read(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
            let json = serde_json::from_slice(&bytes)
                .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
            (file.file_name().unwrap().to_str().unwrap().to_owned(), json)
        })
        .collect();
    docs.sort_by(|(left, _), (right, _)| left.cmp(right));
    docs
}

fn description(schema: &Value) -> TokenStream {
    schema["description"]
        .as_str()
        .map(|doc| quote!(#[doc = #doc]))
        .unwrap_or_default()
}

#[derive(Default)]
struct Generator {
    items: TokenStream,
    defaults: Vec<Defaultable>,
}

/// A generated type that may have a Default: a struct if every required field's type has one, a union by its
/// first alternative that has one. (A string enum's is its first variant, derived where it's made.)
enum Defaultable {
    Struct { name: Ident, fields: Vec<(Ident, String)>, required: Vec<String> },
    Union { name: Ident, variants: Vec<(Ident, String)> },
    /// A string enum or constant, which derives its own.
    Derived(Ident),
}

/// Whether ty (a type's tokens, as a string) has a Default, given the generated types known to.
fn has_default(ty: &str, known: &std::collections::HashSet<String>) -> bool {
    if ["Option <", "Vec <", "std :: collections"].iter().any(|p| ty.starts_with(p)) {
        return true;
    }
    match ty {
        "String" | "bool" | "crate :: Integer" | "()" | "serde_json :: Value" => true,
        // (a number's is 0, made where it's needed: serde_json's Number has none of its own)
        "serde_json :: Number" => true,
        tuple if tuple.starts_with('(') => tuple
            .trim_matches(|c| c == '(' || c == ')')
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .all(|part| has_default(part, known)),
        name => known.contains(name),
    }
}

fn default_value(ty: &str) -> TokenStream {
    if ty == "serde_json :: Number" {
        quote!(serde_json::Number::from(0))
    } else {
        quote!(Default::default())
    }
}

/// The Default impls the types can have, found to a fixed point (a struct's fields may be types made later).
fn default_impls(all: &[Defaultable]) -> TokenStream {
    let mut known: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = TokenStream::new();
    loop {
        let mut grew = false;
        for item in all {
            match item {
                Defaultable::Derived(name) => {
                    grew |= known.insert(name.to_string());
                }
                Defaultable::Struct { name, fields, required } => {
                    if known.contains(&name.to_string()) || !required.iter().all(|ty| has_default(ty, &known)) {
                        continue;
                    }
                    let fields = fields.iter().map(|(field, ty)| {
                        let value = default_value(ty);
                        quote!(#field: #value)
                    });
                    out.extend(quote! {
                        impl Default for #name {
                            fn default() -> Self { #name { #(#fields,)* } }
                        }
                    });
                    known.insert(name.to_string());
                    grew = true;
                }
                Defaultable::Union { name, variants } => {
                    if known.contains(&name.to_string()) {
                        continue;
                    }
                    if let Some((variant, ty)) = variants.iter().find(|(_, ty)| has_default(ty, &known)) {
                        let value = default_value(ty);
                        out.extend(quote! {
                            impl Default for #name {
                                fn default() -> Self { #name::#variant(#value) }
                            }
                        });
                        known.insert(name.to_string());
                        grew = true;
                    }
                }
            }
        }
        if !grew {
            return out;
        }
    }
}

impl Generator {
    fn shape(&mut self, name: &Ident, schema: &Value) -> TokenStream {
        if let Some(reference) = schema["$ref"].as_str() {
            let target = reference
                .strip_suffix(".json")
                .expect("local schema reference");
            let ty = format_ident!("{target}");
            return quote!(#ty);
        }
        if let Some(constant) = schema["const"].as_str() {
            let doc = description(schema);
            self.defaults.push(Defaultable::Derived(name.clone()));
            self.items.extend(quote! {
                #doc
                #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
                pub enum #name {
                    #[default]
                    #[serde(rename = #constant)]
                    Value,
                }
            });
            return quote!(#name);
        }
        if let Some(values) = schema["enum"].as_array() {
            let variants = values.iter().filter(|value| !value.is_null()).enumerate().map(|(n, value)| {
                let value = value.as_str().expect("string enum variant");
                let variant = format_ident!("{}", value.to_upper_camel_case());
                let default = (n == 0).then(|| quote!(#[default]));
                quote!(#default #[serde(rename = #value)] #variant)
            });
            let doc = description(schema);
            self.defaults.push(Defaultable::Derived(name.clone()));
            self.items.extend(quote! {
                #doc
                #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
                pub enum #name { #(#variants),* }
            });
            let ty = quote!(#name);
            return if values.iter().any(Value::is_null) {
                quote!(Option<#ty>)
            } else {
                ty
            };
        }
        if let Some(branches) = schema["anyOf"].as_array() {
            return self.union(name, branches.clone());
        }
        if let Some(types) = schema["type"].as_array() {
            let branches = types
                .iter()
                .map(|ty| {
                    let mut branch = schema.clone();
                    branch["type"] = ty.clone();
                    branch
                })
                .collect();
            return self.union(name, branches);
        }
        if schema.get("type").is_none() {
            assert!(schema["const"].is_null(), "{name}: unsupported constant");
            assert!(
                schema
                    .as_object()
                    .is_some_and(|fields| fields.keys().all(|key| key == "description")),
                "{name}: unsupported schema: {schema}"
            );
            return quote!(serde_json::Value);
        }
        match schema["type"].as_str().expect("schema type") {
            "string" => quote!(String),
            "integer" => quote!(crate::Integer),
            "number" => quote!(serde_json::Number),
            "boolean" => quote!(bool),
            "null" => quote!(()),
            "object" => self.object(name, schema),
            "array" => self.array(name, schema),
            other => panic!("{name}: unsupported schema type {other}"),
        }
    }

    fn union(&mut self, name: &Ident, mut branches: Vec<Value>) -> TokenStream {
        let before = branches.len();
        branches.retain(|branch| branch["type"] != "null");
        let nullable = before != branches.len();
        let ty = if branches.len() == 1 {
            self.shape(name, &branches[0])
        } else {
            let mut union_defaults = Vec::new();
            let variants: Vec<_> = branches
                .iter()
                .map(|branch| {
                    let tag = branch["type"]
                        .as_str()
                        .or_else(|| {
                            branch["$ref"]
                                .as_str()
                                .and_then(|reference| reference.strip_suffix(".json"))
                        })
                        .expect("union alternative type");
                    let variant = format_ident!("{}", tag.to_upper_camel_case());
                    let variant_ty = self.shape(&format_ident!("{name}{variant}"), branch);
                    union_defaults.push((variant.clone(), variant_ty.to_string()));
                    quote!(#variant(#variant_ty))
                })
                .collect();
            self.defaults.push(Defaultable::Union { name: name.clone(), variants: union_defaults });
            assert!(!variants.is_empty(), "{name}: empty union");
            self.items.extend(quote! {
                #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
                #[serde(untagged)]
                pub enum #name { #(#variants),* }
            });
            quote!(#name)
        };
        if nullable { quote!(Option<#ty>) } else { ty }
    }

    fn array(&mut self, name: &Ident, schema: &Value) -> TokenStream {
        if let Some(items) = schema["prefixItems"].as_array() {
            let len = items.len();
            assert!(
                schema["minItems"].as_u64() == Some(len as u64)
                    && schema["maxItems"].as_u64() == Some(len as u64),
                "{name}: expected a fixed-length tuple"
            );
            let members: Vec<_> = items
                .iter()
                .enumerate()
                .map(|(index, item)| self.shape(&format_ident!("{name}Item{index}"), item))
                .collect();
            return quote!((#(#members,)*));
        }
        let item = schema
            .get("items")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let ty = self.shape(&format_ident!("{name}Item"), &item);
        quote!(Vec<#ty>)
    }

    fn object(&mut self, name: &Ident, schema: &Value) -> TokenStream {
        let closed = schema["additionalProperties"] == false;
        let extra_ty = match &schema["additionalProperties"] {
            Value::Object(_) => self.shape(
                &format_ident!("{name}Additional"),
                &schema["additionalProperties"],
            ),
            _ => quote!(serde_json::Value),
        };
        let extra = quote!(std::collections::BTreeMap<String, #extra_ty>);
        if !closed && schema.get("properties").is_none() {
            return extra;
        }

        let mut field_names = Vec::new();
        let mut required_types = Vec::new();
        let fields: Vec<_> = schema["properties"].as_object().into_iter().flatten().map(|(key, field)| {
            // Wire names are kept verbatim, including reserved words and mixed-case keys.
            let snake_case = key.to_snake_case();
            let ident = match snake_case.as_str() {
                "self" | "super" | "crate" => format_ident!("{snake_case}_"),
                ident => format_ident!("r#{ident}"),
            };
            let ty = self.shape(&format_ident!("{name}{}", key.to_upper_camel_case()), field);
            let required = schema["required"].as_array().is_some_and(|fields| fields.iter().any(|field| field == key));
            field_names.push((ident.clone(), if required { ty.to_string() } else { String::new() }));
            if required {
                required_types.push(ty.to_string());
            }
            let (attrs, ty) = if required {
                (quote!(#[serde(deserialize_with = "crate::deserialize_value")]), ty)
            } else {
                (quote!(#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::deserialize_present")]), quote!(Option<#ty>))
            };
            let doc = description(field);
            quote!(#doc #[serde(rename = #key)] #attrs pub #ident: #ty)
        }).collect();

        // (a closed object's unknown fields ignored, not refused: a host or app a version ahead adds fields, and the
        // wire takes them as the schema's own say nothing of them)
        let (attrs, extra) = if closed {
            (quote!(), quote!())
        } else {
            (quote!(), quote!(#[serde(flatten)] pub additional: #extra,))
        };
        if !closed {
            field_names.push((format_ident!("additional"), String::new()));
        }
        self.defaults.push(Defaultable::Struct { name: name.clone(), fields: field_names, required: required_types });
        let doc = description(schema);
        self.items.extend(quote! {
            #doc
            #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
            #attrs
            pub struct #name {
                #(#fields,)*
                #extra
            }
        });
        quote!(#name)
    }
}
