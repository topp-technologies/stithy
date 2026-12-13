//! The plugin policy's catalogs and updates: an organisation's catalog is
//! at an https address with its key; a pinned plugin, or any while each
//! update is approved, waits for an admin instead of updating by itself.

use std::path::Path;

use crate::services::catalogs::Location;
use crate::services::plugins::package::pack_with;
use crate::testing::*;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sha2::Digest as _;
use stithy_core::catalog::{CatalogEntry, CatalogIndex, CatalogVersion, EntryKind};
use stithy_core::plugin::Manifest;

fn manifest(version: &str) -> String {
    format!(
        "id = \"pinme\"\nname = \"Pin me\"\nversion = \"{version}\"\n\n[[views]]\nid = \"v\"\nname = \"Pin me\"\nplace = \"board\"\n"
    )
}

/// A catalog of the plugin in these versions.
fn write_catalog(dir: &Path, versions: &[&str]) {
    let versions = versions
        .iter()
        .map(|v| {
            let package = pack_with(&manifest(v), &[], &[("view/index.html", b"<!doctype html>")]);
            let file = format!("pinme-{v}.stithy");
            std::fs::write(dir.join(&file), &package).unwrap();
            CatalogVersion {
                version: (*v).to_owned(),
                file,
                sha256: sha2::Sha256::digest(&package)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
                manifest: Some(Manifest::parse(&manifest(v)).unwrap()),
                needs: Vec::new(),
                notes: None,
            }
        })
        .collect();
    let index = CatalogIndex {
        format: 1,
        id: "acme".into(),
        name: "Acme".into(),
        entries: vec![CatalogEntry {
            id: "pinme".into(),
            kind: EntryKind::Plugin,
            name: "Pin me".into(),
            description: String::new(),
            author: None,
            category: None,
            default: false,
            versions,
        }],
    };
    std::fs::write(dir.join("index.json"), serde_json::to_vec(&index).unwrap()).unwrap();
}

#[tokio::test]
async fn the_policy_adds_catalogs_and_holds_updates() {
    let (app, _, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let dir = tempfile::tempdir().unwrap();
    write_catalog(dir.path(), &["1.0.0"]);
    state
        .plugins()
        .catalogs()
        .add_location(Location::Dir(dir.path().into()));
    let (status, _) = call(&app, &alice, "POST", "/api/marketplace/refresh", None).await;
    assert!(status.is_success());
    let install = json!({ "catalog": "acme", "id": "pinme", "allow": true });
    let (status, body) = call(&app, &alice, "POST", "/api/marketplace/install", Some(install)).await;
    assert!(status.is_success(), "{body}");

    let (_, policy) = call(&app, &alice, "GET", "/api/plugin-policy", None).await;
    let save = |changes: Value| {
        let mut p = policy.clone();
        for (k, v) in changes.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };

    // A catalog not at https, or with no key, is refused; one that is shows in the marketplace.
    let http =
        json!({ "catalogs": [{ "name": "Platform", "url": "http://plugins.example.com", "key": public_key() }] });
    let (status, body) = call(&app, &alice, "PUT", "/api/plugin-policy", Some(save(http))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let nokey =
        json!({ "catalogs": [{ "name": "Platform", "url": "https://plugins.example.invalid", "key": "nope" }] });
    let (status, _) = call(&app, &alice, "PUT", "/api/plugin-policy", Some(save(nokey))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let good =
        json!({ "catalogs": [{ "name": "Platform", "url": "https://plugins.example.invalid/", "key": public_key() }] });
    let (status, body) = call(&app, &alice, "PUT", "/api/plugin-policy", Some(save(good))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["policy"]["catalogs"][0]["url"], "https://plugins.example.invalid");
    let (_, market) = call(&app, &alice, "GET", "/api/marketplace", None).await;
    let company = market["catalogs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["company"] == true)
        .unwrap_or_else(|| panic!("{market}"));
    assert_eq!(company["location"], "https://plugins.example.invalid");

    // Pinned, a newer version waits.
    let (status, body) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugin-policy",
        Some(save(json!({ "pinned": ["pinme"] }))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    write_catalog(dir.path(), &["1.0.0", "1.0.1"]);
    let waits = || async {
        call(&app, &alice, "POST", "/api/marketplace/refresh", None).await;
        let (_, market) = call(&app, &alice, "GET", "/api/marketplace", None).await;
        let offer = market["offers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["entry"]["id"] == "pinme")
            .unwrap()
            .clone();
        (
            offer["installed"].as_str().unwrap().to_owned(),
            offer["update"]["waits"].clone(),
        )
    };
    assert_eq!(waits().await, ("1.0.0".into(), json!("pinned")));

    // Each approved, it waits too.
    let approve = json!({ "pinned": [], "approve_updates": true });
    call(&app, &alice, "PUT", "/api/plugin-policy", Some(save(approve))).await;
    assert_eq!(waits().await, ("1.0.0".into(), json!("approval")));

    // Neither: it updates by itself.
    call(&app, &alice, "PUT", "/api/plugin-policy", Some(save(json!({})))).await;
    assert_eq!(waits().await.0, "1.0.1");
}

fn public_key() -> String {
    crate::services::plugins::package::public_key(&ed25519_dalek::SigningKey::from_bytes(&[3; 32]))
}
