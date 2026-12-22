use std::collections::BTreeMap;

use k8s_openapi::{
  apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition,
  apimachinery::pkg::apis::meta::v1::Condition,
};
use kube::{CustomResource, CustomResourceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// What happens to the Positron object when its resource is deleted.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, JsonSchema)]
pub enum DeletionPolicy {
  #[default]
  Delete,
  Retain,
  /// Delete the object only if the resource created it, keep an adopted one.
  DeleteCreated,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Status {
  /// Id of the Positron object. For links the id of the group or OAuth client.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub id: Option<Uuid>,
  /// Only set for links: id of the linked user or group.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub member_id: Option<Uuid>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub observed_generation: Option<i64>,
  #[serde(default)]
  pub conditions: Vec<Condition>,
}

/// A Positron group. Members are managed with `GroupMembership` or in the UI.
#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, JsonSchema)]
#[kube(
  group = "positron.profidev.io",
  version = "v1alpha1",
  kind = "Group",
  plural = "groups",
  namespaced,
  status = "Status",
  printcolumn = r#"{"name":"Ready","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
  printcolumn = r#"{"name":"Reason","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
  printcolumn = r#"{"name":"ID","type":"string","jsonPath":".status.id"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct GroupSpec {
  #[schemars(length(min = 1))]
  pub name: String,
  /// Permissions of the group. Managed in the UI if omitted.
  pub permissions: Option<Vec<String>>,
  /// Take over an existing group with the same name.
  #[serde(default)]
  pub adopt: bool,
  #[serde(default)]
  pub deletion_policy: DeletionPolicy,
}

#[derive(Serialize, Deserialize, Clone, Debug, JsonSchema)]
pub struct PolicyMapping {
  /// Name of the group.
  pub group: String,
  /// Value of the claim for members of the group.
  pub value: String,
}

#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, JsonSchema)]
#[kube(
  group = "positron.profidev.io",
  version = "v1alpha1",
  kind = "OAuthPolicy",
  plural = "oauthpolicies",
  namespaced,
  status = "Status",
  printcolumn = r#"{"name":"Ready","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
  printcolumn = r#"{"name":"Reason","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
  printcolumn = r#"{"name":"ID","type":"string","jsonPath":".status.id"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct OAuthPolicySpec {
  #[schemars(length(min = 1))]
  pub name: String,
  pub claim: String,
  /// Value of the claim for users that match no mapping.
  pub default: String,
  /// Group mappings in order of priority. Managed in the UI if omitted.
  pub mappings: Option<Vec<PolicyMapping>>,
  /// Take over an existing policy with the same name.
  #[serde(default)]
  pub adopt: bool,
  #[serde(default)]
  pub deletion_policy: DeletionPolicy,
}

#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, JsonSchema)]
#[kube(
  group = "positron.profidev.io",
  version = "v1alpha1",
  kind = "OAuthScope",
  plural = "oauthscopes",
  namespaced,
  status = "Status",
  printcolumn = r#"{"name":"Ready","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
  printcolumn = r#"{"name":"Reason","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
  printcolumn = r#"{"name":"ID","type":"string","jsonPath":".status.id"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct OAuthScopeSpec {
  #[schemars(length(min = 1))]
  pub name: String,
  /// The scope as requested by clients.
  #[schemars(length(min = 1))]
  pub scope: String,
  /// Names of the policies. Managed in the UI if omitted.
  pub policies: Option<Vec<String>>,
  /// Take over an existing scope with the same name.
  #[serde(default)]
  pub adopt: bool,
  #[serde(default)]
  pub deletion_policy: DeletionPolicy,
}

/// Where the client id and secret are stored.
#[derive(Serialize, Deserialize, Clone, Debug, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SecretTarget {
  /// Name of the Secret, defaults to the name of the resource.
  pub name: Option<String>,
  #[serde(default = "default_id_key")]
  pub client_id_key: String,
  #[serde(default = "default_secret_key")]
  pub client_secret_key: String,
  /// Additional keys filled with a random value of 32 characters, e.g. for a
  /// cookie secret. Existing values are never changed.
  #[serde(default)]
  #[schemars(inner(regex(pattern = r"^[-._a-zA-Z0-9]+$")))]
  pub generate: Vec<String>,
  /// Additional labels of the Secret.
  #[serde(default)]
  pub labels: BTreeMap<String, String>,
}

impl Default for SecretTarget {
  fn default() -> Self {
    Self {
      name: None,
      client_id_key: default_id_key(),
      client_secret_key: default_secret_key(),
      generate: Vec::new(),
      labels: BTreeMap::new(),
    }
  }
}

fn default_id_key() -> String {
  "client-id".into()
}

fn default_secret_key() -> String {
  "client-secret".into()
}

fn default_true() -> bool {
  true
}

/// An OAuth client. Access is managed with `OAuthClientAccess` or in the UI.
#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, JsonSchema)]
#[kube(
  group = "positron.profidev.io",
  version = "v1alpha1",
  kind = "OAuthClient",
  plural = "oauthclients",
  namespaced,
  status = "Status",
  validation = Rule::new("self.spec.confidential == oldSelf.spec.confidential")
    .message("confidential is immutable"),
  printcolumn = r#"{"name":"Ready","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
  printcolumn = r#"{"name":"Reason","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#,
  printcolumn = r#"{"name":"ID","type":"string","jsonPath":".status.id"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClientSpec {
  #[schemars(length(min = 1))]
  pub name: String,
  // Not typed as Url: one undecodable resource would stall the watch of all of them
  pub redirect_uri: String,
  /// Managed in the UI if omitted.
  pub additional_redirect_uris: Option<Vec<String>>,
  /// Default scopes, e.g. `openid`. Managed in the UI if omitted.
  pub scopes: Option<Vec<String>>,
  /// Managed in the UI if omitted.
  pub require_pkce: Option<bool>,
  /// Public clients have no client secret. Immutable.
  #[serde(default = "default_true")]
  pub confidential: bool,
  #[serde(default)]
  pub secret: SecretTarget,
  /// Take over an existing client with the same name. Replaces its client secret.
  #[serde(default)]
  pub adopt: bool,
  #[serde(default)]
  pub deletion_policy: DeletionPolicy,
}

/// Adds one user to one group. Other members are not touched.
#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, JsonSchema)]
#[kube(
  group = "positron.profidev.io",
  version = "v1alpha1",
  kind = "GroupMembership",
  plural = "groupmemberships",
  namespaced,
  status = "Status",
  validation = Rule::new("self.spec.group == oldSelf.spec.group && self.spec.user == oldSelf.spec.user")
    .message("group and user are immutable"),
  printcolumn = r#"{"name":"Group","type":"string","jsonPath":".spec.group"}"#,
  printcolumn = r#"{"name":"User","type":"string","jsonPath":".spec.user"}"#,
  printcolumn = r#"{"name":"Ready","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
  printcolumn = r#"{"name":"Reason","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct GroupMembershipSpec {
  /// Name of the group.
  pub group: String,
  /// Email of the user.
  pub user: String,
  #[serde(default)]
  pub deletion_policy: DeletionPolicy,
}

/// Allows one group or one user to use an OAuth client. Other access is not touched.
#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, JsonSchema)]
#[kube(
  group = "positron.profidev.io",
  version = "v1alpha1",
  kind = "OAuthClientAccess",
  plural = "oauthclientaccesses",
  namespaced,
  status = "Status",
  validation = Rule::new("has(self.spec.group) != has(self.spec.user)")
    .message("exactly one of group and user must be set"),
  validation = Rule::new("self.spec.client == oldSelf.spec.client && has(self.spec.group) == has(oldSelf.spec.group) && (!has(self.spec.group) || self.spec.group == oldSelf.spec.group) && (!has(self.spec.user) || self.spec.user == oldSelf.spec.user)")
    .message("client, group and user are immutable"),
  printcolumn = r#"{"name":"Client","type":"string","jsonPath":".spec.client"}"#,
  printcolumn = r#"{"name":"Group","type":"string","jsonPath":".spec.group"}"#,
  printcolumn = r#"{"name":"User","type":"string","jsonPath":".spec.user"}"#,
  printcolumn = r#"{"name":"Ready","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].status"}"#,
  printcolumn = r#"{"name":"Reason","type":"string","jsonPath":".status.conditions[?(@.type==\"Ready\")].reason"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClientAccessSpec {
  /// Name of the OAuth client.
  pub client: String,
  /// Name of the group.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub group: Option<String>,
  /// Email of the user.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub user: Option<String>,
  #[serde(default)]
  pub deletion_policy: DeletionPolicy,
}

pub fn all() -> Vec<CustomResourceDefinition> {
  vec![
    Group::crd(),
    GroupMembership::crd(),
    OAuthClient::crd(),
    OAuthClientAccess::crd(),
    OAuthPolicy::crd(),
    OAuthScope::crd(),
  ]
}
