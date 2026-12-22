//! Optional controller that syncs Kubernetes custom resources into the database.
use std::{fmt::Debug, sync::Arc, time::Duration};

use centaurus::{
  db::init::Connection,
  error::{ErrorReport, Result},
};
use futures_util::StreamExt;
use k8s_openapi::{
  NamespaceResourceScope,
  apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition,
  apimachinery::pkg::apis::meta::v1::{Condition, Time},
  jiff::Timestamp,
};
use kube::{
  Api, Client, Resource, ResourceExt,
  api::{ListParams, Patch, PatchParams},
  core::object::HasStatus,
  runtime::{
    Controller,
    controller::Action,
    finalizer,
    wait::{await_condition, conditions},
    watcher,
  },
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use tokio::time::timeout;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use crate::utils::Updater;
use crd::{
  DeletionPolicy, Group, GroupMembership, OAuthClient, OAuthClientAccess, OAuthPolicy, OAuthScope,
  Status,
};
use managed::ManagedResource;
use sync::{Identity, SyncError, SyncResult};

#[cfg(test)]
pub use managed::test as test_util;
pub use managed::{ManagedKind, ManagedResources, router};

mod crd;
mod managed;
mod secret;
mod sync;

const FINALIZER: &str = "positron.profidev.io/finalizer";
const RESYNC: Duration = Duration::from_secs(5 * 60);
const RETRY: Duration = Duration::from_secs(5);

struct Context {
  client: Client,
  db: Connection,
  updater: Updater,
  pepper: Vec<u8>,
  managed: ManagedResources,
}

/// Starts the controller in the background. Failures never affect the web server.
pub fn spawn(db: Connection, updater: Updater, pepper: Vec<u8>, managed: ManagedResources) {
  tokio::spawn(async move {
    let client = match client().await {
      Ok(client) => client,
      Err(e) => {
        error!("Kubernetes controller disabled, failed to create client: {e}");
        return;
      }
    };
    let ctx = Arc::new(Context {
      client,
      db,
      updater,
      pepper,
      managed,
    });

    info!("Starting Kubernetes controller");
    tokio::join!(
      run::<Group>(ctx.clone()),
      run::<GroupMembership>(ctx.clone()),
      run::<OAuthPolicy>(ctx.clone()),
      run::<OAuthScope>(ctx.clone()),
      run::<OAuthClient>(ctx.clone()),
      run::<OAuthClientAccess>(ctx),
    );
  });
}

async fn client() -> kube::Result<Client> {
  // the dependencies enable several rustls providers, so none is picked automatically
  rustls::crypto::aws_lc_rs::default_provider()
    .install_default()
    .ok();
  Client::try_default().await
}

/// Prints the CRDs or applies them to the current cluster.
pub async fn crds(apply: bool) -> Result<()> {
  let crds = crd::all();
  if !apply {
    for crd in crds {
      let yaml = serde_saphyr::to_string(&crd).map_err(std::io::Error::other)?;
      println!("---\n{yaml}");
    }
    return Ok(());
  }

  let api: Api<CustomResourceDefinition> = Api::all(client().await?);
  for crd in crds {
    let name = crd.name_any();
    api
      .patch(
        &name,
        &PatchParams::apply("positron").force(),
        &Patch::Apply(&crd),
      )
      .await?;
    timeout(
      Duration::from_secs(30),
      await_condition(api.clone(), &name, conditions::is_crd_established()),
    )
    .await
    .map_err(std::io::Error::other)??;
    info!("Applied CRD {name}");
  }
  Ok(())
}

/// Ids of the synced object, the second one is only set for links.
type Ids = (Uuid, Option<Uuid>);

trait Managed:
  Resource<DynamicType = (), Scope = NamespaceResourceScope>
  + HasStatus<Status = Status>
  + Clone
  + Debug
  + Serialize
  + DeserializeOwned
  + Send
  + Sync
  + 'static
{
  const KIND: ManagedKind;

  /// Fields the resource sets, named like in the edit requests of the API.
  fn fields(&self) -> Vec<&'static str>;

  fn deletion_policy(&self) -> DeletionPolicy;

  fn sync(&self, ctx: &Context) -> impl Future<Output = SyncResult<Ids>> + Send;

  fn delete(&self, ctx: &Context) -> impl Future<Output = Result<()>> + Send;

  /// Id of the row in the database. New rows get the uid of the resource, so a lost status
  /// update or a second instance can not create duplicates.
  fn row_id(&self) -> Result<Uuid> {
    match self.status().and_then(|status| status.id) {
      Some(id) => Ok(id),
      None => Ok(self.meta().uid.as_deref().unwrap_or_default().parse()?),
    }
  }

  /// Whether the resource created its row rather than adopting an existing one. New rows get
  /// the uid of the resource as id, see [`Managed::row_id`].
  fn created(&self) -> bool {
    let uid = self.meta().uid.as_deref().and_then(|uid| uid.parse().ok());
    self
      .status()
      .and_then(|status| status.id)
      .is_none_or(|id| Some(id) == uid)
  }

  fn link(&self) -> Option<(Uuid, Uuid)> {
    let status = self.status()?;
    Some((status.id?, status.member_id?))
  }

  fn identity(&self, ctx: &Context, adopt: bool) -> impl Future<Output = Result<Identity>> + Send {
    async move {
      let mut claimed = Vec::new();
      if adopt && self.status().and_then(|status| status.id).is_none() {
        let api: Api<Self> = Api::all(ctx.client.clone());
        for other in api.list(&ListParams::default()).await? {
          if other.uid() != self.uid() {
            claimed.push(other.row_id()?);
          }
        }
      }

      Ok(Identity {
        id: self.row_id()?,
        adopt,
        claimed,
      })
    }
  }
}

impl Managed for Group {
  const KIND: ManagedKind = ManagedKind::Group;

  fn fields(&self) -> Vec<&'static str> {
    let mut fields = vec!["name"];
    fields.extend(self.spec.permissions.as_ref().map(|_| "permissions"));
    fields
  }

  fn deletion_policy(&self) -> DeletionPolicy {
    self.spec.deletion_policy
  }

  async fn sync(&self, ctx: &Context) -> SyncResult<Ids> {
    let identity = self.identity(ctx, self.spec.adopt).await?;
    let id = sync::group(&ctx.db, &ctx.updater, &identity, &self.spec).await?;
    Ok((id, None))
  }

  async fn delete(&self, ctx: &Context) -> Result<()> {
    sync::delete_group(&ctx.db, &ctx.updater, self.row_id()?).await
  }
}

impl Managed for OAuthPolicy {
  const KIND: ManagedKind = ManagedKind::OAuthPolicy;

  fn fields(&self) -> Vec<&'static str> {
    let mut fields = vec!["name", "claim", "default"];
    fields.extend(self.spec.mappings.as_ref().map(|_| "content"));
    fields
  }

  fn deletion_policy(&self) -> DeletionPolicy {
    self.spec.deletion_policy
  }

  async fn sync(&self, ctx: &Context) -> SyncResult<Ids> {
    let identity = self.identity(ctx, self.spec.adopt).await?;
    let id = sync::policy(&ctx.db, &ctx.updater, &identity, &self.spec).await?;
    Ok((id, None))
  }

  async fn delete(&self, ctx: &Context) -> Result<()> {
    sync::delete_policy(&ctx.db, &ctx.updater, self.row_id()?).await
  }
}

impl Managed for OAuthScope {
  const KIND: ManagedKind = ManagedKind::OAuthScope;

  fn fields(&self) -> Vec<&'static str> {
    let mut fields = vec!["name", "scope"];
    fields.extend(self.spec.policies.as_ref().map(|_| "policies"));
    fields
  }

  fn deletion_policy(&self) -> DeletionPolicy {
    self.spec.deletion_policy
  }

  async fn sync(&self, ctx: &Context) -> SyncResult<Ids> {
    let identity = self.identity(ctx, self.spec.adopt).await?;
    let id = sync::scope(&ctx.db, &ctx.updater, &identity, &self.spec).await?;
    Ok((id, None))
  }

  async fn delete(&self, ctx: &Context) -> Result<()> {
    sync::delete_scope(&ctx.db, &ctx.updater, self.row_id()?).await
  }
}

impl Managed for OAuthClient {
  const KIND: ManagedKind = ManagedKind::OAuthClient;

  fn fields(&self) -> Vec<&'static str> {
    let spec = &self.spec;
    let uris = spec.additional_redirect_uris.as_ref();
    let mut fields = vec!["name", "redirect_uri"];
    fields.extend(uris.map(|_| "additional_redirect_uris"));
    fields.extend(spec.scopes.as_ref().map(|_| "scope"));
    fields.extend(spec.require_pkce.map(|_| "require_pkce"));
    fields
  }

  fn deletion_policy(&self) -> DeletionPolicy {
    self.spec.deletion_policy
  }

  async fn sync(&self, ctx: &Context) -> SyncResult<Ids> {
    let identity = self.identity(ctx, self.spec.adopt).await?;
    let plan = sync::plan_client(&ctx.db, &identity, &self.spec).await?;
    let secret = secret::ensure(&ctx.client, self, plan.id).await?;
    let id = sync::client(&ctx.db, &ctx.updater, &ctx.pepper, &self.spec, plan, secret).await?;
    Ok((id, None))
  }

  async fn delete(&self, ctx: &Context) -> Result<()> {
    sync::delete_client(&ctx.db, &ctx.updater, self.row_id()?).await
  }
}

impl Managed for GroupMembership {
  const KIND: ManagedKind = ManagedKind::GroupMembership;

  // links are never adopted, their status id names the linked object
  fn created(&self) -> bool {
    true
  }

  fn fields(&self) -> Vec<&'static str> {
    vec![]
  }

  fn deletion_policy(&self) -> DeletionPolicy {
    self.spec.deletion_policy
  }

  async fn sync(&self, ctx: &Context) -> SyncResult<Ids> {
    let (group, user) = sync::membership(&ctx.db, &ctx.updater, &self.spec, self.link()).await?;
    Ok((group, Some(user)))
  }

  async fn delete(&self, ctx: &Context) -> Result<()> {
    match self.link() {
      Some(link) => sync::delete_membership(&ctx.db, &ctx.updater, link).await,
      None => Ok(()),
    }
  }
}

impl Managed for OAuthClientAccess {
  const KIND: ManagedKind = ManagedKind::OAuthClientAccess;

  // links are never adopted, their status id names the linked object
  fn created(&self) -> bool {
    true
  }

  fn fields(&self) -> Vec<&'static str> {
    vec![]
  }

  fn deletion_policy(&self) -> DeletionPolicy {
    self.spec.deletion_policy
  }

  async fn sync(&self, ctx: &Context) -> SyncResult<Ids> {
    let (client, member) = sync::access(&ctx.db, &ctx.updater, &self.spec, self.link()).await?;
    Ok((client, Some(member)))
  }

  async fn delete(&self, ctx: &Context) -> Result<()> {
    match self.link() {
      Some(link) => sync::delete_access(&ctx.db, &ctx.updater, link).await,
      None => Ok(()),
    }
  }
}

async fn run<K: Managed>(ctx: Arc<Context>) {
  // The watch retries with a backoff, so missing CRDs can be installed later
  Controller::new(
    Api::<K>::all(ctx.client.clone()),
    watcher::Config::default(),
  )
  .run(reconcile::<K>, error_policy::<K>, ctx)
  .for_each(|result| async move {
    match result {
      Ok((object, _)) => debug!("Reconciled {} {object}", K::kind(&())),
      Err(e) => warn!("Kubernetes controller for {} failed: {e}", K::kind(&())),
    }
  })
  .await;
}

fn error_policy<K: Managed>(_: Arc<K>, _: &ErrorReport, _: Arc<Context>) -> Action {
  Action::requeue(RETRY)
}

async fn reconcile<K: Managed>(object: Arc<K>, ctx: Arc<Context>) -> Result<Action> {
  let namespace = object.namespace().unwrap_or_default();
  let api: Api<K> = Api::namespaced(ctx.client.clone(), &namespace);

  let action = finalizer(&api, FINALIZER, object, |event| async {
    match event {
      finalizer::Event::Apply(object) => apply(&api, &*object, &ctx).await,
      finalizer::Event::Cleanup(object) => {
        let delete = match object.deletion_policy() {
          DeletionPolicy::Delete => true,
          DeletionPolicy::DeleteCreated => object.created(),
          DeletionPolicy::Retain => false,
        };
        if delete {
          object.delete(&ctx).await?;
        }
        if let Some(old) = ctx.managed.remove(&object.uid().unwrap_or_default()) {
          ctx.updater.broadcast(old.message()).await;
        }
        Ok(Action::await_change())
      }
    }
  })
  .await?;
  Ok(action)
}

async fn apply<K: Managed>(api: &Api<K>, object: &K, ctx: &Context) -> Result<Action> {
  let (ids, reason, message) = match object.sync(ctx).await {
    Ok(ids) => (Some(ids), "Reconciled", String::new()),
    Err(SyncError::Pending(message)) => (None, "PendingReference", message),
    Err(SyncError::Conflict(message)) => (None, "Conflict", message),
    Err(SyncError::Invalid(message)) => (None, "Invalid", message),
    Err(SyncError::Internal(e)) => return Err(e),
  };

  let current = object.status().cloned().unwrap_or_default();
  let next = next_status(&current, object.meta().generation, ids, reason, message);
  if next != current {
    api
      .patch_status(
        &object.name_any(),
        &PatchParams::default(),
        &Patch::Merge(json!({ "status": next })),
      )
      .await?;
  }

  // a resource that fails later still owns its object
  if let Some(id) = next.id {
    let managed = ManagedResource {
      kind: K::KIND,
      id,
      member_id: next.member_id,
      fields: object.fields(),
    };
    let message = managed.message();
    if ctx
      .managed
      .insert(object.uid().unwrap_or_default(), managed)
    {
      ctx.updater.broadcast(message).await;
    }
  }

  Ok(Action::requeue(if ids.is_some() { RESYNC } else { RETRY }))
}

/// Keeps the ids of the last successful sync and only touches the transition time on a change.
fn next_status(
  current: &Status,
  generation: Option<i64>,
  ids: Option<Ids>,
  reason: &str,
  message: String,
) -> Status {
  let ready = if ids.is_some() { "True" } else { "False" };
  let last_transition_time = current
    .conditions
    .iter()
    .find(|c| c.type_ == "Ready" && c.status == ready)
    .map_or_else(
      || Time(Timestamp::now()),
      |c| c.last_transition_time.clone(),
    );

  Status {
    id: ids.map(|ids| ids.0).or(current.id),
    member_id: ids.and_then(|ids| ids.1).or(current.member_id),
    observed_generation: generation,
    conditions: vec![Condition {
      type_: "Ready".into(),
      status: ready.into(),
      reason: reason.into(),
      message,
      observed_generation: generation,
      last_transition_time,
    }],
  }
}

#[cfg(test)]
mod test {
  use super::*;

  #[test]
  fn crds_generate_and_serialize() {
    let crds = crd::all();
    assert_eq!(crds.len(), 6);
    for crd in crds {
      assert_eq!(crd.spec.group, "positron.profidev.io");
      serde_saphyr::to_string(&crd).unwrap();
    }
  }

  #[test]
  fn status_keeps_ids_and_transition_time() {
    let id = Uuid::new_v4();
    let ready = next_status(
      &Status::default(),
      Some(1),
      Some((id, None)),
      "Reconciled",
      String::new(),
    );
    let again = next_status(&ready, Some(1), Some((id, None)), "Reconciled", "".into());
    // an unchanged status is not written again
    assert_eq!(ready, again);

    let failed = next_status(&ready, Some(2), None, "Conflict", "taken".into());
    assert_eq!(failed.id, Some(id));
    assert_eq!(failed.conditions[0].status, "False");
  }
}
