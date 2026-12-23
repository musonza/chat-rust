use laravel::http::middleware::Throttle;
use laravel::http::{Method, Middleware, Next, Request, Response};
use rustrict::CensorStr;
use serde_json::{Map, Value};

use crate::config::services::Demo;

/// Guards the chat API when the demo is open to strangers (`DEMO_PUBLIC`):
/// refuses uploads, since the chat screen sends placeholders instead,
/// masks profanity in what people write, and rate-limits sending and typing
/// per person. Does nothing otherwise.
pub struct PublicDemo;

impl Middleware for PublicDemo {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let config = laravel::config();
        let Some(demo) = config.get::<Demo>().filter(|demo| demo.public) else {
            return Ok(next.run(request).await);
        };

        if request
            .header("content-type")
            .is_some_and(|kind| kind.trim_start().to_ascii_lowercase().starts_with("multipart/"))
        {
            return Err(laravel::abort_with(
                422,
                "Real uploads are off in the public demo. The chat screen sends a placeholder instead.",
            ));
        }

        request.transform_input(mask_profanity);

        match limited(&request) {
            Some(Limited::Messages) => {
                Throttle::per_minute(demo.messages_per_minute.max(1))
                    .bucket("demo-messages")
                    .handle(request, next)
                    .await
            }
            Some(Limited::Typing) => {
                Throttle::per_minute(demo.typing_per_minute.max(1))
                    .bucket("demo-typing")
                    .handle(request, next)
                    .await
            }
            None => Ok(next.run(request).await),
        }
    }
}

enum Limited {
    Messages,
    Typing,
}

/// Which limit a chat API request counts against: sending, editing or saving
/// a message (`POST …/messages`, `PATCH …/messages/{id}`,
/// `POST …/messages/{id}/save`), or typing.
fn limited(request: &Request) -> Option<Limited> {
    let segments: Vec<&str> = request.path().trim_end_matches('/').rsplit('/').take(2).collect();
    let method = request.method();

    match segments.as_slice() {
        ["messages", _] if method == Method::POST => Some(Limited::Messages),
        [id, "messages"] if method == Method::PATCH && id.parse::<i64>().is_ok() => Some(Limited::Messages),
        // A save writes a new message, and copies its files.
        ["save", _] if method == Method::POST => Some(Limited::Messages),
        ["typing", _] if method == Method::POST => Some(Limited::Typing),
        _ => None,
    }
}

/// Masks profanity in the fields people read: message bodies, group names,
/// reactions, and the names of placeholder files.
fn mask_profanity(input: &mut Map<String, Value>) {
    for field in ["body", "name", "reaction"] {
        if let Some(Value::String(text)) = input.get_mut(field) {
            mask(text);
        }
    }

    if let Some(Value::Array(files)) = input
        .get_mut("data")
        .and_then(|data| data.get_mut("demo_upload"))
        .and_then(|upload| upload.get_mut("files"))
    {
        for file in files {
            if let Some(Value::String(name)) = file.get_mut("name") {
                mask(name);
            }
        }
    }
}

/// Stars out the offending words, such as `f***`. Clean text is left exactly
/// as written (the filter would otherwise drop accents).
fn mask(text: &mut String) {
    if text.as_str().is_inappropriate() {
        *text = text.as_str().censor();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn masks_what_people_read_and_leaves_clean_text_alone() {
        let mut input = json!({
            "body": "what the fuck",
            "name": "Café crew",
            "reaction": "👍",
            "type": "shit",
            "data": { "demo_upload": { "files": [{ "name": "shit.png", "size": 3 }] } },
        });

        mask_profanity(input.as_object_mut().unwrap());

        assert_eq!(input["body"], "what the f***");
        assert_eq!(input["name"], "Café crew");
        assert_eq!(input["reaction"], "👍");
        assert_eq!(input["type"], "shit");
        assert_ne!(input["data"]["demo_upload"]["files"][0]["name"], "shit.png");
    }

    #[test]
    fn leaves_words_that_only_contain_profanity() {
        let mut input = json!({ "body": "Scunthorpe has a class assistant" });

        mask_profanity(input.as_object_mut().unwrap());

        assert_eq!(input["body"], "Scunthorpe has a class assistant");
    }
}
