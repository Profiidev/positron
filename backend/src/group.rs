//! The group endpoints of centaurus with own handlers to edit and delete, because these must
//! respect Kubernetes resources.
use std::collections::BTreeSet;

use aide::axum::{
  ApiRouter,
  routing::{delete_with, put_with},
};
use axum::Json;
use centaurus::{
  backend::{
    auth::{jwt_auth::JwtAuth, permission::GroupEdit},
    endpoints::group,
  },
  bail,
  db::{init::Connection, tables::ConnectionExt},
  error::Result,
};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
  k8s::ManagedResources,
  utils::{UpdateMessage, Updater},
};

pub fn router() -> ApiRouter {
  ApiRouter::new()
    .api_route("/", group::list_groups_route())
    .api_route("/", group::create_group_route::<UpdateMessage>())
    .api_route("/", delete_with(delete_group, |op| op.id("deleteGroup")))
    .api_route("/", put_with(edit_group, |op| op.id("editGroup")))
    .api_route("/{uuid}", group::group_info_route())
    .api_route("/users", group::list_users_simple_route())
}

#[derive(Deserialize, JsonSchema)]
struct DeleteGroupRequest {
  uuid: Uuid,
}

async fn delete_group(
  _auth: JwtAuth<GroupEdit>,
  db: Connection,
  updater: Updater,
  managed: ManagedResources,
  Json(data): Json<DeleteGroupRequest>,
) -> Result<()> {
  managed.check_unmanaged(data.uuid)?;

  if let Some(admin_group) = db.setup().get_admin_group_id().await?
    && admin_group == data.uuid
  {
    bail!(BAD_REQUEST, "Cannot delete the admin group");
  }

  let users = db.group().get_group_users_ids(data.uuid).await?;
  db.group().delete_group(data.uuid).await?;

  updater
    .broadcast(UpdateMessage::Group { uuid: data.uuid })
    .await;
  for user_id in users {
    updater
      .send_to(user_id, UpdateMessage::UserPermissions)
      .await;
  }

  Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct EditGroupRequest {
  uuid: Uuid,
  name: String,
  permissions: Vec<String>,
  users: Vec<Uuid>,
}

async fn edit_group(
  auth: JwtAuth<GroupEdit>,
  db: Connection,
  updater: Updater,
  managed: ManagedResources,
  Json(data): Json<EditGroupRequest>,
) -> Result<()> {
  if data.name.trim().is_empty() {
    bail!(BAD_REQUEST, "Group name cannot be empty");
  }

  if let Some(existing_group) = db.group().find_group_by_name(&data.name).await?
    && existing_group != data.uuid
  {
    bail!(CONFLICT, "A group with this name already exists");
  }

  let Some(group) = db.group().group_info(data.uuid).await? else {
    bail!(NOT_FOUND, "Group not found");
  };

  let user_permissions = db.group().get_user_permissions(auth.user_id).await?;
  if group
    .permissions
    .iter()
    .any(|perm| !user_permissions.contains(perm))
  {
    bail!(
      FORBIDDEN,
      "Cannot edit a group with permissions you do not have"
    );
  }
  if data
    .permissions
    .iter()
    .any(|perm| !user_permissions.contains(perm))
  {
    bail!(
      FORBIDDEN,
      "Cannot assign permissions you do not have to a group"
    );
  }

  if let Some(admin_group) = db.setup().get_admin_group_id().await?
    && admin_group == data.uuid
  {
    if group
      .permissions
      .iter()
      .any(|p| !data.permissions.contains(p))
    {
      bail!(BAD_REQUEST, "Cannot change permissions of the admin group");
    } else if data.users.is_empty() {
      bail!(NOT_ACCEPTABLE, "Admin group must have at least one user");
    }
  }

  let old_users = db.group().get_group_users_ids(data.uuid).await?;

  let permissions = |permissions: &[String]| permissions.iter().cloned().collect::<BTreeSet<_>>();
  managed.check_fields(
    data.uuid,
    &[
      ("name", group.name != data.name),
      (
        "permissions",
        permissions(&group.permissions) != permissions(&data.permissions),
      ),
    ],
  )?;
  managed.check_links(data.uuid, &old_users, &data.users)?;

  db.group()
    .edit_group(
      data.uuid,
      data.name,
      data.permissions.clone(),
      data.users.clone(),
    )
    .await?;

  updater
    .broadcast(UpdateMessage::Group { uuid: data.uuid })
    .await;

  let permissions_changed = group.permissions.len() != data.permissions.len()
    || group
      .permissions
      .iter()
      .any(|perm| !data.permissions.contains(perm));

  let mut users_to_notify = old_users.clone();
  users_to_notify.extend(data.users.clone());
  users_to_notify.sort_unstable();
  users_to_notify.dedup();

  // Only notify users that where added or removed
  if !permissions_changed {
    users_to_notify.retain(|user_id| {
      let in_old = old_users.contains(user_id);
      let in_new = data.users.contains(user_id);
      in_old != in_new
    });
  }

  for user_id in users_to_notify {
    updater
      .send_to(user_id, UpdateMessage::UserPermissions)
      .await;
  }

  Ok(())
}

#[cfg(test)]
mod test {
  use axum::{
    Extension, Router,
    body::Body,
    http::{Request, StatusCode, header},
    routing::put,
  };
  use serde_json::{Value, json};
  use tower::ServiceExt;

  use super::*;
  use crate::{
    db::test::{
      auth_cookie, auth_state, grant_permissions, insert_group, insert_user, test_db, updater,
    },
    k8s::{
      ManagedKind,
      test_util::{add_link, managed},
    },
  };

  struct Ctx {
    db: Connection,
    app: Router,
    cookie: String,
    user: Uuid,
    admins: Uuid,
    group: Uuid,
    managed: ManagedResources,
  }

  impl Ctx {
    /// `group` has the caller as member and its name is managed.
    async fn new() -> Self {
      let db = test_db().await;
      let jwt = auth_state(&db).await;
      let user = insert_user(&db, "a", "a@example.com").await;
      grant_permissions(&db, user, &["group:edit", "group:view"]).await;
      let cookie = auth_cookie(&db, &jwt, user).await;
      let admins = insert_group(&db, "Admin").await;
      db.setup().set_admin_group_created(admins).await.unwrap();
      let group = insert_group(&db, "g").await;
      db.group()
        .add_users_to_group(group, vec![user])
        .await
        .unwrap();
      let managed = managed(ManagedKind::Group, group, &["name"]);
      let app = Router::new()
        .route("/", put(edit_group).delete(delete_group))
        .layer(Extension(managed.clone()))
        .layer(Extension(updater().await))
        .layer(Extension(jwt))
        .layer(Extension(db.clone()));
      Self {
        db,
        app,
        cookie,
        user,
        admins,
        group,
        managed,
      }
    }

    async fn send(&self, method: &str, body: Value) -> StatusCode {
      let request = Request::builder()
        .method(method)
        .uri("/")
        .header(header::COOKIE, &self.cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
      self.app.clone().oneshot(request).await.unwrap().status()
    }

    async fn edit(&self, id: Uuid, name: &str, permissions: &[&str], users: &[Uuid]) -> StatusCode {
      let body = json!({ "uuid": id, "name": name, "permissions": permissions, "users": users });
      self.send("PUT", body).await
    }
  }

  #[tokio::test]
  async fn managed_fields_are_locked_and_others_editable() {
    let c = Ctx::new().await;
    assert_eq!(
      c.edit(c.group, "new", &[], &[c.user]).await,
      StatusCode::LOCKED
    );
    assert_eq!(
      c.edit(c.group, "g", &["group:view"], &[]).await,
      StatusCode::OK
    );
    let info = c.db.group().group_info(c.group).await.unwrap().unwrap();
    assert_eq!(info.permissions, ["group:view"]);
    assert!(info.users.is_empty());

    assert_eq!(
      c.send("DELETE", json!({ "uuid": c.group })).await,
      StatusCode::LOCKED
    );
    c.managed.remove("object");
    assert_eq!(
      c.send("DELETE", json!({ "uuid": c.group })).await,
      StatusCode::OK
    );
    assert!(c.db.group().group_info(c.group).await.unwrap().is_none());
  }

  #[tokio::test]
  async fn managed_members_can_not_be_removed() {
    let c = Ctx::new().await;
    let other = insert_user(&c.db, "b", "b@example.com").await;
    add_link(&c.managed, ManagedKind::GroupMembership, c.group, c.user);
    assert_eq!(
      c.edit(c.group, "g", &[], &[other]).await,
      StatusCode::LOCKED
    );
    assert_eq!(
      c.edit(c.group, "g", &[], &[c.user, other]).await,
      StatusCode::OK
    );
  }

  #[tokio::test]
  async fn invalid_edits_are_rejected() {
    let c = Ctx::new().await;
    let id = c.group;
    assert_eq!(c.edit(id, " ", &[], &[]).await, StatusCode::BAD_REQUEST);
    assert_eq!(c.edit(id, "Admin", &[], &[]).await, StatusCode::CONFLICT);
    assert_eq!(
      c.edit(id, "g", &["user:edit"], &[]).await,
      StatusCode::FORBIDDEN
    );
    assert_eq!(
      c.edit(Uuid::new_v4(), "x", &[], &[]).await,
      StatusCode::NOT_FOUND
    );
    assert_eq!(
      c.edit(c.admins, "Admin", &[], &[]).await,
      StatusCode::NOT_ACCEPTABLE
    );
    assert_eq!(
      c.send("DELETE", json!({ "uuid": c.admins })).await,
      StatusCode::BAD_REQUEST
    );
  }
}
