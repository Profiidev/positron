//! Full-stack tests of the Kubernetes controller against a real API server
//! (k3s in testcontainers, needs Docker).
mod common;

use std::time::Duration;

use common::TestServer;
use k8s_openapi::api::core::v1::Secret;
use kube::{
  Api, Client,
  api::{ApiResource, DeleteParams, DynamicObject, GroupVersionKind, Patch, PatchParams},
  discovery::pinned_kind,
};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::time::sleep;

struct Cluster {
  client: Client,
}

impl Cluster {
  async fn connect() -> Self {
    rustls::crypto::aws_lc_rs::default_provider()
      .install_default()
      .ok();
    Self {
      client: Client::try_default().await.unwrap(),
    }
  }

  async fn api(&self, kind: &str) -> Api<DynamicObject> {
    let gvk = GroupVersionKind::gvk("positron.profidev.io", "v1alpha1", kind);
    let (resource, _): (ApiResource, _) = pinned_kind(&self.client, &gvk).await.unwrap();
    Api::default_namespaced_with(self.client.clone(), &resource)
  }

  fn secrets(&self) -> Api<Secret> {
    Api::default_namespaced(self.client.clone())
  }

  async fn try_apply(&self, object: &Value) -> kube::Result<DynamicObject> {
    let api = self.api(object["kind"].as_str().unwrap()).await;
    let name = object["metadata"]["name"].as_str().unwrap();
    api
      .patch(
        name,
        &PatchParams::apply("test").force(),
        &Patch::Apply(object),
      )
      .await
  }

  async fn apply(&self, kind: &str, name: &str, spec: Value) {
    self.try_apply(&object(kind, name, spec)).await.unwrap();
  }

  /// Any change triggers a reconcile, so the tests need not wait for the resync.
  async fn touch(&self, kind: &str, name: &str) {
    let stamp = uuid::Uuid::new_v4().to_string();
    let patch = json!({ "metadata": { "annotations": { "touched": stamp } } });
    let api = self.api(kind).await;
    api
      .patch(name, &PatchParams::default(), &Patch::Merge(patch))
      .await
      .unwrap();
  }

  async fn delete(&self, kind: &str, name: &str) {
    let api = self.api(kind).await;
    api.delete(name, &DeleteParams::default()).await.unwrap();
    eventually(&format!("{kind} {name} is gone"), async || {
      api.get_opt(name).await.unwrap().is_none()
    })
    .await;
  }

  async fn wait_reason(&self, kind: &str, name: &str, reason: &str) -> Value {
    let api = self.api(kind).await;
    let mut status = Value::Null;
    for _ in 0..240 {
      let object = api.get(name).await.unwrap();
      status = object.data["status"].clone();
      if status["conditions"][0]["reason"] == reason
        && status["observedGeneration"].as_i64() == object.metadata.generation
      {
        return status;
      }
      sleep(Duration::from_millis(250)).await;
    }
    panic!("{kind} {name} did not become {reason}: {status}");
  }

  async fn ready(&self, kind: &str, name: &str) -> String {
    let status = self.wait_reason(kind, name, "Reconciled").await;
    status["id"].as_str().unwrap().to_string()
  }

  async fn secret(&self, name: &str, key: &str) -> Option<String> {
    let secret = self.secrets().get_opt(name).await.unwrap()?;
    let value = secret.data?.remove(key)?;
    Some(String::from_utf8(value.0).unwrap())
  }
}

fn object(kind: &str, name: &str, spec: Value) -> Value {
  json!({
    "apiVersion": "positron.profidev.io/v1alpha1",
    "kind": kind,
    "metadata": { "name": name },
    "spec": spec,
  })
}

async fn eventually(what: &str, check: impl AsyncFn() -> bool) {
  for _ in 0..240 {
    if check().await {
      return;
    }
    sleep(Duration::from_millis(250)).await;
  }
  panic!("timed out waiting until {what}");
}

async fn get(server: &TestServer, path: &str) -> Value {
  let resp = server.get(path).await;
  assert_eq!(resp.status(), StatusCode::OK, "{path}");
  resp.json().await.unwrap()
}

/// Runs the authorization code flow and returns the response of the token endpoint.
async fn oauth_login(server: &TestServer, id: &str, secret: &str) -> reqwest::Response {
  let resp = server
    .get(&format!(
      "/oauth/authorize?client_id={id}&response_type=code&scope=openid"
    ))
    .await;
  let location = resp.headers()["location"].to_str().unwrap();
  let code = url::Url::parse(location)
    .unwrap()
    .query_pairs()
    .find(|(key, _)| key == "code")
    .expect("authorization code")
    .1
    .to_string();
  let resp = server
    .post(
      &format!("/oauth/authorize_confirm?code={code}&allow=true"),
      json!({}),
    )
    .await;
  assert_eq!(resp.status(), StatusCode::OK, "authorize confirm");
  let location = resp.json::<Value>().await.unwrap()["location"].clone();
  let location = url::Url::parse(location.as_str().unwrap()).unwrap();
  let code = location
    .query_pairs()
    .find(|(key, _)| key == "code")
    .unwrap()
    .1
    .to_string();

  server
    .post_form(
      "/oauth/token",
      (id, secret),
      &[("grant_type", "authorization_code"), ("code", &code)],
    )
    .await
}

#[tokio::test]
async fn k8s_samples_in_reverse_order_login_and_rotation() {
  let (server, _) = TestServer::with_admin(TestServer::start_k8s().await).await;
  let cluster = Cluster::connect().await;

  // reverse order: every resource first misses its references
  let samples = include_str!("k8s-samples.yaml");
  let samples: Vec<Value> = samples
    .split("\n---\n")
    .map(|sample| serde_saphyr::from_str(sample).unwrap())
    .collect();
  for sample in samples.iter().rev() {
    cluster.try_apply(sample).await.unwrap();
  }
  for sample in &samples {
    let name = sample["metadata"]["name"].as_str().unwrap();
    cluster.ready(sample["kind"].as_str().unwrap(), name).await;
  }

  let id_key = "GF_AUTH_GENERIC_OAUTH_CLIENT_ID";
  let secret_key = "GF_AUTH_GENERIC_OAUTH_CLIENT_SECRET";
  let id = cluster.secret("grafana-oidc", id_key).await.unwrap();
  let secret = cluster.secret("grafana-oidc", secret_key).await.unwrap();
  let client = get(&server, &format!("/oauth_management/client/{id}")).await;
  assert_eq!(client["default_scope"].as_array().unwrap().len(), 4);
  assert_eq!(client["group_access"].as_array().unwrap().len(), 2);

  // the admin has access through the GroupMembership
  let resp = oauth_login(&server, &id, &secret).await;
  assert_eq!(resp.status(), StatusCode::OK);

  // deleting the Secret rotates the client secret
  let params = DeleteParams::default();
  cluster
    .secrets()
    .delete("grafana-oidc", &params)
    .await
    .unwrap();
  cluster.touch("OAuthClient", "grafana").await;
  eventually("the new secret works", async || {
    let Some(new) = cluster.secret("grafana-oidc", secret_key).await else {
      return false;
    };
    assert_ne!(new, secret);
    oauth_login(&server, &id, &new).await.status() == StatusCode::OK
  })
  .await;
  let resp = oauth_login(&server, &id, &secret).await;
  assert_ne!(resp.status(), StatusCode::OK);
  assert_eq!(cluster.secret("grafana-oidc", id_key).await.unwrap(), id);
}

#[tokio::test]
async fn k8s_client_secrets_and_validation() {
  let (server, _) = TestServer::with_admin(TestServer::start_k8s().await).await;
  let cluster = Cluster::connect().await;
  let spec = |name: &str| json!({ "name": name, "redirectUri": "https://app.example.com/cb" });

  // a foreign Secret is not touched until it is annotated
  let foreign = Secret {
    metadata: kube::api::ObjectMeta {
      name: Some("app".into()),
      ..Default::default()
    },
    string_data: Some([("client-secret".to_string(), "known-secret".to_string())].into()),
    ..Default::default()
  };
  let params = Default::default();
  cluster.secrets().create(&params, &foreign).await.unwrap();
  cluster.apply("OAuthClient", "app", spec("App")).await;
  cluster.wait_reason("OAuthClient", "app", "Conflict").await;
  assert!(cluster.secret("app", "client-id").await.is_none());

  let patch = json!({ "metadata": { "annotations": { "positron.profidev.io/client": "app" } } });
  cluster
    .secrets()
    .patch("app", &PatchParams::default(), &Patch::Merge(patch))
    .await
    .unwrap();
  cluster.touch("OAuthClient", "app").await;
  let id = cluster.ready("OAuthClient", "app").await;
  assert_eq!(cluster.secret("app", "client-id").await.unwrap(), id);
  let secret = cluster.secret("app", "client-secret").await.unwrap();
  assert_eq!(secret, "known-secret");

  // rejected by the controller, the Secret is left alone
  let mut reserved = spec("App");
  reserved["secret"] = json!({ "generate": ["client-secret"] });
  cluster.apply("OAuthClient", "app", reserved).await;
  cluster.wait_reason("OAuthClient", "app", "Invalid").await;
  let secret = cluster.secret("app", "client-secret").await.unwrap();
  assert_eq!(secret, "known-secret");

  let mut public = spec("Public");
  public["confidential"] = json!(false);
  public["secret"] = json!({ "labels": { "app.kubernetes.io/part-of": "argocd" } });
  cluster.apply("OAuthClient", "public", public).await;
  let id = cluster.ready("OAuthClient", "public").await;
  assert_eq!(cluster.secret("public", "client-id").await.unwrap(), id);
  assert!(cluster.secret("public", "client-secret").await.is_none());
  let secret = cluster.secrets().get("public").await.unwrap();
  let labels = secret.metadata.labels.unwrap();
  assert_eq!(labels["app.kubernetes.io/part-of"], "argocd");
  let client = get(&server, &format!("/oauth_management/client/{id}")).await;
  assert_eq!(client["confidential"], false);

  // rejected by the API server
  let mut bad_key = spec("Public");
  bad_key["confidential"] = json!(false);
  bad_key["secret"] = json!({ "generate": ["not a key"] });
  let mut confidential = spec("Public");
  confidential["confidential"] = json!(true);
  for invalid in [
    object("OAuthClient", "public", confidential),
    object("OAuthClient", "public", bad_key),
    object("OAuthClientAccess", "none", json!({ "client": "App" })),
    object(
      "OAuthClientAccess",
      "both",
      json!({ "client": "App", "group": "g", "user": "u" }),
    ),
    object("Group", "empty", json!({ "name": "" })),
  ] {
    assert!(cluster.try_apply(&invalid).await.is_err(), "{invalid}");
  }
  let link = |group: &str| {
    object(
      "OAuthClientAccess",
      "link",
      json!({ "client": "App", "group": group }),
    )
  };
  cluster.try_apply(&link("a")).await.unwrap();
  assert!(cluster.try_apply(&link("b")).await.is_err());

  // rejected by the controller
  let mut invalid = spec("Invalid");
  invalid["redirectUri"] = json!("nope");
  cluster.apply("OAuthClient", "invalid", invalid).await;
  cluster
    .wait_reason("OAuthClient", "invalid", "Invalid")
    .await;
}

#[tokio::test]
async fn k8s_generated_secret_keys() {
  let _server = TestServer::start_k8s().await;
  let cluster = Cluster::connect().await;
  let spec = |generate: Value| {
    json!({
      "name": "App",
      "redirectUri": "https://app.example.com/cb",
      "secret": { "generate": generate },
    })
  };

  // created together with the credentials
  cluster
    .apply("OAuthClient", "app", spec(json!(["cookie"])))
    .await;
  cluster.ready("OAuthClient", "app").await;
  let client_secret = cluster.secret("app", "client-secret").await.unwrap();
  let cookie = cluster.secret("app", "cookie").await.unwrap();
  assert_eq!(cookie.len(), 32);
  assert_ne!(cookie, client_secret);

  // a new key is added to the existing Secret, everything else is kept
  cluster
    .apply("OAuthClient", "app", spec(json!(["cookie", "session.key"])))
    .await;
  cluster.ready("OAuthClient", "app").await;
  let session = cluster.secret("app", "session.key").await.unwrap();
  assert_eq!(session.len(), 32);
  assert_ne!(session, cookie);
  assert_eq!(cluster.secret("app", "cookie").await.unwrap(), cookie);
  let secret = cluster.secret("app", "client-secret").await.unwrap();
  assert_eq!(secret, client_secret);

  // own values are kept even if they are binary, removed values are generated again
  let patch = json!({ "data": { "cookie": null, "session.key": "/w==" } });
  cluster
    .secrets()
    .patch("app", &PatchParams::default(), &Patch::Merge(patch))
    .await
    .unwrap();
  cluster.touch("OAuthClient", "app").await;
  eventually("the removed key is generated again", async || {
    let new = cluster.secret("app", "cookie").await;
    new.is_some_and(|new| new.len() == 32 && new != cookie)
  })
  .await;
  let data = cluster.secrets().get("app").await.unwrap().data.unwrap();
  assert_eq!(data["session.key"].0, [0xff]);

  // keys that are no longer listed stay, an app may still use them
  cluster.apply("OAuthClient", "app", spec(json!([]))).await;
  cluster.ready("OAuthClient", "app").await;
  assert!(cluster.secret("app", "cookie").await.is_some());
  let secret = cluster.secret("app", "client-secret").await.unwrap();
  assert_eq!(secret, client_secret);
}

#[tokio::test]
async fn k8s_drift_ui_members_and_deletion() {
  let (server, admin) = TestServer::with_admin(TestServer::start_k8s().await).await;
  let cluster = Cluster::connect().await;
  let encrypted = server.encrypt_password("password1234").await;
  let resp = server
    .post(
      "/user/management",
      json!({ "name": "bob", "email": "bob@example.com", "password": encrypted }),
    )
    .await;
  assert_eq!(resp.status(), StatusCode::OK);
  let bob = resp.json::<Value>().await.unwrap()["uuid"].clone();

  let membership = json!({ "group": "Team", "user": "admin@example.com" });
  cluster
    .apply("Group", "team", json!({ "name": "Team" }))
    .await;
  let id = cluster.ready("Group", "team").await;
  cluster.apply("GroupMembership", "admin", membership).await;
  cluster.ready("GroupMembership", "admin").await;
  let path = format!("/group/{id}");
  let edit = async |name: &str, users: Value| {
    let body = json!({ "uuid": id, "name": name, "permissions": ["group:view"], "users": users });
    server.put("/group", body).await.status()
  };
  let members = async || {
    let group = get(&server, &path).await["group"].clone();
    let mut users: Vec<Value> = group["users"]
      .as_array()
      .unwrap()
      .iter()
      .map(|user| user["id"].clone())
      .collect();
    users.sort_by_key(|user| user.to_string());
    users
  };

  // the name and the member belong to resources, other members and the permissions do not
  let list = get(&server, "/k8s").await;
  let entry = |kind: &str| {
    let mut entries = list.as_array().unwrap().iter();
    entries.find(|r| r["kind"] == kind).unwrap().clone()
  };
  assert_eq!(entry("Group")["id"], json!(id));
  assert_eq!(entry("Group")["fields"], json!(["name"]));
  assert_eq!(entry("GroupMembership")["member_id"], json!(admin));
  let status = edit("Renamed", json!([admin, bob])).await;
  assert_eq!(status, StatusCode::LOCKED);
  assert_eq!(edit("Team", json!([bob])).await, StatusCode::LOCKED);
  let resp = server.delete("/group", json!({ "uuid": id })).await;
  assert_eq!(resp.status(), StatusCode::LOCKED);
  assert_eq!(edit("Team", json!([admin, bob])).await, StatusCode::OK);
  cluster.touch("Group", "team").await;
  let mut both = vec![json!(admin), bob.clone()];
  both.sort_by_key(|user| user.to_string());
  assert_eq!(members().await, both);
  let group = get(&server, &path).await["group"].clone();
  assert_eq!(group["permissions"], json!(["group:view"]));

  cluster.delete("GroupMembership", "admin").await;
  assert_eq!(members().await, [bob]);

  let retained = json!({ "name": "Kept", "deletionPolicy": "Retain" });
  cluster.apply("Group", "kept", retained).await;
  let kept = cluster.ready("Group", "kept").await;
  cluster.delete("Group", "kept").await;
  cluster.delete("Group", "team").await;
  get(&server, &format!("/group/{kept}")).await;
  assert_eq!(get(&server, "/k8s").await, json!([]));
  let resp = server.delete("/group", json!({ "uuid": kept })).await;
  assert_eq!(resp.status(), StatusCode::OK);
  assert_eq!(server.get(&path).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn k8s_adoption_of_existing_objects() {
  let (server, admin) = TestServer::with_admin(TestServer::start_k8s().await).await;
  let cluster = Cluster::connect().await;
  let resp = server.post("/group", json!({ "name": "Team" })).await;
  let group = resp.json::<Value>().await.unwrap()["uuid"].clone();
  let resp = server
    .post(
      "/oauth_management/client",
      json!({
        "name": "App", "redirect_uri": "https://old.example.com/", "scope": [],
        "confidential": true, "require_pkce": true
      }),
    )
    .await;
  assert_eq!(resp.status(), StatusCode::OK);
  let created: Value = resp.json().await.unwrap();
  let id = created["client_id"].as_str().unwrap();
  let resp = server
    .put(
      "/oauth_management/client",
      json!({
        "client_id": id, "name": "App", "redirect_uri": "https://old.example.com/",
        "additional_redirect_uris": [], "scope": [], "require_pkce": true,
        "user_access": [admin], "group_access": [group]
      }),
    )
    .await;
  assert_eq!(resp.status(), StatusCode::OK);

  let mut spec = json!({ "name": "App", "redirectUri": "https://new.example.com/" });
  cluster.apply("OAuthClient", "app", spec.clone()).await;
  cluster.wait_reason("OAuthClient", "app", "Conflict").await;
  assert!(cluster.secret("app", "client-id").await.is_none());

  // a deleted resource that never owned the client must not delete it
  cluster.delete("OAuthClient", "app").await;
  get(&server, &format!("/oauth_management/client/{id}")).await;

  spec["adopt"] = json!(true);
  cluster.apply("OAuthClient", "app", spec.clone()).await;
  assert_eq!(cluster.ready("OAuthClient", "app").await, id);
  assert_eq!(cluster.secret("app", "client-id").await.unwrap(), id);
  let secret = cluster.secret("app", "client-secret").await.unwrap();
  assert_ne!(secret, created["client_secret"].as_str().unwrap());
  let client = get(&server, &format!("/oauth_management/client/{id}")).await;
  assert_eq!(client["redirect_uri"], "https://new.example.com/");
  assert_eq!(client["require_pkce"], true);
  assert_eq!(client["user_access"].as_array().unwrap().len(), 1);
  assert_eq!(client["group_access"].as_array().unwrap().len(), 1);

  // only one resource can own it
  cluster.apply("OAuthClient", "second", spec).await;
  cluster
    .wait_reason("OAuthClient", "second", "Conflict")
    .await;

  // an adopted group stays, a created one goes
  let adopted = json!({ "name": "Team", "adopt": true, "deletionPolicy": "DeleteCreated" });
  cluster.apply("Group", "team", adopted).await;
  assert_eq!(json!(cluster.ready("Group", "team").await), group);
  let created = json!({ "name": "Fresh", "adopt": true, "deletionPolicy": "DeleteCreated" });
  cluster.apply("Group", "fresh", created).await;
  let fresh = cluster.ready("Group", "fresh").await;
  cluster.delete("Group", "team").await;
  cluster.delete("Group", "fresh").await;
  get(&server, &format!("/group/{}", group.as_str().unwrap())).await;
  let resp = server.get(&format!("/group/{fresh}")).await;
  assert_eq!(resp.status(), StatusCode::NOT_FOUND);

  let admins = json!({ "name": "Admin", "adopt": true });
  cluster.apply("Group", "admins", admins).await;
  cluster.wait_reason("Group", "admins", "Conflict").await;
}
