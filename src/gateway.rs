use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::discord::{Guild, now_ms};
use crate::json::Json;
use crate::websocket::{ConnectError, Event, WebSocket};
use crate::{App, SHUTDOWN, ai, commands, game};

const INTENTS: u32 = (1 << 0) | (1 << 9) | (1 << 15);
const DEFAULT_GATEWAY: &str = "wss://gateway.discord.gg";
/// Shards whose `shard_id % max_concurrency` match may only IDENTIFY once per this period.
const IDENTIFY_SPACING: Duration = Duration::from_secs(5);

struct Workers {
    messages: Vec<SyncSender<Json>>,
    mentions: Vec<SyncSender<Json>>,
    interactions: Vec<SyncSender<commands::ReceivedInteraction>>,
    ai: Vec<SyncSender<commands::ReceivedInteraction>>,
    autocomplete: Vec<SyncSender<commands::ReceivedInteraction>>,
    threads: Vec<JoinHandle<()>>,
    shard_count: u64,
}

/// Discord gives a guild to shard `(id >> 22) % shard_count`, so on one shard every guild
/// has the same remainder modulo `shard_count`. Taking `% workers` of that directly would send
/// all guilds to a single worker whenever `shard_count` is a multiple of the pool size.
/// Dividing the remainder out first spreads them over the whole pool, and one guild still always
/// maps to the same worker so its messages are handled in order.
fn worker_index(guild: u64, shard_count: u64, workers: usize) -> usize {
    ((guild >> 22) / shard_count.max(1) % workers as u64) as usize
}

impl Workers {
    fn new(app: &Arc<App>) -> Self {
        let mut threads = Vec::new();
        let messages = workers(app, 8, 128, game::message, &mut threads);
        let mentions = workers(app, 4, 4, ai::message, &mut threads);
        let interactions = interaction_workers(app, 8, 16, &mut threads);
        let ai = interaction_workers(app, 4, 4, &mut threads);
        let autocomplete = autocomplete_workers(app, &mut threads);
        Self {
            messages,
            mentions,
            interactions,
            ai,
            autocomplete,
            threads,
            shard_count: u64::from(app.config.shard_count),
        }
    }

    fn message(&self, app: &App, data: Json) {
        if data["author"]["bot"].bool()
            || !data["webhook_id"].str().is_empty()
            || data["guild_id"].str().is_empty()
        {
            return;
        }
        let mentioned = {
            let cache = app.discord.cache.read().unwrap();
            ai::mention_question(&data, cache.user["id"].str()).is_some()
        };
        if mentioned {
            let mut job = data;
            let start = crate::store::random_index(self.mentions.len());
            for channel in self
                .mentions
                .iter()
                .cycle()
                .skip(start)
                .take(self.mentions.len())
            {
                match channel.try_send(job) {
                    Ok(()) => return,
                    Err(TrySendError::Full(value) | TrySendError::Disconnected(value)) => {
                        job = value
                    }
                }
            }
            queue_drop(app, "ai_mention");
            return;
        }
        let id = data["guild_id"].str().parse::<u64>().unwrap_or_default();
        let channel = &self.messages[worker_index(id, self.shard_count, self.messages.len())];
        if channel.try_send(data).is_err() {
            queue_drop(app, "message");
        }
    }

    fn interaction(&self, app: &App, data: Json) {
        let mut job = commands::ReceivedInteraction::new(data);
        let pool = if job.is_autocomplete() {
            &self.autocomplete
        } else if job.is_ai() {
            &self.ai
        } else {
            &self.interactions
        };
        let start = crate::store::random_index(pool.len());
        for channel in pool.iter().cycle().skip(start).take(pool.len()) {
            match channel.try_send(job) {
                Ok(()) => return,
                Err(TrySendError::Full(value) | TrySendError::Disconnected(value)) => job = value,
            }
        }
        queue_drop(app, "interaction_admission");
    }

    fn join(self) {
        drop((
            self.messages,
            self.mentions,
            self.interactions,
            self.ai,
            self.autocomplete,
        ));
        for worker in self.threads {
            let _ = worker.join();
        }
    }
}

/// Counts both queued and executing jobs. A reservation is owned until execution
/// finishes (or an ACK/enqueue fails), so no successfully deferred job loses its slot.
struct Reservation(Arc<AtomicUsize>);
impl Reservation {
    fn acquire(used: &Arc<AtomicUsize>, limit: usize) -> Option<Self> {
        let mut current = used.load(Ordering::Acquire);
        loop {
            if current >= limit {
                return None;
            }
            match used.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self(Arc::clone(used))),
                Err(actual) => current = actual,
            }
        }
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Execution {
    send: SyncSender<(commands::PreparedInteraction, Reservation)>,
    used: Arc<AtomicUsize>,
    limit: usize,
}

fn interaction_workers(
    app: &Arc<App>,
    size: usize,
    capacity: usize,
    threads: &mut Vec<JoinHandle<()>>,
) -> Vec<SyncSender<commands::ReceivedInteraction>> {
    let execution: Vec<Execution> = (0..size)
        .map(|_| {
            let (send, receive) =
                sync_channel::<(commands::PreparedInteraction, Reservation)>(capacity);
            let worker_app = Arc::clone(app);
            threads.push(thread::spawn(move || {
                while let Ok((job, _reservation)) = receive.recv() {
                    if SHUTDOWN.load(Ordering::Relaxed) {
                        break;
                    }
                    commands::execute(&worker_app, job);
                }
            }));
            Execution {
                send,
                used: Arc::new(AtomicUsize::new(0)),
                limit: capacity,
            }
        })
        .collect();
    let execution = Arc::new(execution);
    (0..size)
        .map(|_| {
            let (send, receive) = sync_channel::<commands::ReceivedInteraction>(capacity);
            let execution = Arc::clone(&execution);
            let app = Arc::clone(app);
            threads.push(thread::spawn(move || {
                while let Ok(job) = receive.recv() {
                    if SHUTDOWN.load(Ordering::Relaxed) {
                        break;
                    }
                    admit(&app, &execution, job);
                }
            }));
            send
        })
        .collect()
}

fn admit(app: &Arc<App>, execution: &[Execution], job: commands::ReceivedInteraction) {
    if job.expired() {
        queue_drop(app, "interaction_expired");
        return;
    }
    // Prefer idle/shorter workers instead of a random worker's long FIFO.
    let mut candidates: Vec<_> = execution.iter().collect();
    candidates.sort_by_key(|worker| worker.used.load(Ordering::Acquire));
    let reserved = candidates.into_iter().find_map(|worker| {
        Reservation::acquire(&worker.used, worker.limit).map(|permit| (worker, permit))
    });
    let Some((worker, permit)) = reserved else {
        commands::busy(app, job);
        return;
    };
    if let Some(prepared) = commands::prepare(app, job) {
        // Reservation guarantees capacity; only shutdown/disconnection can fail.
        if worker.send.try_send((prepared, permit)).is_err() {
            queue_drop(app, "interaction_execution");
        }
    }
}

fn autocomplete_workers(
    app: &Arc<App>,
    threads: &mut Vec<JoinHandle<()>>,
) -> Vec<SyncSender<commands::ReceivedInteraction>> {
    (0..2)
        .map(|_| {
            let (send, receive) = sync_channel::<commands::ReceivedInteraction>(8);
            let app = Arc::clone(app);
            threads.push(thread::spawn(move || {
                while let Ok(job) = receive.recv() {
                    if SHUTDOWN.load(Ordering::Relaxed) {
                        break;
                    }
                    // Autocomplete is a final type-8 callback and never enters execution.
                    let _ = commands::prepare(&app, job);
                }
            }));
            send
        })
        .collect()
}

fn workers(
    app: &Arc<App>,
    size: usize,
    capacity: usize,
    handle: fn(&Arc<App>, Json),
    threads: &mut Vec<JoinHandle<()>>,
) -> Vec<SyncSender<Json>> {
    (0..size)
        .map(|_| {
            let app = Arc::clone(app);
            let (send, receive) = sync_channel(capacity);
            threads.push(thread::spawn(move || {
                while let Ok(data) = receive.recv() {
                    if SHUTDOWN.load(Ordering::Relaxed) {
                        break;
                    }
                    handle(&app, data);
                }
            }));
            send
        })
        .collect()
}

#[derive(Default)]
struct Session {
    sequence: Option<i64>,
    id: String,
    resume_url: String,
}

impl Session {
    fn resumable(&self) -> bool {
        !self.id.is_empty() && self.sequence.is_some()
    }

    fn after_disconnect(&mut self, action: &Action) -> &'static str {
        match action {
            Action::Fatal(_) => "stop",
            Action::Identify => {
                *self = Self::default();
                "identify"
            }
            Action::Retry if self.resumable() => "resume",
            Action::Retry => "identify",
        }
    }
}

#[derive(Default)]
pub struct Diagnostics {
    attempts: u64,
    attempt_started_at_ms: Option<u128>,
    auth: Option<&'static str>,
    last_disconnect_at_ms: Option<u128>,
    last_disconnect_reason: Option<&'static str>,
    last_close_code: Option<u16>,
    last_ack_at_ms: Option<u128>,
    ready_count: u64,
    resumed_count: u64,
    queue_drops: u64,
}

impl Diagnostics {
    pub fn json(&self, ping: Option<u128>) -> Json {
        json!({
            "reconnects": (self.attempts.saturating_sub(1)),
            "attemptStartedAtMs": (self.attempt_started_at_ms), "authMode": (self.auth),
            "lastDisconnectAtMs": (self.last_disconnect_at_ms),
            "lastDisconnectReason": (self.last_disconnect_reason), "lastCloseCode": (self.last_close_code),
            "lastHeartbeatAckAtMs": (self.last_ack_at_ms), "lastHeartbeatRttMs": ping,
            "readyCount": (self.ready_count), "resumedCount": (self.resumed_count),
            "queueDrops": (self.queue_drops)
        })
    }

    fn begin(&mut self, at_ms: u128) -> u64 {
        self.attempts += 1;
        self.attempt_started_at_ms = Some(at_ms);
        self.auth = None;
        self.attempts
    }

    fn disconnected(&mut self, reason: &Disconnect, at_ms: u128) {
        self.last_disconnect_at_ms = Some(at_ms);
        self.last_disconnect_reason = Some(reason.kind);
        self.last_close_code = reason.close_code;
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Retry,
    Identify,
    Fatal(u16),
}

#[derive(Debug)]
struct Disconnect {
    kind: &'static str,
    action: Action,
    close_code: Option<u16>,
    detail: String,
}

impl Disconnect {
    fn retry(kind: &'static str, detail: impl Into<String>) -> Self {
        Self {
            kind,
            action: Action::Retry,
            close_code: None,
            detail: detail.into(),
        }
    }

    fn close(code: u16, reason: &str) -> Self {
        let (kind, action) = match code {
            4004 | 4010..=4014 => ("gateway_fatal_close", Action::Fatal(code)),
            4007 | 4009 => ("gateway_session_lost", Action::Identify),
            4008 => ("gateway_rate_limited", Action::Retry),
            _ => ("gateway_close", Action::Retry),
        };
        Self {
            kind,
            action,
            close_code: Some(code),
            detail: close_reason_for_log(reason).into(),
        }
    }
}

// Close text is server-supplied. Preserve common Discord reasons in logs, but
// never print arbitrary text (which can contain credentials or control codes).
fn close_reason_for_log(reason: &str) -> &'static str {
    match reason
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase()
        .as_str()
    {
        "" => "",
        "rate limited" | "rate limit exceeded" => "rate limited",
        "session timed out" | "session timeout" => "session timed out",
        "invalid seq" | "invalid sequence" => "invalid sequence",
        "authentication failed" => "authentication failed",
        "not authenticated" => "not authenticated",
        "already authenticated" => "already authenticated",
        "invalid shard" => "invalid shard",
        "sharding required" => "sharding required",
        "invalid api version" => "invalid API version",
        "invalid intent(s)" => "invalid intents",
        "disallowed intent(s)" => "disallowed intents",
        "unknown error" => "unknown error",
        "unknown opcode" => "unknown opcode",
        "decode error" => "decode error",
        _ => "[unrecognized close text omitted]",
    }
}

pub fn run(app: Arc<App>) -> Result<(), String> {
    let workers = Workers::new(&app);
    let result = app
        .discord
        .rest("GET", "/gateway/bot", None)
        .and_then(|info| {
            let (shard, count) = (app.config.shard_id, app.config.shard_count);
            let limits = Limits::from(&info);
            let delay = identify_delay(shard, limits.max_concurrency);
            eprintln!(
                "Discord Gateway startup at_ms={} pid={} shard={shard}/{count} max_concurrency={} identify_delay_ms={}. {}",
                now_ms(), std::process::id(), limits.max_concurrency, delay.as_millis(), limits.describe(count)
            );
            pause(delay);
            connect_loop(&app, &workers, &limits.url)
        });
    SHUTDOWN.store(true, Ordering::Relaxed);
    workers.join();
    result
}

/// What `/gateway/bot` says about connecting.
struct Limits {
    url: String,
    /// Shard count Discord recommends for the current number of guilds; 0 if unknown.
    recommended: u32,
    max_concurrency: u32,
    remaining: Option<i64>,
}

impl Limits {
    fn from(info: &Json) -> Self {
        let start = &info["session_start_limit"];
        Self {
            url: info["url"].opt_str().unwrap_or(DEFAULT_GATEWAY).to_owned(),
            recommended: info["shards"].int().clamp(0, u32::MAX.into()) as u32,
            max_concurrency: start["max_concurrency"].int().clamp(1, u32::MAX.into()) as u32,
            remaining: start["remaining"].decimal().map(|value| value as i64),
        }
    }

    fn describe(&self, shard_count: u32) -> String {
        let mut text = format!("Discord khuyến nghị {} shard", self.recommended);
        if let Some(remaining) = self.remaining {
            text.push_str(&format!(", còn {remaining} lượt IDENTIFY"));
        }
        if self.recommended > shard_count {
            text.push_str(&format!(
                ". CẢNH BÁO: SHARD_COUNT={shard_count} thấp hơn khuyến nghị, Discord có thể từ chối kết nối (mã 4011)"
            ));
        }
        text
    }
}

/// Shards that share an IDENTIFY slot (`shard_id % max_concurrency`) wait for their turn,
/// so processes started together do not trip Discord's IDENTIFY rate limit.
fn identify_delay(shard_id: u32, max_concurrency: u32) -> Duration {
    IDENTIFY_SPACING * (shard_id / max_concurrency.max(1))
}

/// Sleeps, but returns early when the bot is shutting down.
fn pause(duration: Duration) {
    let end = Instant::now() + duration;
    while !SHUTDOWN.load(Ordering::Relaxed) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(Duration::from_millis(100)));
    }
}

fn fatal_message(code: u16, shard_count: u32) -> String {
    let hint = match code {
        4004 => "Token bot không hợp lệ.".to_owned(),
        4010 => "Discord từ chối thông tin shard. Kiểm tra SHARD_ID và SHARD_COUNT.".to_owned(),
        4011 => format!(
            "Discord yêu cầu thêm shard: tăng SHARD_COUNT (hiện là {shard_count}) rồi khởi động lại mọi shard."
        ),
        4012 => "Phiên bản Gateway không được hỗ trợ.".to_owned(),
        4013 => "Intent gửi lên không hợp lệ.".to_owned(),
        _ => "Kiểm tra token và Message Content Intent.".to_owned(),
    };
    format!("Discord Gateway từ chối phiên (mã {code}). {hint}")
}

// Keep the existing retry policy until production evidence identifies the trigger.
fn retry_delay(backoff: Duration, attempt_elapsed: Duration) -> (Duration, Duration, bool) {
    let reset = attempt_elapsed > Duration::from_secs(60);
    let delay = if reset {
        Duration::from_secs(1)
    } else {
        backoff
    };
    (delay, (delay * 2).min(Duration::from_secs(30)), reset)
}

fn connect_loop(app: &Arc<App>, workers: &Workers, gateway_url: &str) -> Result<(), String> {
    let mut session = Session::default();
    let mut backoff = Duration::from_secs(1);
    let shard = app.config.shard_id;
    let pid = std::process::id();
    while !SHUTDOWN.load(Ordering::Relaxed) {
        let (url, url_kind) = if session.resume_url.is_empty() {
            (gateway_url, "gateway")
        } else {
            (&*session.resume_url, "resume")
        };
        let at_ms = now_ms();
        let attempt = app.discord.cache.write().unwrap().gateway.begin(at_ms);
        let resumable = session.resumable();
        eprintln!(
            "Discord Gateway connect at_ms={at_ms} pid={pid} shard={shard} attempt={attempt} url_kind={url_kind} resumable={resumable}"
        );
        let started = Instant::now();
        let mut upgraded = None;
        let result = match WebSocket::connect(url) {
            Ok(mut ws) => {
                upgraded = Some(Instant::now());
                connection(app, workers, &mut ws, &mut session, Instant::now)
            }
            Err(ConnectError::Transport(error)) => {
                Err(Disconnect::retry("transport_connect", error))
            }
            Err(ConnectError::Upgrade(error)) => Err(Disconnect::retry("websocket_upgrade", error)),
        };
        let elapsed = started.elapsed();
        let websocket_ms = upgraded.map(|upgraded| upgraded.elapsed().as_millis());
        let at_ms = now_ms();
        let (reason, auth, last_ack_at_ms, last_rtt_ms) = {
            let mut cache = app.discord.cache.write().unwrap();
            cache.ready = false;
            match result {
                Err(reason) if !SHUTDOWN.load(Ordering::Relaxed) => {
                    cache.gateway.disconnected(&reason, at_ms);
                    (
                        reason,
                        cache.gateway.auth,
                        cache.gateway.last_ack_at_ms,
                        cache.ping,
                    )
                }
                _ => break,
            }
        };
        let (delay, next, reset) = retry_delay(backoff, elapsed);
        let next_mode = session.after_disconnect(&reason.action);
        let delay_ms = if next_mode == "stop" {
            0
        } else {
            delay.as_millis()
        };
        eprintln!(
            "Discord Gateway disconnect at_ms={at_ms} pid={pid} shard={shard} attempt={attempt} reason={} close_code={:?} detail={:?} attempt_ms={} websocket_ms={websocket_ms:?} auth={auth:?} next={next_mode} retry_ms={delay_ms} backoff_reset={reset} last_ack_at_ms={last_ack_at_ms:?} last_rtt_ms={last_rtt_ms:?}",
            reason.kind,
            reason.close_code,
            reason.detail,
            elapsed.as_millis()
        );
        if let Action::Fatal(code) = reason.action {
            return Err(fatal_message(code, app.config.shard_count));
        }
        pause(delay);
        backoff = next;
    }
    Ok(())
}

trait GatewaySocket {
    fn text(&mut self, text: &str) -> Result<(), String>;
    fn receive(&mut self) -> Result<Event, String>;
}

impl GatewaySocket for WebSocket {
    fn text(&mut self, text: &str) -> Result<(), String> {
        WebSocket::text(self, text)
    }

    fn receive(&mut self) -> Result<Event, String> {
        WebSocket::receive(self)
    }
}

fn connection(
    app: &Arc<App>,
    workers: &Workers,
    ws: &mut impl GatewaySocket,
    session: &mut Session,
    clock: impl Fn() -> Instant,
) -> Result<(), Disconnect> {
    let mut interval = Duration::from_secs(45);
    let start = clock();
    let mut next_beat = start + interval;
    let mut waiting_for_ack = None::<Instant>;
    let mut received_hello = false;
    let hello_deadline = start + Duration::from_secs(15);
    // A bounded last read lets buffered ACKs win over the watchdog, without allowing
    // a continuous stream of dispatch events to postpone a genuinely lost ACK.
    let mut ack_drain = None::<(Instant, usize)>;

    while !SHUTDOWN.load(Ordering::Relaxed) {
        let now = clock();
        if !received_hello && now >= hello_deadline {
            return Err(Disconnect::retry(
                "hello_timeout",
                "Discord Gateway không gửi HELLO",
            ));
        }
        if now >= next_beat {
            if let Some(sent) = waiting_for_ack {
                let (started, reads) = ack_drain.get_or_insert((now, 0));
                if *reads >= 64
                    || now.saturating_duration_since(*started) >= Duration::from_millis(5)
                {
                    return Err(heartbeat_timeout(interval, sent, next_beat, now));
                }
                *reads += 1;
            } else {
                ack_drain = None;
                heartbeat(ws, session)?;
                waiting_for_ack = Some(clock());
                next_beat = clock() + interval;
            }
        }
        match ws
            .receive()
            .map_err(|error| Disconnect::retry("websocket_receive", error))?
        {
            Event::Pending => {
                let now = clock();
                if let Some(sent) = waiting_for_ack.filter(|_| now >= next_beat) {
                    return Err(heartbeat_timeout(interval, sent, next_beat, now));
                }
                let deadline = if received_hello {
                    next_beat
                } else {
                    hello_deadline
                };
                thread::sleep(
                    Duration::from_millis(15).min(deadline.saturating_duration_since(now)),
                );
            }
            Event::Yield => {}
            Event::Close { code, reason } => return Err(Disconnect::close(code, &reason)),
            Event::Text(payload) => {
                let data = Json::parse(&payload)
                    .map_err(|error| Disconnect::retry("gateway_parse", error))?;
                if !data["s"].is_null() {
                    session.sequence = Some(data["s"].int());
                }
                match data["op"].int() {
                    0 => dispatch(app, workers, session, data["t"].str(), data["d"].clone()),
                    1 => {
                        heartbeat(ws, session)?;
                        waiting_for_ack.get_or_insert_with(&clock);
                    }
                    7 => return Err(Disconnect::retry("gateway_reconnect", "op=7")),
                    9 => {
                        let resumable = data["d"].bool();
                        let mut reason = Disconnect::retry(
                            "gateway_invalid_session",
                            format!("op=9 resumable={resumable}"),
                        );
                        if !resumable {
                            reason.action = Action::Identify;
                        }
                        return Err(reason);
                    }
                    10 => {
                        received_hello = true;
                        let ms =
                            data["d"]["heartbeat_interval"].int().clamp(1000, 300_000) as usize;
                        interval = Duration::from_millis(ms as u64);
                        next_beat =
                            clock() + Duration::from_millis(crate::store::random_index(ms) as u64);
                        let token = &app.discord.token;
                        let (mode, payload) = if session.resumable() {
                            (
                                "resume",
                                json!({"op": 6, "d": {"token": token, "session_id": (&session.id), "seq": (session.sequence)}}),
                            )
                        } else {
                            (
                                "identify",
                                identify(token, app.config.shard_id, app.config.shard_count),
                            )
                        };
                        let attempt = {
                            let mut cache = app.discord.cache.write().unwrap();
                            cache.gateway.auth = Some(mode);
                            cache.gateway.attempts
                        };
                        eprintln!(
                            "Discord Gateway auth at_ms={} pid={} shard={} attempt={attempt} mode={mode} heartbeat_interval_ms={ms}",
                            now_ms(),
                            std::process::id(),
                            app.config.shard_id
                        );
                        ws.text(&payload.encode())
                            .map_err(|error| Disconnect::retry("auth_write", error))?;
                    }
                    11 => {
                        if let Some(sent) = waiting_for_ack.take() {
                            ack_drain = None;
                            let rtt = (clock() - sent).as_millis();
                            let mut cache = app.discord.cache.write().unwrap();
                            cache.ping = Some(rtt);
                            cache.gateway.last_ack_at_ms = Some(now_ms());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

fn heartbeat_timeout(
    interval: Duration,
    sent: Instant,
    deadline: Instant,
    now: Instant,
) -> Disconnect {
    Disconnect::retry(
        "heartbeat_timeout",
        format!(
            "interval_ms={} unacked_ms={} loop_late_ms={}",
            interval.as_millis(),
            now.saturating_duration_since(sent).as_millis(),
            now.saturating_duration_since(deadline).as_millis()
        ),
    )
}

fn identify(token: &str, shard_id: u32, shard_count: u32) -> Json {
    json!({"op": 2, "d": {
        "token": token, "intents": INTENTS, "shard": [shard_id, shard_count], "properties": {
            "os": (std::env::consts::OS), "browser": "orenjineko", "device": "orenjineko"
        }, "presence": {
            "status": "idle", "since": null, "afk": false,
            "activities": [{"name": "nối từ | /rank", "type": 0}]
        }
    }})
}

fn heartbeat(ws: &mut impl GatewaySocket, session: &Session) -> Result<(), Disconnect> {
    ws.text(&json!({"op": 1, "d": (session.sequence)}).encode())
        .map_err(|error| Disconnect::retry("heartbeat_write", error))
}

fn dispatch(app: &Arc<App>, workers: &Workers, session: &mut Session, event: &str, data: Json) {
    match event {
        "READY" => {
            session.id = data["session_id"].str().to_owned();
            session.resume_url = data["resume_gateway_url"].str().to_owned();
            let application = data["application"]["id"].str().to_owned();
            let mut cache = app.discord.cache.write().unwrap();
            cache.user = data["user"].clone();
            cache.application = application.clone();
            cache.guilds.clear();
            for guild in data["guilds"].array() {
                cache.guilds.insert(
                    guild["id"].str().to_owned(),
                    Guild::from_gateway(guild.clone(), cache_user(&data)),
                );
            }
            cache.ready = true;
            cache.gateway.ready_count += 1;
            let (attempt, count) = (cache.gateway.attempts, cache.gateway.ready_count);
            drop(cache);
            log_ready(app, "ready", attempt, count);
            // The command list is global, so one shard registers it. Every shard doing a
            // bulk overwrite at once only burns Discord's command-update rate limit.
            if app.config.shard_id == 0 && !app.synced.swap(true, Ordering::Relaxed) {
                let app = Arc::clone(app);
                thread::spawn(move || {
                    if let Err(error) = app.discord.rest(
                        "PUT",
                        &format!("/applications/{application}/commands"),
                        Some(commands::definitions()),
                    ) {
                        eprintln!("Đồng bộ slash command: {error}");
                        app.synced.store(false, Ordering::Relaxed);
                    }
                });
            }
        }
        "RESUMED" => {
            let mut cache = app.discord.cache.write().unwrap();
            cache.ready = true;
            cache.gateway.resumed_count += 1;
            let (attempt, count) = (cache.gateway.attempts, cache.gateway.resumed_count);
            drop(cache);
            log_ready(app, "resumed", attempt, count);
        }
        "GUILD_CREATE" => {
            let guild = data["id"].str().to_owned();
            app.activity.allow(&guild);
            let mut cache = app.discord.cache.write().unwrap();
            let state = Guild::from_gateway(data, cache.user["id"].str());
            cache.guilds.insert(guild, state);
        }
        "GUILD_UPDATE" => {
            let mut cache = app.discord.cache.write().unwrap();
            if let Some(guild) = cache.guilds.get_mut(data["id"].str())
                && let Json::Object(fields) = data
            {
                for (key, value) in fields {
                    guild.data[key.as_str()] = value;
                }
            }
        }
        "GUILD_DELETE" => {
            let mut cache = app.discord.cache.write().unwrap();
            if data["unavailable"].bool() {
                if let Some(guild) = cache.guilds.get_mut(data["id"].str()) {
                    guild.data["unavailable"] = true.into();
                }
            } else {
                cache.guilds.remove(data["id"].str());
            }
        }
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
            if let Some(guild) = app
                .discord
                .cache
                .write()
                .unwrap()
                .guilds
                .get_mut(data["guild_id"].str())
            {
                guild.channels.insert(data["id"].str().to_owned(), data);
            }
        }
        "CHANNEL_DELETE" | "THREAD_DELETE" => {
            if let Some(guild) = app
                .discord
                .cache
                .write()
                .unwrap()
                .guilds
                .get_mut(data["guild_id"].str())
            {
                guild.channels.remove(data["id"].str());
            }
        }
        "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
            if let Some(guild) = app
                .discord
                .cache
                .write()
                .unwrap()
                .guilds
                .get_mut(data["guild_id"].str())
            {
                guild
                    .roles
                    .insert(data["role"]["id"].str().to_owned(), data["role"].clone());
            }
        }
        "GUILD_ROLE_DELETE" => {
            if let Some(guild) = app
                .discord
                .cache
                .write()
                .unwrap()
                .guilds
                .get_mut(data["guild_id"].str())
            {
                guild.roles.remove(data["role_id"].str());
            }
        }
        "GUILD_MEMBER_UPDATE" => {
            let mut cache = app.discord.cache.write().unwrap();
            if data["user"]["id"].str() == cache.user["id"].str()
                && let Some(guild) = cache.guilds.get_mut(data["guild_id"].str())
            {
                let joined = guild.bot_member["joined_at"].clone();
                guild.bot_member = data;
                if guild.bot_member["joined_at"].is_null() {
                    guild.bot_member["joined_at"] = joined;
                }
            }
        }
        "USER_UPDATE" => app.discord.cache.write().unwrap().user = data,
        "MESSAGE_CREATE" => workers.message(app, data),
        "INTERACTION_CREATE" => workers.interaction(app, data),
        _ => {}
    }
}

fn log_ready(app: &App, event: &str, attempt: u64, count: u64) {
    eprintln!(
        "Discord Gateway {event} at_ms={} pid={} shard={} attempt={attempt} count={count}",
        now_ms(),
        std::process::id(),
        app.config.shard_id
    );
}

fn queue_drop(app: &App, queue: &str) {
    let drops = {
        let mut cache = app.discord.cache.write().unwrap();
        cache.gateway.queue_drops += 1;
        cache.gateway.queue_drops
    };
    // Avoid a log write for every dispatch during overload on the Gateway thread.
    if drops.is_power_of_two() {
        eprintln!(
            "Discord Gateway queue_drop at_ms={} pid={} shard={} queue={queue} total={drops}",
            now_ms(),
            std::process::id(),
            app.config.shard_id
        );
    }
}

fn cache_user(data: &Json) -> &str {
    data["user"]["id"].str()
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::Cell;
    use std::collections::VecDeque;

    use crate::test_support::{app, database, dictionary, mock, store};

    struct Script<'a> {
        elapsed_ms: &'a Cell<u64>,
        events: VecDeque<(u64, Event)>,
        sent: Vec<Json>,
    }

    impl GatewaySocket for Script<'_> {
        fn text(&mut self, text: &str) -> Result<(), String> {
            self.sent.push(Json::parse(text.as_bytes()).unwrap());
            Ok(())
        }

        fn receive(&mut self) -> Result<Event, String> {
            let Some((ms, event)) = self.events.pop_front() else {
                return Ok(Event::Pending);
            };
            self.elapsed_ms.set(ms);
            Ok(event)
        }
    }

    fn text(data: Json) -> Event {
        Event::Text(data.encode().into_bytes())
    }

    fn hello() -> Event {
        text(json!({"op": 10, "d": {"heartbeat_interval": 1000}}))
    }

    fn test_app() -> Arc<App> {
        let (app, _) = mock(database(&[("words", dictionary())]), || app(store()));
        // Do not make real REST requests from the READY command sync thread.
        app.synced.store(true, Ordering::Relaxed);
        Arc::new(app)
    }

    fn no_workers() -> Workers {
        Workers {
            messages: vec![],
            mentions: vec![],
            interactions: vec![],
            ai: vec![],
            autocomplete: vec![],
            threads: vec![],
            shard_count: 1,
        }
    }

    #[test]
    fn mentions_use_a_bounded_separate_queue_and_never_enter_games() {
        let app = test_app();
        app.discord.cache.write().unwrap().user = json!({"id": "42"});
        let (game_send, game_receive) = sync_channel(2);
        let (mention_send, mention_receive) = sync_channel(1);
        let (other_send, other_receive) = sync_channel(1);
        let mut workers = no_workers();
        workers.messages = vec![game_send];
        workers.mentions = vec![mention_send, other_send];
        let data = |content: &str| json!({"guild_id": "4194304", "channel_id": "channel", "id": "100", "author": {"id": "user"}, "content": content});
        workers.message(&app, data("<@42> câu hỏi"));
        assert!(game_receive.try_recv().is_err());
        workers.message(&app, data("<@!42> câu hỏi nữa"));
        workers.message(&app, data("<@42> quá tải"));
        assert_eq!(app.discord.cache.read().unwrap().gateway.queue_drops, 1);
        assert!(
            mention_receive.try_recv().unwrap()["content"]
                .str()
                .contains("câu hỏi")
        );
        assert!(
            other_receive.try_recv().unwrap()["content"]
                .str()
                .contains("câu hỏi")
        );
        assert!(game_receive.try_recv().is_err());
        workers.message(&app, data("mèo cam"));
        assert_eq!(game_receive.try_recv().unwrap()["content"].str(), "mèo cam");
        for kind in ["bot", "webhook", "dm"] {
            let mut message = data("<@42> bỏ qua");
            match kind {
                "bot" => message["author"]["bot"] = true.into(),
                "webhook" => message["webhook_id"] = "hook".into(),
                _ => message["guild_id"] = "".into(),
            }
            workers.message(&app, message);
        }
        assert!(game_receive.try_recv().is_err());
        assert!(mention_receive.try_recv().is_err());
        assert!(other_receive.try_recv().is_err());
    }

    #[test]
    fn admission_acks_while_execution_is_blocked_and_releases_failed_slots() {
        use crate::test_support::Reply;
        let mut app = test_app();
        Arc::get_mut(&mut app).unwrap().config.ai.enabled = true;
        let (send, receive) = sync_channel(2);
        let used = Arc::new(AtomicUsize::new(0));
        let execution = [Execution {
            send,
            used: Arc::clone(&used),
            limit: 2,
        }];
        let data = |id: &str| json!({"id": id, "token": "secret", "application_id": "app", "type": 2, "data": {"name": "ai", "options": [{"name": "message", "value": "hello"}]}});
        let held = Reservation::acquire(&used, 2).unwrap(); // Simulate a slow running AI.
        let (_, requests) = mock(
            vec![Reply::empty(
                "POST",
                "/api/v10/interactions/next/secret/callback",
            )],
            || {
                admit(
                    &app,
                    &execution,
                    commands::ReceivedInteraction::fresh(data("next")),
                );
            },
        );
        assert_eq!(requests[0].body["type"].int(), 5);
        assert_eq!(used.load(Ordering::Acquire), 2);
        let (_, requests) = mock(
            vec![Reply::empty(
                "POST",
                "/api/v10/interactions/full/secret/callback",
            )],
            || {
                admit(
                    &app,
                    &execution,
                    commands::ReceivedInteraction::fresh(data("full")),
                );
            },
        );
        assert_eq!(requests[0].body["type"].int(), 4);
        assert_eq!(requests[0].body["data"]["flags"].int(), 64);
        drop(receive.recv().unwrap());
        assert_eq!(used.load(Ordering::Acquire), 1);
        let (_, requests) = mock(
            vec![Reply::json(
                "POST",
                "/api/v10/interactions/failed/secret/callback",
                404,
                json!({"code": 10062, "message": "Unknown interaction"}),
            )],
            || {
                admit(
                    &app,
                    &execution,
                    commands::ReceivedInteraction::fresh(data("failed")),
                );
            },
        );
        assert_eq!(requests.len(), 1);
        assert!(receive.try_recv().is_err());
        assert_eq!(used.load(Ordering::Acquire), 1);
        let mut expired = commands::ReceivedInteraction::fresh(data("expired"));
        expired.deadline = Instant::now();
        mock(vec![], || admit(&app, &execution, expired));
        drop(held);
        assert_eq!(used.load(Ordering::Acquire), 0);
    }

    #[test]
    fn reservations_are_bounded_and_released_on_every_exit() {
        let used = Arc::new(AtomicUsize::new(0));
        let first = Reservation::acquire(&used, 1).unwrap();
        assert!(Reservation::acquire(&used, 1).is_none());
        assert_eq!(used.load(Ordering::Acquire), 1);
        drop(first);
        assert_eq!(used.load(Ordering::Acquire), 0);
        assert!(Reservation::acquire(&used, 1).is_some());
        assert_eq!(used.load(Ordering::Acquire), 0);
    }

    #[test]
    fn buffered_ack_wins_at_deadline_and_op_one_preserves_oldest_send() {
        let app = test_app();
        let start = Instant::now();
        let elapsed_ms = Cell::new(0);
        let mut ws = Script {
            elapsed_ms: &elapsed_ms,
            events: [
                (0, hello()),
                (1000, text(json!({"op": 11}))),
                (1000, text(json!({"op": 99}))),
                (1500, text(json!({"op": 1}))),
                (2000, text(json!({"op": 99}))),
                (2000, text(json!({"op": 11}))),
                (2000, text(json!({"op": 7}))),
            ]
            .into(),
            sent: Vec::new(),
        };
        let reason = connection(
            &app,
            &no_workers(),
            &mut ws,
            &mut Session::default(),
            || start + Duration::from_millis(elapsed_ms.get()),
        )
        .unwrap_err();
        assert_eq!(reason.kind, "gateway_reconnect");
        assert_eq!(app.discord.cache.read().unwrap().ping, Some(1000));
        assert_eq!(ws.sent.iter().filter(|d| d["op"].int() == 1).count(), 3);
    }

    #[test]
    fn continuous_events_cannot_postpone_a_lost_ack_forever() {
        let app = test_app();
        let start = Instant::now();
        let elapsed_ms = Cell::new(0);
        let mut events = VecDeque::from([
            (0, hello()),
            (1000, text(json!({"op": 1}))),
            (2000, text(json!({"op": 99}))),
        ]);
        for _ in 0..100 {
            events.push_back((2000, text(json!({"op": 99}))));
        }
        let mut ws = Script {
            elapsed_ms: &elapsed_ms,
            events,
            sent: Vec::new(),
        };
        let reason = connection(
            &app,
            &no_workers(),
            &mut ws,
            &mut Session::default(),
            || start + Duration::from_millis(elapsed_ms.get()),
        )
        .unwrap_err();
        assert_eq!(reason.kind, "heartbeat_timeout");
        assert!(!ws.events.is_empty());
        assert!(reason.detail.contains("unacked_ms=1000"));
    }

    #[test]
    fn reports_ack_and_then_a_missed_ack_without_changing_the_timeout() {
        let app = test_app();
        let start = Instant::now();
        let elapsed_ms = Cell::new(0);
        let mut ws = Script {
            elapsed_ms: &elapsed_ms,
            events: [
                (0, hello()),
                (
                    1_000,
                    text(json!({"op": 0, "t": "READY", "s": 4, "d": {"session_id": "id"}})),
                ),
                (1_025, text(json!({"op": 11}))),
                (2_000, text(json!({"op": 99}))),
                (3_200, text(json!({"op": 99}))),
            ]
            .into(),
            sent: Vec::new(),
        };
        let mut session = Session::default();
        let reason = connection(&app, &no_workers(), &mut ws, &mut session, || {
            start + Duration::from_millis(elapsed_ms.get())
        })
        .unwrap_err();
        assert_eq!(reason.kind, "heartbeat_timeout");
        assert_eq!(
            reason.detail,
            "interval_ms=1000 unacked_ms=1200 loop_late_ms=200"
        );
        assert_eq!(session.after_disconnect(&reason.action), "resume");
        assert_eq!(
            ws.sent
                .iter()
                .map(|data| data["op"].int())
                .collect::<Vec<_>>(),
            [2, 1, 1]
        );
        assert_eq!(ws.sent[1]["d"].int(), 4);
        let mut cache = app.discord.cache.write().unwrap();
        assert_eq!(cache.ping, Some(25));
        assert!(cache.gateway.last_ack_at_ms.is_some());
        assert_eq!(cache.gateway.ready_count, 1);
        cache.gateway.disconnected(&reason, 3200);
        cache.gateway.begin(4000);
        assert_eq!(cache.gateway.begin(5000), 2);
        let status = cache.gateway.json(cache.ping);
        assert_eq!(status["lastDisconnectReason"].str(), "heartbeat_timeout");
        assert_eq!(status["lastDisconnectAtMs"].int(), 3200);
        assert_eq!(status["reconnects"].int(), 1);
        assert!(status["authMode"].is_null());
    }

    #[test]
    fn distinguishes_resumable_and_expired_sessions_from_rate_limited_closes() {
        let app = test_app();
        for (event, kind, next, code) in [
            (text(json!({"op": 7})), "gateway_reconnect", "resume", None),
            (
                text(json!({"op": 9, "d": true})),
                "gateway_invalid_session",
                "resume",
                None,
            ),
            (
                text(json!({"op": 9, "d": false})),
                "gateway_invalid_session",
                "identify",
                None,
            ),
            (
                Event::Close {
                    code: 4008,
                    reason: "Rate limited.".into(),
                },
                "gateway_rate_limited",
                "resume",
                Some(4008),
            ),
            (
                Event::Close {
                    code: 4009,
                    reason: "Session timed out.".into(),
                },
                "gateway_session_lost",
                "identify",
                Some(4009),
            ),
            (
                Event::Close {
                    code: 4004,
                    reason: "arbitrary untrusted text".into(),
                },
                "gateway_fatal_close",
                "stop",
                Some(4004),
            ),
        ] {
            let start = Instant::now();
            let elapsed_ms = Cell::new(0);
            let mut ws = Script {
                elapsed_ms: &elapsed_ms,
                events: [
                    (0, hello()),
                    (1, text(json!({"op": 0, "t": "RESUMED", "s": 12}))),
                    (2, event),
                ]
                .into(),
                sent: Vec::new(),
            };
            let mut session = Session {
                id: "id".into(),
                sequence: Some(11),
                resume_url: "wss://resume.example".into(),
            };
            let reason = connection(&app, &no_workers(), &mut ws, &mut session, || {
                start + Duration::from_millis(elapsed_ms.get())
            })
            .unwrap_err();
            assert_eq!(ws.sent[0]["op"].int(), 6);
            assert_eq!(ws.sent[0]["d"]["seq"].int(), 11);
            assert_eq!(reason.kind, kind);
            assert_eq!(reason.close_code, code);
            assert_eq!(session.after_disconnect(&reason.action), next);
            assert_eq!(session.resumable(), next != "identify");
            assert_eq!(session.resume_url.is_empty(), next == "identify");
        }
        let cache = app.discord.cache.read().unwrap();
        assert_eq!(cache.gateway.resumed_count, 6);
        assert_eq!(cache.gateway.auth, Some("resume"));
        assert_eq!(close_reason_for_log("Rate limited."), "rate limited");
        assert_eq!(
            close_reason_for_log("token=example"),
            "[unrecognized close text omitted]"
        );
    }

    #[test]
    fn current_backoff_restarts_after_each_long_attempt_even_during_repeated_failures() {
        let secs = Duration::from_secs;
        let mut backoff = secs(1);
        for expected in [1, 2, 4, 8, 16, 30, 30] {
            let (delay, next, reset) = retry_delay(backoff, secs(60));
            assert_eq!(delay, secs(expected));
            assert!(!reset);
            backoff = next;
        }
        for _ in 0..3 {
            let (delay, next, reset) = retry_delay(backoff, secs(61));
            assert_eq!(delay, secs(1));
            assert!(reset);
            backoff = next;
        }
    }

    #[test]
    fn identify_names_the_shard_this_process_serves() {
        let payload = identify("secret", 2, 4);
        assert_eq!(payload["op"].int(), 2);
        let shard = payload["d"]["shard"].array();
        assert_eq!((shard[0].int(), shard[1].int()), (2, 4));
        assert_eq!(payload["d"]["token"].str(), "secret");
        assert_eq!(payload["d"]["intents"].int(), i64::from(INTENTS));
        let encoded = payload.encode();
        assert!(encoded.contains(r#""shard":[2,4]"#), "{encoded}");
    }

    #[test]
    fn identify_waits_only_for_shards_that_share_a_slot() {
        let secs = |shard, concurrency| identify_delay(shard, concurrency).as_secs();
        assert_eq!((secs(0, 1), secs(1, 1), secs(3, 1)), (0, 5, 15));
        // With max_concurrency 16, shards 0-15 identify together, 16-31 five seconds later.
        assert_eq!(
            (secs(0, 16), secs(15, 16), secs(16, 16), secs(33, 16)),
            (0, 0, 5, 10)
        );
        assert_eq!(secs(7, 0), 35, "a bogus 0 is treated as 1");
    }

    #[test]
    fn gateway_limits_are_read_with_safe_defaults() {
        let info = json!({
            "url": "wss://gateway.example", "shards": 6,
            "session_start_limit": {"remaining": 990, "max_concurrency": 4}
        });
        let limits = Limits::from(&info);
        assert_eq!(limits.url, "wss://gateway.example");
        assert_eq!(
            (limits.recommended, limits.max_concurrency, limits.remaining),
            (6, 4, Some(990))
        );
        let described = limits.describe(2);
        assert!(
            described.contains("khuyến nghị 6")
                && described.contains("còn 990")
                && described.contains("CẢNH BÁO")
        );
        assert!(!limits.describe(6).contains("CẢNH BÁO"));

        let bare = Limits::from(&json!({}));
        assert_eq!(bare.url, DEFAULT_GATEWAY);
        assert_eq!(
            (bare.recommended, bare.max_concurrency, bare.remaining),
            (0, 1, None)
        );
        assert!(!bare.describe(1).contains("CẢNH BÁO"));
    }

    #[test]
    fn fatal_close_codes_explain_what_to_fix() {
        assert!(
            fatal_message(4010, 2).contains("SHARD_ID")
                && fatal_message(4010, 2).contains("SHARD_COUNT")
        );
        let more = fatal_message(4011, 2);
        assert!(
            more.contains("tăng SHARD_COUNT") && more.contains("(hiện là 2)"),
            "{more}"
        );
        assert!(fatal_message(4004, 1).contains("Token"));
        assert!(fatal_message(4014, 1).contains("Message Content Intent"));
    }

    #[test]
    fn a_shards_guilds_spread_over_every_message_worker_in_a_stable_order() {
        let snowflake = |timestamp: u64| timestamp << 22 | 0x2a;
        for (count, shard) in [(1u64, 0u64), (2, 1), (8, 3), (16, 5), (4, 0)] {
            let mut used = [0usize; 8];
            for round in 0..800u64 {
                let guild = snowflake(round * count + shard);
                assert_eq!((guild >> 22) % count, shard);
                let worker = worker_index(guild, count, 8);
                assert_eq!(
                    worker,
                    worker_index(guild, count, 8),
                    "same guild, same worker"
                );
                used[worker] += 1;
            }
            assert!(
                used.iter().all(|uses| *uses == 100),
                "{count}/{shard}: {used:?}"
            );
        }
        // One shard keeps the previous placement.
        assert_eq!(worker_index(snowflake(21), 1, 8), 21 % 8);
        // A degenerate count must not divide by zero.
        assert_eq!(worker_index(snowflake(21), 0, 8), 21 % 8);
    }
}
