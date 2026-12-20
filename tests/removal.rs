mod common;

use common::user;
use laravel::testing::prelude::*;
use musonza_chat::{ChatError, MemberRemoval, NewConversation, Role};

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
