use std::collections::HashSet;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::App;
use crate::config::AiConfig;
use crate::discord::{
    COLOR, Discord, EPHEMERAL, Interaction, clip, display_name, field, safe_message,
};
use crate::http::Request;
use crate::json::Json;

const ANSWER_TITLE: &str = ":crystal_ball: Trí tuệ nhân tạo";
const QUESTION_FIELD: &str = "Bạn hỏi";
const ANSWER_FIELD: &str = "AI trả lời";
const STREAMING_FOOTER: &str = "⏳ đang soạn...";
const PENDING_ANSWER: &str = "*đang soạn...*";
const MAX_REPLY: usize = 1024;
const EDIT_INTERVAL: Duration = Duration::from_millis(1500);

/// Only explicit mention tokens trigger AI; reply metadata alone is not a request.
pub fn mention_question(message: &Json, bot: &str) -> Option<String> {
    if bot.is_empty()
        || message["guild_id"].str().is_empty()
        || message["author"]["bot"].bool()
        || !message["webhook_id"].str().is_empty()
    {
        return None;
    }
    let content = message["content"].str();
    let mention = format!("<@{bot}>");
    let nickname = format!("<@!{bot}>");
    (content.contains(&mention) || content.contains(&nickname)).then(|| {
        content
            .replace(&mention, "")
            .replace(&nickname, "")
            .trim()
            .to_owned()
    })
}

enum Response<'a> {
    Interaction(&'a Interaction<'a>),
    Message {
        discord: &'a Discord,
        channel: &'a str,
        original: String,
        source: &'a str,
    },
}

impl Response<'_> {
    fn edit(&self, data: Json) -> Result<(), String> {
        match self {
            Self::Interaction(event) => event.edit(data),
            Self::Message {
                discord,
                channel,
                original,
                ..
            } => {
                discord.rest(
                    "PATCH",
                    &format!("/channels/{channel}/messages/{original}"),
                    Some(safe_message(data)),
                )?;
                Ok(())
            }
        }
    }

    fn reply_data(&self, mut data: Json) -> Json {
        if let Self::Message { source, .. } = self {
            data["message_reference"] =
                json!({"message_id": (*source), "fail_if_not_exists": false});
        }
        safe_message(data)
    }

    fn follow(&self, data: Json) -> Result<(), String> {
        match self {
            Self::Interaction(event) => event.follow(data),
            Self::Message {
                discord, channel, ..
            } => {
                discord.send(channel, self.reply_data(data))?;
                Ok(())
            }
        }
    }

    fn follow_file(&self, mut data: Json, bytes: &[u8]) -> Result<(), String> {
        match self {
            Self::Interaction(event) => event.follow_file(data, bytes),
            Self::Message {
                discord, channel, ..
            } => {
                data["attachments"] = json!([{"id": 0, "filename": "ai-latex.png"}]);
                discord.upload(
                    &format!("/channels/{channel}/messages"),
                    self.reply_data(data),
                    "ai-latex.png",
                    bytes,
                )?;
                Ok(())
            }
        }
    }
}

pub fn message(app: &std::sync::Arc<App>, data: Json) {
    let bot = app.discord.cache.read().unwrap().user["id"]
        .str()
        .to_owned();
    let Some(question) = mention_question(&data, &bot) else {
        return;
    };
    let Some(_activity) = app.activity.begin(data["guild_id"].str()) else {
        return;
    };
    if let Err(error) = execute_message(app, &data, &question) {
        eprintln!("AI mention: {error}");
    }
}

fn execute_message(app: &App, message: &Json, question: &str) -> Result<(), String> {
    let config = &app.config.ai;
    let payload = if !config.enabled {
        json!({"content": "Tính năng AI hiện chưa được cấu hình!"})
    } else if question.is_empty() {
        json!({"content": "Bạn muốn hỏi gì? Gửi @orenjineko <câu hỏi> hoặc dùng /ai."})
    } else {
        json!({"embeds": [(answer(config, question, "", true, 0, 1))]})
    };
    let channel = message["channel_id"].str();
    let source = message["id"].str();
    let mut payload = payload;
    payload["message_reference"] = json!({"message_id": source, "fail_if_not_exists": false});
    let sent = app.discord.send(channel, payload)?;
    if !config.enabled || question.is_empty() {
        return Ok(());
    }
    let original = sent["id"].str().to_owned();
    if original.is_empty() {
        return Err("Discord không trả về ID phản hồi AI".into());
    }
    let response = Response::Message {
        discord: &app.discord,
        channel,
        original,
        source,
    };
    let result = respond(app, &response, question, &config.prompt, channel, source);
    if result.is_err() {
        let _ = response.edit(
            json!({"content": "Đã xảy ra lỗi khi trả lời AI. Vui lòng thử lại.", "embeds": []}),
        );
    }
    result
}

pub fn execute(app: &App, event: &mut Interaction) -> Result<(), String> {
    let config = &app.config.ai;
    // Configuration and question validation, plus the visibility-preserving defer,
    // are completed by commands::prepare before any execution/provider work.
    let question = event.option("message").str().to_owned();
    let system = event
        .option("system")
        .opt_str()
        .filter(|system| !system.is_empty())
        .unwrap_or(&config.prompt)
        .to_owned();
    let _ = event.edit(json!({"embeds": [(answer(config, &question, "", true, 0, 1))]}));

    respond(
        app,
        &Response::Interaction(event),
        &question,
        &system,
        event.channel(),
        event.data["id"].str(),
    )
}

fn respond(
    app: &App,
    event: &Response<'_>,
    question: &str,
    system: &str,
    channel: &str,
    before: &str,
) -> Result<(), String> {
    let config = &app.config.ai;
    let context = match app.discord.rest(
        "GET",
        &format!("/channels/{channel}/messages?limit=10&before={before}"),
        None,
    ) {
        Ok(context) => context,
        Err(error) => {
            eprintln!("Lấy ngữ cảnh AI: {error}");
            return event
                .edit(json!({"content": "Không thể đọc lịch sử của kênh này.", "embeds": []}));
        }
    };
    let bot = app.discord.cache.read().unwrap().user["id"]
        .str()
        .to_owned();
    let mut messages = vec![json!({"role": "system", "content": system})];
    messages.extend(context_messages(context.array().to_vec(), &bot));
    messages.push(json!({"role": "user", "content": question}));

    let has_images = messages
        .iter()
        .any(|message| matches!(message["content"], Json::Array(_)));
    let (mut text, mut result) = stream(config, event, question, &messages);
    let mut warning = None;
    if has_images
        && text.trim().is_empty()
        && result.as_ref().is_err_and(AiError::retry_without_images)
    {
        for message in &mut messages {
            if let Json::Array(parts) = &message["content"] {
                message["content"] = parts
                    .iter()
                    .filter(|part| part["type"].str() == "text")
                    .map(|part| part["text"].str())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into();
            }
        }
        warning = Some(
            "Model/provider hiện tại không hỗ trợ xem ảnh; AI đã trả lời chỉ dựa trên văn bản."
                .to_owned(),
        );
        (text, result) = stream(config, event, question, &messages);
    }
    if let Err(error) = result {
        let message = error.display(config.timeout);
        if text.trim().is_empty() {
            return event.edit(json!({"content": message, "embeds": []}));
        }
        warning = Some(message);
    }

    let parts = split_chunks(&text);
    for (index, part) in parts.iter().enumerate() {
        let mut payload =
            json!({"embeds": [(answer(config, question, part, false, index, parts.len()))]});
        if index + 1 == parts.len()
            && let Some(warning) = &warning
        {
            payload["content"] = format!("⚠️ {warning}").into();
        }
        if index == 0 {
            event.edit(payload)?;
        } else {
            event.follow(payload)?;
        }
    }
    let result = send_preview(event, &text);
    if let Err(error) = result {
        eprintln!("Preview LaTeX: {error}");
        event.follow(json!({"content": "⚠️ Không thể tạo preview LaTeX. Bạn vẫn có thể xem LaTeX gốc trong câu trả lời."}))?;
    }
    Ok(())
}

fn send_preview(event: &Response<'_>, text: &str) -> Result<(), String> {
    let preview = crate::latex::preview(text)?;
    let warning = (preview.skipped > 0).then(|| format!(
        "⚠️ {} công thức không được preview (không hợp lệ, chưa được hỗ trợ hoặc vượt giới hạn). Xem LaTeX gốc trong câu trả lời.",
        preview.skipped
    ));
    if let Some(image) = preview.image {
        let mut payload = json!({"embeds": [{
            "title": "🔎 Preview LaTeX", "color": COLOR, "image": {"url": "attachment://ai-latex.png"},
            "footer": {"text": (format!("{} công thức · theo thứ tự xuất hiện, bỏ trùng", preview.rendered))}
        }]});
        if let Some(warning) = warning {
            payload["content"] = warning.into();
        }
        return event.follow_file(payload, &image);
    }
    if let Some(warning) = warning {
        event.follow(json!({"content": warning}))?;
    }
    Ok(())
}

fn image_url(value: &Json) -> Option<&str> {
    let url = value.opt_str()?;
    let (scheme, remainder) = url.split_once("://")?;
    let host = remainder.split(['/', '?', '#']).next().unwrap_or_default();
    (matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        && !host.is_empty()
        && !url.chars().any(char::is_control))
    .then_some(url)
}

fn attachment_image(attachment: &Json) -> Option<&str> {
    let image = match attachment["content_type"].opt_str() {
        Some(value) => matches!(
            value
                .split(';')
                .next()?
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "image/gif" | "image/jpeg" | "image/jpg" | "image/png" | "image/webp"
        ),
        None => {
            let name = attachment["filename"]
                .opt_str()
                .unwrap_or(attachment["url"].str());
            let basename = name.split(['?', '#']).next()?;
            matches!(
                basename.rsplit_once('.')?.1.to_ascii_lowercase().as_str(),
                "gif" | "jpeg" | "jpg" | "png" | "webp"
            )
        }
    };
    if !image {
        return None;
    }
    image_url(&attachment["url"]).or_else(|| image_url(&attachment["proxy_url"]))
}

fn message_images(message: &Json) -> impl Iterator<Item = &str> {
    message["attachments"]
        .array()
        .iter()
        .filter_map(attachment_image)
        .chain(
            message["embeds"]
                .array()
                .iter()
                .flat_map(|embed| [&embed["image"], &embed["thumbnail"]])
                .filter_map(|asset| {
                    image_url(&asset["proxy_url"]).or_else(|| image_url(&asset["url"]))
                }),
        )
}

fn embed_field<'a>(embed: &'a Json, name: &str) -> Option<&'a str> {
    embed["fields"]
        .array()
        .iter()
        .find(|field| field["name"].str() == name)
        .map(|field| field["value"].str().trim())
        .filter(|value| !value.is_empty())
}

fn context_messages(mut messages: Vec<Json>, bot: &str) -> Vec<Json> {
    messages.retain(|message| message["flags"].int() & i64::from(EPHEMERAL) == 0);
    messages.sort_by_key(|message| message["id"].str().parse::<u64>().unwrap_or_default());
    let mut seen = HashSet::new();
    let mut newest = Vec::new();
    for message in messages.iter().rev() {
        let author = &message["author"];
        let assistant = !bot.is_empty() && author["id"].str() == bot;
        if assistant
            && let Some(embed) = message["embeds"]
                .array()
                .iter()
                .find(|embed| embed["title"].str() == ANSWER_TITLE)
        {
            if embed["footer"]["text"].str().ends_with(STREAMING_FOOTER) {
                continue;
            }
            let Some(reply) =
                embed_field(embed, ANSWER_FIELD).filter(|text| *text != PENDING_ANSWER)
            else {
                continue;
            };
            // History is reversed below. A mention may already supply the user turn.
            newest.push(json!({"role": "assistant", "content": reply}));
            let source = message["message_reference"]["message_id"].str();
            let has_source = !source.is_empty()
                && messages.iter().any(|original| {
                    original["id"].str() == source && !original["content"].str().trim().is_empty()
                });
            if !has_source && let Some(question) = embed_field(embed, QUESTION_FIELD) {
                newest.push(json!({"role": "user", "content": question}));
            }
            continue;
        }
        let role = if assistant { "assistant" } else { "user" };
        let text = message["content"].str().trim();
        let images = if assistant || seen.len() >= 4 {
            Vec::new()
        } else {
            let remaining = 4 - seen.len();
            message_images(message)
                .filter(|url| seen.insert(*url))
                .take(remaining)
                .collect::<Vec<_>>()
        };
        if text.is_empty() && images.is_empty() {
            continue;
        }
        let name = display_name(author, &Json::Null);
        let name = if name.is_empty() {
            "Người dùng"
        } else {
            name
        };
        let text = if text.is_empty() {
            "[đã gửi hình ảnh]"
        } else {
            text
        };
        let text = format!("{name}: {text}");
        let content = if images.is_empty() {
            Json::from(text)
        } else {
            let mut parts = vec![json!({"type": "text", "text": text})];
            parts.extend(
                images
                    .into_iter()
                    .map(|url| json!({"type": "image_url", "image_url": {"url": url}})),
            );
            parts.into()
        };
        newest.push(json!({"role": role, "content": content}));
    }
    newest.reverse();
    newest
}

enum Update {
    Text(String),
    Finished(Result<(), AiError>),
}

#[derive(Debug)]
enum AiError {
    Http(u16, Json),
    Event(Json),
    Transport(String),
    Empty,
}

impl AiError {
    fn retry_without_images(&self) -> bool {
        let (status, code) = match self {
            Self::Http(status, error) => (i64::from(*status), &error["code"]),
            Self::Event(error) => (
                error["status"].int(),
                if error["code"].is_null() {
                    &error["type"]
                } else {
                    &error["code"]
                },
            ),
            Self::Empty => return true,
            Self::Transport(_) => return false,
        };
        if matches!(status, 401 | 403 | 429) || matches!(code.int(), 401 | 403 | 429) {
            return false;
        }
        let code = code.str().to_ascii_lowercase().replace(['-', '_', ' '], "");
        if ["auth", "apikey", "permission", "ratelimit", "timeout"]
            .iter()
            .any(|part| code.contains(part))
        {
            return false;
        }
        matches!(status, 400 | 415 | 422) || matches!(self, Self::Event(_))
    }

    fn display(&self, timeout: Duration) -> String {
        match self {
            Self::Http(status, error) => error["message"]
                .opt_str()
                .map(|message| format!("Lỗi từ AI: {}", clip(message, 1500)))
                .unwrap_or_else(|| format!("Lỗi {status} từ AI")),
            Self::Event(error) => format!(
                "Lỗi từ AI: {}",
                clip(
                    error["message"]
                        .opt_str()
                        .unwrap_or("luồng phản hồi bị ngắt"),
                    1500
                )
            ),
            Self::Transport(error) if error.starts_with("HTTP 28:") => {
                format!("AI không phản hồi trong {}ms", timeout.as_millis())
            }
            Self::Transport(_) => "Không thể kết nối tới AI, vui lòng thử lại sau!".into(),
            Self::Empty => "AI trả về nội dung rỗng.".into(),
        }
    }
}

fn stream(
    config: &AiConfig,
    event: &Response<'_>,
    question: &str,
    messages: &[Json],
) -> (String, Result<(), AiError>) {
    let (tx, rx) = channel();
    thread::scope(|scope| {
        #[cfg(test)]
        let inherit_transport = crate::test_support::inherit_transport();
        scope.spawn(move || {
            #[cfg(test)]
            inherit_transport();
            let result = upstream(config, messages, &tx);
            let _ = tx.send(Update::Finished(result));
        });
        let mut text = String::new();
        let mut next_edit = Instant::now() + EDIT_INTERVAL;
        let mut rendered = 0;
        loop {
            if Instant::now() >= next_edit {
                if text.len() != rendered {
                    if let Err(error) = event
                        .edit(json!({"embeds": [(answer(config, question, &text, true, 0, 1))]}))
                    {
                        eprintln!("Cập nhật luồng AI: {error}");
                    }
                    rendered = text.len();
                }
                next_edit = Instant::now() + EDIT_INTERVAL;
            }
            match rx.recv_timeout(next_edit.saturating_duration_since(Instant::now())) {
                Ok(Update::Text(delta)) => text.push_str(&delta),
                Ok(Update::Finished(result)) => {
                    let result = result.and_then(|()| {
                        if text.trim().is_empty() {
                            Err(AiError::Empty)
                        } else {
                            Ok(())
                        }
                    });
                    return (text, result);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return (text, Err(AiError::Transport("Luồng AI đã đóng".into())));
                }
            }
        }
    })
}

#[derive(Default)]
struct Sse {
    received: usize,
    pending: Vec<u8>,
    raw: Vec<u8>,
    events: bool,
    done: bool,
    error: Option<Json>,
}

impl Sse {
    fn push(&mut self, bytes: &[u8], send: &Sender<Update>) -> bool {
        self.received += bytes.len();
        if self.received > 2 * 1024 * 1024 {
            return false;
        }
        if !self.events {
            self.raw.extend_from_slice(bytes);
        }
        for segment in bytes.split_inclusive(|byte| *byte == b'\n') {
            self.pending.extend_from_slice(segment);
            if segment.ends_with(b"\n") {
                self.line(send);
                self.pending.clear();
                if self.done || self.error.is_some() {
                    return false;
                }
            }
        }
        true
    }

    fn line(&mut self, send: &Sender<Update>) {
        let Ok(line) = std::str::from_utf8(&self.pending) else {
            return;
        };
        let Some(payload) = line.strip_prefix("data:") else {
            return;
        };
        self.events = true;
        self.raw.clear();
        let payload = payload.trim();
        if payload == "[DONE]" {
            self.done = true;
            return;
        }
        let Ok(data) = Json::parse(payload.as_bytes()) else {
            return;
        };
        if !data["error"].is_null() {
            self.error = Some(data["error"].clone());
            return;
        }
        let content = data["choices"][0]["delta"]["content"].str();
        if !content.is_empty() {
            let _ = send.send(Update::Text(content.into()));
        }
    }
}

fn upstream(config: &AiConfig, messages: &[Json], send: &Sender<Update>) -> Result<(), AiError> {
    let mut headers = vec![
        "Content-Type: application/json".into(),
        "Accept: text/event-stream".into(),
    ];
    if !config.key.is_empty() {
        headers.push(format!("Authorization: Bearer {}", config.key));
    }
    let payload = json!({"model": (&config.model), "messages": (Json::Array(messages.to_vec())), "max_tokens": 2048, "stream": true}).encode();
    let mut sse = Sse::default();
    let response = Request {
        method: "POST",
        url: &format!("{}/chat/completions", config.base),
        headers: &headers,
        body: Some(payload.as_bytes()),
        timeout: config.timeout,
        redirects: false,
    }
    .stream(&mut |data| sse.push(data, send));
    if !sse.pending.is_empty() && !sse.done && sse.error.is_none() {
        sse.line(send);
    }
    if let Some(error) = sse.error {
        return Err(AiError::Event(error));
    }
    if sse.done {
        return Ok(());
    }
    let code = response.map_err(AiError::Transport)?;
    if sse.events && (200..300).contains(&code) {
        return Ok(());
    }
    let data = Json::parse(&sse.raw).unwrap_or_default();
    if !(200..300).contains(&code) {
        return Err(AiError::Http(code, data["error"].clone()));
    }
    if !data["error"].is_null() {
        return Err(AiError::Event(data["error"].clone()));
    }
    let text = data["choices"][0]["message"]["content"].str();
    if !text.is_empty() {
        let _ = send.send(Update::Text(text.into()));
    }
    Ok(())
}

fn split_chunks(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    loop {
        let max = clip(rest, MAX_REPLY).len();
        if max == rest.len() {
            break;
        }
        let start = clip(rest, MAX_REPLY - 200).len();
        let window = &rest[start..max];
        let cut = ["\n\n", "\n", " "]
            .iter()
            .find_map(|separator| {
                window
                    .rfind(separator)
                    .map(|index| start + index + separator.len())
            })
            .unwrap_or(max);
        let part = rest[..cut].trim_end();
        if !part.is_empty() {
            parts.push(part);
        }
        rest = &rest[cut..];
    }
    if !rest.trim().is_empty() {
        parts.push(rest.trim_end());
    }
    parts
}

fn answer(
    config: &AiConfig,
    question: &str,
    text: &str,
    streaming: bool,
    index: usize,
    total: usize,
) -> Json {
    let mut footer = vec![format!("Model: {}", clip(&config.model, 150))];
    if total > 1 {
        footer.push(format!("phần {}/{total}", index + 1));
    }
    if streaming {
        footer.push(STREAMING_FOOTER.into());
    }
    let mut fields = Vec::new();
    if index == 0 {
        fields.push(field(QUESTION_FIELD, clip(question, MAX_REPLY), false));
    }
    let response = if text.is_empty() {
        PENDING_ANSWER.to_owned()
    } else if streaming && clip(text, MAX_REPLY).len() < text.len() {
        format!("{}\n\n*⏳ đang soạn tiếp...*", clip(text, MAX_REPLY - 40))
    } else {
        text.to_owned()
    };
    fields.push(field(ANSWER_FIELD, response, false));
    json!({
        "title": ANSWER_TITLE, "color": COLOR, "fields": fields,
        "footer": {"text": (footer.join(" · "))}, "timestamp": (crate::web::timestamp())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_explicit_bot_mentions_and_preserves_question_text() {
        let data = |content: &str| json!({"guild_id": "guild", "content": content, "author": {"id": "user"}});
        for (content, question) in [
            ("<@42> Xin chào 🍊", "Xin chào 🍊"),
            ("Giúp <@!42> mình\nnhé", "Giúp  mình\nnhé"),
            ("<@42> <@!42> hỏi <@7>", "hỏi <@7>"),
            ("  <@42> \n", ""),
        ] {
            assert_eq!(
                mention_question(&data(content), "42").as_deref(),
                Some(question)
            );
        }
        for content in ["@orenjineko xin chào", "<@420>", "<@7>", "@everyone", ""] {
            assert!(mention_question(&data(content), "42").is_none());
        }
        let mut reply = data("Không có token mention");
        reply["mentions"] = json!([{"id": "42"}]);
        reply["referenced_message"] = json!({"author": {"id": "42"}});
        assert!(mention_question(&reply, "42").is_none());
        assert!(mention_question(&data("<@42> hỏi"), "").is_none());
        for (key, value) in [
            ("guild_id", Json::from("")),
            ("webhook_id", Json::from("hook")),
        ] {
            let mut message = data("<@42> hỏi");
            message[key] = value;
            assert!(mention_question(&message, "42").is_none());
        }
        let mut bot = data("<@42> hỏi");
        bot["author"]["bot"] = true.into();
        assert!(mention_question(&bot, "42").is_none());
    }

    #[test]
    fn image_context_prioritizes_new_images_and_deduplicates() {
        let images = context_messages(
            vec![
                json!({"id": "1", "author": {"id": "1", "username": "Lan"}, "attachments": [{"filename": "a.png", "url": "https://image/a.png"}]}),
                json!({"id": "2", "author": {"id": "bot", "username": "Neko"}, "content": "Xin chào", "embeds": [{"image": {"url": "https://image/hidden"}}]}),
                json!({"id": "3", "author": {"id": "3", "username": "Nam"}, "embeds": [
                    {"image": {"url": "https://image/a.png"}, "thumbnail": {"proxy_url": "https://image/b"}},
                    {"image": {"url": "https://image/c"}, "thumbnail": {"proxy_url": "https://image/d"}},
                    {"image": {"url": "https://image/e"}}
                ]}),
            ],
            "bot",
        );
        assert_eq!(images.len(), 2);
        assert_eq!(images[0]["role"].str(), "assistant");
        assert_eq!(images[1]["content"].array().len(), 5);
        assert!(
            images[1]["content"][0]["text"]
                .str()
                .contains("[đã gửi hình ảnh]")
        );
    }

    #[test]
    fn parses_sse_split_across_network_chunks() {
        let (tx, rx) = channel();
        let mut sse = Sse::default();
        assert!(sse.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"Hel", &tx));
        assert!(!sse.push(b"lo\"}}]}\r\n\r\ndata: [DONE]\n", &tx));
        assert!(matches!(rx.try_recv(), Ok(Update::Text(text)) if text == "Hello"));
        assert!(sse.done);
    }

    #[test]
    fn reply_respects_utf16_limits_and_authentication_blocks_fallback() {
        let text = format!("{}\n\n{}", "🍊".repeat(490), "a".repeat(1500));
        let chunks = split_chunks(&text);
        assert_eq!(chunks[0], "🍊".repeat(490));
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk.encode_utf16().count() <= MAX_REPLY)
        );
        assert!(AiError::Http(415, Json::Null).retry_without_images());
        assert!(!AiError::Event(json!({"type": "rate_limit"})).retry_without_images());
    }
}

#[cfg(test)]
mod provider_tests {
    use super::*;
    use crate::test_support::{Reply, app, database, dictionary, mock, store};

    fn test_app() -> App {
        let (mut app, _) = mock(database(&[("words", dictionary())]), || app(store()));
        app.config.ai.enabled = true;
        app.discord.cache.write().unwrap().user = json!({"id": "42", "username": "Neko"});
        app
    }

    fn source() -> Json {
        json!({"id": "100", "channel_id": "channel", "guild_id": "guild", "author": {"id": "user"}, "content": "<@42> hỏi"})
    }

    fn initial() -> Reply {
        Reply::json(
            "POST",
            "/api/v10/channels/channel/messages",
            200,
            json!({"id": "reply"}),
        )
    }

    fn history() -> Reply {
        Reply::json(
            "GET",
            "/api/v10/channels/channel/messages?limit=10&before=100",
            200,
            json!([]),
        )
    }

    fn provider(text: &str) -> Reply {
        Reply::json(
            "POST",
            "/chat/completions",
            200,
            json!({"choices": [{"message": {"content": text}}]}),
        )
    }

    fn edit() -> Reply {
        Reply::empty("PATCH", "/api/v10/channels/channel/messages/reply")
    }

    #[test]
    fn bare_mentions_and_disabled_ai_only_send_safe_guidance() {
        let mut app = test_app();
        for (enabled, question, expected) in [
            (true, "", "Bạn muốn hỏi gì?"),
            (false, "hỏi", "chưa được cấu hình"),
        ] {
            app.config.ai.enabled = enabled;
            let (_, requests) = mock(vec![initial()], || {
                execute_message(&app, &source(), question).unwrap()
            });
            assert_eq!(requests.len(), 1);
            assert!(requests[0].body["content"].str().contains(expected));
            assert_eq!(
                requests[0].body["message_reference"]["message_id"].str(),
                "100"
            );
            assert_eq!(requests[0].body["allowed_mentions"]["parse"], json!([]));
            assert!(!requests[0].body["allowed_mentions"]["replied_user"].bool());
        }
    }

    #[test]
    fn mention_pipeline_uses_default_prompt_history_and_public_chunked_replies() {
        let app = test_app();
        let text = format!("{} @everyone", "a".repeat(1600));
        let (_, requests) = mock(
            vec![initial(), history(), provider(&text), edit(), initial()],
            || {
                message(&std::sync::Arc::new(app), source());
            },
        );
        assert_eq!(requests.len(), 5);
        assert_eq!(
            requests[2].body["messages"][0],
            json!({"role": "system", "content": "Test"})
        );
        assert_eq!(
            requests[2].body["messages"][1],
            json!({"role": "user", "content": "hỏi"})
        );
        for request in [&requests[0], &requests[3], &requests[4]] {
            assert_eq!(request.body["allowed_mentions"]["parse"], json!([]));
            assert!(!request.body["allowed_mentions"]["replied_user"].bool());
            assert_eq!(request.body["flags"].int() & 64, 0);
        }
        assert_eq!(
            requests[4].body["message_reference"]["message_id"].str(),
            "100"
        );
        assert!(
            requests[3].body["embeds"][0]["fields"]
                .array()
                .iter()
                .any(|field| field["value"].str().contains(&"a".repeat(100)))
        );
    }

    #[test]
    fn mention_failures_do_not_leave_loading_or_call_provider_without_a_reply() {
        let app = test_app();
        mock(
            vec![Reply::json(
                "POST",
                "/api/v10/channels/channel/messages",
                403,
                json!({"code": 50013}),
            )],
            || {
                assert!(execute_message(&app, &source(), "hỏi").is_err());
            },
        );
        let (_, requests) = mock(
            vec![
                initial(),
                Reply::json(
                    "GET",
                    "/api/v10/channels/channel/messages?limit=10&before=100",
                    403,
                    json!({"code": 50013}),
                ),
                edit(),
            ],
            || {
                execute_message(&app, &source(), "hỏi").unwrap();
            },
        );
        assert!(
            requests[2].body["content"]
                .str()
                .contains("Không thể đọc lịch sử")
        );
        let (_, requests) = mock(
            vec![
                initial(),
                history(),
                Reply::json(
                    "POST",
                    "/chat/completions",
                    401,
                    json!({"error": {"message": "Unauthorized"}}),
                ),
                edit(),
            ],
            || {
                execute_message(&app, &source(), "hỏi").unwrap();
            },
        );
        assert!(!requests[3].body["content"].str().is_empty());
        assert_eq!(requests[3].body["embeds"], json!([]));
    }

    #[test]
    fn mention_image_fallback_and_latex_upload_share_the_pipeline() {
        let app = test_app();
        let mut history = history();
        history.body = json!([{"id": "99", "author": {"id": "other", "username": "Lan"}, "content": "ảnh", "attachments": [{"filename": "a.png", "url": "https://image/a.png"}]}]).encode().into_bytes();
        let (_, requests) = mock(
            vec![
                initial(),
                history,
                Reply::json(
                    "POST",
                    "/chat/completions",
                    415,
                    json!({"error": {"message": "Unsupported image"}}),
                ),
                provider("Kết quả $x^2$"),
                edit(),
                initial(),
            ],
            || {
                execute_message(&app, &source(), "hỏi").unwrap();
            },
        );
        assert!(matches!(
            requests[2].body["messages"][1]["content"],
            Json::Array(_)
        ));
        assert!(matches!(
            requests[3].body["messages"][1]["content"],
            Json::Str(_)
        ));
        assert!(
            requests[4].body["content"]
                .str()
                .contains("không hỗ trợ xem ảnh")
        );
        let upload = &requests[5];
        assert!(
            upload
                .headers
                .iter()
                .any(|h| h.starts_with("Content-Type: multipart/form-data"))
        );
        let raw = String::from_utf8_lossy(&upload.raw_body);
        assert!(raw.contains("ai-latex.png"));
        let payload = raw
            .split_once("\r\n\r\n")
            .unwrap()
            .1
            .split("\r\n--")
            .next()
            .unwrap();
        let payload = Json::parse(payload.as_bytes()).unwrap();
        assert_eq!(
            payload["allowed_mentions"],
            json!({"parse": [], "replied_user": false})
        );
        assert_eq!(
            payload["message_reference"],
            json!({"message_id": "100", "fail_if_not_exists": false})
        );
    }

    #[test]
    fn history_uses_only_visible_answer_parts_in_chronological_order() {
        let config = test_app().config.ai;
        let first = answer(&config, "Kể chuyện", "Mở đầu", false, 0, 2);
        let last = answer(&config, "Kể chuyện", "Kết thúc", false, 1, 2);
        let first = json!({"id": "9", "author": {"id": "42"}, "embeds": [first]});
        let last =
            json!({"id": "10", "author": {"id": "42"}, "content": "⚠️ Cảnh báo", "embeds": [last]});
        assert_eq!(
            context_messages(vec![last.clone(), first], "42"),
            vec![
                json!({"role": "user", "content": "Kể chuyện"}),
                json!({"role": "assistant", "content": "Mở đầu"}),
                json!({"role": "assistant", "content": "Kết thúc"}),
            ]
        );
        assert_eq!(
            context_messages(vec![last], "42"),
            vec![json!({"role": "assistant", "content": "Kết thúc"})]
        );
    }

    #[test]
    fn history_restores_mention_question_only_when_source_text_is_missing() {
        let embed = answer(&test_app().config.ai, "hỏi", "đáp", false, 0, 1);
        let reply = json!({"id": "101", "author": {"id": "42"}, "embeds": [embed],
            "message_reference": {"message_id": "100"}});
        let mut original = source();
        original["author"]["username"] = "Lan".into();
        assert_eq!(
            context_messages(vec![reply.clone(), original], "42"),
            vec![
                json!({"role": "user", "content": "Lan: <@42> hỏi"}),
                json!({"role": "assistant", "content": "đáp"}),
            ]
        );
        assert_eq!(
            context_messages(vec![reply], "42"),
            vec![
                json!({"role": "user", "content": "hỏi"}),
                json!({"role": "assistant", "content": "đáp"}),
            ]
        );
    }

    #[test]
    fn history_ignores_private_unfinished_unrelated_and_other_authors_embeds() {
        let config = test_app().config.ai;
        let embed = answer(&config, "hỏi", "đáp", false, 0, 1);
        let streaming = answer(&config, "hỏi", "chưa xong", true, 0, 1);
        let empty = answer(&config, "hỏi", "  ", false, 0, 1);
        let messages = vec![
            json!({"author": {"id": "42"}, "flags": EPHEMERAL, "embeds": [(embed.clone())]}),
            json!({"author": {"id": "42"}, "embeds": [streaming]}),
            json!({"author": {"id": "42"}, "embeds": [empty]}),
            json!({"author": {"id": "42"}, "embeds": [{"title": "🔎 Preview LaTeX", "image": {"url": "https://image/preview.png"}}]}),
            json!({"author": {"id": "other", "bot": true}, "embeds": [(embed.clone())]}),
        ];
        assert!(context_messages(messages, "42").is_empty());
        assert!(context_messages(vec![json!({"embeds": [embed]})], "").is_empty());
    }

    #[test]
    fn slash_ai_restores_public_history_and_keeps_custom_system_and_private_followups() {
        let app = test_app();
        let previous = answer(&app.config.ai, "Thủ đô của Nhật?", "Tokyo", false, 0, 1);
        let mut history = history();
        history.body = json!([{"id": "99", "author": {"id": "42"}, "embeds": [previous]}])
            .encode()
            .into_bytes();
        let data = json!({"id": "100", "channel_id": "channel", "application_id": "app", "token": "secret", "data": {"options": [{"name": "message", "value": "hỏi"}, {"name": "system", "value": "Custom"}]}});
        let mut event = Interaction::received(
            &app.discord,
            data,
            Instant::now(),
            Instant::now() + Duration::from_secs(2),
            crate::discord::AckState::Deferred,
            true,
        );
        let path = "/api/v10/webhooks/app/secret/messages/@original";
        let (_, requests) = mock(
            vec![
                Reply::empty("PATCH", path),
                history,
                provider(&"a".repeat(1600)),
                Reply::empty("PATCH", path),
                Reply::empty("POST", "/api/v10/webhooks/app/secret"),
            ],
            || {
                execute(&app, &mut event).unwrap();
            },
        );
        assert_eq!(requests.len(), 5);
        assert_eq!(
            requests[2].body["messages"],
            json!([
                {"role": "system", "content": "Custom"},
                {"role": "user", "content": "Thủ đô của Nhật?"},
                {"role": "assistant", "content": "Tokyo"},
                {"role": "user", "content": "hỏi"}
            ])
        );
        assert_eq!(requests[4].body["flags"].int(), 64);
        assert_eq!(requests[4].body["allowed_mentions"]["parse"], json!([]));
    }

    #[test]
    fn upstream_supports_providers_that_return_json_instead_of_sse() {
        let config = AiConfig {
            enabled: true,
            base: "http://localhost/v1".into(),
            key: "test-key".into(),
            model: "test".into(),
            prompt: "Test".into(),
            timeout: Duration::from_secs(2),
        };
        let reply = Reply::json(
            "POST",
            "/v1/chat/completions",
            200,
            json!({
                "choices": [{"message": {"content": "Xin chào"}}]
            }),
        );
        let (_, requests) = mock(vec![reply], || {
            let (tx, rx) = channel();
            upstream(&config, &[json!({"role": "user", "content": "Chào"})], &tx).unwrap();
            assert!(matches!(rx.try_recv(), Ok(Update::Text(text)) if text == "Xin chào"));
        });
        let request = &requests[0];
        assert_eq!(
            request.headers,
            [
                "Content-Type: application/json",
                "Accept: text/event-stream",
                "Authorization: Bearer test-key",
            ],
        );
        assert_eq!(
            request.body,
            json!({
                "model": "test", "max_tokens": 2048, "stream": true,
                "messages": [{"role": "user", "content": "Chào"}]
            }),
        );
    }
}
