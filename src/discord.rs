use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::http::{Request, encode_component};
use crate::json::Json;

pub const ADMIN: u128 = 1 << 3;
pub const MANAGE_GUILD: u128 = 1 << 5;
pub const ADD_REACTIONS: u128 = 1 << 6;
pub const VIEW_CHANNEL: u128 = 1 << 10;
pub const SEND_MESSAGES: u128 = 1 << 11;
pub const EMBED_LINKS: u128 = 1 << 14;
pub const ATTACH_FILES: u128 = 1 << 15;
pub const READ_HISTORY: u128 = 1 << 16;
pub const EPHEMERAL: u32 = 64;
pub const SILENT: u32 = 4096;
pub const COLOR: u32 = 13250094;

pub struct Discord {
    base: String,
    pub token: String,
    global_delay: Mutex<Option<Instant>>,
    pub cache: RwLock<Cache>,
}

#[derive(Default)]
pub struct Cache {
    pub user: Json,
    pub application: String,
    pub ready: bool,
    pub ping: Option<u128>,
    pub gateway: crate::gateway::Diagnostics,
    pub guilds: HashMap<String, Guild>,
}

#[derive(Default)]
pub struct Guild {
    pub data: Json,
    pub roles: HashMap<String, Json>,
    pub channels: HashMap<String, Json>,
    pub bot_member: Json,
}

impl Guild {
    pub fn from_gateway(data: Json, bot: &str) -> Self {
        let bot_member = data["members"]
            .array()
            .iter()
            .find(|member| member["user"]["id"].str() == bot)
            .cloned()
            .unwrap_or_default();
        let roles = by_id(data["roles"].array());
        let mut channels = by_id(data["channels"].array());
        channels.extend(by_id(data["threads"].array()));
        Self {
            roles,
            channels,
            bot_member,
            data,
        }
    }

    pub fn permissions(&self, guild: &str, user: &str, member: &Json, channel: &Json) -> u128 {
        if user == self.data["owner_id"].str() {
            return u128::MAX;
        }
        let roles: HashSet<_> = member["roles"].array().iter().map(Json::str).collect();
        let base = self
            .roles
            .get(guild)
            .map(|role| bits(&role["permissions"]))
            .unwrap_or_default();
        let mut permissions = roles
            .iter()
            .filter_map(|role| self.roles.get(*role))
            .fold(base, |current, role| current | bits(&role["permissions"]));
        if permissions & ADMIN != 0 {
            return u128::MAX;
        }
        let mut overwrite_channel = channel;
        if matches!(channel["type"].int(), 10..=12)
            && let Some(parent) = self.channels.get(channel["parent_id"].str())
        {
            overwrite_channel = parent;
        }
        let overwrites = overwrite_channel["permission_overwrites"].array();
        let mut deny = 0;
        let mut allow = 0;
        for overwrite in overwrites {
            let id = overwrite["id"].str();
            if overwrite["type"].int() != 0 {
                continue;
            }
            if id == guild {
                permissions = apply(permissions, overwrite);
            } else if roles.contains(id) {
                deny |= bits(&overwrite["deny"]);
                allow |= bits(&overwrite["allow"]);
            }
        }
        permissions = (permissions & !deny) | allow;
        if let Some(overwrite) = overwrites
            .iter()
            .find(|item| item["type"].int() == 1 && item["id"].str() == user)
        {
            permissions = apply(permissions, overwrite);
        }
        permissions
    }
}

fn apply(current: u128, overwrite: &Json) -> u128 {
    (current & !bits(&overwrite["deny"])) | bits(&overwrite["allow"])
}

fn by_id(array: &[Json]) -> HashMap<String, Json> {
    array
        .iter()
        .map(|item| (item["id"].str().to_owned(), item.clone()))
        .collect()
}

pub fn bits(value: &Json) -> u128 {
    value.str().parse().unwrap_or_default()
}
pub fn has(permissions: u128, required: u128) -> bool {
    permissions & ADMIN != 0 || permissions & required == required
}

// Return only constant labels; interaction and webhook paths embed credentials.
fn route_label(path: &str) -> &'static str {
    let (path, _) = path.split_once('?').unwrap_or((path, ""));
    let mut parts = path.trim_start_matches('/').split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("gateway"), Some("bot"), _) => "/gateway/bot",
        (Some("applications"), _, Some("commands")) => "/applications/:id/commands",
        (Some("channels"), _, Some("messages")) => {
            if parts.nth(1) == Some("reactions") {
                "/channels/:id/messages/:id/reactions"
            } else {
                "/channels/:id/messages"
            }
        }
        (Some("channels"), _, _) => "/channels/:id",
        (Some("guilds"), _, _) => "/guilds/:id",
        (Some("interactions"), _, _) => "/interactions/:id/:token/callback",
        (Some("webhooks"), _, _) => "/webhooks/:id/:token",
        (Some("users"), Some("@me"), _) => "/users/@me",
        _ => "other",
    }
}

#[derive(Clone, Copy)]
struct RequestPolicy {
    deadline: Option<Instant>,
    transport_retry: bool,
}

impl RequestPolicy {
    const DEFAULT: Self = Self {
        deadline: None,
        transport_retry: false,
    };

    fn safe_retry() -> Self {
        Self {
            deadline: Some(Instant::now() + Duration::from_secs(25)),
            transport_retry: true,
        }
    }

    fn timeout(self) -> Result<Duration, String> {
        let remaining = self
            .deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_secs(12));
        if remaining < Duration::from_millis(1) {
            return Err("HTTP 28: Discord request deadline exceeded".into());
        }
        Ok(remaining.min(Duration::from_secs(12)))
    }

    fn wait(self, duration: Duration) -> Result<(), String> {
        if let Some(deadline) = self.deadline
            && duration >= deadline.saturating_duration_since(Instant::now())
        {
            return Err("HTTP 28: Discord request deadline exceeded during rate-limit wait".into());
        }
        thread::sleep(duration);
        Ok(())
    }
}

fn message_nonce() -> Result<String, String> {
    static SALT: OnceLock<Result<u128, String>> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let salt = SALT
        .get_or_init(|| {
            use std::io::Read;
            let mut bytes = [0; 16];
            std::fs::File::open("/dev/urandom")
                .and_then(|mut file| file.read_exact(&mut bytes))
                .map_err(|_| "Không thể tạo nonce Discord an toàn".to_owned())?;
            Ok(u128::from_ne_bytes(bytes))
        })
        .as_ref()
        .map_err(Clone::clone)?;
    // A process-stable random 128-bit salt separates shards and restarts. Adding
    // a non-wrapping counter is injective within this process; base36 fits u128
    // in at most 25 characters without truncating the salt or sequence.
    // `try_update` is newer than the project's Rust 1.88 minimum.
    #[allow(deprecated)]
    let sequence = NEXT
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .map_err(|_| "Đã hết nonce Discord trong tiến trình".to_owned())?;
    let mut value = salt.wrapping_add(u128::from(sequence));
    let mut bytes = [b'0'; 25];
    let mut start = bytes.len();
    loop {
        start -= 1;
        bytes[start] = b"0123456789abcdefghijklmnopqrstuvwxyz"[(value % 36) as usize];
        value /= 36;
        if value == 0 {
            break;
        }
    }
    Ok(std::str::from_utf8(&bytes[start..]).unwrap().to_owned())
}

fn valid_nonce(value: &Json) -> bool {
    match value {
        Json::Str(value) => !value.is_empty() && value.chars().count() <= 25,
        Json::Num(value) => value.parse::<u64>().is_ok(),
        _ => false,
    }
}

impl Discord {
    pub fn new(token: &str) -> Self {
        Self {
            base: "https://discord.com/api/v10".into(),
            token: token.into(),
            global_delay: Mutex::new(None),
            cache: RwLock::new(Cache::default()),
        }
    }

    #[cfg(test)]
    pub fn test_client() -> Self {
        let mut discord = Self::new("discord-test-token");
        discord.base = "http://localhost/api/v10".into();
        discord
    }

    pub fn rest(&self, method: &str, path: &str, data: Option<Json>) -> Result<Json, String> {
        let data = data.map(|json| json.encode());
        self.request(
            method,
            path,
            data.as_deref().map(str::as_bytes),
            "application/json",
        )
    }

    pub fn upload(
        &self,
        path: &str,
        data: Json,
        filename: &str,
        file: &[u8],
    ) -> Result<Json, String> {
        let boundary = format!(
            "orenjineko-{}-{}",
            now_ms(),
            crate::store::random_index(usize::MAX)
        );
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n{}\r\n\
            --{boundary}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n",
            data.encode(),
        ).into_bytes();
        body.extend_from_slice(file);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        self.request(
            "POST",
            path,
            Some(&body),
            &format!("multipart/form-data; boundary={boundary}"),
        )
    }

    pub(crate) fn request_deadline(
        &self,
        method: &str,
        path: &str,
        data: Option<Json>,
        deadline: Instant,
    ) -> Result<Json, String> {
        let data = data.map(|json| json.encode());
        self.request_with_policy(
            method,
            path,
            data.as_deref().map(str::as_bytes),
            "application/json",
            RequestPolicy {
                deadline: Some(deadline),
                transport_retry: false,
            },
        )
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: &str,
    ) -> Result<Json, String> {
        self.request_with_policy(method, path, body, content_type, RequestPolicy::DEFAULT)
    }

    fn request_with_policy(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: &str,
        policy: RequestPolicy,
    ) -> Result<Json, String> {
        // Webhook/callback URLs contain their own credential.
        let auth = !path.starts_with("/interactions/") && !path.starts_with("/webhooks/");
        let mut headers = vec![
            concat!(
                "User-Agent: DiscordBot (https://github.com/hakolilim/orenjineko, ",
                env!("CARGO_PKG_VERSION"),
                ")"
            )
            .into(),
        ];
        if auth {
            headers.push(format!("Authorization: Bot {}", self.token));
        }
        if body.is_some() {
            headers.push(format!("Content-Type: {content_type}"));
        } else if method == "PUT" {
            headers.push("Content-Length: 0".into());
        }
        let url = format!("{}{path}", self.base);
        let started = Instant::now();
        // At most two ambiguous transport outcomes (one curl 28/56 retry).
        // Explicit 429 responses do not consume that allowance: Discord has
        // confirmed rejection, so they retain the existing five-response cap.
        // Both kinds of attempts and every wait share the policy deadline.
        let mut transport_failures = 0;
        let mut rate_limits = 0;
        let mut attempt = 0;
        loop {
            if auth {
                let wait = self
                    .global_delay
                    .lock()
                    .unwrap()
                    .map(|deadline| deadline.saturating_duration_since(Instant::now()));
                if let Some(wait) = wait {
                    policy.wait(wait)?;
                }
            }
            let timeout = policy.timeout()?;
            attempt += 1;
            let detailed = Request {
                method,
                url: &url,
                headers: &headers,
                body,
                timeout,
                redirects: false,
            }
            .send_detailed();
            let detailed = match detailed {
                Ok(response) => response,
                Err(error) => {
                    transport_failures += 1;
                    let retry = policy.transport_retry
                        && transport_failures < 2
                        && matches!(error.curl_code, Some(28 | 56))
                        && policy.timeout().is_ok();
                    eprintln!(
                        "Discord REST transport at_ms={} pid={} method={method} route={} attempt={attempt} curl_code={:?} retry={retry} elapsed_ms={} {}",
                        now_ms(),
                        std::process::id(),
                        route_label(path),
                        error.curl_code,
                        started.elapsed().as_millis(),
                        error.timings,
                    );
                    if retry {
                        continue;
                    }
                    return Err(error.to_string());
                }
            };
            let response = detailed.response;
            if response.success() {
                return response.json();
            }
            let data = response.json().unwrap_or_default();
            eprintln!(
                "Discord REST HTTP at_ms={} pid={} method={method} route={} attempt={attempt} status={} discord_code={} elapsed_ms={} {}",
                now_ms(),
                std::process::id(),
                route_label(path),
                response.code,
                data["code"].int(),
                started.elapsed().as_millis(),
                detailed.timings,
            );
            if response.code == 429 {
                rate_limits += 1;
                let retry_after = data["retry_after"]
                    .decimal()
                    .filter(|seconds| seconds.is_finite());
                let global = data["global"].bool();
                let duration =
                    Duration::from_secs_f64(retry_after.unwrap_or(1.0).clamp(0.05, 60.0));
                let retry_ms = (rate_limits < 5).then_some(duration.as_millis());
                eprintln!(
                    "Discord REST 429 at_ms={} pid={} method={method} route={} global={global} attempt={attempt} retry_after_s={retry_after:?} retry_ms={retry_ms:?}",
                    now_ms(),
                    std::process::id(),
                    route_label(path),
                );
                if auth && global {
                    let mut delay = self.global_delay.lock().unwrap();
                    let until = Instant::now() + duration;
                    *delay = Some(delay.unwrap_or(until).max(until));
                }
                if rate_limits < 5 {
                    policy.wait(duration)?;
                    continue;
                }
            }
            return Err(format!(
                "Discord {method}: HTTP {} code={} {}",
                response.code,
                data["code"].int(),
                data["message"].str()
            ));
        }
    }

    pub fn send(&self, channel: &str, data: Json) -> Result<Json, String> {
        let policy = RequestPolicy::safe_retry();
        let mut data = safe_message(data);
        if !valid_nonce(&data["nonce"]) {
            data["nonce"] = message_nonce()?.into();
        }
        data["enforce_nonce"] = true.into();
        let body = data.encode();
        self.request_with_policy(
            "POST",
            &format!("/channels/{channel}/messages"),
            Some(body.as_bytes()),
            "application/json",
            policy,
        )
    }

    pub fn react(&self, channel: &str, message: &str, emoji: &str) -> Result<(), String> {
        let emoji = emoji
            .trim()
            .trim_matches(['<', '>'])
            .trim_start_matches("a:")
            .trim_start_matches(':');
        let emoji = encode_component(emoji);
        self.request_with_policy(
            "PUT",
            &format!("/channels/{channel}/messages/{message}/reactions/{emoji}/@me"),
            None,
            "application/json",
            RequestPolicy::safe_retry(),
        )?;
        Ok(())
    }

    pub fn channel(&self, guild: &str, channel: &str) -> Option<Json> {
        self.cache
            .read()
            .unwrap()
            .guilds
            .get(guild)?
            .channels
            .get(channel)
            .cloned()
    }

    pub fn guild_name(&self, guild: &str) -> String {
        self.cache
            .read()
            .unwrap()
            .guilds
            .get(guild)
            .and_then(|guild| guild.data["name"].opt_str())
            .unwrap_or("Máy chủ")
            .to_owned()
    }

    pub fn bot_permissions(&self, guild_id: &str, channel: &Json) -> Result<u128, String> {
        let bot_id = self.cache.read().unwrap().user["id"].str().to_owned();
        let cached = self
            .cache
            .read()
            .unwrap()
            .guilds
            .get(guild_id)
            .map(|guild| guild.bot_member.clone());
        let member = match cached {
            Some(member) if !member.is_null() => member,
            _ => self.rest("GET", &format!("/guilds/{guild_id}/members/{bot_id}"), None)?,
        };
        let cache = self.cache.read().unwrap();
        let guild = cache
            .guilds
            .get(guild_id)
            .ok_or("Máy chủ chưa có trong bộ nhớ Discord")?;
        Ok(guild.permissions(guild_id, &bot_id, &member, channel))
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::test_support::{Reply, mock};

    #[test]
    fn generated_nonces_are_unique_base36_values_within_discord_length_limit() {
        let nonces: HashSet<_> = (0..1024).map(|_| message_nonce().unwrap()).collect();
        assert_eq!(nonces.len(), 1024);
        for nonce in nonces {
            assert!(!nonce.is_empty() && nonce.len() <= 25);
            assert!(u128::from_str_radix(&nonce, 36).is_ok());
        }
    }

    #[test]
    fn send_retries_once_with_the_same_enforced_nonce_and_safe_mentions() {
        let discord = Discord::test_client();
        let path = "/api/v10/channels/c/messages";
        let (result, received) = mock(
            vec![
                Reply::transport_error("POST", path, 28),
                Reply::json("POST", path, 200, json!({"id": "m"})),
            ],
            || discord.send("c", json!({"content": "hello"})),
        );
        assert_eq!(result.unwrap()["id"].str(), "m");
        assert_eq!(received.len(), 2);
        assert_eq!(received[0].body, received[1].body);
        assert!(valid_nonce(&received[0].body["nonce"]));
        assert!(received[0].body["nonce"].str().len() <= 25);
        assert!(received[0].body["enforce_nonce"].bool());
        assert_eq!(received[0].body["allowed_mentions"]["parse"], json!([]));
        assert!(
            received
                .iter()
                .all(|request| request.timeout <= Duration::from_secs(12))
        );
    }

    #[test]
    fn nonce_is_unique_per_call_and_preserves_valid_supplied_values() {
        let discord = Discord::test_client();
        let path = "/api/v10/channels/c/messages";
        let (_, received) = mock(
            (0..4)
                .map(|_| Reply::json("POST", path, 200, Json::Null))
                .collect(),
            || {
                discord.send("c", json!({})).unwrap();
                discord.send("c", json!({"nonce": ""})).unwrap();
                discord.send("c", json!({"nonce": "caller-nonce"})).unwrap();
                discord.send("c", json!({"nonce": 123})).unwrap();
            },
        );
        assert_ne!(received[0].body["nonce"], received[1].body["nonce"]);
        assert_eq!(received[2].body["nonce"].str(), "caller-nonce");
        assert_eq!(received[3].body["nonce"], json!(123));
        assert!(!valid_nonce(&json!("01234567890123456789012345")));
    }

    #[test]
    fn send_stops_after_two_transport_failures_and_does_not_retry_other_codes() {
        let discord = Discord::test_client();
        let path = "/api/v10/channels/c/messages";
        let (result, received) = mock(
            vec![
                Reply::transport_error("POST", path, 56),
                Reply::transport_error("POST", path, 28),
            ],
            || discord.send("c", json!({})),
        );
        assert!(result.unwrap_err().starts_with("HTTP 28:"));
        assert_eq!(received.len(), 2);
        let (result, received) = mock(vec![Reply::transport_error("POST", path, 7)], || {
            discord.send("c", json!({}))
        });
        assert!(result.unwrap_err().starts_with("HTTP 7:"));
        assert_eq!(received.len(), 1);
    }

    #[test]
    fn reaction_retries_receive_failure_with_an_empty_put() {
        let discord = Discord::test_client();
        let path = "/api/v10/channels/c/messages/m/reactions/hello/@me";
        let (result, received) = mock(
            vec![
                Reply::transport_error("PUT", path, 56),
                Reply::empty("PUT", path),
            ],
            || discord.react("c", "m", "hello"),
        );
        result.unwrap();
        assert_eq!(received.len(), 2);
        assert!(
            received
                .iter()
                .all(|request| request.headers.contains(&"Content-Length: 0".into()))
        );
    }

    #[test]
    fn arbitrary_post_and_upload_are_not_transport_retried() {
        let discord = Discord::test_client();
        let path = "/api/v10/webhooks/app/secret";
        let (result, received) = mock(vec![Reply::transport_error("POST", path, 28)], || {
            discord.rest("POST", "/webhooks/app/secret", Some(json!({})))
        });
        assert!(result.is_err());
        assert_eq!(received.len(), 1);
        let (result, received) = mock(vec![Reply::transport_error("POST", path, 56)], || {
            discord.upload("/webhooks/app/secret", json!({}), "file.png", b"png")
        });
        assert!(result.is_err());
        assert_eq!(received.len(), 1);
        assert!(!received[0].raw_body.is_empty());
    }

    #[test]
    fn callback_and_webhook_bypass_global_gate_and_authorization() {
        let discord = Discord::test_client();
        *discord.global_delay.lock().unwrap() = Some(Instant::now() + Duration::from_secs(60));
        for path in ["/interactions/id/secret/callback", "/webhooks/app/secret"] {
            let (result, received) = mock(
                vec![Reply::empty("POST", format!("/api/v10{path}"))],
                || {
                    discord.request_deadline(
                        "POST",
                        path,
                        Some(json!({})),
                        Instant::now() + Duration::from_millis(200),
                    )
                },
            );
            result.unwrap();
            assert!(received[0].timeout <= Duration::from_millis(200));
            assert!(
                !received[0]
                    .headers
                    .iter()
                    .any(|header| header.starts_with("Authorization:"))
            );
        }
    }

    #[test]
    fn callback_deadline_bounds_429_wait_and_does_not_retry_transport_failure() {
        let discord = Discord::test_client();
        let path = "/api/v10/interactions/id/secret/callback";
        let (result, received) = mock(
            vec![Reply::json(
                "POST",
                path,
                429,
                json!({"retry_after": 60, "global": true}),
            )],
            || {
                discord.request_deadline(
                    "POST",
                    "/interactions/id/secret/callback",
                    None,
                    Instant::now() + Duration::from_millis(100),
                )
            },
        );
        assert!(result.unwrap_err().starts_with("HTTP 28:"));
        assert_eq!(received.len(), 1);
        assert!(discord.global_delay.lock().unwrap().is_none());
        let (result, received) = mock(vec![Reply::transport_error("POST", path, 28)], || {
            discord.request_deadline(
                "POST",
                "/interactions/id/secret/callback",
                None,
                Instant::now() + Duration::from_millis(100),
            )
        });
        assert!(result.is_err());
        assert_eq!(received.len(), 1);
    }

    #[test]
    fn deadline_includes_global_wait_and_all_transport_attempts() {
        let discord = Discord::test_client();
        *discord.global_delay.lock().unwrap() = Some(Instant::now() + Duration::from_secs(60));
        let (result, received) = mock(vec![], || discord.send("c", json!({})));
        assert!(result.unwrap_err().starts_with("HTTP 28:"));
        assert!(received.is_empty());
        *discord.global_delay.lock().unwrap() = None;
        let path = "/api/v10/channels/c/messages";
        let (result, received) = mock(
            vec![
                Reply::transport_error("POST", path, 28).delayed(Duration::from_millis(20)),
                Reply::json("POST", path, 200, Json::Null),
            ],
            || {
                discord.request_with_policy(
                    "POST",
                    "/channels/c/messages",
                    None,
                    "application/json",
                    RequestPolicy {
                        deadline: Some(Instant::now() + Duration::from_millis(200)),
                        transport_retry: true,
                    },
                )
            },
        );
        result.unwrap();
        assert!(received[1].timeout < received[0].timeout);
        assert!(received[1].timeout <= Duration::from_millis(180));
    }

    #[test]
    fn explicit_429_retries_share_the_nonce_and_leave_one_transport_retry() {
        let discord = Discord::test_client();
        let path = "/api/v10/channels/c/messages";
        let (result, received) = mock(
            vec![
                Reply::transport_error("POST", path, 28),
                Reply::json(
                    "POST",
                    path,
                    429,
                    json!({"retry_after": (Json::Num("0.05".into()))}),
                ),
                Reply::json("POST", path, 200, json!({"id": "m"})),
            ],
            || discord.send("c", json!({"content": "hello"})),
        );
        assert_eq!(result.unwrap()["id"].str(), "m");
        assert_eq!(received.len(), 3);
        assert!(received.windows(2).all(|pair| pair[0].body == pair[1].body));
    }

    #[test]
    fn send_rate_limit_wait_cannot_exceed_the_total_25_second_budget() {
        let discord = Discord::test_client();
        let (result, received) = mock(
            vec![Reply::json(
                "POST",
                "/api/v10/channels/c/messages",
                429,
                json!({"retry_after": 60, "global": true}),
            )],
            || discord.send("c", json!({})),
        );
        assert!(result.unwrap_err().starts_with("HTTP 28:"));
        assert_eq!(received.len(), 1);
        assert!(discord.global_delay.lock().unwrap().is_some());
    }

    #[test]
    fn expired_deadline_never_starts_a_request() {
        let discord = Discord::test_client();
        let (result, received) = mock(vec![], || {
            discord.request_deadline(
                "POST",
                "/interactions/id/secret/callback",
                None,
                Instant::now(),
            )
        });
        assert!(result.unwrap_err().starts_with("HTTP 28:"));
        assert!(received.is_empty());
    }

    #[test]
    fn http_errors_preserve_discord_code_without_transport_retry() {
        let discord = Discord::test_client();
        let (result, received) = mock(
            vec![Reply::json(
                "POST",
                "/api/v10/channels/c/messages",
                400,
                json!({"code": 40060, "message": "Already acknowledged"}),
            )],
            || discord.send("c", json!({})),
        );
        assert!(result.unwrap_err().contains("HTTP 400 code=40060"));
        assert_eq!(received.len(), 1);
    }
}

pub fn safe_message(mut data: Json) -> Json {
    data["allowed_mentions"] = json!({"parse": [], "replied_user": false});
    data
}

/// Initial callback outcomes are deliberately not represented by a boolean.
/// An uncertain transport result must never be retried as a new callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckState {
    Unattempted,
    Attempted,
    Deferred,
    Component,
    Completed,
    Terminal,
    Unknown,
}

pub struct Interaction<'a> {
    pub discord: &'a Discord,
    pub data: Json,
    pub received_at: Instant,
    pub deadline: Instant,
    state: std::cell::Cell<AckState>,
    private: bool,
}

impl<'a> Interaction<'a> {
    #[cfg(test)]
    pub fn new(discord: &'a Discord, data: Json) -> Self {
        let received_at = Instant::now();
        Self::received(
            discord,
            data,
            received_at,
            received_at + Duration::from_millis(2500),
            AckState::Unattempted,
            false,
        )
    }

    pub fn received(
        discord: &'a Discord,
        data: Json,
        received_at: Instant,
        deadline: Instant,
        state: AckState,
        private: bool,
    ) -> Self {
        Self {
            discord,
            data,
            received_at,
            deadline,
            state: std::cell::Cell::new(state),
            private,
        }
    }

    pub fn state(&self) -> AckState {
        self.state.get()
    }

    pub fn into_parts(self) -> (Json, AckState, bool) {
        (self.data, self.state.get(), self.private)
    }

    pub fn guild(&self) -> &str {
        self.data["guild_id"].str()
    }

    pub fn channel(&self) -> &str {
        self.data["channel_id"]
            .opt_str()
            .unwrap_or(self.data["channel"]["id"].str())
    }

    pub fn user(&self) -> &Json {
        if self.data["member"]["user"].is_null() {
            &self.data["user"]
        } else {
            &self.data["member"]["user"]
        }
    }

    pub fn option(&self, name: &str) -> &Json {
        self.data["data"]["options"]
            .array()
            .iter()
            .find(|option| option["name"].str() == name)
            .map(|option| &option["value"])
            .unwrap_or(&Json::Null)
    }

    pub fn can_manage(&self) -> bool {
        has(bits(&self.data["member"]["permissions"]), MANAGE_GUILD)
    }

    pub fn callback(&mut self, kind: u32, payload: Json) -> Result<(), String> {
        if self.state() != AckState::Unattempted {
            return Err("Interaction initial callback already attempted".into());
        }
        if Instant::now() >= self.deadline {
            self.state.set(AckState::Terminal);
            return Err("Interaction initial callback deadline expired".into());
        }
        self.state.set(AckState::Attempted);
        let id = self.data["id"].str();
        let token = self.data["token"].str();
        let result = self.discord.request_deadline(
            "POST",
            &format!("/interactions/{id}/{token}/callback"),
            Some(json!({"type": kind, "data": payload})),
            self.deadline,
        );
        match result {
            Ok(_) => {
                self.state.set(match kind {
                    5 => AckState::Deferred,
                    6 => AckState::Component,
                    _ => AckState::Completed,
                });
                Ok(())
            }
            Err(error) => {
                self.state.set(
                    if error.contains("10062")
                        || error.contains("40060")
                        || Instant::now() >= self.deadline
                    {
                        AckState::Terminal
                    } else {
                        AckState::Unknown
                    },
                );
                Err(error)
            }
        }
    }

    pub fn reply(&mut self, data: Json) -> Result<(), String> {
        let private = data["flags"].int() & i64::from(EPHEMERAL) != 0;
        if self.state() == AckState::Deferred {
            if private && !self.private {
                return self.private_result(data);
            }
            return self.edit(data);
        }
        if matches!(self.state(), AckState::Completed | AckState::Component) {
            return self.follow(data);
        }
        self.private = private;
        self.callback(4, safe_message(data))
    }

    pub fn text(&mut self, text: impl Into<Json>, private: bool) -> Result<(), String> {
        self.reply(
            json!({"content": (text.into()), "flags": (if private { EPHEMERAL } else { 0 })}),
        )
    }

    pub fn defer(&mut self, private: bool) -> Result<(), String> {
        self.private = private;
        self.callback(5, json!({"flags": (if private { EPHEMERAL } else { 0 })}))
    }

    fn webhook(&self) -> String {
        format!(
            "/webhooks/{}/{}",
            self.data["application_id"].str(),
            self.data["token"].str()
        )
    }

    pub fn edit(&self, data: Json) -> Result<(), String> {
        if !matches!(self.state(), AckState::Deferred | AckState::Completed) {
            return Err("Interaction has no editable original response".into());
        }
        self.discord.rest(
            "PATCH",
            &format!("{}/messages/@original", self.webhook()),
            Some(safe_message(data)),
        )?;
        self.state.set(AckState::Completed);
        Ok(())
    }

    /// Complete a public loading response before sending private validation errors.
    /// Discord can otherwise treat the first followup as an edit and ignore flags.
    fn private_result(&self, mut data: Json) -> Result<(), String> {
        self.edit(json!({"content": "Đã xử lý yêu cầu.", "embeds": [], "components": []}))?;
        data["flags"] = EPHEMERAL.into();
        self.follow(data)?;
        self.discord.rest(
            "DELETE",
            &format!("{}/messages/@original", self.webhook()),
            None,
        )?;
        Ok(())
    }

    pub fn edit_text(&self, text: impl Into<Json>) -> Result<(), String> {
        self.edit(json!({"content": (text.into())}))
    }

    pub fn follow(&self, data: Json) -> Result<(), String> {
        if !matches!(
            self.state(),
            AckState::Deferred | AckState::Completed | AckState::Component
        ) {
            return Err("Interaction has not been acknowledged".into());
        }
        self.discord
            .rest("POST", &self.webhook(), Some(self.follow_data(data)))?;
        Ok(())
    }

    fn follow_data(&self, mut data: Json) -> Json {
        if self.private {
            data["flags"] = EPHEMERAL.into();
        }
        safe_message(data)
    }

    pub fn follow_file(&self, mut data: Json, bytes: &[u8]) -> Result<(), String> {
        data["attachments"] = json!([{"id": 0, "filename": "ai-latex.png"}]);
        self.discord.upload(
            &self.webhook(),
            self.follow_data(data),
            "ai-latex.png",
            bytes,
        )?;
        Ok(())
    }

    pub fn error(&mut self) {
        const ERROR: &str = "Đã xảy ra lỗi khi thực thi lệnh. Vui lòng thử lại.";
        let result = match self.state() {
            AckState::Unattempted => self.text(ERROR, true),
            AckState::Deferred if self.private => self.edit_text(ERROR),
            AckState::Deferred => self.private_result(json!({"content": ERROR})),
            AckState::Component | AckState::Completed => {
                self.follow(json!({"content": ERROR, "flags": EPHEMERAL}))
            }
            // The request may already have reached Discord. Never try another initial response.
            AckState::Attempted | AckState::Terminal | AckState::Unknown => return,
        };
        if let Err(error) = result {
            eprintln!("Gửi lỗi Discord: {error}");
        }
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use crate::test_support::{Reply, mock};

    fn data() -> Json {
        json!({"id": "interaction", "token": "token", "application_id": "app"})
    }

    fn callback(status: u16, body: Json) -> Reply {
        Reply::json(
            "POST",
            "/api/v10/interactions/interaction/token/callback",
            status,
            body,
        )
    }

    #[test]
    fn terminal_callback_codes_never_send_a_second_initial_response() {
        let discord = Discord::test_client();
        for code in [10062, 40060] {
            let (_, requests) = mock(vec![callback(400, json!({"code": code}))], || {
                let mut event = Interaction::new(&discord, data());
                assert!(event.defer(false).is_err());
                assert_eq!(event.state(), AckState::Terminal);
                assert!(event.callback(4, json!({"content": "retry"})).is_err());
                event.error();
            });
            assert_eq!(requests.len(), 1);
        }
    }

    #[test]
    fn transport_timeout_never_replays_the_initial_callback() {
        let discord = Discord::test_client();
        let (_, requests) = mock(
            vec![Reply::transport_error(
                "POST",
                "/api/v10/interactions/interaction/token/callback",
                28,
            )],
            || {
                let mut event = Interaction::new(&discord, data());
                assert!(event.defer(false).unwrap_err().starts_with("HTTP 28:"));
                assert_eq!(event.state(), AckState::Unknown);
                assert!(event.callback(4, json!({"content": "retry"})).is_err());
                assert!(
                    event
                        .follow(json!({"content": "not acknowledged"}))
                        .is_err()
                );
                event.error();
            },
        );
        assert_eq!(requests.len(), 1);
        assert!(requests[0].timeout <= Duration::from_millis(2500));
    }

    #[test]
    fn ambiguous_callback_result_never_replays_or_reports_success() {
        let discord = Discord::test_client();
        // A successful HTTP response with a malformed body is also uncertain:
        // Discord may have accepted the callback before the response was corrupted.
        let mut reply = callback(200, Json::Null);
        reply.body = b"not json".to_vec();
        let (_, requests) = mock(vec![reply], || {
            let mut event = Interaction::new(&discord, data());
            assert!(event.defer(false).is_err());
            assert_eq!(event.state(), AckState::Unknown);
            assert!(event.callback(4, json!({})).is_err());
            assert!(event.edit_text("not acknowledged").is_err());
            event.error();
        });
        assert_eq!(requests.len(), 1);
    }

    #[test]
    fn private_deferred_failure_completes_loading_using_original_edit() {
        let discord = Discord::test_client();
        let (_, requests) = mock(
            vec![
                callback(204, Json::Null),
                Reply::empty("PATCH", "/api/v10/webhooks/app/token/messages/@original"),
            ],
            || {
                let mut event = Interaction::new(&discord, data());
                event.defer(true).unwrap();
                assert_eq!(event.state(), AckState::Deferred);
                event.error();
                assert_eq!(event.state(), AckState::Completed);
            },
        );
        assert_eq!(requests.len(), 2);
        assert!(requests[1].body["content"].str().contains("lỗi"));
    }

    #[test]
    fn public_deferred_failure_completes_original_before_private_followup() {
        let discord = Discord::test_client();
        let (_, requests) = mock(
            vec![
                callback(204, Json::Null),
                Reply::empty("PATCH", "/api/v10/webhooks/app/token/messages/@original"),
                Reply::empty("POST", "/api/v10/webhooks/app/token"),
                Reply::empty("DELETE", "/api/v10/webhooks/app/token/messages/@original"),
            ],
            || {
                let mut event = Interaction::new(&discord, data());
                event.defer(false).unwrap();
                event.error();
                assert_eq!(event.state(), AckState::Completed);
            },
        );
        assert!(!requests[1].body["content"].str().contains("lỗi"));
        assert!(requests[2].body["content"].str().contains("lỗi"));
        assert_eq!(requests[2].body["flags"].int(), 64);
    }

    #[test]
    fn component_ack_cannot_edit_original_even_when_erroring() {
        let discord = Discord::test_client();
        let (_, requests) = mock(
            vec![
                callback(204, Json::Null),
                Reply::empty("POST", "/api/v10/webhooks/app/token"),
            ],
            || {
                let mut event = Interaction::new(&discord, data());
                event.callback(6, json!({})).unwrap();
                assert!(event.edit_text("would corrupt shared message").is_err());
                event.error();
            },
        );
        assert_eq!(requests[0].body["type"].int(), 6);
        assert_eq!(requests[1].body["flags"].int(), 64);
    }
}

pub fn field(name: &str, value: impl Into<Json>, inline: bool) -> Json {
    json!({"name": name, "value": (value.into()), "inline": inline})
}

pub fn embed(fields: Vec<Json>) -> Json {
    json!({"color": COLOR, "fields": fields})
}

pub fn display_name<'a>(user: &'a Json, member: &'a Json) -> &'a str {
    member["nick"]
        .opt_str()
        .or_else(|| user["global_name"].opt_str())
        .unwrap_or(user["username"].str())
}

pub fn avatar(user: &Json) -> String {
    let id = user["id"].str();
    if let Some(hash) = user["avatar"].opt_str() {
        return format!(
            "https://cdn.discordapp.com/avatars/{id}/{hash}.{}?size=128",
            if hash.starts_with("a_") { "gif" } else { "png" }
        );
    }
    let index = user["discriminator"]
        .str()
        .parse::<u64>()
        .ok()
        .filter(|value| *value > 0)
        .map(|value| value % 5)
        .unwrap_or_else(|| (id.parse::<u64>().unwrap_or_default() >> 22) % 6);
    format!("https://cdn.discordapp.com/embed/avatars/{index}.png")
}

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

pub fn snowflake_ms(id: &str) -> u128 {
    (id.parse::<u128>().unwrap_or_default() >> 22) + 1_420_070_400_000
}

pub fn clip(text: &str, max: usize) -> &str {
    let mut length = 0;
    for (index, character) in text.char_indices() {
        length += character.len_utf16();
        if length > max {
            return &text[..index];
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{Reply, mock};

    #[test]
    fn retries_a_global_429_and_tracks_the_global_deadline() {
        let discord = Discord::test_client();
        let (result, received) = mock(
            vec![
                Reply::json(
                    "GET",
                    "/api/v10/gateway/bot",
                    429,
                    json!({"retry_after": (Json::Num("0.05".into())), "global": true}),
                ),
                Reply::json(
                    "GET",
                    "/api/v10/gateway/bot",
                    200,
                    json!({"url": "wss://gateway.example"}),
                ),
            ],
            || discord.rest("GET", "/gateway/bot", None),
        );
        assert_eq!(result.unwrap()["url"].str(), "wss://gateway.example");
        assert_eq!(received.len(), 2);
        assert!(discord.global_delay.lock().unwrap().is_some());
    }

    #[test]
    fn repeated_route_429s_stop_after_five_attempts_without_setting_a_global_deadline() {
        let discord = Discord::test_client();
        let (result, received) = mock(
            (0..5)
                .map(|_| {
                    Reply::json(
                        "GET",
                        "/api/v10/channels/123",
                        429,
                        json!({"retry_after": (Json::Num("0.05".into()))}),
                    )
                })
                .collect(),
            || discord.rest("GET", "/channels/123", None),
        );
        assert!(result.unwrap_err().contains("HTTP 429"));
        assert_eq!(received.len(), 5);
        assert!(discord.global_delay.lock().unwrap().is_none());
    }

    #[test]
    fn rate_limit_labels_do_not_include_credentials_or_query_parameters() {
        assert_eq!(
            route_label("/interactions/123/secret/callback?with_response=true"),
            "/interactions/:id/:token/callback"
        );
        assert_eq!(
            route_label("/webhooks/123/secret/messages/@original"),
            "/webhooks/:id/:token"
        );
        assert_eq!(
            route_label("/channels/123/messages/456/reactions/emoji/@me"),
            "/channels/:id/messages/:id/reactions"
        );
        assert_eq!(route_label("/secret/token"), "other");
    }

    #[test]
    fn permissions_apply_everyone_combined_roles_then_member() {
        let mut guild = Guild::default();
        guild.roles.insert(
            "guild".into(),
            json!({"permissions": (VIEW_CHANNEL.to_string())}),
        );
        guild.roles.insert(
            "red".into(),
            json!({"permissions": (SEND_MESSAGES.to_string())}),
        );
        let channel = json!({"permission_overwrites": [
            {"id": "guild", "type": 0, "deny": (SEND_MESSAGES.to_string()), "allow": "0"},
            {"id": "red", "type": 0, "deny": "0", "allow": (SEND_MESSAGES.to_string())},
            {"id": "user", "type": 1, "deny": (VIEW_CHANNEL.to_string()), "allow": "0"}
        ]});
        assert_eq!(
            guild.permissions("guild", "user", &json!({"roles": ["red"]}), &channel),
            SEND_MESSAGES
        );
    }
}
