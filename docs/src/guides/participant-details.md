# Participant details

The crate only knows participants as a type and an id. To show names and avatars, bind a `ParticipantDetails` hook; the HTTP routes then add `details` to every participant (in conversations and inbox entries) and `sender_details` to every message:

```rust
use musonza_chat::{DetailsMap, ParticipantDetails, ParticipantRef, details_fn};

Application::configure()
    .with_services(|app| {
        app.instance_as::<dyn ParticipantDetails>(details_fn(|people: Vec<ParticipantRef>| async move {
            let ids: Vec<i64> = people.iter().filter(|p| p.kind == "user").map(|p| p.id).collect();
            let users = User::query().filter(User::id.is_in(ids)).get().await?;

            Ok(users
                .into_iter()
                .map(|u| (ParticipantRef::new("user", u.id), json!({ "name": u.name, "avatar": u.avatar_url })))
                .collect::<DetailsMap>())
        }));
    })
```

The hook gets every participant a response mentions in one call, without duplicates, so it can load them in one query. Anyone it leaves out gets `null`, which is also what everyone gets until you bind a hook. For your own responses, `musonza_chat::participant_details(people).await?` calls the same hook. You can also implement the `ParticipantDetails` trait on a struct instead of using `details_fn`.
