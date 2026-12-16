//! mesh-endpoints.json, beside the host's socket: what runs here is told of the mesh's other members' providers
//! (Python's Mesh.changed): those that serve HTTP as endpoints through the host's proxy (meshproxy), those that serve
//! no API (Apple's) as agents (agentproxy), the proxy itself, and this host. Written by the host (mesh.rs), read by
//! its tools and the models' lists (providers.rs) and by terminals (client-core): one shape for all of them.

use baude_wire::types as wire;
use serde::{Deserialize, Serialize};

/// The file: the host process that wrote it (its pid: read only while it's alive), the endpoints and agents, the
/// proxy and this host.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct EndpointsFile {
    pub pid: Option<i32>,
    #[serde(deserialize_with = "crate::given::each")]
    pub endpoints: Vec<MeshEndpoint>,
    #[serde(deserialize_with = "crate::given::each")]
    pub agents: Vec<MeshAgents>,
    #[serde(deserialize_with = "crate::given::lenient")]
    pub proxy: Option<wire::Proxy>,
    #[serde(deserialize_with = "crate::given::lenient")]
    pub me: Option<Me>,
}

/// This host, as the mesh knows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Me {
    pub id: String,
    pub name: String,
}

/// Another member's provider that serves HTTP, as an endpoint here (through the host's proxy): its id, its name
/// ("Ollama on studio"), whose it is, where it's reached and with what key, and its models.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MeshEndpoint {
    pub id: String,
    pub name: Option<String>,
    pub provider: Option<String>,
    pub provider_name: Option<String>,
    pub host: Option<String>,
    pub host_name: Option<String>,
    pub url: String,
    pub key: Option<String>,
    #[serde(deserialize_with = "crate::given::each")]
    pub models: Vec<MeshModel>,
}

/// A model of a member's provider, as far as what runs here reads it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MeshModel {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(rename = "displayName", skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
    /// Whether it thinks (only true says so).
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "crate::given::flag")]
    pub thinking: Option<bool>,
}

impl MeshModel {
    /// A provider's model as its member publishes it, whole (an agent's).
    pub(crate) fn of(m: &wire::ProviderModel) -> Self {
        Self {
            value: Some(m.value.clone()),
            display_name: m.display_name.clone(),
            id: m.id.clone(),
            window: m.window.as_ref().and_then(baude_wire::Integer::as_i64),
            version: m.version.clone(),
            digest: m.digest.clone(),
            tools: m.tools,
            input: m.input.clone(),
            thinking: m.thinking,
        }
    }

    /// As an endpoint lists it: by its API id (no value or version: the endpoint's own models).
    pub(crate) fn served(m: &wire::ProviderModel) -> Self {
        Self { value: None, version: None, ..Self::of(m) }
    }
}

/// Another member's provider that serves no API (Apple's): its models run there as agents.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MeshAgents {
    pub provider: Option<String>,
    pub provider_name: Option<String>,
    pub host: String,
    pub host_name: Option<String>,
    #[serde(deserialize_with = "crate::given::each")]
    pub models: Vec<MeshModel>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_file_reads_back_as_written_and_as_other_programs_read_it() {
        let model = wire::ProviderModel {
            value: "ollama/qwen".into(),
            display_name: Some("Qwen".into()),
            id: Some("qwen".into()),
            window: Some(32768.into()),
            version: Some("1".into()),
            thinking: Some(true),
            ..Default::default()
        };
        let file = EndpointsFile {
            pid: Some(42),
            endpoints: vec![MeshEndpoint {
                id: "studio-ollama".into(),
                name: Some("Ollama on studio".into()),
                provider: Some("ollama".into()),
                provider_name: Some("Ollama".into()),
                host: Some("h1".into()),
                host_name: Some("studio".into()),
                url: "http://127.0.0.1:9/h1/ollama".into(),
                key: Some("k".into()),
                models: vec![MeshModel::served(&model)],
            }],
            agents: vec![MeshAgents { provider: Some("apple".into()), host: "h2".into(), models: vec![MeshModel::of(&model)], ..Default::default() }],
            proxy: Some(wire::Proxy { url: Some("http://127.0.0.1:9".into()), key: Some("k".into()) }),
            me: Some(Me { id: "h0".into(), name: "Mac".into() }),
        };
        let v = serde_json::to_value(&file).unwrap();
        // (an endpoint's models by their API id: no value or version; an agent's whole)
        assert_eq!(v["endpoints"][0]["models"][0], json!({"displayName": "Qwen", "id": "qwen", "window": 32768, "thinking": true}));
        assert_eq!(v["agents"][0]["models"][0]["value"], "ollama/qwen");
        assert_eq!(v["agents"][0]["provider_name"], serde_json::Value::Null);
        assert_eq!(v["me"], json!({"id": "h0", "name": "Mac"}));
        let back: EndpointsFile = serde_json::from_value(v).unwrap();
        assert_eq!(back, file);
        // (an odd entry left out, the rest read)
        let odd: EndpointsFile = serde_json::from_value(json!({"pid": 1, "endpoints": [3, {"id": "x", "url": "http://a"}]})).unwrap();
        assert_eq!(odd.endpoints.len(), 1);
    }
}
