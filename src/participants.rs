//! Participant kinds: which ids of each kind exist, and who they are.
//!
//! A [`ParticipantRef`] is a kind and an id. The package doesn't need the
//! participant to be a row in the app's database, so a kind can be the
//! app's users (with integer or UUID keys), contacts in a CRM, Slack
//! members or phone numbers. Register a resolver per kind and the package
//! checks every participant before it is added to a conversation, and asks
//! the resolver for names and avatars to show:
//!
//! ```ignore
//! use musonza_chat::participants::{accept_if, cached, fail_open};
//! use musonza_chat::{ParticipantId, RegistersParticipantKinds, Resolved};
//!
//! Application::configure().with_services(|app| {
//!     app.chat_participants()
//!         // The app's users, with UUID keys.
//!         .kind("user", |ids: Vec<ParticipantId>| async move {
//!             let ids: Vec<Uuid> = ids.iter().filter_map(|id| id.parse().ok()).collect();
//!             let users = User::query().filter(User::id.is_in(ids)).get().await?;
//!             Ok(users
//!                 .into_iter()
//!                 .map(|u| (u.id.into(), json!({ "name": u.name })))
//!                 .collect::<Resolved>())
//!         })
//!         // Contacts in another service, cached for five minutes, let
//!         // through while that service is down.
//!         .kind("contact", fail_open(cached(Duration::from_secs(300), lookup_contacts)))
//!         // Phone numbers, checked for shape only.
//!         .kind("phone", accept_if(|id: &ParticipantId| is_e164(id.as_str())));
//! })
//! ```
//!
//! A resolver gets a batch of ids and returns the ones that exist, each
//! with its details (`null` for none). Ids it leaves out don't exist.
//!
//! With no resolvers registered, every well-formed participant is accepted,
//! as before. Once any is registered, a kind without one is refused, except
//! the participants of the app's registered [bots](crate::Bot).
//!
//! A resolver says who exists, not who a user may reach. The
//! [HTTP routes](crate::http) only let users add participants of their own
//! kind, until the app says who may add the others with
//! [`addable`](ParticipantKinds::addable).
//!
//! What a resolver returns for a participant is also stored with each of
//! their memberships as [`Participant::meta`](crate::Participant::meta), so
//! lists of members show names without calling the resolver. Turn that off
//! with `CHAT_PARTICIPANT_META=false`, and refresh it after someone changes
//! their name with [`refresh_meta`], or keep them fresh in the background
//! by scheduling the [`RefreshParticipantMeta`] job.
//!
//! People can disappear from the app after they joined. The
//! `chat:missing-participants` console command lists the members of
//! conversations their resolver no longer finds, and
//! `chat:clean-up-participants` removes them from their groups or makes them
//! anonymous. [`anonymize`] does the latter for people you name.

mod anonymize;
mod clean_up;
mod missing;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use laravel::container::Registrar;
use laravel::queue::{Queueable, job};

use crate::details::DetailsMap;
use crate::models::Participant;
use crate::tables::{self, prefixed};
use crate::{Bots, ChatConfig, ChatError, ParticipantId, ParticipantRef};

pub use anonymize::{ANONYMIZED_KIND, anonymize};
pub(crate) use clean_up::CleanUpParticipants;
pub(crate) use missing::MissingParticipants;

/// What a resolver found: each id that exists, with its details, such as
/// `{ "name": "Ada" }`, or `null` for none.
pub type Resolved = HashMap<ParticipantId, serde_json::Value>;

/// The future [`ParticipantResolver::resolve`] returns.
pub type ResolveFuture<'a> = Pin<Box<dyn Future<Output = laravel::Result<Resolved>> + Send + 'a>>;

/// Says which ids of one kind exist and who they are. Register one per kind
/// with [`ParticipantKinds::kind`]. An async closure that takes a
/// `Vec<ParticipantId>` and returns [`Resolved`] is one already; implement
/// the trait on a type of your own for something you want to test or reuse.
pub trait ParticipantResolver: Send + Sync + 'static {
    /// The ids among `ids`, all of kind `kind`, that exist, with their
    /// details. The list has no duplicates.
    fn resolve<'a>(&'a self, kind: &'a str, ids: &'a [ParticipantId]) -> ResolveFuture<'a>;

    /// [`resolve`](Self::resolve), without answers remembered from before.
    /// The `chat:missing-participants` command asks this way, so that someone
    /// just deleted isn't taken as still there. The same as `resolve` by
    /// default; implement it on a resolver that keeps a cache of its own, or
    /// that wraps another resolver.
    fn resolve_uncached<'a>(
        &'a self,
        kind: &'a str,
        ids: &'a [ParticipantId],
    ) -> ResolveFuture<'a> {
        self.resolve(kind, ids)
    }

    /// What to do when [`resolve`](Self::resolve) fails, such as when the
    /// service behind it is down. [`OnError::Refuse`] by default.
    fn on_error(&self) -> OnError {
        OnError::Refuse
    }
}

impl<F, Fut> ParticipantResolver for F
where
    F: Fn(Vec<ParticipantId>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Resolved>> + Send + 'static,
{
    fn resolve<'a>(&'a self, _kind: &'a str, ids: &'a [ParticipantId]) -> ResolveFuture<'a> {
        Box::pin(self(ids.to_vec()))
    }
}

/// What happens when a resolver fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OnError {
    /// Refuse the change with [`ChatError::ParticipantLookupFailed`]
    /// (status 503). Nobody unknown gets in while the resolver is down.
    Refuse,
    /// Report the error and accept the ids unchecked, without details.
    /// Chat keeps working while the resolver is down.
    Allow,
}

/// The registered participant kinds. Reach it with
/// [`app.chat_participants()`](RegistersParticipantKinds::chat_participants)
/// in `with_services`.
#[derive(Default, Clone)]
pub struct ParticipantKinds {
    kinds: HashMap<String, Arc<dyn ParticipantResolver>>,
    add_rules: HashMap<String, Arc<dyn AddRule>>,
}

impl ParticipantKinds {
    /// Registers the resolver for participants of `kind`, replacing any
    /// registered before.
    pub fn kind(
        &mut self,
        kind: impl Into<String>,
        resolver: impl ParticipantResolver,
    ) -> &mut Self {
        self.kinds.insert(kind.into(), Arc::new(resolver));
        self
    }

    /// Says which participants of `kind` a logged-in user may add to
    /// conversations through the [HTTP routes](crate::http), replacing any
    /// rule given before. Use [`by_anyone`] to let every user add all of them,
    /// or an async closure that takes the user and a batch of ids, and
    /// returns the ids that user may add:
    ///
    /// ```ignore
    /// app.chat_participants()
    ///     .kind("contact", lookup_contacts)
    ///     // Only contacts the user owns.
    ///     .addable("contact", |me: ParticipantRef, ids: Vec<ParticipantId>| async move {
    ///         crm::owned_by(&me.id, ids).await
    ///     })
    ///     .addable("bot", by_anyone());
    /// ```
    ///
    /// Without a rule, users can add participants of their own kind and no
    /// others. A rule for their own kind limits that too.
    pub fn addable(&mut self, kind: impl Into<String>, rule: impl AddRule) -> &mut Self {
        self.add_rules.insert(kind.into(), Arc::new(rule));
        self
    }

    /// Whether any kind has a resolver. With none, every well-formed
    /// participant is accepted.
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    /// The resolver for `kind`, if one is registered.
    pub fn resolver(&self, kind: &str) -> Option<Arc<dyn ParticipantResolver>> {
        self.kinds.get(kind).cloned()
    }
}

/// Adds `app.chat_participants()` to the registrar.
pub trait RegistersParticipantKinds {
    /// The participant kinds, to register [`kind`](ParticipantKinds::kind)s on.
    fn chat_participants(&mut self) -> &mut ParticipantKinds;
}

impl RegistersParticipantKinds for Registrar {
    fn chat_participants(&mut self) -> &mut ParticipantKinds {
        self.builder::<ParticipantKinds>()
    }
}

// ---------------------------------------------------------------- helpers

/// A resolver that accepts the ids `accept` approves, without details and
/// without a lookup: for kinds such as phone numbers, where the shape of
/// the id is all there is to check.
pub fn accept_if<P>(accept: P) -> AcceptIf<P>
where
    P: Fn(&ParticipantId) -> bool + Send + Sync + 'static,
{
    AcceptIf(accept)
}

/// See [`accept_if`].
pub struct AcceptIf<P>(P);

impl<P> ParticipantResolver for AcceptIf<P>
where
    P: Fn(&ParticipantId) -> bool + Send + Sync + 'static,
{
    fn resolve<'a>(&'a self, _kind: &'a str, ids: &'a [ParticipantId]) -> ResolveFuture<'a> {
        let found = ids
            .iter()
            .filter(|id| (self.0)(id))
            .map(|id| (id.clone(), serde_json::Value::Null))
            .collect();

        Box::pin(async move { Ok(found) })
    }
}

/// Wraps a resolver so what it finds is kept in the app's default cache
/// for `ttl`, and only ids missing from the cache are asked for. Ids the
/// resolver doesn't find aren't cached, so someone new is found as soon as
/// they exist. If the cache can't be read or written, the resolver is asked
/// directly and the error reported.
pub fn cached<R: ParticipantResolver>(ttl: Duration, resolver: R) -> Cached<R> {
    Cached { ttl, resolver }
}

/// See [`cached`].
pub struct Cached<R> {
    ttl: Duration,
    resolver: R,
}

impl<R: ParticipantResolver> ParticipantResolver for Cached<R> {
    fn resolve<'a>(&'a self, kind: &'a str, ids: &'a [ParticipantId]) -> ResolveFuture<'a> {
        Box::pin(async move {
            let keys: Vec<String> = ids.iter().map(|id| cache_key(kind, id)).collect();
            let hits: Vec<Option<serde_json::Value>> = match laravel::cache::many(&keys).await {
                Ok(hits) => hits,
                Err(error) => {
                    laravel::report(error);
                    vec![None; ids.len()]
                }
            };

            let mut found = Resolved::new();
            let mut missing = Vec::new();
            for (id, hit) in ids.iter().zip(hits) {
                match hit {
                    Some(details) => {
                        found.insert(id.clone(), details);
                    }
                    None => missing.push(id.clone()),
                }
            }

            if missing.is_empty() {
                return Ok(found);
            }

            let fresh = self.resolver.resolve(kind, &missing).await?;
            let entries: Vec<(String, &serde_json::Value)> = fresh
                .iter()
                .map(|(id, details)| (cache_key(kind, id), details))
                .collect();
            let ttl = laravel::time::ExactDuration::from(self.ttl);
            if let Err(error) = laravel::cache::put_many(entries, ttl).await {
                laravel::report(error);
            }

            found.extend(fresh);
            Ok(found)
        })
    }

    fn resolve_uncached<'a>(
        &'a self,
        kind: &'a str,
        ids: &'a [ParticipantId],
    ) -> ResolveFuture<'a> {
        self.resolver.resolve_uncached(kind, ids)
    }

    fn on_error(&self) -> OnError {
        self.resolver.on_error()
    }
}

fn cache_key(kind: &str, id: &ParticipantId) -> String {
    let key = ParticipantRef::new(kind, id).key();
    if key.len() <= 150 {
        format!("musonza_chat.participant.{key}")
    } else {
        format!(
            "musonza_chat.participant.sha256.{}",
            crate::text::sha256_hex(key.as_bytes())
        )
    }
}

/// Wraps a resolver so that when it fails, the ids are accepted unchecked
/// and the error is reported ([`OnError::Allow`]), instead of the change
/// being refused.
pub fn fail_open<R: ParticipantResolver>(resolver: R) -> FailOpen<R> {
    FailOpen(resolver)
}

/// See [`fail_open`].
pub struct FailOpen<R>(R);

impl<R: ParticipantResolver> ParticipantResolver for FailOpen<R> {
    fn resolve<'a>(&'a self, kind: &'a str, ids: &'a [ParticipantId]) -> ResolveFuture<'a> {
        self.0.resolve(kind, ids)
    }

    fn resolve_uncached<'a>(
        &'a self,
        kind: &'a str,
        ids: &'a [ParticipantId],
    ) -> ResolveFuture<'a> {
        self.0.resolve_uncached(kind, ids)
    }

    fn on_error(&self) -> OnError {
        OnError::Allow
    }
}

// ------------------------------------------------------------- who adds whom

/// The future [`AddRule::allowed`] returns.
pub type AddRuleFuture<'a> =
    Pin<Box<dyn Future<Output = laravel::Result<Vec<ParticipantId>>> + Send + 'a>>;

/// Says which participants of one kind a user may add to conversations
/// through the [HTTP routes](crate::http). Give one per kind to
/// [`ParticipantKinds::addable`]. An async closure that takes a
/// [`ParticipantRef`] and a `Vec<ParticipantId>` and returns the allowed ids
/// is one already.
pub trait AddRule: Send + Sync + 'static {
    /// The ids among `ids`, all of the rule's kind, that `me` may add. The
    /// list has no duplicates and never includes `me`. If this fails, nobody
    /// is added and the error goes to the client.
    fn allowed<'a>(&'a self, me: &'a ParticipantRef, ids: &'a [ParticipantId])
    -> AddRuleFuture<'a>;
}

impl<F, Fut> AddRule for F
where
    F: Fn(ParticipantRef, Vec<ParticipantId>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Vec<ParticipantId>>> + Send + 'static,
{
    fn allowed<'a>(
        &'a self,
        me: &'a ParticipantRef,
        ids: &'a [ParticipantId],
    ) -> AddRuleFuture<'a> {
        Box::pin(self(me.clone(), ids.to_vec()))
    }
}

/// An [`AddRule`] that lets every user add every participant of the kind
/// that exists. Whoever can add a participant can read their details, so
/// for people whose names are private, give a rule that checks the user.
pub fn by_anyone() -> ByAnyone {
    ByAnyone
}

/// See [`by_anyone`].
pub struct ByAnyone;

impl AddRule for ByAnyone {
    fn allowed<'a>(
        &'a self,
        _me: &'a ParticipantRef,
        ids: &'a [ParticipantId],
    ) -> AddRuleFuture<'a> {
        Box::pin(async move { Ok(ids.to_vec()) })
    }
}

/// Checks that `me` may add each of `people` to a conversation, by the
/// [`addable`](ParticipantKinds::addable) rule for each kind. The HTTP routes
/// run it before they start a conversation or add members; run it in
/// handlers of your own that take participants from a client. It doesn't
/// check that they exist, which [`check`] does.
///
/// # Errors
///
/// [`ChatError::InvalidParticipant`] for an empty, overlong or malformed
/// kind or id, [`ChatError::NotAllowedToAddParticipant`] for the first one
/// `me` may not add, and whatever error a rule returns.
pub async fn check_addable(me: &ParticipantRef, people: &[ParticipantRef]) -> laravel::Result<()> {
    if let Some(bad) = people.iter().find(|who| !who.is_valid()) {
        return Err(ChatError::InvalidParticipant(bad.key()).into());
    }

    let kinds = kinds().await?;
    let others: Vec<ParticipantRef> = people.iter().filter(|who| *who != me).cloned().collect();

    for (kind, ids) in by_kind(&others) {
        let allowed = match kinds.add_rules.get(kind) {
            Some(rule) => rule.allowed(me, &ids).await?,
            None if kind == me.kind => continue,
            None => Vec::new(),
        };

        if let Some(refused) = ids.into_iter().find(|id| !allowed.contains(id)) {
            let who = ParticipantRef::new(kind, refused);
            return Err(ChatError::NotAllowedToAddParticipant(who.key()).into());
        }
    }

    Ok(())
}

// ---------------------------------------------------------------- checks

async fn kinds() -> laravel::Result<laravel::container::Inject<ParticipantKinds>> {
    laravel::resolve::<ParticipantKinds>().await
}

fn by_kind(people: &[ParticipantRef]) -> BTreeMap<&str, Vec<ParticipantId>> {
    let mut grouped: BTreeMap<&str, Vec<ParticipantId>> = BTreeMap::new();
    for who in people {
        let ids = grouped.entry(who.kind.as_str()).or_default();
        if !ids.contains(&who.id) {
            ids.push(who.id.clone());
        }
    }
    grouped
}

/// Checks that each of `people` may join a conversation: that it can be
/// stored and, when any resolver is registered, that its kind's resolver
/// finds it. Returns the details the resolvers gave.
///
/// # Errors
///
/// [`ChatError::InvalidParticipant`] for an empty, overlong or malformed
/// kind or id, [`ChatError::UnknownParticipant`] for one that doesn't
/// exist or whose kind has no resolver, and
/// [`ChatError::ParticipantLookupFailed`] when a resolver that refuses on
/// error fails.
pub async fn check(people: &[ParticipantRef]) -> laravel::Result<DetailsMap> {
    if let Some(bad) = people.iter().find(|who| !who.is_valid()) {
        return Err(ChatError::InvalidParticipant(bad.key()).into());
    }

    let kinds = kinds().await?;
    let mut details = DetailsMap::new();
    if kinds.is_empty() {
        return Ok(details);
    }

    let bots = laravel::resolve::<Bots>().await?;
    let people: Vec<ParticipantRef> = people
        .iter()
        .filter(|who| !bots.is_bot(*who))
        .cloned()
        .collect();

    for (kind, ids) in by_kind(&people) {
        let Some(resolver) = kinds.resolver(kind) else {
            let who = ParticipantRef::new(kind, ids[0].clone());
            return Err(ChatError::UnknownParticipant(who.key()).into());
        };

        let found = match resolver.resolve(kind, &ids).await {
            Ok(found) => found,
            Err(error) => {
                laravel::report(error);
                match resolver.on_error() {
                    OnError::Allow => continue,
                    _ => return Err(ChatError::ParticipantLookupFailed(kind.to_owned()).into()),
                }
            }
        };

        for id in ids {
            match found.get(&id) {
                None => {
                    return Err(
                        ChatError::UnknownParticipant(ParticipantRef::new(kind, id).key()).into(),
                    );
                }
                Some(serde_json::Value::Null) => {}
                Some(value) => {
                    details.insert(ParticipantRef::new(kind, id), value.clone());
                }
            }
        }
    }

    Ok(details)
}

/// Details from the registered resolvers for the participants whose kind
/// has one; the rest are left out. A resolver that fails is reported and
/// gives no details, so a page still loads while it is down.
pub(crate) async fn resolved_details(people: &[ParticipantRef]) -> laravel::Result<Lookup> {
    let kinds = kinds().await?;
    let mut details = DetailsMap::new();
    let mut unresolved = Vec::new();
    let mut failed_kinds = Vec::new();

    for (kind, ids) in by_kind(people) {
        let Some(resolver) = kinds.resolver(kind) else {
            unresolved.extend(ids.into_iter().map(|id| ParticipantRef::new(kind, id)));
            continue;
        };

        match resolver.resolve(kind, &ids).await {
            Ok(found) => {
                for (id, value) in found {
                    if !value.is_null() {
                        details.insert(ParticipantRef::new(kind, id), value);
                    }
                }
            }
            Err(error) => {
                laravel::report(error);
                failed_kinds.push(kind.to_owned());
            }
        }
    }

    Ok(Lookup {
        details,
        unresolved,
        failed_kinds,
    })
}

/// What [`resolved_details`] found.
pub(crate) struct Lookup {
    /// The details the resolvers gave.
    pub(crate) details: DetailsMap,
    /// Participants whose kind has no resolver.
    pub(crate) unresolved: Vec<ParticipantRef>,
    /// Kinds whose resolver failed, so nothing is known about their people.
    pub(crate) failed_kinds: Vec<String>,
}

/// Whether participant snapshots are kept, from `CHAT_PARTICIPANT_META`.
pub(crate) fn keeps_meta() -> bool {
    laravel::config().section::<ChatConfig>().participant_meta
}

/// Asks the resolvers about `people` again and stores what they say as the
/// [`meta`](Participant::meta) of each of their memberships. Call it when
/// someone changes their name or avatar, such as from a listener on the
/// app's own user-updated event. Does nothing with `CHAT_PARTICIPANT_META`
/// off. Participants a resolver no longer finds keep their old snapshot.
pub async fn refresh_meta(people: &[ParticipantRef]) -> laravel::Result<()> {
    if !keeps_meta() || people.is_empty() {
        return Ok(());
    }

    let details = crate::participant_details(people.iter().cloned()).await?;
    store_meta(details).await?;

    Ok(())
}

/// Stores each participant's details as the `meta` of all their
/// memberships. Returns how many memberships changed.
async fn store_meta(details: DetailsMap) -> laravel::Result<u64> {
    let now = laravel::now().timestamp();
    let mut changed = 0;

    for (who, meta) in details {
        changed += Participant::query()
            .filter(Participant::of(&who))
            .update()
            .meta(Some(meta))
            .meta_refreshed_at(Some(now))
            .await?;
    }

    Ok(changed)
}

/// Refreshes snapshots older than `older_than` (or never filled in), a
/// page of `batch_size` memberships at a time: each page's participants go
/// to their resolvers in one call per kind, and what comes back is stored
/// on every membership of those participants. Returns how many memberships
/// were refreshed.
///
/// Participants a resolver no longer finds, or gives no details for, keep
/// their snapshot and are asked about again once `older_than` has passed.
/// Kinds whose resolver fails are tried again on the next run. Resolvers
/// wrapped in [`cached`] answer from the cache where they can. Does nothing
/// with `CHAT_PARTICIPANT_META` off.
pub async fn refresh_stale_meta(older_than: Duration, batch_size: u64) -> laravel::Result<u64> {
    let (refreshed, _) = refresh_pages(older_than, batch_size, 0, None).await?;

    Ok(refreshed)
}

/// [`refresh_stale_meta`] from the membership after id `after`, until every
/// page is done or `budget` has passed. Returns how many memberships were
/// refreshed, and where to go on from when the budget ran out.
async fn refresh_pages(
    older_than: Duration,
    batch_size: u64,
    mut after: i64,
    budget: Option<Duration>,
) -> laravel::Result<(u64, Option<i64>)> {
    if !keeps_meta() {
        return Ok((0, None));
    }

    let started = Instant::now();
    let age = laravel::time::SignedDuration::try_from(older_than)
        .unwrap_or(laravel::time::SignedDuration::MAX);
    let cutoff = laravel::now().timestamp() - age;
    let batch_size = batch_size.max(1);
    let mut refreshed = 0;

    loop {
        let page = Participant::query()
            .filter(
                Participant::id.gt(after)
                    & (Participant::meta_refreshed_at.is_null()
                        | Participant::meta_refreshed_at.lt(cutoff)),
            )
            .order_by(Participant::id)
            .limit(batch_size)
            .get()
            .await?;

        let Some(last) = page.last() else {
            break;
        };
        after = last.id;

        refreshed += refresh_page(&page).await?;

        if (page.len() as u64) < batch_size {
            break;
        }
        if budget.is_some_and(|budget| started.elapsed() >= budget) {
            return Ok((refreshed, Some(after)));
        }
    }

    Ok((refreshed, None))
}

/// Asks about everyone in one page of memberships and stores the answers.
/// Returns how many memberships were refreshed.
async fn refresh_page(page: &[Participant]) -> laravel::Result<u64> {
    let people: Vec<ParticipantRef> = page
        .iter()
        .map(Participant::who)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (mut details, failed_kinds) = crate::details::look_up(&people).await?;

    // Most snapshots are still right. Those only need a new date, which one
    // statement can give them all.
    let mut outdated: BTreeSet<ParticipantRef> = BTreeSet::new();
    for chunk in people.chunks(UPDATE_CHUNK) {
        let memberships: Vec<MetaRow> = tables::table(prefixed!("participants"))
            .select(["messageable_type", "messageable_id", "meta"])
            .filter(Participant::of_any(chunk))
            .get()
            .await?;
        for row in memberships {
            let who = ParticipantRef::new(row.messageable_type, row.messageable_id);
            if details
                .get(&who)
                .is_some_and(|now| row.meta.as_ref() != Some(now))
            {
                outdated.insert(who);
            }
        }
    }

    let changed: DetailsMap = outdated
        .iter()
        .filter_map(|who| details.remove_entry(who))
        .collect();
    let mut refreshed = store_meta(changed).await?;

    let (unchanged, unanswered): (Vec<ParticipantRef>, Vec<ParticipantRef>) = people
        .into_iter()
        .filter(|who| !outdated.contains(who) && !failed_kinds.contains(&who.kind))
        .partition(|who| details.contains_key(who));
    refreshed += mark_asked(&unchanged).await?;
    mark_asked(&unanswered).await?;

    Ok(refreshed)
}

/// How many participants one statement names at most.
const UPDATE_CHUNK: usize = 1_000;

#[derive(Debug, laravel::db::FromRow)]
struct MetaRow {
    messageable_type: String,
    messageable_id: String,
    meta: Option<serde_json::Value>,
}

/// Records that `people` were asked about now, on all their memberships,
/// leaving their snapshots as they are. Returns how many memberships.
async fn mark_asked(people: &[ParticipantRef]) -> laravel::Result<u64> {
    let now = laravel::now().timestamp();
    let mut marked = 0;

    for chunk in people.chunks(UPDATE_CHUNK) {
        marked += Participant::query()
            .filter(Participant::of_any(chunk))
            .update()
            .meta_refreshed_at(Some(now))
            .await?;
    }

    Ok(marked)
}

/// How long one [`RefreshParticipantMeta`] job works before it leaves the
/// rest to another. Queue workers stop a job after 60 seconds by default.
const JOB_BUDGET: Duration = Duration::from_secs(20);

/// A queued job that refreshes stale participant snapshots with
/// [`refresh_stale_meta`]. After about 20 seconds it queues another job for
/// the rest, so a large table doesn't run into the worker's timeout.
/// Nothing runs it unless the app schedules it:
///
/// ```ignore
/// .with_schedule(|schedule, _| {
///     schedule.job(RefreshParticipantMeta::default()).daily();
/// })
/// ```
#[derive(Debug, Queueable)]
pub struct RefreshParticipantMeta {
    /// Snapshots older than this many seconds are refreshed. One day by default.
    pub older_than_secs: u64,
    /// How many memberships are read, and sent to the resolvers, at a time.
    /// 500 by default.
    pub batch_size: u64,
    /// Go on from the membership after this id. 0, the start, by default;
    /// the job sets it when it queues the rest of its work.
    #[serde(default)]
    pub after_id: i64,
}

impl Default for RefreshParticipantMeta {
    fn default() -> Self {
        Self {
            older_than_secs: 86_400,
            batch_size: 500,
            after_id: 0,
        }
    }
}

impl RefreshParticipantMeta {
    /// Refreshes snapshots older than `age`.
    pub fn older_than(age: Duration) -> Self {
        Self {
            older_than_secs: age.as_secs(),
            ..Self::default()
        }
    }

    /// Reads this many memberships at a time.
    pub fn batch_size(mut self, batch_size: u64) -> Self {
        self.batch_size = batch_size;
        self
    }
}

#[job(name = "musonza_chat.refresh_participant_meta", tries = 1)]
impl RefreshParticipantMeta {
    async fn handle(self) -> laravel::Result<()> {
        let older_than = Duration::from_secs(self.older_than_secs);
        let (_, rest) =
            refresh_pages(older_than, self.batch_size, self.after_id, Some(JOB_BUDGET)).await?;

        if let Some(after_id) = rest {
            laravel::queue::dispatch(Self { after_id, ..self }).await?;
        }

        Ok(())
    }
}
