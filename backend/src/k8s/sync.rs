//! Database side of the controller, free of any Kubernetes API access.
use std::collections::BTreeSet;

use argon2::password_hash::generate_salt;
use base64::{Engine, prelude::BASE64_STANDARD_NO_PAD};
use centaurus::{
  backend::auth::pw_state::hash_secret,
  db::{init::Connection, tables::ConnectionExt},
  error::{ErrorReport, Result},
};
use entity::{
  group, group_user, o_auth_client, o_auth_client_group, o_auth_client_user, o_auth_policy,
  o_auth_scope,
};
use sea_orm::{IntoActiveModel, prelude::*};
use tracing::warn;
use url::Url;
use uuid::Uuid;

use super::crd::{
  GroupMembershipSpec, GroupSpec, OAuthClientAccessSpec, OAuthClientSpec, OAuthPolicySpec,
  OAuthScopeSpec,
};
use crate::{
  db::{DBTrait, oauth::oauth_policy::OAuthPolicyContent},
  oauth_management::DEFAULT_SCOPES,
  utils::{UpdateMessage, Updater, generate_secret, permissions},
};

#[derive(Debug)]
pub enum SyncError {
  /// A referenced object does not exist (yet)
  Pending(String),
  Conflict(String),
  Invalid(String),
  Internal(ErrorReport),
}

pub type SyncResult<T> = std::result::Result<T, SyncError>;

impl<E: Into<ErrorReport>> From<E> for SyncError {
  fn from(value: E) -> Self {
    Self::Internal(value.into())
  }
}

/// Decides which database row belongs to a resource.
pub struct Identity {
  /// Id of the row: the one from the status or the uid of the resource
  pub id: Uuid,
  /// The resource may take over an existing row with the same name
  pub adopt: bool,
  /// Ids that belong to other resources
  pub claimed: Vec<Uuid>,
}

impl Identity {
  /// `exists` tells if there already is a row for `self.id`.
  fn resolve(&self, name: &str, by_name: Option<Uuid>, exists: bool) -> SyncResult<Uuid> {
    if name.trim().is_empty() {
      return Err(SyncError::Invalid("name must not be empty".into()));
    }

    match by_name {
      None => Ok(self.id),
      Some(id) if id == self.id => Ok(id),
      Some(id) if self.adopt && !exists && !self.claimed.contains(&id) => Ok(id),
      Some(_) if self.adopt => Err(SyncError::Conflict(format!(
        "{name} is already managed by another resource"
      ))),
      Some(_) => Err(SyncError::Conflict(format!(
        "{name} already exists, set adopt to take it over"
      ))),
    }
  }
}

pub async fn group(
  db: &Connection,
  updater: &Updater,
  identity: &Identity,
  spec: &GroupSpec,
) -> SyncResult<Uuid> {
  if let Some(unknown) = spec
    .permissions
    .iter()
    .flatten()
    .find(|p| !permissions().contains(&p.as_str()))
  {
    return Err(SyncError::Invalid(format!("unknown permission {unknown}")));
  }

  let table = db.group();
  let exists = table.group_info(identity.id).await?.is_some();
  let by_name = table.find_group_by_name(&spec.name).await?;
  let id = identity.resolve(&spec.name, by_name, exists)?;
  if db.setup().get_admin_group_id().await? == Some(id) {
    return Err(SyncError::Conflict(
      "the admin group can not be managed".into(),
    ));
  }

  let wanted = spec
    .permissions
    .as_ref()
    .map(|p| p.iter().cloned().collect::<BTreeSet<_>>());

  let Some(current) = table.group_info(id).await? else {
    let model = group::Model {
      id,
      name: spec.name.clone(),
    };
    model.into_active_model().insert(&db.0).await?;
    if let Some(wanted) = wanted.filter(|w| !w.is_empty()) {
      table
        .add_permissions_to_group(id, wanted.into_iter().collect())
        .await?;
    }
    updater.broadcast(UpdateMessage::Group { uuid: id }).await;
    return Ok(id);
  };

  let existing: BTreeSet<_> = current.permissions.into_iter().collect();
  let wanted = wanted.unwrap_or_else(|| existing.clone());
  let permissions_changed = wanted != existing;

  if permissions_changed || current.name != spec.name {
    let users: Vec<Uuid> = current.users.iter().map(|u| u.id).collect();
    table
      .edit_group(
        id,
        spec.name.clone(),
        wanted.into_iter().collect(),
        users.clone(),
      )
      .await?;
    updater.broadcast(UpdateMessage::Group { uuid: id }).await;
    if permissions_changed {
      notify_users(updater, users).await;
    }
  }

  Ok(id)
}

pub async fn delete_group(db: &Connection, updater: &Updater, id: Uuid) -> Result<()> {
  if db.setup().get_admin_group_id().await? == Some(id) {
    warn!("Not deleting the admin group");
    return Ok(());
  }
  if db.group().group_info(id).await?.is_none() {
    return Ok(());
  }

  let users = db.group().get_group_users_ids(id).await?;
  db.group().delete_group(id).await?;
  updater.broadcast(UpdateMessage::Group { uuid: id }).await;
  notify_users(updater, users).await;
  Ok(())
}

pub async fn policy(
  db: &Connection,
  updater: &Updater,
  identity: &Identity,
  spec: &OAuthPolicySpec,
) -> SyncResult<Uuid> {
  let table = db.oauth_policy();
  let exists = table.get_policy(identity.id).await?.is_some();
  let by_name = table.by_name(&spec.name).await?;
  let id = identity.resolve(&spec.name, by_name, exists)?;

  let mut wanted = None;
  if let Some(mappings) = &spec.mappings {
    let mut content = Vec::new();
    for (index, mapping) in mappings.iter().enumerate() {
      content.push(OAuthPolicyContent {
        group_id: find_group(db, &mapping.group).await?,
        group_name: mapping.group.clone(),
        content: mapping.value.clone(),
        index: index as i32,
      });
    }
    wanted = Some(content);
  }

  let current = table.policy_info(id).await?;
  if current.is_none() {
    let model = o_auth_policy::Model {
      id,
      name: spec.name.clone(),
      claim: spec.claim.clone(),
      default: spec.default.clone(),
    };
    model.into_active_model().insert(&db.0).await?;
  }

  let key = |content: &[OAuthPolicyContent]| {
    content
      .iter()
      .map(|c| (c.group_id, c.content.clone()))
      .collect::<Vec<_>>()
  };
  let changed = current.as_ref().is_none_or(|current| {
    current.name != spec.name
      || current.claim != spec.claim
      || current.default != spec.default
      || wanted
        .as_ref()
        .is_some_and(|wanted| key(wanted) != key(&current.content))
  });

  if changed {
    let content = wanted
      .or(current.map(|current| current.content))
      .unwrap_or_default();
    table
      .update_policy(
        id,
        spec.name.clone(),
        spec.claim.clone(),
        spec.default.clone(),
        content,
      )
      .await?;
    updater
      .broadcast(UpdateMessage::OAuthPolicy { uuid: id })
      .await;
  }

  Ok(id)
}

pub async fn delete_policy(db: &Connection, updater: &Updater, id: Uuid) -> Result<()> {
  if db.oauth_policy().get_policy(id).await?.is_some() {
    db.oauth_policy().delete_policy(id).await?;
    updater
      .broadcast(UpdateMessage::OAuthPolicy { uuid: id })
      .await;
  }
  Ok(())
}

pub async fn scope(
  db: &Connection,
  updater: &Updater,
  identity: &Identity,
  spec: &OAuthScopeSpec,
) -> SyncResult<Uuid> {
  if spec.scope.trim().is_empty() {
    return Err(SyncError::Invalid("scope must not be empty".into()));
  }

  let table = db.oauth_scope();
  let exists = table.scope_info(identity.id).await?.is_some();
  let by_name = table.by_name(&spec.name).await?;
  let id = identity.resolve(&spec.name, by_name, exists)?;
  if table.scope_exists_by_scope(spec.scope.clone(), id).await? {
    return Err(SyncError::Conflict(format!(
      "scope {} already exists with another name",
      spec.scope
    )));
  }

  let mut wanted = None;
  if let Some(names) = &spec.policies {
    let mut policies = BTreeSet::new();
    for name in names {
      let Some(policy) = db.oauth_policy().by_name(name).await? else {
        return Err(SyncError::Pending(format!("policy {name} does not exist")));
      };
      policies.insert(policy);
    }
    wanted = Some(policies);
  }

  let current = table.scope_info(id).await?;
  if let Some(current) = &current {
    if DEFAULT_SCOPES.contains(&current.scope.as_str()) && current.scope != spec.scope {
      return Err(SyncError::Invalid(
        "the scope of a default scope can not be changed".into(),
      ));
    }
  } else {
    let model = o_auth_scope::Model {
      id,
      name: spec.name.clone(),
      scope: spec.scope.clone(),
    };
    model.into_active_model().insert(&db.0).await?;
  }

  let existing: BTreeSet<Uuid> = current
    .iter()
    .flat_map(|current| current.policies.iter().map(|p| p.uuid))
    .collect();
  let wanted = wanted.unwrap_or_else(|| existing.clone());
  let changed = current
    .is_none_or(|current| current.name != spec.name || current.scope != spec.scope)
    || wanted != existing;

  if changed {
    table
      .edit_scope(
        id,
        spec.name.clone(),
        spec.scope.clone(),
        wanted.into_iter().collect(),
      )
      .await?;
    updater
      .broadcast(UpdateMessage::OAuthScope { uuid: id })
      .await;
  }

  Ok(id)
}

pub async fn delete_scope(db: &Connection, updater: &Updater, id: Uuid) -> Result<()> {
  let Some(scope) = db.oauth_scope().scope_info(id).await? else {
    return Ok(());
  };
  if DEFAULT_SCOPES.contains(&scope.scope.as_str()) {
    warn!("Not deleting the default scope {}", scope.scope);
    return Ok(());
  }

  db.oauth_scope().delete_scope(id).await?;
  updater
    .broadcast(UpdateMessage::OAuthScope { uuid: id })
    .await;
  Ok(())
}

/// Validated spec of a client with all references resolved.
pub struct ClientPlan {
  pub id: Uuid,
  redirect_uri: String,
  additional_redirect_uris: Option<BTreeSet<String>>,
  scopes: Option<BTreeSet<Uuid>>,
}

/// First step of syncing a client. Changes nothing, so a rejected client gets no Secret.
pub async fn plan_client(
  db: &Connection,
  identity: &Identity,
  spec: &OAuthClientSpec,
) -> SyncResult<ClientPlan> {
  let table = db.oauth_client();
  let exists = table.client_info(identity.id).await?.is_some();
  let by_name = table.by_name(&spec.name).await?;
  let id = identity.resolve(&spec.name, by_name, exists)?;

  let redirect_uri = parse_uri(&spec.redirect_uri)?;
  let additional_redirect_uris = spec
    .additional_redirect_uris
    .as_ref()
    .map(|uris| uris.iter().map(|uri| parse_uri(uri)).collect())
    .transpose()?;

  let mut scopes = None;
  if let Some(names) = &spec.scopes {
    let mut ids = BTreeSet::new();
    for name in names {
      let Some(scope) = db.oauth_scope().get_scope_by_scope(name.clone()).await? else {
        return Err(SyncError::Pending(format!("scope {name} does not exist")));
      };
      ids.insert(scope.id);
    }
    scopes = Some(ids);
  }

  if let Some(current) = table.client_info(id).await?
    && current.confidential != spec.confidential
  {
    return Err(SyncError::Invalid(format!(
      "confidential can not be changed, the existing client has {}",
      current.confidential
    )));
  }

  Ok(ClientPlan {
    id,
    redirect_uri,
    additional_redirect_uris,
    scopes,
  })
}

/// Second step of syncing a client. `secret` is `None` for public clients.
pub async fn client(
  db: &Connection,
  updater: &Updater,
  pepper: &[u8],
  spec: &OAuthClientSpec,
  plan: ClientPlan,
  secret: Option<String>,
) -> SyncResult<Uuid> {
  let id = plan.id;
  let table = db.oauth_client();

  let created = table.client_info(id).await?.is_none();
  if created {
    let salt = BASE64_STANDARD_NO_PAD.encode(generate_salt());
    let secret = secret.clone().unwrap_or_else(generate_secret);
    table
      .create_client(o_auth_client::Model {
        id,
        name: spec.name.clone(),
        redirect_uri: plan.redirect_uri.clone(),
        client_secret: hash(pepper, &salt, secret).await?,
        salt,
        confidential: spec.confidential,
        require_pkce: spec.require_pkce.unwrap_or_default(),
      })
      .await?;
  } else if let Some(secret) = secret {
    let model = table.get_client(id).await?;
    let hash = hash(pepper, &model.salt, secret).await?;
    if hash != model.client_secret {
      table.set_secret_hash(id, hash).await?;
    }
  }

  let Some(current) = table.client_info(id).await? else {
    return Err(SyncError::Pending("client was deleted".into()));
  };
  let existing_uris: BTreeSet<String> = current
    .additional_redirect_uris
    .iter()
    .map(|uri| uri.to_string())
    .collect();
  let existing_scopes: BTreeSet<Uuid> = current.default_scope.iter().map(|s| s.uuid).collect();
  let uris = plan
    .additional_redirect_uris
    .unwrap_or_else(|| existing_uris.clone());
  let scopes = plan.scopes.unwrap_or_else(|| existing_scopes.clone());
  let require_pkce = spec.require_pkce.unwrap_or(current.require_pkce);

  let changed = current.name != spec.name
    || current.redirect_uri.as_str() != plan.redirect_uri
    || current.require_pkce != require_pkce
    || uris != existing_uris
    || scopes != existing_scopes;

  if changed {
    table
      .edit_client(
        id,
        spec.name.clone(),
        require_pkce,
        plan.redirect_uri,
        uris.into_iter().collect(),
        scopes.into_iter().collect(),
        current.user_access.iter().map(|u| u.id).collect(),
        current.group_access.iter().map(|g| g.uuid).collect(),
      )
      .await?;
  }
  if changed || created {
    updater
      .broadcast(UpdateMessage::OAuthClient { uuid: id })
      .await;
  }

  Ok(id)
}

pub async fn delete_client(db: &Connection, updater: &Updater, id: Uuid) -> Result<()> {
  if db.oauth_client().client_info(id).await?.is_some() {
    db.oauth_client().remove_client(id).await?;
    updater
      .broadcast(UpdateMessage::OAuthClient { uuid: id })
      .await;
  }
  Ok(())
}

/// Adds the member and returns the group and user id. `previous` are the ids of the last sync.
pub async fn membership(
  db: &Connection,
  updater: &Updater,
  spec: &GroupMembershipSpec,
  previous: Option<(Uuid, Uuid)>,
) -> SyncResult<(Uuid, Uuid)> {
  let link = (
    find_group(db, &spec.group).await?,
    find_user(db, &spec.user).await?,
  );
  if let Some(previous) = previous.filter(|previous| *previous != link) {
    delete_membership(db, updater, previous).await?;
  }

  let (group, user) = link;
  if !db.group().is_in_group(group, user).await? {
    db.group().add_users_to_group(group, vec![user]).await?;
    updater
      .broadcast(UpdateMessage::Group { uuid: group })
      .await;
    notify_users(updater, vec![user]).await;
  }
  Ok(link)
}

pub async fn delete_membership(
  db: &Connection,
  updater: &Updater,
  (group, user): (Uuid, Uuid),
) -> Result<()> {
  if db.setup().get_admin_group_id().await? == Some(group)
    && db.group().is_last_admin(group, user).await?
  {
    warn!("Not removing the last member of the admin group");
    return Ok(());
  }

  group_user::Entity::delete_many()
    .filter(group_user::Column::GroupId.eq(group))
    .filter(group_user::Column::UserId.eq(user))
    .exec(&db.0)
    .await?;
  updater
    .broadcast(UpdateMessage::Group { uuid: group })
    .await;
  notify_users(updater, vec![user]).await;
  Ok(())
}

/// Grants access and returns the client id and the id of the group or user.
pub async fn access(
  db: &Connection,
  updater: &Updater,
  spec: &OAuthClientAccessSpec,
  previous: Option<(Uuid, Uuid)>,
) -> SyncResult<(Uuid, Uuid)> {
  let table = db.oauth_client();
  let Some(client) = table.by_name(&spec.client).await? else {
    return Err(SyncError::Pending(format!(
      "client {} does not exist",
      spec.client
    )));
  };
  let (member, exists) = match (&spec.group, &spec.user) {
    (Some(group), None) => {
      let id = find_group(db, group).await?;
      let groups = table.client_groups(client).await?;
      (id, groups.iter().any(|g| g.uuid == id))
    }
    (None, Some(user)) => {
      let id = find_user(db, user).await?;
      let users = table.client_users(client).await?;
      (id, users.iter().any(|u| u.id == id))
    }
    _ => {
      return Err(SyncError::Invalid(
        "exactly one of group and user must be set".into(),
      ));
    }
  };

  let link = (client, member);
  if let Some(previous) = previous.filter(|previous| *previous != link) {
    delete_access(db, updater, previous).await?;
  }

  if !exists {
    if spec.group.is_some() {
      table.add_groups_to_client(client, vec![member]).await?;
    } else {
      table.add_users_to_client(client, vec![member]).await?;
    }
    updater
      .broadcast(UpdateMessage::OAuthClient { uuid: client })
      .await;
  }
  Ok(link)
}

pub async fn delete_access(
  db: &Connection,
  updater: &Updater,
  (client, member): (Uuid, Uuid),
) -> Result<()> {
  // ids are unique across both tables, so only the matching link is deleted
  o_auth_client_group::Entity::delete_many()
    .filter(o_auth_client_group::Column::Client.eq(client))
    .filter(o_auth_client_group::Column::GroupId.eq(member))
    .exec(&db.0)
    .await?;
  o_auth_client_user::Entity::delete_many()
    .filter(o_auth_client_user::Column::Client.eq(client))
    .filter(o_auth_client_user::Column::UserId.eq(member))
    .exec(&db.0)
    .await?;
  updater
    .broadcast(UpdateMessage::OAuthClient { uuid: client })
    .await;
  Ok(())
}

async fn find_group(db: &Connection, name: &str) -> SyncResult<Uuid> {
  db.group()
    .find_group_by_name(name)
    .await?
    .ok_or_else(|| SyncError::Pending(format!("group {name} does not exist")))
}

async fn find_user(db: &Connection, email: &str) -> SyncResult<Uuid> {
  db.user()
    .try_get_user_by_email(&email.to_lowercase())
    .await?
    .map(|user| user.id)
    .ok_or_else(|| SyncError::Pending(format!("user {email} does not exist")))
}

fn parse_uri(uri: &str) -> SyncResult<String> {
  match Url::parse(uri) {
    Ok(url) => Ok(url.to_string()),
    Err(e) => Err(SyncError::Invalid(format!("invalid uri {uri}: {e}"))),
  }
}

/// Argon2 is slow on purpose, so it must not run on the async threads.
async fn hash(pepper: &[u8], salt: &str, secret: String) -> Result<String> {
  let (pepper, salt) = (pepper.to_vec(), salt.to_string());
  tokio::task::spawn_blocking(move || hash_secret(&pepper, &salt, secret.as_bytes()))
    .await
    .map_err(std::io::Error::other)?
}

async fn notify_users(updater: &Updater, users: Vec<Uuid>) {
  for user in users {
    updater.send_to(user, UpdateMessage::UserPermissions).await;
  }
}

#[cfg(test)]
mod test {
  use super::*;
  use crate::{
    db::test::{insert_group, insert_user, test_db, updater},
    k8s::crd::PolicyMapping,
  };

  const PEPPER: &[u8] = b"pepper";

  fn identity(adopt: bool) -> Identity {
    Identity {
      id: Uuid::new_v4(),
      adopt,
      claimed: vec![],
    }
  }

  fn group_spec(name: &str, permissions: Option<&[&str]>) -> GroupSpec {
    GroupSpec {
      name: name.into(),
      permissions: permissions.map(|p| p.iter().map(|p| (*p).into()).collect()),
      adopt: false,
      deletion_policy: Default::default(),
    }
  }

  fn policy_spec(name: &str, mappings: Option<&[(&str, &str)]>) -> OAuthPolicySpec {
    OAuthPolicySpec {
      name: name.into(),
      claim: "role".into(),
      default: "Viewer".into(),
      mappings: mappings.map(|m| {
        m.iter()
          .map(|(group, value)| PolicyMapping {
            group: (*group).into(),
            value: (*value).into(),
          })
          .collect()
      }),
      adopt: false,
      deletion_policy: Default::default(),
    }
  }

  fn scope_spec(name: &str, scope: &str, policies: Option<&[&str]>) -> OAuthScopeSpec {
    OAuthScopeSpec {
      name: name.into(),
      scope: scope.into(),
      policies: policies.map(|p| p.iter().map(|p| (*p).into()).collect()),
      adopt: false,
      deletion_policy: Default::default(),
    }
  }

  fn client_spec(name: &str) -> OAuthClientSpec {
    OAuthClientSpec {
      name: name.into(),
      redirect_uri: "https://app.example.com/cb".into(),
      additional_redirect_uris: None,
      scopes: None,
      require_pkce: None,
      confidential: true,
      secret: Default::default(),
      adopt: false,
      deletion_policy: Default::default(),
    }
  }

  async fn sync_client(
    db: &Connection,
    identity: &Identity,
    spec: &OAuthClientSpec,
    secret: &str,
  ) -> SyncResult<Uuid> {
    let plan = plan_client(db, identity, spec).await?;
    let secret = spec.confidential.then(|| secret.to_string());
    client(db, &updater().await, PEPPER, spec, plan, secret).await
  }

  #[tokio::test]
  async fn group_is_created_with_own_id_and_drift_is_reverted() {
    let (db, updater) = (test_db().await, updater().await);
    let identity = identity(false);
    let user = insert_user(&db, "a", "a@example.com").await;
    let spec = group_spec("g", Some(&["group:view", "group:view"]));

    let id = group(&db, &updater, &identity, &spec).await.unwrap();
    assert_eq!(id, identity.id);
    db.group()
      .edit_group(id, "renamed".into(), vec![], vec![user])
      .await
      .unwrap();

    group(&db, &updater, &identity, &spec).await.unwrap();
    let info = db.group().group_info(id).await.unwrap().unwrap();
    assert_eq!(info.name, "g");
    assert_eq!(info.permissions, ["group:view"]);
    // members are never touched
    assert_eq!(info.users.len(), 1);

    // deleted in the UI: recreated with the same id
    db.group().delete_group(id).await.unwrap();
    assert_eq!(group(&db, &updater, &identity, &spec).await.unwrap(), id);
  }

  #[tokio::test]
  async fn omitted_permissions_are_unmanaged_and_empty_ones_are_cleared() {
    let (db, updater) = (test_db().await, updater().await);
    let identity = identity(false);
    let permissions = async || {
      let id = identity.id;
      db.group().get_group_permissions(id).await.unwrap()
    };

    let spec = group_spec("g", Some(&["group:view"]));
    group(&db, &updater, &identity, &spec).await.unwrap();
    group(&db, &updater, &identity, &group_spec("g2", None))
      .await
      .unwrap();
    assert_eq!(permissions().await, ["group:view"]);
    group(&db, &updater, &identity, &group_spec("g2", Some(&[])))
      .await
      .unwrap();
    assert!(permissions().await.is_empty());
  }

  #[tokio::test]
  async fn existing_objects_need_adopt_and_must_not_be_claimed() {
    let (db, updater) = (test_db().await, updater().await);
    let existing = insert_group(&db, "g").await;
    let spec = group_spec("g", None);

    let result = group(&db, &updater, &identity(false), &spec).await;
    assert!(matches!(result, Err(SyncError::Conflict(_))));

    let claimed = Identity {
      claimed: vec![existing],
      ..identity(true)
    };
    let result = group(&db, &updater, &claimed, &spec).await;
    assert!(matches!(result, Err(SyncError::Conflict(_))));

    let id = group(&db, &updater, &identity(true), &spec).await.unwrap();
    assert_eq!(id, existing);

    // an already synced resource can not take over another row by a rename
    let own = identity(true);
    group(&db, &updater, &own, &group_spec("other", None))
      .await
      .unwrap();
    let result = group(&db, &updater, &own, &spec).await;
    assert!(matches!(result, Err(SyncError::Conflict(_))));
  }

  #[tokio::test]
  async fn invalid_specs_are_rejected() {
    let (db, updater) = (test_db().await, updater().await);
    for spec in [group_spec(" ", None), group_spec("g", Some(&["nope"]))] {
      let result = group(&db, &updater, &identity(false), &spec).await;
      assert!(matches!(result, Err(SyncError::Invalid(_))));
    }

    let mut spec = client_spec("c");
    spec.redirect_uri = "not a url".into();
    let result = sync_client(&db, &identity(false), &spec, "s").await;
    assert!(matches!(result, Err(SyncError::Invalid(_))));
    assert!(db.oauth_client().list_client().await.unwrap().is_empty());
  }

  #[tokio::test]
  async fn admin_group_is_protected() {
    let (db, updater) = (test_db().await, updater().await);
    let admins = insert_group(&db, "Admin").await;
    db.setup().set_admin_group_created(admins).await.unwrap();
    insert_user(&db, "a", "a@example.com").await;
    insert_user(&db, "b", "b@example.com").await;

    let result = group(&db, &updater, &identity(true), &group_spec("Admin", None)).await;
    assert!(matches!(result, Err(SyncError::Conflict(_))));
    delete_group(&db, &updater, admins).await.unwrap();
    assert!(db.group().group_info(admins).await.unwrap().is_some());

    let spec = |user: &str| GroupMembershipSpec {
      group: "Admin".into(),
      user: user.into(),
      deletion_policy: Default::default(),
    };
    let a = membership(&db, &updater, &spec("A@example.com"), None)
      .await
      .unwrap();
    let b = membership(&db, &updater, &spec("b@example.com"), None)
      .await
      .unwrap();
    delete_membership(&db, &updater, a).await.unwrap();
    delete_membership(&db, &updater, b).await.unwrap();
    let left = db.group().get_group_users_ids(admins).await.unwrap();
    assert_eq!(left, [b.1]);
  }

  #[tokio::test]
  async fn policy_waits_for_groups_and_keeps_order() {
    let (db, updater) = (test_db().await, updater().await);
    let identity = identity(false);
    let spec = policy_spec("p", Some(&[("z", "Admin"), ("a", "Editor")]));

    let result = policy(&db, &updater, &identity, &spec).await;
    assert!(matches!(result, Err(SyncError::Pending(_))));
    assert!(db.oauth_policy().list().await.unwrap().is_empty());

    insert_group(&db, "z").await;
    insert_group(&db, "a").await;
    let id = policy(&db, &updater, &identity, &spec).await.unwrap();
    // unmanaged mappings survive other changes
    policy(&db, &updater, &identity, &policy_spec("p2", None))
      .await
      .unwrap();

    let info = db.oauth_policy().policy_info(id).await.unwrap().unwrap();
    assert_eq!(info.name, "p2");
    let values: Vec<_> = info.content.iter().map(|c| c.content.as_str()).collect();
    assert_eq!(values, ["Admin", "Editor"]);

    delete_policy(&db, &updater, id).await.unwrap();
    delete_policy(&db, &updater, id).await.unwrap();
    assert!(db.oauth_policy().list().await.unwrap().is_empty());
  }

  #[tokio::test]
  async fn scope_syncs_policies_and_protects_defaults() {
    let (db, updater) = (test_db().await, updater().await);
    crate::oauth_management::init(&db).await;

    let own = identity(false);
    let spec = scope_spec("s", "grafana", Some(&["p"]));
    let result = scope(&db, &updater, &own, &spec).await;
    assert!(matches!(result, Err(SyncError::Pending(_))));
    policy(&db, &updater, &identity(false), &policy_spec("p", None))
      .await
      .unwrap();
    let id = scope(&db, &updater, &own, &spec).await.unwrap();
    let info = db.oauth_scope().scope_info(id).await.unwrap().unwrap();
    assert_eq!(info.policies.len(), 1);

    // same scope string under another name
    let duplicate = scope_spec("s2", "grafana", None);
    let result = scope(&db, &updater, &identity(true), &duplicate).await;
    assert!(matches!(result, Err(SyncError::Conflict(_))));

    let changed = scope_spec("Openid", "openid2", None);
    let result = scope(&db, &updater, &identity(true), &changed).await;
    assert!(matches!(result, Err(SyncError::Invalid(_))));
    let adopted = scope_spec("Openid", "openid", Some(&["p"]));
    let openid = scope(&db, &updater, &identity(true), &adopted)
      .await
      .unwrap();
    delete_scope(&db, &updater, openid).await.unwrap();
    delete_scope(&db, &updater, id).await.unwrap();
    let left = db.oauth_scope().get_scope_names().await.unwrap();
    assert_eq!(left.len(), DEFAULT_SCOPES.len());
  }

  #[tokio::test]
  async fn client_preserves_unmanaged_fields_and_rotates_secret() {
    let db = test_db().await;
    let identity = identity(false);
    crate::oauth_management::init(&db).await;
    let user = insert_user(&db, "a", "a@example.com").await;
    let team = insert_group(&db, "team").await;
    let openid = db.oauth_scope().by_name("Openid").await.unwrap().unwrap();

    let id = sync_client(&db, &identity, &client_spec("c"), "one")
      .await
      .unwrap();
    let before = db.oauth_client().get_client(id).await.unwrap();
    let extra = "https://extra.example.com/".to_string();
    db.oauth_client()
      .edit_client(
        id,
        "drift".into(),
        true,
        "https://evil.example.com/".into(),
        vec![extra],
        vec![openid],
        vec![user],
        vec![team],
      )
      .await
      .unwrap();

    sync_client(&db, &identity, &client_spec("c"), "two")
      .await
      .unwrap();
    let info = db.oauth_client().client_info(id).await.unwrap().unwrap();
    assert_eq!(info.name, "c");
    assert_eq!(info.redirect_uri.as_str(), "https://app.example.com/cb");
    assert!(info.require_pkce);
    assert_eq!(info.additional_redirect_uris.len(), 1);
    assert_eq!(info.default_scope.len(), 1);
    assert_eq!(info.user_access.len(), 1);
    assert_eq!(info.group_access.len(), 1);

    let after = db.oauth_client().get_client(id).await.unwrap();
    assert_ne!(before.client_secret, after.client_secret);
    let expected = hash_secret(PEPPER, &after.salt, b"two").unwrap();
    assert_eq!(after.client_secret, expected);

    let mut public = client_spec("c");
    public.confidential = false;
    let result = sync_client(&db, &identity, &public, "two").await;
    assert!(matches!(result, Err(SyncError::Invalid(_))));
    let mut unknown = client_spec("c");
    unknown.scopes = Some(vec!["nope".into()]);
    let result = sync_client(&db, &identity, &unknown, "two").await;
    assert!(matches!(result, Err(SyncError::Pending(_))));
  }

  #[tokio::test]
  async fn access_only_touches_its_own_link() {
    let (db, updater) = (test_db().await, updater().await);
    insert_user(&db, "a", "a@example.com").await;
    let other = insert_group(&db, "other").await;
    let spec = |group: Option<&str>, user: Option<&str>| OAuthClientAccessSpec {
      client: "c".into(),
      group: group.map(Into::into),
      user: user.map(Into::into),
      deletion_policy: Default::default(),
    };

    let result = access(&db, &updater, &spec(Some("team"), None), None).await;
    assert!(matches!(result, Err(SyncError::Pending(_))));
    let id = sync_client(&db, &identity(false), &client_spec("c"), "s")
      .await
      .unwrap();
    db.oauth_client()
      .add_groups_to_client(id, vec![other])
      .await
      .unwrap();
    insert_group(&db, "team").await;

    let team = access(&db, &updater, &spec(Some("team"), None), None)
      .await
      .unwrap();
    // applying it again is a no-op
    access(&db, &updater, &spec(Some("team"), None), Some(team))
      .await
      .unwrap();
    let user = access(&db, &updater, &spec(None, Some("a@example.com")), None)
      .await
      .unwrap();
    let info = db.oauth_client().client_info(id).await.unwrap().unwrap();
    assert_eq!((info.group_access.len(), info.user_access.len()), (2, 1));

    delete_access(&db, &updater, team).await.unwrap();
    delete_access(&db, &updater, user).await.unwrap();
    let info = db.oauth_client().client_info(id).await.unwrap().unwrap();
    assert_eq!(info.group_access[0].uuid, other);
    assert_eq!((info.group_access.len(), info.user_access.len()), (1, 0));
    delete_client(&db, &updater, id).await.unwrap();
    delete_client(&db, &updater, id).await.unwrap();
  }
}
