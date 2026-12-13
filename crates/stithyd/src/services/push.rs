//! Web Push notifications (RFC 8030, encrypted per RFC 8291, signed with VAPID
//! per RFC 8292) for when an agent needs its user. Payloads are short and carry
//! no transcript text; the browser's service worker shows them.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::http::{HeaderValue, Uri};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use stithy_core::{ProjectId, SessionId, User, UserId, now_unix};
use stithy_store::{PushSubscription, Store};
use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike, ES256KeyPair};
use web_push_native::{Auth, WebPushBuilder, p256};

use super::notify::Notice;
use super::secrets::read_or_create_key;
use super::{ServiceError, ServiceResult};

/// A subscription is dropped after this many failed deliveries in a row.
const MAX_FAILURES: i64 = 5;
/// How long a push service keeps a message for an offline device.
const TTL: Duration = Duration::from_secs(4 * 3600);
/// Push services accept 4 KB; ours stay far below.
pub const MAX_PAYLOAD: usize = 1024;

/// Hosts of the browsers' push services. The daemon only posts to these, so a
/// subscription can't make it send requests into the local network.
const PUSH_HOSTS: &[&str] = &[
    "googleapis.com",
    "google.com",
    "mozilla.com",
    "push.apple.com",
    "notify.windows.com",
];

/// A subscription as the browser's `PushSubscription.toJSON()` gives it.
#[derive(Debug, serde::Deserialize)]
pub struct NewSubscription {
    pub endpoint: String,
    pub keys: SubscriptionKeys,
}

#[derive(Debug, serde::Deserialize)]
pub struct SubscriptionKeys {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Clone)]
pub struct PushService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    key: ES256KeyPair,
    public_key: String,
    /// VAPID `sub`: how push services can reach the operator.
    contact: String,
    client: reqwest::Client,
    /// Also accept http endpoints on loopback (development and tests).
    allow_loopback: bool,
}

impl PushService {
    /// Loads the VAPID key from `key_path`, creating it on first start.
    pub fn new(store: Store, key_path: &Path, public_url: Option<&str>, allow_loopback: bool) -> anyhow::Result<Self> {
        let raw = read_or_create_key(key_path, || Ok(ES256KeyPair::generate().to_bytes()))?;
        let key = ES256KeyPair::from_bytes(&raw)
            .map_err(|e| anyhow::anyhow!("{} holds no VAPID key: {e}", key_path.display()))?;
        let public_key = B64URL.encode(key.public_key().public_key().to_bytes_uncompressed());
        let contact = match public_url {
            Some(url) if url.starts_with("https://") => url.trim_end_matches('/').to_owned(),
            _ => "mailto:stithy@localhost".to_owned(),
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("building the push client")?;
        Ok(Self {
            inner: Arc::new(Inner {
                store,
                key,
                public_key,
                contact,
                client,
                allow_loopback,
            }),
        })
    }

    /// The VAPID public key (base64url, uncompressed point) browsers subscribe with.
    pub fn public_key(&self) -> &str {
        &self.inner.public_key
    }

    pub async fn subscribe(&self, user: &User, sub: NewSubscription, user_agent: Option<&str>) -> ServiceResult<()> {
        check_endpoint(&sub.endpoint, self.inner.allow_loopback)?;
        parse_keys(&sub.keys.p256dh, &sub.keys.auth).map_err(|e| ServiceError::Invalid(e.to_string()))?;
        self.inner
            .store
            .push_subscriptions()
            .upsert(&PushSubscription {
                endpoint: sub.endpoint,
                user_id: user.id,
                p256dh: sub.keys.p256dh,
                auth: sub.keys.auth,
                user_agent: user_agent.map(|ua| ua.chars().take(200).collect()),
                created_at: now_unix(),
                last_ok_at: None,
                failures: 0,
            })
            .await?;
        Ok(())
    }

    pub async fn unsubscribe(&self, user: &User, endpoint: &str) -> ServiceResult<()> {
        if !self
            .inner
            .store
            .push_subscriptions()
            .delete_for_user(user.id, endpoint)
            .await?
        {
            return Err(ServiceError::NotFound);
        }
        Ok(())
    }

    /// Sends a test notification to all of the user's devices; returns how many got it.
    pub async fn send_test(&self, user: &User) -> ServiceResult<usize> {
        let subs = self.inner.store.push_subscriptions().list_for_user(user.id).await?;
        if subs.is_empty() {
            return Err(ServiceError::Conflict(
                "notifications are not turned on for any device".into(),
            ));
        }
        let notice = Notice {
            title: "Notifications work".into(),
            body: "Stithy will tell you here when an agent needs you.".into(),
            tag: "test".into(),
            url: "/settings/notifications".into(),
            urgent: false,
        };
        Ok(self.deliver(subs, &notice, None).await)
    }

    /// Sends a notice to the devices of these people that follow the project.
    /// To `users` of `project`; to each of them wherever, for a notice
    /// about the whole server (no project).
    pub async fn deliver_to(
        &self,
        project: Option<ProjectId>,
        users: &HashSet<UserId>,
        notice: &Notice,
        topic: Option<SessionId>,
    ) -> ServiceResult<usize> {
        let store = self.inner.store.push_subscriptions();
        let subs: Vec<_> = match project {
            Some(project) => store
                .list_for_project(project)
                .await?
                .into_iter()
                .filter(|s| users.contains(&s.user_id))
                .collect(),
            None => {
                let mut subs = Vec::new();
                for user in users {
                    subs.extend(store.list_for_user(*user).await?);
                }
                subs
            }
        };
        if subs.is_empty() {
            return Ok(0);
        }
        Ok(self.deliver(subs, notice, topic).await)
    }

    /// Sends to every subscription at once; returns how many accepted it.
    async fn deliver(&self, subs: Vec<PushSubscription>, notice: &Notice, topic: Option<SessionId>) -> usize {
        let payload = payload(notice);
        debug_assert!(payload.len() <= MAX_PAYLOAD);
        let sends = subs.iter().map(|sub| self.send(sub, &payload, notice.urgent, topic));
        futures::future::join_all(sends)
            .await
            .into_iter()
            .filter(|ok| *ok)
            .count()
    }

    async fn send(&self, sub: &PushSubscription, payload: &[u8], urgent: bool, topic: Option<SessionId>) -> bool {
        let subs = self.inner.store.push_subscriptions();
        let result = self.post(sub, payload, urgent, topic).await;
        let outcome = match result {
            Ok(status) if status.is_success() => {
                if let Err(e) = subs.mark_ok(&sub.endpoint, now_unix()).await {
                    tracing::warn!(error = %e, "recording a push delivery failed");
                }
                return true;
            }
            // The browser unsubscribed or the subscription expired.
            Ok(status) if matches!(status.as_u16(), 404 | 410) => {
                tracing::info!(status = %status, "push subscription is gone; removing it");
                subs.delete(&sub.endpoint).await.map(|_| ())
            }
            Ok(status) => {
                tracing::warn!(status = %status, "push service refused a notification");
                self.count_failure(sub).await
            }
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "sending a push notification failed");
                self.count_failure(sub).await
            }
        };
        if let Err(e) = outcome {
            tracing::warn!(error = %e, "updating a push subscription failed");
        }
        false
    }

    async fn count_failure(&self, sub: &PushSubscription) -> stithy_store::Result<()> {
        let subs = self.inner.store.push_subscriptions();
        if subs.mark_failed(&sub.endpoint).await? >= MAX_FAILURES {
            tracing::info!("push subscription keeps failing; removing it");
            subs.delete(&sub.endpoint).await?;
        }
        Ok(())
    }

    async fn post(
        &self,
        sub: &PushSubscription,
        payload: &[u8],
        urgent: bool,
        topic: Option<SessionId>,
    ) -> anyhow::Result<reqwest::StatusCode> {
        let endpoint: Uri = sub.endpoint.parse().context("bad endpoint")?;
        let (public, auth) = parse_keys(&sub.p256dh, &sub.auth)?;
        let mut request = WebPushBuilder::new(endpoint, public, auth)
            .with_valid_duration(TTL)
            .with_vapid(&self.inner.key, &self.inner.contact)
            .build(payload.to_vec())
            .map_err(|e| anyhow::anyhow!("encrypting the notification: {e}"))?;
        let headers = request.headers_mut();
        headers.insert(
            "urgency",
            HeaderValue::from_static(if urgent { "high" } else { "normal" }),
        );
        if let Some(topic) = topic {
            // A newer message for the session replaces one still waiting at the push service.
            headers.insert("topic", HeaderValue::from_str(&topic.0.simple().to_string())?);
        }
        let request = reqwest::Request::try_from(request)?;
        Ok(self.inner.client.execute(request).await?.status())
    }
}

fn payload(notice: &Notice) -> Vec<u8> {
    serde_json::to_vec(notice).expect("serializable")
}

/// Only https endpoints at the browsers' push services.
fn check_endpoint(endpoint: &str, allow_loopback: bool) -> ServiceResult<()> {
    let invalid = || ServiceError::Invalid("not a push service endpoint".into());
    let uri: Uri = endpoint.parse().map_err(|_| invalid())?;
    let host = uri.host().ok_or_else(invalid)?.to_ascii_lowercase();
    if allow_loopback && uri.scheme_str() == Some("http") && matches!(host.as_str(), "127.0.0.1" | "localhost") {
        return Ok(());
    }
    let known = PUSH_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")));
    if uri.scheme_str() != Some("https") || !known || endpoint.len() > 1024 {
        return Err(invalid());
    }
    Ok(())
}

fn parse_keys(p256dh: &str, auth: &str) -> anyhow::Result<(p256::PublicKey, Auth)> {
    let public = B64URL
        .decode(p256dh.trim_end_matches('='))
        .ok()
        .and_then(|raw| p256::PublicKey::from_sec1_bytes(&raw).ok())
        .context("p256dh is not a P-256 public key")?;
    let auth = B64URL
        .decode(auth.trim_end_matches('='))
        .ok()
        .filter(|raw| raw.len() == 16)
        .context("auth is not a 16 byte secret")?;
    let auth: [u8; 16] = auth.try_into().expect("checked length");
    Ok((public, Auth::from(auth)))
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::Mutex as StdMutex;

    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use stithy_core::Username;
    use web_push_native::jwt_simple::claims::NoCustomClaims;
    use web_push_native::jwt_simple::prelude::{ES256PublicKey, VerificationOptions};

    use super::*;

    #[test]
    fn endpoints_must_be_push_services() {
        assert!(check_endpoint("https://fcm.googleapis.com/fcm/send/abc", false).is_ok());
        assert!(check_endpoint("https://updates.push.services.mozilla.com/wpush/v2/x", false).is_ok());
        assert!(check_endpoint("https://web.push.apple.com/QK", false).is_ok());
        assert!(check_endpoint("http://fcm.googleapis.com/fcm/send/abc", false).is_err());
        assert!(check_endpoint("https://127.0.0.1/x", false).is_err());
        assert!(check_endpoint("https://evilgoogleapis.com/x", false).is_err());
        assert!(check_endpoint("https://internal.local/x", false).is_err());
        assert!(check_endpoint("http://127.0.0.1:9/x", false).is_err());
        assert!(check_endpoint("http://127.0.0.1:9/x", true).is_ok());
        assert!(check_endpoint("http://10.0.0.1/x", true).is_err());
    }

    /// What the mock push service received.
    #[derive(Default)]
    struct Received {
        requests: Vec<(HeaderMap, Vec<u8>)>,
    }

    type Mock = Arc<StdMutex<(Received, StatusCode)>>;

    async fn mock_push_service() -> (SocketAddr, Mock) {
        let state: Mock = Arc::new(StdMutex::new((Received::default(), StatusCode::CREATED)));
        let app = axum::Router::new()
            .route(
                "/push/{id}",
                axum::routing::post(
                    |State(s): State<Mock>, headers: HeaderMap, body: axum::body::Bytes| async move {
                        let mut s = s.lock().unwrap();
                        s.0.requests.push((headers, body.to_vec()));
                        s.1
                    },
                ),
            )
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (addr, state)
    }

    async fn service(store: &Store) -> PushService {
        let dir = tempfile::tempdir().unwrap().keep();
        PushService::new(
            store.clone(),
            &dir.join("vapid.key"),
            Some("https://stithy.example"),
            true,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn delivers_an_encrypted_signed_notification_and_drops_gone_subscriptions() {
        let store = stithy_store::testing::store().await;
        let user = store
            .users()
            .create(&Username::parse("ada").unwrap(), "h", false)
            .await
            .unwrap();
        let push = service(&store).await;
        let (addr, mock) = mock_push_service().await;

        // The browser's side: a key pair and an auth secret.
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).unwrap();
        let browser = p256::SecretKey::from_slice(&secret).unwrap();
        let auth = [7u8; 16];
        let endpoint = format!("http://{addr}/push/abc");
        push.subscribe(
            &user,
            NewSubscription {
                endpoint: endpoint.clone(),
                keys: SubscriptionKeys {
                    p256dh: B64URL.encode(browser.public_key().to_sec1_bytes()),
                    auth: B64URL.encode(auth),
                },
            },
            Some("test browser"),
        )
        .await
        .unwrap();

        assert_eq!(push.send_test(&user).await.unwrap(), 1);
        {
            let s = mock.lock().unwrap();
            let (headers, body) = &s.0.requests[0];
            assert_eq!(headers["content-encoding"], "aes128gcm");
            assert!(headers.contains_key("ttl"));
            // VAPID: a JWT signed with the key the browsers subscribed with.
            let vapid = headers["authorization"].to_str().unwrap();
            let (token, k) = vapid
                .strip_prefix("vapid t=")
                .and_then(|rest| rest.split_once(", k="))
                .unwrap();
            assert_eq!(k, push.public_key());
            let public = ES256PublicKey::from_bytes(&B64URL.decode(k).unwrap()).unwrap();
            let options = VerificationOptions {
                allowed_audiences: Some(["http://127.0.0.1".to_owned()].into()),
                ..Default::default()
            };
            let claims = public.verify_token::<NoCustomClaims>(token, Some(options)).unwrap();
            assert_eq!(claims.subject.as_deref(), Some("https://stithy.example"));
            // Only the browser can read it.
            let plain = web_push_native::decrypt(body.clone(), &browser, &Auth::from(auth)).unwrap();
            let notice: serde_json::Value = serde_json::from_slice(&plain).unwrap();
            assert_eq!(notice["title"], "Notifications work");
            assert_eq!(notice["url"], "/settings/notifications");
        }
        let sub = &store.push_subscriptions().list_for_user(user.id).await.unwrap()[0];
        assert!(sub.last_ok_at.is_some());

        // Failures count; a 410 removes the subscription.
        mock.lock().unwrap().1 = StatusCode::INTERNAL_SERVER_ERROR;
        assert_eq!(push.send_test(&user).await.unwrap(), 0);
        assert_eq!(
            store.push_subscriptions().list_for_user(user.id).await.unwrap()[0].failures,
            1
        );
        mock.lock().unwrap().1 = StatusCode::GONE;
        assert_eq!(push.send_test(&user).await.unwrap(), 0);
        assert!(
            store
                .push_subscriptions()
                .list_for_user(user.id)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(push.send_test(&user).await.is_err());
    }

    #[tokio::test]
    async fn keeps_its_key() {
        let store = stithy_store::testing::store().await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vapid.key");
        let make = || PushService::new(store.clone(), &path, None, false).unwrap();
        let a = make();
        assert_eq!(a.public_key(), make().public_key());
        assert_eq!(B64URL.decode(a.public_key()).unwrap().len(), 65);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
