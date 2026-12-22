//! The participant details hook: lets the application say who a
//! participant is, such as a name and an avatar, so API responses can show
//! people instead of bare ids.
//!
//! Resolvers registered per kind with
//! [`app.chat_participants()`](crate::RegistersParticipantKinds::chat_participants)
//! give details too, and also check that participants exist; prefer them.
//! This hook still answers for kinds without a resolver.
//!
//! The package stores participants as a [`ParticipantRef`] (a type name and
//! an id) and knows nothing about the application's user table. Bind an
//! implementation of [`ParticipantDetails`] in the container and the HTTP
//! routes add a `details` object to every participant and a `sender_details`
//! object to every message:
//!
//! ```ignore
//! use musonza_chat::{DetailsMap, ParticipantDetails, ParticipantRef, details_fn};
//!
//! Application::configure()
//!     .with_services(|app| {
//!         app.instance_as::<dyn ParticipantDetails>(details_fn(|people: Vec<ParticipantRef>| async move {
//!             let ids: Vec<i64> = people.iter().filter(|p| p.kind == "user").filter_map(|p| p.id.parse().ok()).collect();
//!             let users = User::query().filter(User::id.is_in(ids)).get().await?;
//!
//!             Ok(users
//!                 .into_iter()
//!                 .map(|u| (ParticipantRef::new("user", u.id), json!({ "name": u.name, "avatar": u.avatar_url })))
//!                 .collect::<DetailsMap>())
//!         }));
//!     })
//! ```
//!
//! The hook is called once per response with every participant the
//! response mentions, so it can load them in one query. Participants it
//! leaves out of its map get `null` details.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::ParticipantRef;

/// Details by participant, as [`ParticipantDetails::details`] returns them.
pub type DetailsMap = HashMap<ParticipantRef, serde_json::Value>;

/// The future [`ParticipantDetails::details`] returns.
pub type DetailsFuture<'a> = Pin<Box<dyn Future<Output = laravel::Result<DetailsMap>> + Send + 'a>>;

/// Supplies details, such as a name and an avatar, for participants.
/// Bind it as `dyn ParticipantDetails`; [`details_fn`] turns an async
/// closure into one.
pub trait ParticipantDetails: Send + Sync + 'static {
    /// Details for each of `people` that the application knows. The list
    /// has no duplicates.
    fn details<'a>(&'a self, people: &'a [ParticipantRef]) -> DetailsFuture<'a>;
}

/// The default hook, bound by [`ChatServiceProvider`](crate::ChatServiceProvider):
/// no details for anyone.
pub struct NoDetails;

impl ParticipantDetails for NoDetails {
    fn details<'a>(&'a self, _people: &'a [ParticipantRef]) -> DetailsFuture<'a> {
        Box::pin(async { Ok(DetailsMap::new()) })
    }
}

/// A [`ParticipantDetails`] made from an async closure; see [`details_fn`].
pub struct DetailsFn<F>(F);

/// Makes a [`ParticipantDetails`] from a closure that takes the participants
/// and returns a future of their [`DetailsMap`].
pub fn details_fn<F, Fut>(resolve: F) -> Arc<dyn ParticipantDetails>
where
    F: Fn(Vec<ParticipantRef>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<DetailsMap>> + Send + 'static,
{
    Arc::new(DetailsFn(resolve))
}

impl<F, Fut> ParticipantDetails for DetailsFn<F>
where
    F: Fn(Vec<ParticipantRef>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<DetailsMap>> + Send + 'static,
{
    fn details<'a>(&'a self, people: &'a [ParticipantRef]) -> DetailsFuture<'a> {
        Box::pin((self.0)(people.to_vec()))
    }
}

/// Details for `people`, skipping duplicates: from the resolver of each
/// kind that has one (see [`participants`](crate::participants)), and from
/// the application's [`ParticipantDetails`] hook for the rest, in one call. For building your own responses; the HTTP routes
/// already call it.
pub async fn participant_details<I>(people: I) -> laravel::Result<DetailsMap>
where
    I: IntoIterator<Item = ParticipantRef>,
{
    let people: Vec<ParticipantRef> = people
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    Ok(look_up(&people).await?.0)
}

/// Details for `people`, who must be free of duplicates, and the kinds whose
/// resolver failed.
pub(crate) async fn look_up(
    people: &[ParticipantRef],
) -> laravel::Result<(DetailsMap, Vec<String>)> {
    if people.is_empty() {
        return Ok((DetailsMap::new(), Vec::new()));
    }

    let found = crate::participants::resolved_details(people).await?;
    let mut details = found.details;

    if !found.unresolved.is_empty() {
        let hook = laravel::resolve::<dyn ParticipantDetails>().await?;
        details.extend(hook.details(&found.unresolved).await?);
    }

    Ok((details, found.failed_kinds))
}
