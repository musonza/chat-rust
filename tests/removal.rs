mod common;

use common::user;
use laravel::testing::prelude::*;
use musonza_chat::{ChatError, MemberRemoval, MessagePage, NewConversation, Role};

fn error_of(result: laravel::Result<impl std::fmt::Debug>) -> String {
    let error = result.expect_err("should fail");
    match error.downcast_ref::<ChatError>() {
        Some(chat) => format!("{chat:?}"),
        None => panic!("unexpected error: {error}"),
    }
}

#[laravel::test(app = common::create)]
async fn the_creator_is_the_first_admin(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(2), user(3)])
        .created_by(&user(1))
        .start()
        .await?;

    let people = conversation.participants().await?;
    let roles: Vec<_> = people.iter().map(|p| (p.who(), p.is_admin())).collect();
    assert_eq!(roles, [(user(1), true), (user(2), false), (user(3), false)]);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn by_default_members_can_only_leave(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(2), user(3)])
        .created_by(&user(1))
        .start()
        .await?;

    // Not even the admin can remove someone else.
    let error = error_of(
        conversation
            .remove_participant_as(&user(1), &user(2), MemberRemoval::LeaveOnly)
            .await,
    );
    assert_eq!(error, "NotAllowedToRemove");

    conversation
        .remove_participant_as(&user(3), &user(3), MemberRemoval::LeaveOnly)
        .await?;
    assert!(!conversation.has_participant(&user(3)).await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn admins_can_remove_when_allowed(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(2), user(3)])
        .created_by(&user(1))
        .start()
        .await?;

    let error = error_of(
        conversation
            .remove_participant_as(&user(2), &user(3), MemberRemoval::Admins)
            .await,
    );
    assert_eq!(error, "NotAllowedToRemove");

    conversation
        .remove_participant_as(&user(1), &user(3), MemberRemoval::Admins)
        .await?;
    assert!(!conversation.has_participant(&user(3)).await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn any_member_keeps_the_php_behavior(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;

    conversation
        .remove_participant_as(&user(2), &user(3), MemberRemoval::AnyMember)
        .await?;
    assert!(!conversation.has_participant(&user(3)).await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn only_admins_change_roles(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(2), user(3)])
        .created_by(&user(1))
        .start()
        .await?;

    let error = error_of(
        conversation
            .set_role_as(&user(2), &user(3), Role::Admin)
            .await,
    );
    assert_eq!(error, "NotAnAdmin");

    let promoted = conversation
        .set_role_as(&user(1), &user(2), Role::Admin)
        .await?;
    assert!(promoted.is_admin());

    conversation
        .remove_participant_as(&user(2), &user(3), MemberRemoval::Admins)
        .await?;

    Ok(())
}

#[laravel::test]
async fn an_unknown_removal_rule_stops_the_app_from_booting() {
    let error = common::configure()
        .with_envs([("CHAT_MEMBER_REMOVAL", "everyone")])
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();

    assert!(error.contains("CHAT_MEMBER_REMOVAL"), "{error}");
}

#[laravel::test(app = common::create)]
async fn direct_conversations_keep_their_members_and_roles(
    _app: Application,
) -> laravel::Result<()> {
    let dm = NewConversation::direct(&user(1), &user(2)).start().await?;

    let error = error_of(
        dm.remove_participant_as(&user(1), &user(1), MemberRemoval::AnyMember)
            .await,
    );
    assert_eq!(error, "DirectConversationIsFixed");
    assert!(dm.has_participant(&user(1)).await?);

    let error = error_of(dm.remove_participants(&[user(2)]).await);
    assert_eq!(error, "DirectConversationIsFixed");

    let error = error_of(dm.set_role_unchecked(&user(2), Role::Admin).await);
    assert_eq!(error, "DirectConversationIsFixed");

    Ok(())
}

#[test]
fn removal_rules_parse() {
    assert_eq!(MemberRemoval::parse("").unwrap(), MemberRemoval::LeaveOnly);
    assert_eq!(
        MemberRemoval::parse(" leave_only ").unwrap(),
        MemberRemoval::LeaveOnly
    );
    assert_eq!(
        MemberRemoval::parse("admins").unwrap(),
        MemberRemoval::Admins
    );
    assert_eq!(
        MemberRemoval::parse("any_member").unwrap(),
        MemberRemoval::AnyMember
    );
    assert!(MemberRemoval::parse("everyone").is_err());
    assert_eq!(Role::Member.as_str(), "member");
}

#[laravel::test(app = common::create)]
async fn with_admins_only_admins_can_add(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(2), user(3)])
        .created_by(&user(1))
        .start()
        .await?;

    conversation
        .remove_participant_as(&user(1), &user(3), MemberRemoval::Admins)
        .await?;

    // A friend can't add the removed member straight back...
    let error = error_of(
        conversation
            .add_participants_as(&user(2), &[user(3)], MemberRemoval::Admins)
            .await,
    );
    assert_eq!(error, "NotAllowedToAdd");
    assert!(!conversation.has_participant(&user(3)).await?);

    // ...but an admin can.
    conversation
        .add_participants_as(&user(1), &[user(3)], MemberRemoval::Admins)
        .await?;
    assert!(conversation.has_participant(&user(3)).await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn other_rules_let_any_member_add(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(2)])
        .created_by(&user(1))
        .start()
        .await?;

    conversation
        .add_participants_as(&user(2), &[user(3)], MemberRemoval::LeaveOnly)
        .await?;
    conversation
        .add_participants_as(&user(3), &[user(4)], MemberRemoval::AnyMember)
        .await?;
    assert!(conversation.has_participant(&user(4)).await?);

    // Strangers can't add anyone.
    let error = error_of(
        conversation
            .add_participants_as(&user(9), &[user(5)], MemberRemoval::AnyMember)
            .await,
    );
    assert_eq!(error, "NotAParticipant(\"user:9\")");

    Ok(())
}

#[laravel::test(app = common::create)]
async fn new_members_start_when_they_join(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(2), user(3)])
        .created_by(&user(1))
        .start()
        .await?;
    conversation.send(&user(1), "Before Carol").await?;

    conversation.add_participants(&[user(4)]).await?;
    conversation.send(&user(1), "Welcome").await?;

    let seen = conversation
        .messages_for(&user(4), MessagePage::default())
        .await?;
    let bodies: Vec<_> = seen.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["Welcome"]);

    // Removed and added back, they don't see what was said while out.
    conversation.remove_participants(&[user(3)]).await?;
    conversation.send(&user(1), "While Bob was out").await?;
    conversation.add_participants(&[user(3)]).await?;

    let seen = conversation
        .messages_for(&user(3), MessagePage::default())
        .await?;
    assert!(seen.is_empty());

    Ok(())
}

fn showing_history() -> Application {
    common::configure()
        .with_env("CHAT_NEW_MEMBERS_SEE_HISTORY", "true")
        .create()
}

#[laravel::test(app = showing_history)]
async fn new_members_can_see_history_when_allowed(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(2)])
        .created_by(&user(1))
        .start()
        .await?;
    conversation.send(&user(1), "Before Carol").await?;

    conversation.add_participants(&[user(4)]).await?;

    let seen = conversation
        .messages_for(&user(4), MessagePage::default())
        .await?;
    assert_eq!(seen.len(), 1);
    // Still nothing unread for them.
    assert_eq!(conversation.unread_count(&user(4)).await?, 0);

    Ok(())
}
