use std::collections::BTreeSet;

use aide::axum::{
  ApiRouter,
  routing::{delete_with, get_with, post_with, put_with},
};
use argon2::password_hash::generate_salt;
use axum::{Json, extract::Path};
use base64::{Engine, prelude::BASE64_STANDARD_NO_PAD};
use centaurus::{
  backend::{
    auth::{jwt_auth::JwtAuth, pw_state::PasswordState},
    config::SiteConfig,
  },
  bail,
  db::{
    init::Connection,
    tables::{ConnectionExt, group::SimpleUserInfo, user::SimpleGroupInfo},
  },
  error::Result,
};
use entity::o_auth_client;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::{
  db::{
    DBTrait,
    oauth::{oauth_client::OAuthClientInfo, oauth_scope::SimpleOAuthScopeInfo},
  },
  k8s::ManagedResources,
  utils::{OAuthClientEdit, OAuthClientView, UpdateMessage, Updater, generate_secret},
};

pub fn router() -> ApiRouter {
  ApiRouter::new()
    .api_route("/", get_with(list, |op| op.id("listOauthClients")))
    .api_route("/", delete_with(delete, |op| op.id("deleteOauthClient")))
    .api_route("/", post_with(create, |op| op.id("createOauthClient")))
    .api_route("/", put_with(edit, |op| op.id("editOauthClient")))
    .api_route("/{uuid}", get_with(info, |op| op.id("infoOauthClient")))
    .api_route(
      "/{uuid}",
      post_with(secret_regenerate, |op| op.id("regenerateSecretOauthClient")),
    )
    .api_route("/site_url", get_with(site_url, |op| op.id("siteUrl")))
    .api_route(
      "/groups",
      get_with(simple_group_list, |op| op.id("listGroupsOAuthClient")),
    )
    .api_route(
      "/users",
      get_with(simple_user_list, |op| op.id("listUsersOAuthClient")),
    )
    .api_route(
      "/scopes",
      get_with(simple_scope_list, |op| op.id("listScopesOAuthClient")),
    )
}

async fn list(
  _auth: JwtAuth<OAuthClientView>,
  db: Connection,
) -> Result<Json<Vec<OAuthClientInfo>>> {
  Ok(Json(db.oauth_client().list_client().await?))
}

async fn simple_group_list(
  _auth: JwtAuth<OAuthClientView>,
  db: Connection,
) -> Result<Json<Vec<SimpleGroupInfo>>> {
  let groups = db.group().list_groups_simple().await?;
  Ok(Json(groups))
}

async fn simple_user_list(
  _auth: JwtAuth<OAuthClientView>,
  db: Connection,
) -> Result<Json<Vec<SimpleUserInfo>>> {
  let users = db.user().list_users_simple().await?;
  Ok(Json(users))
}

async fn simple_scope_list(
  _auth: JwtAuth<OAuthClientView>,
  db: Connection,
) -> Result<Json<Vec<SimpleOAuthScopeInfo>>> {
  let scopes = db.oauth_scope().list_simple().await?;
  Ok(Json(scopes))
}

#[derive(Deserialize, JsonSchema)]
struct DeleteClientRequest {
  client_id: Uuid,
}

async fn delete(
  _auth: JwtAuth<OAuthClientEdit>,
  db: Connection,
  managed: ManagedResources,
  Json(req): Json<DeleteClientRequest>,
) -> Result<()> {
  managed.check_unmanaged(req.client_id)?;
  db.oauth_client().remove_client(req.client_id).await?;
  Ok(())
}

#[derive(Deserialize, Debug, JsonSchema)]
struct ClientCreate {
  name: String,
  redirect_uri: Url,
  scope: Vec<Uuid>,
  confidential: bool,
  require_pkce: bool,
}

#[derive(Serialize, JsonSchema)]
struct ClientCreateRes {
  client_id: Uuid,
  client_secret: String,
}

async fn create(
  _auth: JwtAuth<OAuthClientEdit>,
  db: Connection,
  updater: Updater,
  pw_state: PasswordState,
  Json(req): Json<ClientCreate>,
) -> Result<Json<ClientCreateRes>> {
  if db
    .oauth_client()
    .client_exists(req.name.clone(), Uuid::max())
    .await?
  {
    bail!(CONFLICT, "client with the given name already exists");
  }

  let secret = generate_secret();
  let client_id = Uuid::now_v7();

  let salt = BASE64_STANDARD_NO_PAD.encode(generate_salt());
  let client_secret = pw_state.pw_hash_raw(&salt, &secret)?;

  db.oauth_client()
    .create_client(o_auth_client::Model {
      name: req.name.clone(),
      id: client_id,
      redirect_uri: req.redirect_uri.to_string(),
      client_secret,
      salt,
      confidential: req.confidential,
      require_pkce: req.require_pkce,
    })
    .await?;

  db.oauth_client()
    .add_default_scope(client_id, req.scope)
    .await?;

  updater
    .broadcast(UpdateMessage::OAuthClient { uuid: client_id })
    .await;

  Ok(Json(ClientCreateRes {
    client_id,
    client_secret: secret,
  }))
}

#[derive(Deserialize, JsonSchema)]
struct OAuthClientPath {
  uuid: Uuid,
}

async fn info(
  _auth: JwtAuth<OAuthClientView>,
  db: Connection,
  Path(OAuthClientPath { uuid }): Path<OAuthClientPath>,
) -> Result<Json<OAuthClientInfo>> {
  let Some(client) = db.oauth_client().client_info(uuid).await? else {
    bail!(NOT_FOUND, "client not found");
  };
  Ok(Json(client))
}

#[derive(Deserialize, JsonSchema)]
struct OAuthClientEditReq {
  client_id: Uuid,
  name: String,
  require_pkce: bool,
  redirect_uri: Url,
  additional_redirect_uris: Vec<Url>,
  scope: Vec<Uuid>,
  user_access: Vec<Uuid>,
  group_access: Vec<Uuid>,
}

async fn edit(
  _auth: JwtAuth<OAuthClientEdit>,
  db: Connection,
  updater: Updater,
  managed: ManagedResources,
  Json(req): Json<OAuthClientEditReq>,
) -> Result<()> {
  if db
    .oauth_client()
    .client_exists(req.name.clone(), req.client_id)
    .await?
  {
    bail!(CONFLICT, "client with the given name already exists");
  }

  let Some(current) = db.oauth_client().client_info(req.client_id).await? else {
    bail!(NOT_FOUND, "client not found");
  };
  let uris = |uris: &[Url]| uris.iter().cloned().collect::<BTreeSet<_>>();
  let scopes: BTreeSet<Uuid> = current.default_scope.iter().map(|s| s.uuid).collect();
  managed.check_fields(
    req.client_id,
    &[
      ("name", current.name != req.name),
      ("redirect_uri", current.redirect_uri != req.redirect_uri),
      (
        "additional_redirect_uris",
        uris(&current.additional_redirect_uris) != uris(&req.additional_redirect_uris),
      ),
      ("scope", scopes != req.scope.iter().copied().collect()),
      ("require_pkce", current.require_pkce != req.require_pkce),
    ],
  )?;
  let users = current.user_access.iter().map(|u| u.id);
  let groups = current.group_access.iter().map(|g| g.uuid);
  managed.check_links(
    req.client_id,
    &users.chain(groups).collect::<Vec<_>>(),
    &[req.user_access.as_slice(), &req.group_access].concat(),
  )?;

  db.oauth_client()
    .edit_client(
      req.client_id,
      req.name,
      req.require_pkce,
      req.redirect_uri.to_string(),
      req
        .additional_redirect_uris
        .iter()
        .map(|u| u.to_string())
        .collect(),
      req.scope,
      req.user_access,
      req.group_access,
    )
    .await?;

  updater
    .broadcast(UpdateMessage::OAuthClient {
      uuid: req.client_id,
    })
    .await;

  Ok(())
}

#[derive(Serialize, JsonSchema)]
struct OAuthRegenerateResponse {
  secret: String,
}

async fn secret_regenerate(
  _auth: JwtAuth<OAuthClientEdit>,
  db: Connection,
  pw: PasswordState,
  managed: ManagedResources,
  Path(path): Path<OAuthClientPath>,
) -> Result<Json<OAuthRegenerateResponse>> {
  managed.check_unmanaged(path.uuid)?;
  let secret = generate_secret();
  let client = db.oauth_client().get_client(path.uuid).await?;

  let hash = pw.pw_hash_raw(&client.salt, &secret)?;
  db.oauth_client().set_secret_hash(path.uuid, hash).await?;

  Ok(Json(OAuthRegenerateResponse { secret }))
}

#[derive(Serialize, JsonSchema)]
struct SiteUrlResponse {
  url: Url,
}

async fn site_url(_auth: JwtAuth, config: SiteConfig) -> Result<Json<SiteUrlResponse>> {
  Ok(Json(SiteUrlResponse {
    url: config.site_url,
  }))
}

#[cfg(test)]
mod test {
  use crate::{
    db::test::{
      auth_cookie, auth_state, body_json, grant_permissions, insert_user, password_state, test_db,
      updater,
    },
    k8s::{
      ManagedKind, ManagedResources,
      test_util::{add_link, managed},
    },
    utils::UpdateMessage,
  };
  use axum::{
    Extension, Router,
    body::Body,
    http::{Request, StatusCode, header},
    routing::get,
  };
  use centaurus::{
    backend::endpoints::websocket::state::Updater,
    backend::{
      auth::{jwt_state::JwtState, pw_state::PasswordState},
      config::SiteConfig,
    },
    db::init::Connection,
  };
  use serde_json::{Value, json};
  use tower::ServiceExt;
  use uuid::Uuid;

  struct Ctx {
    db: Connection,
    jwt: JwtState,
    upd: Updater<UpdateMessage>,
    pw: PasswordState,
    cookie: String,
    managed: ManagedResources,
  }

  async fn ctx(perms: &[&str]) -> Ctx {
    let db = test_db().await;
    let jwt = auth_state(&db).await;
    let upd = updater().await;
    let pw = password_state().await;
    let user = insert_user(&db, "admin", "admin@x.com").await;
    grant_permissions(&db, user, perms).await;
    let cookie = auth_cookie(&db, &jwt, user).await;
    Ctx {
      db,
      jwt,
      upd,
      pw,
      cookie,
      managed: Default::default(),
    }
  }

  fn app(c: &Ctx) -> Router {
    Router::new()
      .route(
        "/",
        get(super::list)
          .delete(super::delete)
          .post(super::create)
          .put(super::edit),
      )
      .route("/{uuid}", get(super::info).post(super::secret_regenerate))
      .route("/site_url", get(super::site_url))
      .route("/groups", get(super::simple_group_list))
      .route("/users", get(super::simple_user_list))
      .route("/scopes", get(super::simple_scope_list))
      .layer(Extension(SiteConfig::default()))
      .layer(Extension(c.managed.clone()))
      .layer(Extension(c.pw.clone()))
      .layer(Extension(c.upd.clone()))
      .layer(Extension(c.jwt.clone()))
      .layer(Extension(c.db.clone()))
  }

  fn request(method: &str, uri: &str, cookie: &str, body: Option<Value>) -> Request<Body> {
    let builder = Request::builder()
      .method(method)
      .uri(uri)
      .header(header::COOKIE, cookie);
    match body {
      Some(value) => builder
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(value.to_string()))
        .unwrap(),
      None => builder.body(Body::empty()).unwrap(),
    }
  }

  #[tokio::test]
  async fn create_info_edit_secret_delete_flow() {
    let c = ctx(&["oauth_client:view", "oauth_client:edit"]).await;
    let app = app(&c);

    // create
    let resp = app
      .clone()
      .oneshot(request(
        "POST",
        "/",
        &c.cookie,
        Some(json!({
          "name": "MyApp",
          "redirect_uri": "https://app.example.com/cb",
          "scope": [],
          "confidential": true,
          "require_pkce": false
        })),
      ))
      .await
      .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let created = body_json(resp).await;
    let client_id = created["client_id"].as_str().unwrap().to_string();
    assert!(!created["client_secret"].as_str().unwrap().is_empty());

    // info
    let resp = app
      .clone()
      .oneshot(request("GET", &format!("/{client_id}"), &c.cookie, None))
      .await
      .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["name"], "MyApp");

    // edit (rename)
    let resp = app
      .clone()
      .oneshot(request(
        "PUT",
        "/",
        &c.cookie,
        Some(json!({
          "client_id": client_id,
          "name": "Renamed",
          "require_pkce": true,
          "redirect_uri": "https://app.example.com/cb",
          "additional_redirect_uris": [],
          "scope": [],
          "user_access": [],
          "group_access": []
        })),
      ))
      .await
      .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // secret regenerate returns a new secret
    let resp = app
      .clone()
      .oneshot(request("POST", &format!("/{client_id}"), &c.cookie, None))
      .await
      .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(!body_json(resp).await["secret"].as_str().unwrap().is_empty());

    // list shows one client
    let resp = app
      .clone()
      .oneshot(request("GET", "/", &c.cookie, None))
      .await
      .unwrap();
    assert_eq!(body_json(resp).await.as_array().unwrap().len(), 1);

    // delete
    let resp = app
      .oneshot(request(
        "DELETE",
        "/",
        &c.cookie,
        Some(json!({ "client_id": client_id })),
      ))
      .await
      .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
  }

  #[tokio::test]
  async fn create_duplicate_name_conflicts() {
    let c = ctx(&["oauth_client:edit"]).await;
    let app = app(&c);
    let body = json!({
      "name": "Dup",
      "redirect_uri": "https://app.example.com/cb",
      "scope": [],
      "confidential": true,
      "require_pkce": false
    });
    app
      .clone()
      .oneshot(request("POST", "/", &c.cookie, Some(body.clone())))
      .await
      .unwrap();
    let resp = app
      .oneshot(request("POST", "/", &c.cookie, Some(body)))
      .await
      .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
  }

  #[tokio::test]
  async fn info_missing_client_is_404() {
    let c = ctx(&["oauth_client:view"]).await;
    let resp = app(&c)
      .oneshot(request(
        "GET",
        &format!("/{}", Uuid::new_v4()),
        &c.cookie,
        None,
      ))
      .await
      .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
  }

  #[tokio::test]
  async fn simple_lists_and_site_url() {
    let c = ctx(&["oauth_client:view"]).await;
    let app = app(&c);

    for uri in ["/groups", "/users", "/scopes", "/site_url"] {
      let resp = app
        .clone()
        .oneshot(request("GET", uri, &c.cookie, None))
        .await
        .unwrap();
      assert_eq!(resp.status(), StatusCode::OK, "GET {uri} failed");
    }
  }

  #[tokio::test]
  async fn view_only_user_cannot_create() {
    let c = ctx(&["oauth_client:view"]).await;
    let resp = app(&c)
      .oneshot(request(
        "POST",
        "/",
        &c.cookie,
        Some(json!({
          "name": "X",
          "redirect_uri": "https://x/cb",
          "scope": [],
          "confidential": true,
          "require_pkce": false
        })),
      ))
      .await
      .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
  }

  #[tokio::test]
  async fn managed_client_is_locked() {
    use crate::db::{DBTrait, test::insert_group};
    let mut c = ctx(&["oauth_client:edit"]).await;
    let body = json!({
      "name": "App", "redirect_uri": "https://app.example.com/cb", "scope": [],
      "confidential": true, "require_pkce": false
    });
    let resp = app(&c)
      .oneshot(request("POST", "/", &c.cookie, Some(body)))
      .await
      .unwrap();
    let id = body_json(resp).await["client_id"].clone();
    let client = id.as_str().unwrap().parse().unwrap();
    let team = insert_group(&c.db, "team").await;
    let table = c.db.oauth_client();
    table
      .add_groups_to_client(client, vec![team])
      .await
      .unwrap();
    let fields = ["name", "redirect_uri", "scope"];
    c.managed = managed(ManagedKind::OAuthClient, client, &fields);
    add_link(&c.managed, ManagedKind::OAuthClientAccess, client, team);

    let edit = async |changes: Value| {
      let mut body = json!({
        "client_id": id, "name": "App", "redirect_uri": "https://app.example.com/cb",
        "additional_redirect_uris": [], "scope": [], "require_pkce": false,
        "user_access": [], "group_access": [team]
      });
      let changes = changes.as_object().unwrap().clone();
      body.as_object_mut().unwrap().extend(changes);
      let request = request("PUT", "/", &c.cookie, Some(body));
      app(&c).oneshot(request).await.unwrap().status()
    };
    for locked in [
      json!({ "name": "New" }),
      json!({ "redirect_uri": "https://evil.example.com/" }),
      json!({ "scope": [Uuid::new_v4()] }),
      json!({ "group_access": [] }),
    ] {
      assert_eq!(edit(locked.clone()).await, StatusCode::LOCKED, "{locked}");
    }
    let open = json!({
      "require_pkce": true, "additional_redirect_uris": ["https://extra.example.com/"]
    });
    assert_eq!(edit(open).await, StatusCode::OK);
    let missing = json!({ "client_id": Uuid::new_v4(), "name": "Other" });
    assert_eq!(edit(missing).await, StatusCode::NOT_FOUND);

    for request in [
      request("DELETE", "/", &c.cookie, Some(json!({ "client_id": id }))),
      request("POST", &format!("/{client}"), &c.cookie, None),
    ] {
      let resp = app(&c).oneshot(request).await.unwrap();
      assert_eq!(resp.status(), StatusCode::LOCKED);
    }
  }
}
