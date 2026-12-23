//! Fuzzing attachments: generated file names, contents and claimed types,
//! sent through the library and uploaded through the JSON route, then read
//! back, linked and downloaded. See `tests/common/fuzz.rs` for `FUZZ_SEED`
//! and `FUZZ_CASES`.

mod common;

use common::fuzz::{cases, nasty_text, samples, seed};
use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::http::client::Attachment as Upload;
use laravel::storage;
use laravel::testing::prelude::*;
use musonza_chat::{Attachment, NewAttachment, NewConversation, OutgoingMessage};
use proptest::prelude::*;

fn create() -> Application {
    common::configure()
        .with_services(|app| {
            app.instance(HeaderGuard);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route
                    .prefix("/chat")
                    .middleware(Authenticate::via::<HeaderGuard>())
                    .group(|route| {
                        musonza_chat::http::routes::<User>(route);
                    });
            });
        })
        .create()
}

const ALICE: User = User { id: 1 };
const BOB: User = User { id: 2 };

/// File contents: arbitrary bytes, often behind an image signature (or a
/// broken one), or a script dressed as a document.
fn contents() -> impl Strategy<Value = Vec<u8>> {
    let signature = prop_oneof![
        Just(Vec::new()),
        Just(b"\x89PNG\r\n\x1a\n".to_vec()),
        Just(vec![0xFF, 0xD8, 0xFF, 0xE0]),
        Just(b"GIF89a".to_vec()),
        Just(b"RIFF\0\0\0\0WEBPVP8 ".to_vec()),
        Just(b"RIFF\0\0\0\0WEB".to_vec()),
        Just(b"\x89PN".to_vec()),
        Just(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>".to_vec()),
        Just(b"<!doctype html><script>alert(1)</script>".to_vec()),
        Just(b"%PDF-1.4".to_vec()),
    ];

    (signature, proptest::collection::vec(any::<u8>(), 0..64)).prop_map(|(mut head, tail)| {
        head.extend(tail);
        head
    })
}

/// A claimed type: a real one, one with parameters, or nonsense.
fn claimed_type() -> impl Strategy<Value = Option<String>> {
    proptest::option::of(prop_oneof![
        Just("image/svg+xml".to_owned()),
        Just("text/html; charset=utf-8".to_owned()),
        Just("application/pdf".to_owned()),
        Just("image/png".to_owned()),
        nasty_text(8),
        "[a-z]{1,10}/[a-z0-9.+-]{1,20}",
    ])
}

/// What every stored attachment must look like, whatever was sent.
fn check_stored(case: &str, file: &Attachment, sent_bytes: &[u8]) {
    let name = file.name.as_str();
    assert!(!name.is_empty(), "{case}: empty name");
    assert!(name.chars().count() <= 255, "{case}: long name {name:?}");
    assert!(
        !name.contains(['/', '\\']) && name != "." && name != "..",
        "{case}: path in name {name:?}"
    );
    assert!(
        name.chars().all(|c| !c.is_control() && !is_bidi_control(c)),
        "{case}: control character in name {name:?}"
    );
    assert_eq!(name, name.trim(), "{case}: untrimmed name");

    assert_eq!(file.size, sent_bytes.len() as i64, "{case}");

    if let Some(mime) = &file.mime_type {
        assert!(is_media_type(mime), "{case}: stored type {mime:?}");
    }
    if file.is_image {
        assert!(
            matches!(
                file.mime_type.as_deref(),
                Some("image/png" | "image/jpeg" | "image/gif" | "image/webp")
            ),
            "{case}: image with type {:?}",
            file.mime_type
        );
    }
}

/// Characters that reorder text, which can disguise `exe.pdf` as `fdp.exe`.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A bare `type/subtype` media type of token characters.
fn is_media_type(value: &str) -> bool {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };

    value.len() <= 100
        && value
            .split_once('/')
            .is_some_and(|(kind, sub)| token(kind) && token(sub))
}

/// Downloads the file through the route and checks the headers a browser
/// acts on.
async fn check_download(case: &str, app: &Application, conversation: i64, file: &Attachment) {
    let response = app
        .get(format!(
            "/api/chat/conversations/{conversation}/messages/{}/attachments/{}",
            file.message_id, file.id
        ))
        .acting_as(&BOB)
        .await;

    assert_eq!(
        response.status().as_u16(),
        200,
        "{case}: {}",
        response.text()
    );

    let disposition = response
        .header("content-disposition")
        .unwrap_or_else(|| panic!("{case}: no visible-ASCII Content-Disposition"));
    let content_type = response.header("content-type").unwrap_or_default();

    if file.is_image {
        assert!(disposition.starts_with("inline"), "{case}: {disposition}");
        assert!(content_type.starts_with("image/"), "{case}: {content_type}");
    } else {
        assert!(
            disposition.starts_with("attachment"),
            "{case}: {disposition}"
        );
        assert_eq!(content_type, "application/octet-stream", "{case}");
    }
}

#[laravel::test(app = create)]
async fn any_file_sent_from_code_is_stored_safely(app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let strategy = (nasty_text(16), contents(), claimed_type());

    for (index, (name, bytes, claimed)) in samples(strategy, cases(160)).into_iter().enumerate() {
        let case = format!("seed {} case {index}: {name:?} {claimed:?}", seed());

        let mut file = NewAttachment::bytes(bytes.clone(), name.clone());
        if let Some(claimed) = &claimed {
            file = file.mime_type(claimed.clone());
        }

        let sent = conversation
            .send(&user(1), OutgoingMessage::text("").attach(file))
            .await
            .unwrap_or_else(|error| panic!("{case}: {error:#}"));

        let stored = Attachment::query()
            .filter(Attachment::message_id.eq(sent.id))
            .get()
            .await?;
        assert_eq!(stored.len(), 1, "{case}");
        check_stored(&case, &stored[0], &bytes);

        let url = stored[0]
            .url()
            .await
            .unwrap_or_else(|error| panic!("{case}: no link: {error:#}"));
        assert!(url.contains("signature="), "{case}: {url}");

        check_download(&case, &app, conversation.id, &stored[0]).await;
    }

    // Every message still lists, with every link signed.
    let listed = app
        .get(format!(
            "/api/chat/conversations/{}/messages?limit=100",
            conversation.id
        ))
        .acting_as(&BOB)
        .await;
    assert_eq!(listed.status().as_u16(), 200, "{}", listed.text());

    Ok(())
}

#[laravel::test(app = create)]
async fn any_upload_is_stored_safely(app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let path = format!("/api/chat/conversations/{}/messages", conversation.id);
    // Names a browser could send: no ASCII control characters or quotes,
    // which browsers escape and the test client's multipart encoding can't
    // carry. Everything else, bidi controls included, goes through raw.
    let name = nasty_text(16).prop_map(|name| {
        name.chars()
            .filter(|c| !c.is_ascii_control() && *c != '"')
            .collect::<String>()
    });

    for (index, (name, bytes)) in samples((name, contents()), cases(96))
        .into_iter()
        .enumerate()
    {
        let case = format!("seed {} case {index}: {name:?}", seed());

        let response = app
            .post(&path)
            .acting_as(&ALICE)
            .attach("files[]", Upload::from_data(bytes.clone(), name.clone()))
            .form([("body", "Sent a file")])
            .await;

        // The framework keeps only the last segment of a part's file name.
        // A part whose name is empty, or is then empty, such as `a\\`, may be
        // refused or read as an empty file input, as browsers send one.
        let blank_name = name.is_empty() || name.ends_with(['/', '\\']);
        if blank_name && response.status().as_u16() == 422 {
            continue;
        }
        assert_eq!(
            response.status().as_u16(),
            201,
            "{case}: {}",
            response.text()
        );

        let body = response.json();
        if blank_name && body["attachments"].as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        let id = body["attachments"][0]["id"]
            .as_i64()
            .unwrap_or_else(|| panic!("{case}: no attachment in {body}"));
        let file = Attachment::query()
            .filter(Attachment::id.eq(id))
            .first_or_fail()
            .await?;
        check_stored(&case, &file, &bytes);
        assert_eq!(body["attachments"][0]["name"], file.name, "{case}");
        assert_eq!(body["type"] == "image", file.is_image, "{case}");

        check_download(&case, &app, conversation.id, &file).await;
    }

    Ok(())
}
