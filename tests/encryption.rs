mod common;

use common::user;
use laravel::crypt::Encrypter;
use laravel::model::create;
use laravel::testing::prelude::*;
use musonza_chat::{Message, MessagePage, NewConversation};

fn encrypting() -> Application {
    common::configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

#[laravel::test(app = common::create)]
async fn bodies_are_stored_as_sent_by_default(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let sent = conversation.send(&user(1), "Hello").await?;

    let stored = Message::find_or_fail(sent.id).await?;
    assert_eq!(stored.body, "Hello");
    assert!(!stored.is_encrypted);

    Ok(())
}

#[laravel::test(app = encrypting)]
async fn bodies_are_encrypted_at_rest(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let sent = conversation
        .send(&user(1), "The launch code is 1234")
        .await?;

    // The sender gets plain text back...
    assert_eq!(sent.body, "The launch code is 1234");
    assert!(sent.is_encrypted);

    // ...the row holds ciphertext that the app key opens...
    let stored = Message::find_or_fail(sent.id).await?;
    assert!(stored.is_encrypted);
    assert!(!stored.body.contains("launch code"));
    let encrypter = Encrypter::from_config(&laravel::config().app)?;
    assert_eq!(
        encrypter.decrypt_string(&stored.body)?,
        "The launch code is 1234"
    );

    // ...and reading through the package decrypts it.
    let page = conversation
        .messages_for(&user(2), MessagePage::latest(10))
        .await?;
    assert_eq!(page[0].body, "The launch code is 1234");

    Ok(())
}

#[laravel::test(app = encrypting)]
async fn messages_from_before_encryption_stay_readable(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;

    // A message stored before CHAT_ENCRYPT_MESSAGES was turned on.
    create!(Message {
        conversation_id: conversation.id,
        sender_type: "user",
        sender_id: 1_i64,
        body: "Old and plain",
    })
    .await?;
    conversation.send(&user(2), "New and secret").await?;

    let page = conversation
        .messages_for(&user(1), MessagePage::latest(10))
        .await?;
    let bodies: Vec<&str> = page.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["New and secret", "Old and plain"]);
    assert_eq!(
        page.iter().map(|m| m.is_encrypted).collect::<Vec<_>>(),
        [true, false]
    );

    Ok(())
}

#[laravel::test(app = encrypting)]
async fn messages_loaded_by_hand_can_be_decrypted(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let sent = conversation.send(&user(1), "Hi").await?;

    let mut stored = Message::find_or_fail(sent.id).await?;
    stored.decrypt()?;
    assert_eq!(stored.body, "Hi");

    Ok(())
}

#[laravel::test]
async fn encryption_without_a_key_refuses_to_boot() {
    let app = common::configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .with_env("APP_KEY", "")
        .create();

    let error = app
        .boot()
        .await
        .expect_err("boot should fail without APP_KEY");
    assert!(
        error.to_string().contains("CHAT_ENCRYPT_MESSAGES"),
        "{error}"
    );
}
