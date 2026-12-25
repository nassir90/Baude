//! A cluster's objects as kubectl gives them, as far as Baude reads them: what every object has (Object: its name,
//! namespace, labels, what controls it) and, for each kind a page lists, the fields its columns show. Read leniently,
//! as kubectl's JSON is another program's: a field that isn't what Kubernetes says it is reads as if it weren't
//! there, so one odd object never costs a page its rows.

use std::collections::BTreeMap;

use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, IgnoredAny},
};
use serde_json::Value;

use super::pages::PrinterColumn;
use crate::{
    given::{self, Each, Lenient},
    jsonfields::{Said, Truthy, said},
};

/// A text field: whatever is there, as text.
pub(super) type Text = Option<Said>;
/// A whole number.
pub(super) type Whole = Lenient<Option<i64>>;
/// A map of texts (labels, annotations, a node selector).
pub(super) type Texts = Lenient<BTreeMap<String, Said>>;

/// Lenient structs of kubectl's JSON: every field is optional, named in camel case as Kubernetes has them.
macro_rules! read {
    ($($(#[$doc:meta])* struct $name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty,)* })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        pub(super) struct $name { $($(#[$attr])* pub $field: $ty,)* }
    )*};
}

// ---------------------------------------------------------------- any object
read! {
    struct Meta {
        #[serde(deserialize_with = "given::text")]
        name: Option<String>,
        #[serde(deserialize_with = "given::text")]
        namespace: Option<String>,
        #[serde(deserialize_with = "given::text")]
        uid: Option<String>,
        resource_version: Text,
        creation_timestamp: Text,
        labels: Texts,
        annotations: Texts,
        owner_references: Each<Owner>,
    }
    /// What another object says of the one that controls it.
    struct Owner {
        kind: Text,
        name: Text,
        controller: Truthy,
    }
    /// What an object says of itself outside its spec and status. (A Helm release has its name and namespace here,
    /// and no metadata.)
    struct Top {
        metadata: Lenient<Meta>,
        api_version: Text,
        #[serde(deserialize_with = "given::text")]
        name: Option<String>,
        #[serde(deserialize_with = "given::text")]
        namespace: Option<String>,
    }
}

/// An object of any kind, as kubectl gave it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Object {
    top: Top,
    // (the whole of it, another program's data: read as its page's kind (read), by a custom resource's JSONPaths, and
    // shown as it is for a Helm release)
    raw: Value,
}

impl<'de> Deserialize<'de> for Object {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(d)?;
        let top = if raw.is_object() { Top::deserialize(&raw).unwrap_or_default() } else { Top::default() };
        Ok(Object { top, raw })
    }
}

/// What an object is known by across a watch's events: its uid, or its namespace and name without one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Uid {
    Uid(String),
    Named(String, String),
}

impl std::fmt::Display for Uid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Uid::Uid(uid) => f.write_str(uid),
            Uid::Named(namespace, name) => write!(f, "{namespace}/{name}"),
        }
    }
}

impl Object {
    /// It, read as a kind (T's default where it isn't one).
    pub(super) fn read<T: DeserializeOwned + Default>(&self) -> T {
        if self.raw.is_object() { T::deserialize(&self.raw).unwrap_or_default() } else { T::default() }
    }

    /// The whole of it, as kubectl gave it.
    pub(crate) fn raw(&self) -> &Value {
        &self.raw
    }

    pub(super) fn meta(&self) -> &Meta {
        &self.top.metadata
    }

    /// Its name ("" for none).
    pub(crate) fn name(&self) -> &str {
        self.meta().name.as_deref().or(self.top.name.as_deref()).unwrap_or_default()
    }

    /// Its namespace ("" for none).
    pub(crate) fn namespace(&self) -> &str {
        self.meta().namespace.as_deref().or(self.top.namespace.as_deref()).unwrap_or_default()
    }

    pub(crate) fn uid(&self) -> Uid {
        let m = self.meta();
        match &m.uid {
            Some(uid) => Uid::Uid(uid.clone()),
            None => Uid::Named(m.namespace.clone().unwrap_or_default(), m.name.clone().unwrap_or_default()),
        }
    }

    /// Its resource version ("" for none).
    pub(crate) fn version(&self) -> &str {
        said(&self.meta().resource_version)
    }

    pub(crate) fn annotation(&self, key: &str) -> &str {
        self.meta().annotations.get(key).map_or("", |s| s.0.as_str())
    }

    /// The version of its API ("v1" of "apps/v1"; "" for none).
    pub(super) fn api_version(&self) -> &str {
        said(&self.top.api_version).rsplit('/').next().unwrap_or_default()
    }

    /// (kind, name) of what controls it: the owner that says it does, else the first one.
    pub(crate) fn controller(&self) -> Option<(&str, &str)> {
        let owners = &self.meta().owner_references;
        let owner = owners.iter().find(|o| o.controller.0).or(owners.first())?;
        Some((said(&owner.kind), said(&owner.name)))
    }

    /// Whether a watch's event brought another state of it (by its version, where it has one).
    pub(crate) fn differs(&self, before: &Object) -> bool {
        if self.version().is_empty() { self.raw != before.raw } else { self.version() != before.version() }
    }
}

/// kubectl get -o json's answer for many: its items.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Listing {
    pub items: Each<Object>,
}

// ---------------------------------------------------------------- the kinds the pages list
read! {
    /// (status.conditions' item)
    struct Condition {
        #[serde(rename = "type")]
        kind: Text,
        status: Text,
    }

    struct Node { spec: Lenient<NodeSpec>, status: Lenient<NodeStatus>, }
    struct NodeSpec { unschedulable: Truthy, }
    struct NodeStatus {
        addresses: Each<Address>,
        node_info: Lenient<NodeInfo>,
        conditions: Each<Condition>,
    }
    struct Address {
        #[serde(rename = "type")]
        kind: Text,
        address: Text,
    }
    struct NodeInfo { kubelet_version: Text, }

    /// A Deployment, StatefulSet, ReplicaSet or ReplicationController.
    struct Workload { spec: Lenient<WorkloadSpec>, status: Lenient<WorkloadStatus>, }
    struct WorkloadSpec { replicas: Whole, }
    struct WorkloadStatus {
        replicas: Whole,
        ready_replicas: Whole,
        updated_replicas: Whole,
        available_replicas: Whole,
        conditions: Each<Condition>,
    }

    struct DaemonSet { spec: Lenient<DaemonSetSpec>, status: Lenient<DaemonSetStatus>, }
    struct DaemonSetSpec { template: Lenient<PodTemplate>, }
    struct PodTemplate { spec: Lenient<PodTemplateSpec>, }
    struct PodTemplateSpec { node_selector: Texts, }
    struct DaemonSetStatus {
        desired_number_scheduled: Whole,
        current_number_scheduled: Whole,
        number_ready: Whole,
        updated_number_scheduled: Whole,
        number_available: Whole,
    }

    struct Job { spec: Lenient<JobSpec>, status: Lenient<JobStatus>, }
    struct JobSpec { completions: Whole, parallelism: Whole, }
    struct JobStatus {
        active: Truthy,
        succeeded: Whole,
        start_time: Text,
        completion_time: Text,
        conditions: Each<Condition>,
    }

    struct CronJob { spec: Lenient<CronJobSpec>, status: Lenient<CronJobStatus>, }
    struct CronJobSpec { schedule: Text, time_zone: Text, suspend: Truthy, }
    struct CronJobStatus { active: Each<IgnoredAny>, last_schedule_time: Text, }

    /// (its keys alone are shown)
    struct ConfigMap {
        data: Lenient<BTreeMap<String, IgnoredAny>>,
        binary_data: Lenient<BTreeMap<String, IgnoredAny>>,
    }
    /// As the secrets' template writes one: its keys' names, never a value.
    struct Secret {
        #[serde(rename = "type")]
        kind: Text,
        keys: Each<String>,
    }

    struct Autoscaler { spec: Lenient<AutoscalerSpec>, status: Lenient<AutoscalerStatus>, }
    struct AutoscalerSpec { min_replicas: Whole, max_replicas: Whole, }
    struct AutoscalerStatus { current_replicas: Whole, }

    struct DisruptionBudget { spec: Lenient<DisruptionBudgetSpec>, status: Lenient<DisruptionBudgetStatus>, }
    /// (each a number or a percentage)
    struct DisruptionBudgetSpec { min_available: Text, max_unavailable: Text, }
    struct DisruptionBudgetStatus { current_healthy: Whole, desired_healthy: Whole, }

    struct PriorityClass { value: Whole, global_default: Truthy, }
    struct RuntimeClass { handler: Text, }
    struct Lease { spec: Lenient<LeaseSpec>, }
    struct LeaseSpec { holder_identity: Text, }
    struct WebhookConfiguration { webhooks: Each<IgnoredAny>, }

    struct Port { port: Whole, node_port: Whole, protocol: Text, }
    struct LoadBalancer { ingress: Each<Reached>, }
    /// Where a load balancer is reached.
    struct Reached { ip: Text, hostname: Text, }

    struct Service { spec: Lenient<ServiceSpec>, status: Lenient<BalancedStatus>, }
    struct ServiceSpec {
        #[serde(rename = "type")]
        kind: Text,
        #[serde(rename = "clusterIP")]
        cluster_ip: Text,
        #[serde(rename = "externalIPs")]
        external_ips: Each<String>,
        ports: Each<Port>,
    }
    struct BalancedStatus { load_balancer: Lenient<LoadBalancer>, }

    struct Endpoints { subsets: Each<EndpointSubset>, }
    struct EndpointSubset { addresses: Each<EndpointAddress>, ports: Each<Port>, }
    struct EndpointAddress { ip: Text, }

    struct EndpointSlice { address_type: Text, ports: Each<Port>, endpoints: Each<Endpoint>, }
    struct Endpoint { addresses: Each<String>, }

    struct Ingress { spec: Lenient<IngressSpec>, status: Lenient<BalancedStatus>, }
    struct IngressSpec { rules: Each<IngressRule>, }
    struct IngressRule { host: Text, http: Lenient<IngressHttp>, }
    struct IngressHttp { paths: Each<IngressPath>, }
    struct IngressPath { path: Text, backend: Lenient<IngressBackend>, }
    struct IngressBackend { service: Lenient<IngressService>, }
    struct IngressService { name: Text, port: Lenient<IngressPort>, }
    struct IngressPort { number: Whole, name: Text, }

    struct IngressClass { spec: Lenient<IngressClassSpec>, }
    struct IngressClassSpec { controller: Text, }
    struct NetworkPolicy { spec: Lenient<NetworkPolicySpec>, }
    struct NetworkPolicySpec { policy_types: Each<String>, }

    struct VolumeClaim { spec: Lenient<VolumeClaimSpec>, status: Lenient<VolumeClaimStatus>, }
    struct VolumeClaimSpec { storage_class_name: Text, resources: Lenient<VolumeResources>, }
    struct VolumeResources { requests: Lenient<Capacity>, }
    struct VolumeClaimStatus { phase: Text, capacity: Lenient<Capacity>, }
    struct Capacity { storage: Text, }

    struct Volume { spec: Lenient<VolumeSpec>, status: Lenient<PhaseStatus>, }
    struct VolumeSpec { storage_class_name: Text, capacity: Lenient<Capacity>, claim_ref: Lenient<ClaimRef>, }
    struct ClaimRef { namespace: Text, name: Text, }

    struct StorageClass { provisioner: Text, reclaim_policy: Text, }
    struct Namespace { status: Lenient<PhaseStatus>, }
    struct PhaseStatus { phase: Text, }

    struct Event {
        #[serde(rename = "type")]
        kind: Text,
        message: Text,
        involved_object: Lenient<Subject>,
        source: Lenient<EventSource>,
        reporting_component: Text,
        count: Whole,
        last_timestamp: Text,
        event_time: Text,
    }
    struct EventSource { component: Text, }

    struct RoleBinding { subjects: Each<Subject>, }
    /// Another object named by its kind and name.
    struct Subject { kind: Text, name: Text, }

    struct Definition { spec: Lenient<DefinitionSpec>, }
    struct DefinitionSpec {
        group: Text,
        scope: Text,
        names: Lenient<DefinitionNames>,
        versions: Each<DefinitionVersion>,
        additional_printer_columns: Each<PrinterColumn>,
    }
    struct DefinitionNames { kind: Text, plural: Text, }
    struct DefinitionVersion {
        name: Text,
        served: Truthy,
        storage: Truthy,
        additional_printer_columns: Option<Each<PrinterColumn>>,
    }
}

/// A release, as helm list -o json gives it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Release {
    pub chart: Text,
    pub revision: Text,
    pub app_version: Text,
    pub status: Text,
    pub updated: Text,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(v: Value) -> Object {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn one_odd_field_costs_only_itself() {
        let job: Job = object(json!({"spec": {"completions": "three", "parallelism": 2}, "status": [1]})).read();
        assert_eq!((*job.spec.completions, *job.spec.parallelism), (None, Some(2)));
        for odd in [json!(null), json!(["a"]), json!("text"), json!({"metadata": 3, "status": "odd"})] {
            let o = object(odd);
            assert_eq!((o.name(), o.namespace(), o.version()), ("", "", ""));
            assert!(o.controller().is_none());
            assert!(o.read::<Service>().spec.ports.is_empty());
        }
    }

    #[test]
    fn a_change_is_told_by_the_version_or_by_the_object_without_one() {
        let at = |version: &str, x: i64| object(json!({"metadata": {"name": "a", "resourceVersion": version}, "x": x}));
        assert!(!at("1", 1).differs(&at("1", 2)));
        assert!(at("2", 1).differs(&at("1", 1)));
        assert!(at("", 1).differs(&at("", 2)));
        assert!(!at("", 1).differs(&at("", 1)));
    }
}
