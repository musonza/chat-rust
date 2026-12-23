# Participants and details

A participant is a kind and an id: `ParticipantRef::new("user", 42)`. The id is a `ParticipantId`, stored as text, so it can be an integer key, a UUID or any string, and the participant doesn't have to be a row in your database at all: a contact in a CRM, a Slack member or a phone number works the same way.

```rust
ParticipantRef::new("user", 42);                 // an integer key
ParticipantRef::new("user", user.uuid);          // a UUID (with the `uuid` feature, or `.to_string()`)
ParticipantRef::new("contact", "c_81f2");         // someone in another service
ParticipantRef::new("phone", "+263771234567");    // no record anywhere
```

`ParticipantId::from(42)` and `ParticipantId::from("42")` are the same id. JSON always carries ids as strings (`"messageable_id": "42"`), so large integer keys reach JavaScript intact; the HTTP routes accept a number or a string. Use `id.parse::<i64>()` (or your key type) to get your key back. Ids are at most 191 characters, kinds at most 100, and neither may be empty or hold control characters.

## Resolvers: who exists, and who they are

Register a resolver per kind. The package then checks every participant before they join a conversation, and asks the resolver for the names and avatars it shows:

```rust
use musonza_chat::participants::{accept_if, cached, fail_open};
use musonza_chat::{ParticipantId, RegistersParticipantKinds, Resolved};

Application::configure()
    .with_services(|app| {
        app.chat_participants()
            // The app's users: one query for the whole batch.
            .kind("user", |ids: Vec<ParticipantId>| async move {
                let ids: Vec<i64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
                let users = User::query().filter(User::id.is_in(ids)).get().await?;
                Ok(users
                    .into_iter()
                    .map(|u| (u.id.into(), json!({ "name": u.name, "avatar": u.avatar_url })))
                    .collect::<Resolved>())
            })
            // Contacts in another service: cached for five minutes, and let
            // through unchecked while the service is down.
            .kind("contact", fail_open(cached(Duration::from_secs(300), crm_contacts)))
            // Phone numbers: the shape is all there is to check.
            .kind("phone", accept_if(|id: &ParticipantId| is_e164(id.as_str())));
    })
```

A resolver gets a batch of ids of one kind, without duplicates, and returns the ones that exist, each with its details (`null` for none). Any id it leaves out doesn't exist, and adding it fails with `ChatError::UnknownParticipant` (422). The HTTP routes add the details to every participant (`details`) and message (`sender_details`).

- **No resolvers registered:** every well-formed participant is accepted, and details come from the `ParticipantDetails` hook below.
- **Some registered:** a kind without a resolver is refused, except your registered [bots](bots.md).
- **A resolver fails:** by default the change is refused with `ChatError::ParticipantLookupFailed` (503), so nobody unchecked gets in. Wrap it in `fail_open(..)` to report the error and let the ids through instead. Reads never fail: a failing resolver just gives no details.
- **`cached(ttl, resolver)`** keeps what the resolver finds in the app's default cache and asks only for ids it doesn't have. Ids it didn't find aren't cached, so new people show up at once.

For a resolver you want to test or reuse, implement the trait on a type:

```rust
use musonza_chat::{ParticipantId, ParticipantResolver};
use musonza_chat::participants::ResolveFuture;

struct SlackMembers { client: SlackClient }

impl ParticipantResolver for SlackMembers {
    fn resolve<'a>(&'a self, _kind: &'a str, ids: &'a [ParticipantId]) -> ResolveFuture<'a> {
        Box::pin(async move { self.client.users_info(ids).await })
    }
}
```

Call `musonza_chat::participants::check(&people).await?` to run the same check in your own code, and `musonza_chat::participant_details(people).await?` for details in your own responses.

## Who users may add

A resolver says who exists. It doesn't say who a user may reach, so over the HTTP routes users can only add participants of their own kind until you allow more. Give each other kind a rule:

```rust
use musonza_chat::participants::by_anyone;

app.chat_participants()
    .kind("contact", crm_contacts)
    // Each user can add the contacts they own.
    .addable("contact", |me: ParticipantRef, ids: Vec<ParticipantId>| async move {
        crm::owned_by(&me.id, ids).await
    })
    // Everyone can add any bot.
    .addable("bot", by_anyone());
```

A rule gets the logged-in user and a batch of ids of its kind, and returns the ones that user may add. Clients then name a contact with its kind, and can mix it with plain ids, which are of the user's own kind:

```json
{ "participant_ids": [{ "kind": "contact", "id": "c_81f2" }], "direct": true }
```

- Adding anyone the rule leaves out fails with `ChatError::NotAllowedToAddParticipant` (403), and nobody is added. The answer is the same whether or not they exist, so clients can't use it to look for ids.
- Whoever adds a participant can see their details. Use `by_anyone()` only for kinds whose names every user may see.
- A rule for the users' own kind limits that too, for example to people in the same company.
- Rules apply when users start conversations and add members over HTTP. A direct conversation that already exists still opens. Your own calls to `NewConversation` and `add_participants` skip them; run `participants::check_addable(&me, &people).await?` in handlers of your own that take participants from a client.

## Snapshots

When someone joins a conversation, what their resolver returned is stored with the membership as `meta`, so member lists and inboxes show names without calling the resolver. Snapshots don't follow later changes by themselves. When someone renames themselves, call `musonza_chat::participants::refresh_meta(&[who]).await?`, for example from a listener on your own user-updated event. To catch changes you don't hear about, such as names edited in another service, schedule the refresh job:

```rust
use musonza_chat::RefreshParticipantMeta;

.with_schedule(|schedule, _| {
    // Snapshots older than a day, 500 memberships per resolver call.
    schedule.job(RefreshParticipantMeta::default()).daily();
    // Or: RefreshParticipantMeta::older_than(Duration::from_secs(6 * 3600)).batch_size(200)
})
```

It pages through memberships whose snapshot is older than the given age, asks each kind's resolver about a page's participants in one call (through `cached` where you used it), and updates every membership of the people it finds. Participants a resolver no longer finds, or has no details for, keep their snapshot and are asked about again once the age has passed; kinds whose resolver fails are tried again next run. A job that has worked for about 20 seconds queues another for the rest, so a large table doesn't hit the queue worker's timeout. Nothing runs unless you schedule it; `musonza_chat::participants::refresh_stale_meta(age, batch_size)` does the same work inline. Set `CHAT_PARTICIPANT_META=false` to keep no snapshots and always ask the resolvers.

## People the app can no longer find

Someone can disappear from your app after they joined a conversation, such as a deleted user. Their memberships and messages stay. This command lists the members of conversations whose resolver no longer finds them:

```sh
laravel chat:missing-participants
```

```text
┌──────┬────┬────────────┬───────────────┐
│ Kind ┆ Id ┆ Name       ┆ Conversations │
╞══════╪════╪════════════╪═══════════════╡
│ user ┆ 42 ┆ Bob Moyo   ┆ 3             │
│ user ┆ 57 ┆ Carol Dube ┆ 1             │
└──────┴────┴────────────┴───────────────┘
Participants checked: 3. Not found: 2.
```

The name comes from their snapshot. The command only lists people; what to do about them is up to you. `--kind user` checks one kind, `--json` writes the list as JSON (with the whole snapshot as `meta`), and `--batch-size` sets how many ids a resolver gets at a time (500 unless you say otherwise, 1,000 at most).

It asks the resolvers past `cached(..)`, so someone deleted a minute ago is listed too. A resolver of your own that keeps a cache can do the same by implementing `ParticipantResolver::resolve_uncached`. When a resolver fails, nobody it was asked about is listed, also with `fail_open`; the command says so, goes on with the other kinds and exits with status 1. Kinds without a resolver are counted but not checked, and registered bots are left out. People who are no longer in any conversation, but whose messages remain, aren't checked.

## The details hook

Kinds without a resolver get details from the `ParticipantDetails` hook, if you bind one. It predates resolvers and doesn't check that anyone exists:

```rust
use musonza_chat::{DetailsMap, ParticipantDetails, ParticipantRef, details_fn};

app.instance_as::<dyn ParticipantDetails>(details_fn(|people: Vec<ParticipantRef>| async move {
    let ids: Vec<i64> = people.iter().filter(|p| p.kind == "user").filter_map(|p| p.id.parse().ok()).collect();
    let users = User::query().filter(User::id.is_in(ids)).get().await?;
    Ok(users
        .into_iter()
        .map(|u| (ParticipantRef::new("user", u.id), json!({ "name": u.name })))
        .collect::<DetailsMap>())
}));
```
