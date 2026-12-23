use gcp_auth::{CustomServiceAccount, TokenProvider};
use laravel::http::client;
use laravel::model::update;
use musonza_chat::UnreadMessages;
use serde_json::json;
use tokio::sync::OnceCell;

use crate::config::services::Firebase;
use crate::models::Device;

pub async fn notify(unread: UnreadMessages) -> laravel::Result<()> {
    if unread.recipient.kind != "user" {
        return Ok(());
    }
    let user_id = unread.recipient.id.parse::<u64>()?;
    let devices = Device::query()
        .filter(Device::user_id.eq(user_id) & Device::push_id.is_not_null())
        .get()
        .await?;

    for device in devices {
        // Report a failure instead of returning it, so one bad phone doesn't
        // make the job run again and notify the others twice.
        if let Err(error) = push(device, &unread).await {
            laravel::report(error);
        }
    }

    Ok(())
}

/// Sends through Firebase, which reaches iPhones as well as Android.
async fn push(mut device: Device, unread: &UnreadMessages) -> laravel::Result<()> {
    let config = laravel::config();
    let project = &config.section::<Firebase>().project;
    let preview = unread.messages.last().map(|message| message.body.as_str());
    let text = preview
        .filter(|body| !body.is_empty())
        .unwrap_or("Open the app to read it");

    let response = client::post(format!(
        "https://fcm.googleapis.com/v1/projects/{project}/messages:send"
    ))
    .token(firebase_access_token().await?)
    .json(json!({
        "message": {
            "fid": device.push_id,
            "notification": { "title": unread.subject(), "body": text },
            // Values must be strings. The app opens this conversation on a tap.
            "data": { "conversation_id": unread.conversation.id.to_string() },
        },
    }))
    .await?;

    if response.status() == 404 {
        // The app was uninstalled, or its id was replaced.
        update!(device {
            push_id: None::<String>
        })
        .await?;
        return Ok(());
    }
    response.ensure_successful()?;

    Ok(())
}

/// A short-lived token for Firebase, kept until it is about to expire.
async fn firebase_access_token() -> laravel::Result<String> {
    static ACCOUNT: OnceCell<CustomServiceAccount> = OnceCell::const_new();

    let account = ACCOUNT
        .get_or_try_init(async || {
            let config = laravel::config();
            CustomServiceAccount::from_file(&config.section::<Firebase>().credentials)
        })
        .await?;
    let token = account
        .token(&["https://www.googleapis.com/auth/firebase.messaging"])
        .await?;

    Ok(token.as_str().to_owned())
}
