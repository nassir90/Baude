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
    }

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

    let tokens = documents(source, "tokens").into_iter().map(|(file, _)| {
        let path = format!("/../../schema/tokens/{file}");
        quote!((#file, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), #path))))
    });

    let shared_data = quote! {
        pub mod constants {
            //! Protocol constants from the shared schema.
            #(#constants)*
        }

        pub const TYPE_DOCUMENTS: &[(&str, &str)] = &[#(#type_documents),*];

        pub mod tokens {
            //! Design token sets and resolver documents from the shared schema.
            pub const DOCUMENTS: &[(&str, &str)] = &[#(#tokens),*];
        }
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
            let variants = values.iter().filter(|value| !value.is_null()).map(|value| {
                let value = value.as_str().expect("string enum variant");
                let variant = format_ident!("{}", value.to_upper_camel_case());
                quote!(#[serde(rename = #value)] #variant)
            });
            let doc = description(schema);
            self.items.extend(quote! {
                #doc
                #[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
                    quote!(#variant(#variant_ty))
                })
                .collect();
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

        let fields: Vec<_> = schema["properties"].as_object().into_iter().flatten().map(|(key, field)| {
            // Wire names are kept verbatim, including reserved words and mixed-case keys.
            let snake_case = key.to_snake_case();
            let ident = match snake_case.as_str() {
                "self" | "super" | "crate" => format_ident!("{snake_case}_"),
                ident => format_ident!("r#{ident}"),
            };
            let ty = self.shape(&format_ident!("{name}{}", key.to_upper_camel_case()), field);
            let required = schema["required"].as_array().is_some_and(|fields| fields.iter().any(|field| field == key));
            let (attrs, ty) = if required {
                (quote!(#[serde(deserialize_with = "crate::deserialize_value")]), ty)
            } else {
                (quote!(#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::deserialize_present")]), quote!(Option<#ty>))
            };
            let doc = description(field);
            quote!(#doc #[serde(rename = #key)] #attrs pub #ident: #ty)
        }).collect();

        let (attrs, extra) = if closed {
            (quote!(#[serde(deny_unknown_fields)]), quote!())
        } else {
            (quote!(), quote!(#[serde(flatten)] pub additional: #extra,))
        };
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
