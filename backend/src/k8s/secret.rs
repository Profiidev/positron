use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::Secret;
use kube::{
  Api, Client, Resource, ResourceExt,
  api::{ObjectMeta, Patch, PatchParams, PostParams},
};
use serde_json::json;
use uuid::Uuid;

use super::{
  crd::OAuthClient,
  sync::{SyncError, SyncResult},
};
use crate::utils::generate_secret;

/// Marks a Secret that was not created by the controller as usable for an OAuthClient.
const CLIENT_ANNOTATION: &str = "positron.profidev.io/client";

/// Makes sure the Secret of the client exists and returns the client secret in it.
/// The Secret is the source of truth, the database only stores its hash.
pub async fn ensure(client: &Client, cr: &OAuthClient, id: Uuid) -> SyncResult<Option<String>> {
  let target = &cr.spec.secret;
  if target.client_id_key == target.client_secret_key {
    return Err(SyncError::Invalid(
      "clientIdKey and clientSecretKey must differ".into(),
    ));
  }
  if target.generate.contains(&target.client_id_key)
    || target.generate.contains(&target.client_secret_key)
  {
    return Err(SyncError::Invalid(
      "generate must not contain clientIdKey or clientSecretKey".into(),
    ));
  }

  let namespace = cr.namespace().unwrap_or_default();
  let api: Api<Secret> = Api::namespaced(client.clone(), &namespace);
  let name = target.name.clone().unwrap_or_else(|| cr.name_any());
  let id = id.to_string();

  let Some(existing) = api.get_opt(&name).await? else {
    let secret = cr.spec.confidential.then(generate_secret);
    let mut data = BTreeMap::from([(target.client_id_key.clone(), id)]);
    if let Some(secret) = &secret {
      data.insert(target.client_secret_key.clone(), secret.clone());
    }
    for key in &target.generate {
      data.insert(key.clone(), generate_secret());
    }

    // fails if another instance created it in the meantime, the retry then uses that one
    api
      .create(
        &PostParams::default(),
        &Secret {
          metadata: ObjectMeta {
            name: Some(name),
            labels: Some(target.labels.clone()),
            owner_references: cr.controller_owner_ref(&()).map(|owner| vec![owner]),
            ..Default::default()
          },
          string_data: Some(data),
          ..Default::default()
        },
      )
      .await?;
    return Ok(secret);
  };

  let owned = existing
    .owner_references()
    .iter()
    .any(|owner| Some(&owner.uid) == cr.meta().uid.as_ref());
  if !owned && existing.annotations().get(CLIENT_ANNOTATION) != Some(&cr.name_any()) {
    return Err(SyncError::Conflict(format!(
      "Secret {name} already exists, annotate it with {CLIENT_ANNOTATION}={} to use it",
      cr.name_any()
    )));
  }

  let value = |key: &str| {
    let value = existing.data.as_ref()?.get(key)?;
    String::from_utf8(value.0.clone())
      .ok()
      .filter(|value| !value.is_empty())
  };

  let mut data = BTreeMap::new();
  if value(&target.client_id_key).as_ref() != Some(&id) {
    data.insert(&target.client_id_key, id);
  }
  let secret = match value(&target.client_secret_key) {
    _ if !cr.spec.confidential => None,
    Some(secret) => Some(secret),
    None => {
      let secret = generate_secret();
      data.insert(&target.client_secret_key, secret.clone());
      Some(secret)
    }
  };
  for key in &target.generate {
    // own values may be binary, so do not use `value` here
    let current = existing.data.as_ref().and_then(|data| data.get(key));
    if current.is_none_or(|value| value.0.is_empty()) {
      data.insert(key, generate_secret());
    }
  }
  let labels_missing = target
    .labels
    .iter()
    .any(|(key, value)| existing.labels().get(key) != Some(value));

  if !data.is_empty() || labels_missing {
    // the resource version makes concurrent writes fail instead of overwriting each other
    let patch = json!({
      "metadata": {
        "resourceVersion": existing.resource_version(),
        "labels": target.labels,
      },
      "stringData": data,
    });
    api
      .patch(&name, &PatchParams::default(), &Patch::Merge(patch))
      .await?;
  }

  Ok(secret)
}
