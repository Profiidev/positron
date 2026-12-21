//! Knows which objects and fields belong to Kubernetes resources, so the API can protect them.
use std::sync::Arc;

use aide::{
  OperationIo,
  axum::{ApiRouter, routing::get_with},
};
use axum::{Extension, Json, extract::FromRequestParts};
use centaurus::{
  backend::auth::{
    jwt_auth::JwtAuth,
    permission::{GroupView, Permission, UserView},
  },
  bail,
  db::{init::Connection, tables::ConnectionExt},
  error::Result,
};
use dashmap::DashMap;
use schemars::JsonSchema;
use serde::Serialize;
use uuid::Uuid;

use crate::utils::{OAuthClientView, OAuthPolicyView, OAuthScopeView, UpdateMessage};

#[derive(Serialize, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedKind {
  Group,
  GroupMembership,
  OAuthPolicy,
  OAuthScope,
  OAuthClient,
  OAuthClientAccess,
}

impl ManagedKind {
  /// Any of these permissions is enough to see the resource.
  fn view_permissions(self) -> Vec<&'static str> {
    match self {
      Self::Group => vec![GroupView::name()],
      Self::GroupMembership => vec![GroupView::name(), UserView::name()],
      Self::OAuthPolicy => vec![OAuthPolicyView::name()],
      Self::OAuthScope => vec![OAuthScopeView::name()],
      Self::OAuthClient | Self::OAuthClientAccess => vec![OAuthClientView::name()],
    }
  }
}

#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq, Eq)]
pub struct ManagedResource {
  pub kind: ManagedKind,
  /// Id of the object. For links the id of the group or OAuth client.
  pub id: Uuid,
  /// Only set for links: id of the linked user or group.
  pub member_id: Option<Uuid>,
  /// Fields that can not be changed, named like in the edit requests.
  pub fields: Vec<&'static str>,
}

impl ManagedResource {
  /// Tells the clients to reload the object.
  pub fn message(&self) -> UpdateMessage {
    let uuid = self.id;
    match self.kind {
      ManagedKind::Group | ManagedKind::GroupMembership => UpdateMessage::Group { uuid },
      ManagedKind::OAuthPolicy => UpdateMessage::OAuthPolicy { uuid },
      ManagedKind::OAuthScope => UpdateMessage::OAuthScope { uuid },
      ManagedKind::OAuthClient | ManagedKind::OAuthClientAccess => {
        UpdateMessage::OAuthClient { uuid }
      }
    }
  }
}

/// All synced resources by their uid. Empty until the first sync, or if the controller is disabled.
#[derive(Clone, Default, FromRequestParts, OperationIo)]
#[from_request(via(Extension))]
pub struct ManagedResources(Arc<DashMap<String, ManagedResource>>);

impl ManagedResources {
  /// Returns whether anything changed.
  pub fn insert(&self, uid: String, resource: ManagedResource) -> bool {
    self.0.insert(uid, resource.clone()) != Some(resource)
  }

  pub fn remove(&self, uid: &str) -> Option<ManagedResource> {
    self.0.remove(uid).map(|(_, resource)| resource)
  }

  /// Rejects the edit of an object if one of the changed fields is managed.
  pub fn check_fields(&self, id: Uuid, fields: &[(&str, bool)]) -> Result<()> {
    for (field, _) in fields.iter().filter(|(_, changed)| *changed) {
      if self
        .0
        .iter()
        .any(|r| r.id == id && r.fields.contains(field))
      {
        bail!(LOCKED, "{field} is managed by Kubernetes");
      }
    }
    Ok(())
  }

  /// Rejects the removal of managed links. `id` can be on either side of the links.
  pub fn check_links(&self, id: Uuid, current: &[Uuid], requested: &[Uuid]) -> Result<()> {
    let removed = |other: &Uuid| current.contains(other) && !requested.contains(other);
    if self.0.iter().any(|r| {
      r.member_id
        .is_some_and(|member| (r.id == id && removed(&member)) || (member == id && removed(&r.id)))
    }) {
      bail!(LOCKED, "a removed entry is managed by Kubernetes");
    }
    Ok(())
  }

  /// Rejects actions on objects that belong to a resource. Links to the object do not count.
  pub fn check_unmanaged(&self, id: Uuid) -> Result<()> {
    if self.0.iter().any(|r| r.id == id && r.member_id.is_none()) {
      bail!(LOCKED, "the object is managed by Kubernetes");
    }
    Ok(())
  }
}

pub fn router() -> ApiRouter {
  ApiRouter::new().api_route("/", get_with(list, |op| op.id("listManagedResources")))
}

/// Resources the user may see. All pages share it, so it does not need a permission itself.
async fn list(
  auth: JwtAuth,
  db: Connection,
  managed: ManagedResources,
) -> Result<Json<Vec<ManagedResource>>> {
  let permissions = db.group().get_user_permissions(auth.user_id).await?;
  let visible = managed
    .0
    .iter()
    .filter(|r| {
      let required = r.kind.view_permissions();
      permissions.iter().any(|p| required.contains(&p.as_str()))
    })
    .map(|r| r.clone())
    .collect();
  Ok(Json(visible))
}

#[cfg(test)]
pub mod test {
  use axum::{
    Router,
    body::Body,
    http::{Request, header},
    routing::get,
  };
  use serde_json::json;
  use tower::ServiceExt;

  use super::*;
  use crate::db::test::{
    auth_cookie, auth_state, body_json, grant_permissions, insert_user, test_db,
  };

  /// Registry with one resource that owns the given fields of an object.
  pub fn managed(kind: ManagedKind, id: Uuid, fields: &[&'static str]) -> ManagedResources {
    let managed = ManagedResources::default();
    managed.insert(
      "object".into(),
      ManagedResource {
        kind,
        id,
        member_id: None,
        fields: fields.to_vec(),
      },
    );
    managed
  }

  pub fn add_link(managed: &ManagedResources, kind: ManagedKind, id: Uuid, member: Uuid) {
    managed.insert(
      member.to_string(),
      ManagedResource {
        kind,
        id,
        member_id: Some(member),
        fields: vec![],
      },
    );
  }

  #[test]
  fn only_changed_managed_fields_are_rejected() {
    let id = Uuid::new_v4();
    let managed = managed(ManagedKind::Group, id, &["name"]);

    assert!(managed.check_fields(id, &[("name", true)]).is_err());
    let allowed = [("name", false), ("permissions", true)];
    assert!(managed.check_fields(id, &allowed).is_ok());
    let other = Uuid::new_v4();
    assert!(managed.check_fields(other, &[("name", true)]).is_ok());

    assert!(managed.check_unmanaged(id).is_err());
    assert!(managed.remove("object").is_some());
    assert!(managed.check_unmanaged(id).is_ok());
  }

  #[test]
  fn links_are_protected_from_both_sides() {
    let (group, user, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let managed = ManagedResources::default();
    add_link(&managed, ManagedKind::GroupMembership, group, user);

    assert!(
      managed
        .check_links(group, &[user, other], &[other])
        .is_err()
    );
    assert!(managed.check_links(user, &[group], &[]).is_err());
    assert!(managed.check_links(group, &[user, other], &[user]).is_ok());
    // already gone, the controller adds it again
    assert!(managed.check_links(group, &[other], &[]).is_ok());
    // a link alone does not protect the object
    assert!(managed.check_unmanaged(group).is_ok());
  }

  #[test]
  fn insert_reports_changes() {
    let id = Uuid::new_v4();
    let managed = managed(ManagedKind::Group, id, &["name"]);
    let mut resource = managed.0.get("object").unwrap().clone();
    assert!(!managed.insert("object".into(), resource.clone()));
    resource.fields.push("permissions");
    assert!(managed.insert("object".into(), resource));
  }

  #[tokio::test]
  async fn list_only_returns_visible_kinds() {
    let db = test_db().await;
    let jwt = auth_state(&db).await;
    let user = insert_user(&db, "a", "a@example.com").await;
    grant_permissions(&db, user, &["user:view"]).await;
    let cookie = auth_cookie(&db, &jwt, user).await;
    let (group, member) = (Uuid::new_v4(), Uuid::new_v4());
    let managed = managed(ManagedKind::Group, group, &["name"]);
    add_link(&managed, ManagedKind::GroupMembership, group, member);

    let app = Router::new()
      .route("/", get(list))
      .layer(Extension(managed))
      .layer(Extension(jwt))
      .layer(Extension(db));
    let request = |cookie: &str| {
      Request::builder()
        .uri("/")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
    };
    let resp = app.clone().oneshot(request("")).await.unwrap();
    assert!(!resp.status().is_success());
    let resp = app.oneshot(request(&cookie)).await.unwrap();
    assert_eq!(
      body_json(resp).await,
      json!([{ "kind": "GroupMembership", "id": group, "member_id": member, "fields": [] }])
    );
  }
}
