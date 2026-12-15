//! Cross-team events: a dated period during which the TAK accounts of several teams share
//! one more group, so their people see each other in ATAK.
//!
//! Nothing is stored about the state of an event beyond its two dates and a cancellation
//! date: the state is a function of the clock ([`phase`]), so an event starts and ends
//! without anyone writing anything, and a reconciliation pass run at any time gives every
//! account the groups it must have at that time ([`access_groups`]).
//!
//! An event has one or more groups, each with its own channel (TAK group). A team takes part
//! as a player of one group or as an observer of all of them, and a single access can be
//! placed apart from its team ([`Placement`]). What an account sees and who sees it comes
//! from the directions TAK Server gives to LDAP group names: a player is in `cn=<channel>`
//! (seen and seeing), an observer in `cn=<channel>_READ` (seeing only). Every access stays in
//! the group of its own team, an observer too: whether its team sees it is the person's
//! choice on the device, which can switch that channel off.

use std::collections::{BTreeMap, BTreeSet};

use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::names::{read_only_group, AccessKind};

/// Longest event, start to end.
pub const MAX_EVENT_DURATION: Duration = Duration::days(366);
/// Shortest event: below this the group would come and go before anyone notices.
pub const MIN_EVENT_DURATION: Duration = Duration::minutes(1);
/// How far ahead an event may be planned.
pub const MAX_EVENT_LEAD: Duration = Duration::days(732);

/// The current time, as the database stores it ([`as_stored`]).
pub fn clock_now() -> OffsetDateTime {
    as_stored(OffsetDateTime::now_utc())
}

/// A date at the precision PostgreSQL stores (microseconds, what is below is dropped), so a
/// date computed or received here compares equal to the same one read back from the database.
pub fn as_stored(at: OffsetDateTime) -> OffsetDateTime {
    at.replace_nanosecond(at.nanosecond() / 1_000 * 1_000).unwrap_or(at)
}

/// Groups an event may have, the first one included.
pub const MAX_EVENT_GROUPS: usize = 10;
/// Longest display name of a group of an event.
pub const MAX_GROUP_NAME_LEN: usize = 40;

/// Where an event stands at a given time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventPhase {
    /// Not started yet: no group exists.
    Scheduled,
    /// Between its start and its end: the group holds the participating teams.
    Running,
    /// Past its end (reached, or brought forward by the host).
    Ended,
    /// Called off by the host or an administrator, or its host team was deleted.
    Cancelled,
}

impl EventPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            EventPhase::Scheduled => "scheduled",
            EventPhase::Running => "running",
            EventPhase::Ended => "ended",
            EventPhase::Cancelled => "cancelled",
        }
    }

    /// An event that is over can no longer be changed, and no longer holds its group name.
    pub fn is_open(self) -> bool {
        matches!(self, EventPhase::Scheduled | EventPhase::Running)
    }
}

/// The phase of an event at `now`. The start is inclusive and the end exclusive, so two
/// events that follow each other never overlap.
pub fn phase(
    starts_at: OffsetDateTime,
    ends_at: OffsetDateTime,
    cancelled_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> EventPhase {
    if cancelled_at.is_some() {
        EventPhase::Cancelled
    } else if now < starts_at {
        EventPhase::Scheduled
    } else if now < ends_at {
        EventPhase::Running
    } else {
        EventPhase::Ended
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventError {
    /// The event is over (ended or cancelled): nothing about it can change.
    Closed,
    /// The dates make no event: end before start, end already past, too short, too long,
    /// too far ahead, or a start moved after the event has begun.
    InvalidDates,
    /// Only a running event can be ended early.
    NotRunning,
    /// The team is already invited or already takes part.
    AlreadyInEvent,
    /// There is no invitation waiting for an answer.
    NotInvited,
    /// The team does not take part in the event.
    NotParticipating,
    /// The first group is the event's own: a team nobody placed is in it.
    FirstGroup,
}

/// The display name of a group of an event, spaces tidied: 1 to [`MAX_GROUP_NAME_LEN`]
/// characters, on one line. `None` for anything else.
pub fn group_display_name(raw: &str) -> Option<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let fits = (1..=MAX_GROUP_NAME_LEN).contains(&name.chars().count()) && !name.chars().any(char::is_control);
    fits.then_some(name)
}

/// True when two groups of an event would read as the same one: display names are unique
/// within an event, whatever the case.
pub fn same_group_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether a group can be deleted: at any time while the event is open, before or during
/// it, never the first. Once the event has started its channel stays taken for good, since
/// missions, points and files may hang on it (see [`group_channel_released`]).
pub fn group_deletion(event: EventPhase, is_first: bool) -> Result<(), EventError> {
    match event {
        EventPhase::Ended | EventPhase::Cancelled => Err(EventError::Closed),
        _ if is_first => Err(EventError::FirstGroup),
        EventPhase::Scheduled | EventPhase::Running => Ok(()),
    }
}

/// Whether deleting a group gives its channel back. Only before the event starts: no account
/// ever had it in TAK Server. From the start, the name is never given again. The server
/// keeps the name as well when the organisers sent the group a data package ahead of the
/// start: the file is in TAK Server under it.
pub fn group_channel_released(event: EventPhase) -> bool {
    event == EventPhase::Scheduled
}

/// Checks the dates of a new event and returns them as they will be stored. A missing start,
/// or one already past, means "now": an event may start immediately.
pub fn new_event_dates(
    starts_at: Option<OffsetDateTime>,
    ends_at: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<(OffsetDateTime, OffsetDateTime), EventError> {
    let (starts_at, ends_at) = (starts_at.map(as_stored), as_stored(ends_at));
    let starts_at = starts_at.filter(|s| *s > now).unwrap_or(now);
    check_span(starts_at, ends_at, now)?;
    Ok((starts_at, ends_at))
}

/// Checks a change of dates on an existing event and returns the dates to store.
///
/// A scheduled event can move both dates. A running one has started: its start stays, only
/// its end moves (to end it now, see [`end_now`]).
pub fn changed_event_dates(
    current: (OffsetDateTime, OffsetDateTime),
    cancelled_at: Option<OffsetDateTime>,
    starts_at: Option<OffsetDateTime>,
    ends_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<(OffsetDateTime, OffsetDateTime), EventError> {
    let (current_start, current_end) = current;
    let (starts_at, ends_at) = (starts_at.map(as_stored), ends_at.map(as_stored));
    match phase(current_start, current_end, cancelled_at, now) {
        EventPhase::Ended | EventPhase::Cancelled => Err(EventError::Closed),
        EventPhase::Running => {
            if starts_at.is_some_and(|s| s != current_start) {
                return Err(EventError::InvalidDates);
            }
            let ends_at = ends_at.unwrap_or(current_end);
            check_span(current_start, ends_at, now)?;
            Ok((current_start, ends_at))
        }
        EventPhase::Scheduled => {
            let starts_at = starts_at.map(|s| if s > now { s } else { now }).unwrap_or(current_start);
            let ends_at = ends_at.unwrap_or(current_end);
            check_span(starts_at, ends_at, now)?;
            Ok((starts_at, ends_at))
        }
    }
}

fn check_span(starts_at: OffsetDateTime, ends_at: OffsetDateTime, now: OffsetDateTime) -> Result<(), EventError> {
    let length = ends_at - starts_at;
    let ok = length >= MIN_EVENT_DURATION
        && length <= MAX_EVENT_DURATION
        && ends_at > now
        && starts_at - now <= MAX_EVENT_LEAD;
    if ok {
        Ok(())
    } else {
        Err(EventError::InvalidDates)
    }
}

/// The end date that ends a running event at once.
pub fn end_now(
    starts_at: OffsetDateTime,
    ends_at: OffsetDateTime,
    cancelled_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<OffsetDateTime, EventError> {
    match phase(starts_at, ends_at, cancelled_at, now) {
        EventPhase::Running => Ok(now),
        EventPhase::Scheduled => Err(EventError::NotRunning),
        EventPhase::Ended | EventPhase::Cancelled => Err(EventError::Closed),
    }
}

/// Where an invited team stands in an event. The host team is not in this list: it takes
/// part by definition. In an event the administrators organise, which has no host, every
/// team they put in it is `Accepted` at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Participation {
    /// Invited by the host, no answer yet.
    Invited,
    /// Takes part: its accounts get the event's group while the event runs.
    Accepted,
    Declined,
    /// Had accepted, then left.
    Left,
    /// Taken out by the host (an invitation withdrawn, or a participating team removed).
    Removed,
}

impl Participation {
    pub fn as_str(self) -> &'static str {
        match self {
            Participation::Invited => "invited",
            Participation::Accepted => "accepted",
            Participation::Declined => "declined",
            Participation::Left => "left",
            Participation::Removed => "removed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "invited" => Some(Participation::Invited),
            "accepted" => Some(Participation::Accepted),
            "declined" => Some(Participation::Declined),
            "left" => Some(Participation::Left),
            "removed" => Some(Participation::Removed),
            _ => None,
        }
    }
}

/// What can happen to a team's participation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipationChange {
    /// The host invites the team (again, after it declined, left or was removed).
    Invite,
    /// The invited team says yes.
    Accept,
    /// The invited team says no.
    Decline,
    /// A participating team walks out.
    Leave,
    /// The host withdraws the invitation or takes the team out.
    Remove,
    /// An administrator puts the team in an event they organise: it takes part at once,
    /// with no invitation to answer.
    Assign,
}

/// The single rule for how a team's participation moves. `current` is `None` for a team the
/// event does not know yet. Nothing moves once the event is over.
pub fn next_participation(
    event: EventPhase,
    current: Option<Participation>,
    change: ParticipationChange,
) -> Result<Participation, EventError> {
    use Participation::*;
    if !event.is_open() {
        return Err(EventError::Closed);
    }
    match (change, current) {
        (ParticipationChange::Invite, None | Some(Declined | Left | Removed)) => Ok(Invited),
        (ParticipationChange::Invite, Some(Invited | Accepted)) => Err(EventError::AlreadyInEvent),
        (ParticipationChange::Accept, Some(Invited)) => Ok(Accepted),
        (ParticipationChange::Decline, Some(Invited)) => Ok(Declined),
        (ParticipationChange::Accept | ParticipationChange::Decline, _) => Err(EventError::NotInvited),
        (ParticipationChange::Leave, Some(Accepted)) => Ok(Left),
        (ParticipationChange::Leave, _) => Err(EventError::NotParticipating),
        (ParticipationChange::Remove, Some(Invited | Accepted)) => Ok(Removed),
        (ParticipationChange::Remove, _) => Err(EventError::NotParticipating),
        (ParticipationChange::Assign, None | Some(Invited | Declined | Left | Removed)) => Ok(Accepted),
        (ParticipationChange::Assign, Some(Accepted)) => Err(EventError::AlreadyInEvent),
    }
}

/// A group of an event: its identifier on the platform and its channel, the TAK group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupChannel {
    pub id: Uuid,
    pub channel: String,
}

/// Where the organisers put a team, or a single access, in an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// A player of that group: seen by its members and seeing them.
    Group(Uuid),
    /// Sees every group of the event and is seen by none of them. It stays in the group of
    /// its own team, as any access of that team.
    Observer,
}

impl Placement {
    /// The `role` column of a stored placement.
    pub fn role(self) -> &'static str {
        match self {
            Placement::Group(_) => "player",
            Placement::Observer => "observer",
        }
    }

    /// Reads a stored placement; `None` for a row that makes no sense.
    pub fn from_row(role: &str, group_id: Option<Uuid>) -> Option<Self> {
        match (role, group_id) {
            ("player", Some(group)) => Some(Placement::Group(group)),
            ("observer", None) => Some(Placement::Observer),
            _ => None,
        }
    }
}

/// A TAK access as the rules of the groups need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakAccess<'a> {
    pub id: Uuid,
    pub kind: AccessKind,
    pub team_id: Uuid,
    /// The team's own TAK group.
    pub team_slug: &'a str,
    /// Only an active team exists in TAK Server.
    pub team_is_active: bool,
}

/// An event as the reconciliation needs it: its dates, its groups, the teams that take part
/// (the host and every team that accepted) and where the organisers placed them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledEvent {
    pub id: Uuid,
    pub starts_at: OffsetDateTime,
    pub ends_at: OffsetDateTime,
    pub cancelled_at: Option<OffsetDateTime>,
    /// In their order: the first one is the event's first group.
    pub groups: Vec<GroupChannel>,
    /// The channel of the files meant for the event's observers alone: a TAK group they
    /// have read-only, so that nobody is seen through it, and that no group of the event
    /// has. `None` for an event that was over before it existed.
    pub observer_channel: Option<String>,
    pub teams: BTreeSet<Uuid>,
    /// Teams placed by the organisers. A placement of a team that does not take part (it
    /// left, or has not accepted yet) has no effect.
    pub team_placements: BTreeMap<Uuid, Placement>,
    /// Accesses placed apart from their team, by access identifier.
    pub access_placements: BTreeMap<Uuid, Placement>,
}

impl ScheduledEvent {
    pub fn is_running(&self, now: OffsetDateTime) -> bool {
        phase(self.starts_at, self.ends_at, self.cancelled_at, now) == EventPhase::Running
    }

    /// The channel of a group of this event.
    pub fn channel_of(&self, group_id: Uuid) -> Option<&str> {
        self.groups.iter().find(|g| g.id == group_id).map(|g| g.channel.as_str())
    }

    /// Every channel of the event, the first group's first.
    pub fn channels(&self) -> Vec<String> {
        self.groups.iter().map(|g| g.channel.clone()).collect()
    }

    /// The channels the devices of a team have while the event runs, whatever the direction:
    /// the channel of its group when it plays, every channel of the event when it observes,
    /// none when it does not take part. It is what TAK Server hands the team by group and
    /// not by direction: video feeds, device profiles, files and missions. An access placed
    /// apart from its team is not counted: this is about the team.
    pub fn team_channels(&self, team_id: Uuid) -> Vec<String> {
        match self.team_placement(team_id) {
            None => Vec::new(),
            Some(Placement::Group(id)) => self.channel_of(id).map(str::to_string).into_iter().collect(),
            Some(Placement::Observer) => self.channels(),
        }
    }

    /// True when the team takes part as an observer.
    pub fn team_is_observer(&self, team_id: Uuid) -> bool {
        self.team_placement(team_id) == Some(Placement::Observer)
    }

    /// A placement as it applies: a group this event does not have (or no longer has) means
    /// the first group. `None` for an event without any group.
    fn settle(&self, placement: Option<Placement>) -> Option<Placement> {
        let first = self.groups.first()?.id;
        Some(match placement {
            Some(Placement::Observer) => Placement::Observer,
            Some(Placement::Group(id)) if self.channel_of(id).is_some() => Placement::Group(id),
            Some(Placement::Group(_)) | None => Placement::Group(first),
        })
    }

    /// Where a team stands in the event: `None` when it does not take part, the first group
    /// when nobody placed it.
    pub fn team_placement(&self, team_id: Uuid) -> Option<Placement> {
        if !self.teams.contains(&team_id) {
            return None;
        }
        self.settle(self.team_placements.get(&team_id).copied())
    }

    /// Where an access stands in the event: where it was placed apart from its team, else
    /// where its team is. A shared access is its team: it always follows it.
    pub fn access_placement(&self, access: &TakAccess<'_>) -> Option<Placement> {
        let of_team = self.team_placement(access.team_id)?;
        match self.access_placements.get(&access.id) {
            Some(own) if access.kind != AccessKind::Shared => self.settle(Some(*own)),
            _ => Some(of_team),
        }
    }
}

/// The LDAP groups an access must be in at `now`.
///
/// Always the group of its team, in both directions. For each running event its team takes
/// part in: the channel of its group when it plays, or `<channel>_READ` for every group of
/// the event when it observes. An observer is thus received by nobody of the event and by
/// its own team, on the team's channel: the server does not hide it from its team (the
/// user's decision of 2026-11-30, in place of a swap of `<team>` for `<team>_READ`). The
/// person hides from the team by switching the team's channel off on the device, which TAK
/// Server remembers for the account.
///
/// An observer also has the observers' channel of the event, read-only like the others
/// (`<observers' channel>_READ`): it is where the organisers put the data packages meant
/// for the observers alone (the user's decision of 2026-12-11). Nobody holds it the other
/// way, so nobody is seen through it, two observers included: it carries files, not
/// positions. (An observers' channel held both ways existed for a day, 2026-12-05, and was
/// removed: the observers had no use for seeing each other.)
///
/// An access of a team that is not active (pending, rejected, suspended) has no group at
/// all: it loses its event groups exactly as it loses its own, and gets them back when the
/// team is reactivated.
pub fn access_groups(access: &TakAccess<'_>, events: &[ScheduledEvent], now: OffsetDateTime) -> BTreeSet<String> {
    let mut groups = BTreeSet::new();
    if !access.team_is_active {
        return groups;
    }
    for event in events.iter().filter(|e| e.is_running(now)) {
        match event.access_placement(access) {
            None => {}
            Some(Placement::Group(id)) => groups.extend(event.channel_of(id).map(str::to_string)),
            Some(Placement::Observer) => {
                groups.extend(event.groups.iter().map(|g| read_only_group(&g.channel)));
                groups.extend(event.observer_channel.as_deref().map(read_only_group));
            }
        }
    }
    groups.insert(access.team_slug.to_string());
    groups
}

/// The next instant after `after` at which an event starts or ends, that is the next time
/// the groups change without anyone doing anything.
pub fn next_boundary(events: &[ScheduledEvent], after: OffsetDateTime) -> Option<OffsetDateTime> {
    events.iter().filter(|e| e.cancelled_at.is_none()).flat_map(|e| [e.starts_at, e.ends_at]).filter(|t| *t > after).min()
}

/// Channels of the events that started or ended in `(since, until]`, every group of each:
/// where a pass run at `until` is expected to make video streams and maps appear or
/// disappear because of the schedule alone, when the previous pass ran at `since`.
pub fn groups_due(events: &[ScheduledEvent], since: OffsetDateTime, until: OffsetDateTime) -> BTreeSet<String> {
    events
        .iter()
        .filter(|e| e.cancelled_at.is_none())
        .filter(|e| [e.starts_at, e.ends_at].iter().any(|t| *t > since && *t <= until))
        .flat_map(|e| e.groups.iter().map(|g| g.channel.clone()))
        .collect()
}

/// The LDAP groups an access enters or leaves between `since` and `until` because of the
/// schedule alone: those it must be in at one of the two instants and not at the other.
/// They carry their suffix (`<channel>_READ` for an observer). The group of its team is
/// never among them: an access keeps it whatever it does in an event.
pub fn memberships_due(
    access: &TakAccess<'_>,
    events: &[ScheduledEvent],
    since: OffsetDateTime,
    until: OffsetDateTime,
) -> BTreeSet<String> {
    let before = access_groups(access, events, since);
    let after = access_groups(access, events, until);
    before.symmetric_difference(&after).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    const T0: OffsetDateTime = datetime!(2026-11-20 08:00 UTC);

    fn at(minutes: i64) -> OffsetDateTime {
        T0 + Duration::minutes(minutes)
    }

    /// A stable identifier per name, so the tests read with names.
    fn id(name: &str) -> Uuid {
        Uuid::from_u128(name.bytes().fold(0u128, |acc, b| acc.wrapping_mul(257).wrapping_add(b as u128)))
    }

    /// An event whose groups have the given channels, the first one first, and whose
    /// observers have `<first channel>-observers`.
    fn event(channels: &[&str], start: i64, end: i64, teams: &[&str]) -> ScheduledEvent {
        ScheduledEvent {
            id: id(channels.first().copied().unwrap_or("no-group")),
            starts_at: at(start),
            ends_at: at(end),
            cancelled_at: None,
            groups: channels.iter().map(|c| GroupChannel { id: id(c), channel: c.to_string() }).collect(),
            observer_channel: channels.first().map(|c| format!("{c}-observers")),
            teams: teams.iter().map(|t| id(t)).collect(),
            team_placements: BTreeMap::new(),
            access_placements: BTreeMap::new(),
        }
    }

    impl ScheduledEvent {
        fn team_in(mut self, team: &str, channel: &str) -> Self {
            self.team_placements.insert(id(team), Placement::Group(id(channel)));
            self
        }

        fn team_observes(mut self, team: &str) -> Self {
            self.team_placements.insert(id(team), Placement::Observer);
            self
        }

        fn access_in(mut self, username: &str, channel: &str) -> Self {
            self.access_placements.insert(id(username), Placement::Group(id(channel)));
            self
        }

        fn access_observes(mut self, username: &str) -> Self {
            self.access_placements.insert(id(username), Placement::Observer);
            self
        }
    }

    /// An access of an active team: `alpha-shared` is the shared access of team `alpha`,
    /// `alpha-x-…` an external one, anything else an individual one.
    fn access(username: &str) -> TakAccess<'_> {
        let (team_slug, rest) = username.split_once('-').unwrap();
        let kind = match rest {
            "shared" => AccessKind::Shared,
            r if r.starts_with("x-") => AccessKind::External,
            _ => AccessKind::Individual,
        };
        TakAccess { id: id(username), kind, team_id: id(team_slug), team_slug, team_is_active: true }
    }

    /// The LDAP groups of an access at a given minute.
    fn groups(username: &str, events: &[ScheduledEvent], minutes: i64) -> Vec<String> {
        access_groups(&access(username), events, at(minutes)).into_iter().collect()
    }

    #[test]
    fn phase_follows_the_clock() {
        let (start, end) = (at(60), at(120));
        assert_eq!(phase(start, end, None, at(0)), EventPhase::Scheduled);
        assert_eq!(phase(start, end, None, at(60)), EventPhase::Running, "the start is inclusive");
        assert_eq!(phase(start, end, None, at(119)), EventPhase::Running);
        assert_eq!(phase(start, end, None, at(120)), EventPhase::Ended, "the end is exclusive");
        assert_eq!(phase(start, end, None, at(500)), EventPhase::Ended);
        for now in [0, 60, 90, 500] {
            assert_eq!(phase(start, end, Some(at(10)), at(now)), EventPhase::Cancelled, "cancelled whatever the time");
        }
        assert!(EventPhase::Scheduled.is_open() && EventPhase::Running.is_open());
        assert!(!EventPhase::Ended.is_open() && !EventPhase::Cancelled.is_open());
    }

    #[test]
    fn a_group_is_named_on_one_short_line() {
        assert_eq!(group_display_name("  Red   force ").as_deref(), Some("Red force"));
        assert_eq!(group_display_name("B").as_deref(), Some("B"), "one character names a group");
        assert_eq!(group_display_name("日本").as_deref(), Some("日本"), "the display name is free; the channel is not");
        assert_eq!(group_display_name(&"é".repeat(MAX_GROUP_NAME_LEN)).map(|n| n.chars().count()), Some(40));
        for bad in ["", "   ", "Red\u{0}force", &"x".repeat(MAX_GROUP_NAME_LEN + 1)] {
            assert_eq!(group_display_name(bad), None, "{bad:?}");
        }
        assert_eq!(group_display_name("Red\nforce").as_deref(), Some("Red force"), "a line break is a space");
        assert!(same_group_name("Red force", "RED FORCE") && same_group_name("Équipe", "équipe"));
        assert!(!same_group_name("Red", "Red 2"));
    }

    #[test]
    fn a_group_can_be_deleted_while_the_event_is_open_and_never_the_first() {
        for open in [EventPhase::Scheduled, EventPhase::Running] {
            assert_eq!(group_deletion(open, false), Ok(()));
            assert_eq!(group_deletion(open, true), Err(EventError::FirstGroup));
        }
        for over in [EventPhase::Ended, EventPhase::Cancelled] {
            for first in [true, false] {
                assert_eq!(group_deletion(over, first), Err(EventError::Closed));
            }
        }
        // Its channel is free again only if it never existed in TAK Server.
        assert!(group_channel_released(EventPhase::Scheduled));
        assert!(!group_channel_released(EventPhase::Running));
    }

    #[test]
    fn a_team_gets_the_event_group_only_while_the_event_runs() {
        let events = [event(&["evt-exercise"], 60, 120, &["alpha", "bravo"])];
        assert_eq!(groups("alpha-shared", &events, 59), ["alpha"], "not before the start");
        assert_eq!(groups("alpha-shared", &events, 60), ["alpha", "evt-exercise"]);
        assert_eq!(groups("bravo-ann", &events, 90), ["bravo", "evt-exercise"]);
        assert_eq!(groups("bravo-x-pilot", &events, 90), ["bravo", "evt-exercise"], "every kind of access");
        assert_eq!(groups("bravo-ann", &events, 120), ["bravo"], "gone at the end");
        assert_eq!(groups("charlie-shared", &events, 90), ["charlie"], "a team that does not take part never gets it");
    }

    #[test]
    fn a_team_that_is_not_active_has_no_group_at_all() {
        let events = [event(&["evt-exercise", "evt-exercise-red"], 0, 120, &["alpha", "bravo"]).access_observes("alpha-ann")];
        for username in ["alpha-shared", "alpha-ann"] {
            let suspended = TakAccess { team_is_active: false, ..access(username) };
            assert!(access_groups(&suspended, &events, at(30)).is_empty(), "{username}: neither its own group nor the event's");
            assert!(access_groups(&suspended, &events, at(500)).is_empty(), "nor outside the event");
        }
        assert_eq!(groups("bravo-shared", &events, 30), ["bravo", "evt-exercise"], "the other participant keeps the event group");
    }

    #[test]
    fn a_cancelled_event_gives_no_group() {
        let mut cancelled = event(&["evt-exercise"], 0, 120, &["alpha", "bravo"]).access_observes("alpha-ann");
        cancelled.cancelled_at = Some(at(30));
        assert_eq!(groups("alpha-shared", &[cancelled.clone()], 40), ["alpha"]);
        assert_eq!(groups("alpha-ann", &[cancelled], 40), ["alpha"], "nor an observer's");
    }

    #[test]
    fn several_events_add_up() {
        let events = [
            event(&["evt-one"], 0, 100, &["alpha", "bravo"]),
            event(&["evt-two"], 50, 200, &["alpha", "charlie"]),
            event(&["evt-three"], 300, 400, &["alpha"]),
        ];
        assert_eq!(groups("alpha-shared", &events, 10), ["alpha", "evt-one"]);
        assert_eq!(groups("alpha-shared", &events, 60), ["alpha", "evt-one", "evt-two"]);
        assert_eq!(groups("alpha-shared", &events, 150), ["alpha", "evt-two"]);
        assert_eq!(groups("alpha-shared", &events, 250), ["alpha"]);
        assert_eq!(groups("charlie-shared", &events, 60), ["charlie", "evt-two"], "charlie never sees bravo's event");
    }

    #[test]
    fn a_team_plays_in_the_group_it_was_placed_in() {
        let events = [event(&["evt-drill", "evt-drill-red", "evt-drill-staff"], 0, 100, &["alpha", "bravo", "charlie"])
            .team_in("bravo", "evt-drill-red")
            .team_in("charlie", "evt-drill")];
        assert_eq!(groups("alpha-shared", &events, 10), ["alpha", "evt-drill"], "a team nobody placed is in the first group");
        assert_eq!(groups("charlie-ann", &events, 10), ["charlie", "evt-drill"], "placed in the first group");
        for username in ["bravo-shared", "bravo-ann", "bravo-x-pilot"] {
            assert_eq!(groups(username, &events, 10), ["bravo", "evt-drill-red"], "{username}: its team's group and no other");
        }
        assert_eq!(groups("bravo-ann", &events, 100), ["bravo"], "nothing after the end");
        // The team's placement is known through the same rule the reconciliation applies.
        assert_eq!(events[0].team_placement(id("alpha")), Some(Placement::Group(id("evt-drill"))));
        assert_eq!(events[0].team_placement(id("bravo")), Some(Placement::Group(id("evt-drill-red"))));
        assert_eq!(events[0].team_placement(id("delta")), None, "a team that does not take part stands nowhere");
    }

    #[test]
    fn a_placement_in_a_group_that_is_gone_means_the_first_group() {
        let events = [event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha"])
            .team_in("alpha", "evt-drill-old")
            .access_in("alpha-ann", "evt-gone")];
        assert_eq!(groups("alpha-shared", &events, 10), ["alpha", "evt-drill"]);
        assert_eq!(groups("alpha-ann", &events, 10), ["alpha", "evt-drill"]);
        // An event without any group gives nothing, whatever the placements.
        let empty = [event(&[], 0, 100, &["alpha"]).access_observes("alpha-ann")];
        assert_eq!(groups("alpha-shared", &empty, 10), ["alpha"]);
        assert_eq!(groups("alpha-ann", &empty, 10), ["alpha"]);
    }

    #[test]
    fn an_observer_sees_every_group_and_is_seen_by_nobody() {
        let events = [event(&["evt-drill", "evt-drill-red"], 60, 120, &["alpha", "bravo"])
            .team_in("bravo", "evt-drill-red")
            .access_observes("alpha-x-supervisor")];
        assert_eq!(groups("alpha-x-supervisor", &events, 59), ["alpha"], "an ordinary access of its team before the start");
        assert_eq!(
            groups("alpha-x-supervisor", &events, 60),
            ["alpha", "evt-drill-observers_READ", "evt-drill-red_READ", "evt-drill_READ"],
            "OUT only in every group of the event, and still in its own team's group"
        );
        assert_eq!(groups("alpha-x-supervisor", &events, 120), ["alpha"], "and again after the end");
        // The rest of its team plays as before.
        assert_eq!(groups("alpha-shared", &events, 90), ["alpha", "evt-drill"]);
        assert_eq!(groups("bravo-shared", &events, 90), ["bravo", "evt-drill-red"]);
        // Never a channel and its read-only form at once, and never its team read-only.
        let held = groups("alpha-x-supervisor", &events, 90);
        assert!(held.iter().all(|g| g == "alpha" || g.ends_with("_READ")), "{held:?}");
        assert!(!held.contains(&"alpha_READ".to_string()), "the server does not hide an observer from its team");
    }

    /// The observers of an event hold one more channel, read-only like those of the groups:
    /// the data packages meant for them alone are stored for it. No player holds it in any
    /// direction, and no observer holds it the other way: nobody is seen through it.
    #[test]
    fn the_observers_of_an_event_read_a_channel_no_group_has() {
        let events = [event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha", "bravo", "charlie"])
            .team_in("bravo", "evt-drill-red")
            .team_observes("charlie")
            .access_observes("alpha-x-supervisor")];
        let own = "evt-drill-observers";
        for observer in ["alpha-x-supervisor", "charlie-shared", "charlie-ann"] {
            let held = groups(observer, &events, 10);
            assert!(held.contains(&format!("{own}_READ")), "{observer}: reads it: {held:?}");
            assert!(!held.contains(&own.to_string()), "{observer}: never both ways, nobody is seen there: {held:?}");
        }
        for player in ["alpha-shared", "alpha-ann", "bravo-shared", "bravo-x-pilot"] {
            let held = groups(player, &events, 10);
            assert!(!held.iter().any(|g| g.starts_with(own)), "{player}: neither in it nor reading it: {held:?}");
        }
        assert!(!events[0].channels().contains(&own.to_string()), "it is not the channel of a group");
        assert!(!events[0].team_channels(id("charlie")).contains(&own.to_string()));
        // It comes and goes with the event, as the other read-only channels do.
        assert!(memberships_due(&access("alpha-x-supervisor"), &events, at(-5), at(5)).contains(&format!("{own}_READ")));
        assert!(memberships_due(&access("alpha-x-supervisor"), &events, at(95), at(105)).contains(&format!("{own}_READ")));
        // An event that was over before observers had one: nothing more than the groups'.
        let mut old = events[0].clone();
        old.observer_channel = None;
        assert_eq!(groups("alpha-x-supervisor", &[old], 10), ["alpha", "evt-drill-red_READ", "evt-drill_READ"]);
    }

    #[test]
    fn a_whole_team_can_observe() {
        let events = [event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha", "bravo"]).team_observes("bravo")];
        for username in ["bravo-shared", "bravo-ann", "bravo-x-pilot"] {
            assert_eq!(
                groups(username, &events, 10),
                ["bravo", "evt-drill-observers_READ", "evt-drill-red_READ", "evt-drill_READ"],
                "{username}: its members still see each other on the team's channel"
            );
        }
        assert_eq!(events[0].team_placement(id("bravo")), Some(Placement::Observer));
        assert_eq!(groups("alpha-shared", &events, 10), ["alpha", "evt-drill"]);
    }

    #[test]
    fn a_team_has_the_channel_of_its_group_or_every_channel_when_it_observes() {
        let event = event(&["evt-drill", "evt-drill-red", "evt-drill-staff"], 0, 100, &["alpha", "bravo", "charlie"])
            .team_in("bravo", "evt-drill-red")
            .team_observes("charlie")
            .access_observes("alpha-ann")
            .access_in("alpha-bob", "evt-drill-red");
        assert_eq!(event.channels(), ["evt-drill", "evt-drill-red", "evt-drill-staff"], "in the order of the groups");
        assert_eq!(event.team_channels(id("alpha")), ["evt-drill"], "a team nobody placed: the first group");
        assert_eq!(event.team_channels(id("bravo")), ["evt-drill-red"]);
        assert_eq!(event.team_channels(id("charlie")), event.channels(), "a team that observes has them all");
        assert!(event.team_is_observer(id("charlie")) && !event.team_is_observer(id("alpha")));
        assert!(event.team_channels(id("delta")).is_empty(), "a team that does not take part has none");
        assert!(!event.team_is_observer(id("delta")));
        // The accesses of alpha placed apart change nothing to what the team has.
        let gone = self::event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha"]).team_in("alpha", "evt-drill-old");
        assert_eq!(gone.team_channels(id("alpha")), ["evt-drill"], "a group that is gone: the first group");
        assert!(self::event(&[], 0, 100, &["alpha"]).team_channels(id("alpha")).is_empty());
    }

    #[test]
    fn an_access_can_be_placed_apart_from_its_team() {
        let events = [event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha", "bravo"])
            .team_in("alpha", "evt-drill")
            .team_observes("bravo")
            .access_in("alpha-ann", "evt-drill-red")
            .access_in("bravo-x-guest", "evt-drill")];
        assert_eq!(groups("alpha-ann", &events, 10), ["alpha", "evt-drill-red"], "in another group than its team");
        assert_eq!(groups("alpha-bob", &events, 10), ["alpha", "evt-drill"], "the others follow the team");
        // A player in a team of observers: seen in its group, and by its team, which watches.
        assert_eq!(groups("bravo-x-guest", &events, 10), ["bravo", "evt-drill"]);
        assert_eq!(groups("bravo-ann", &events, 10), ["bravo", "evt-drill-observers_READ", "evt-drill-red_READ", "evt-drill_READ"]);
        assert_eq!(events[0].access_placement(&access("alpha-ann")), Some(Placement::Group(id("evt-drill-red"))));
        assert_eq!(events[0].access_placement(&access("alpha-bob")), Some(Placement::Group(id("evt-drill"))));
    }

    #[test]
    fn an_access_placed_apart_stays_where_it_is_when_its_team_moves() {
        // The organiser of Alpha watches the event; the rest of the team plays.
        let placed = |team: Placement| {
            let mut event =
                event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha"]).access_observes("alpha-x-organiser");
            event.team_placements.insert(id("alpha"), team);
            event
        };
        for team in [Placement::Group(id("evt-drill")), Placement::Group(id("evt-drill-red")), Placement::Observer] {
            let event = placed(team);
            assert_eq!(event.access_placement(&access("alpha-x-organiser")), Some(Placement::Observer), "{team:?}");
            assert_eq!(event.access_placement(&access("alpha-ann")), Some(team), "the others follow the team");
        }
        // The same for one placed in a group: the team joins it there, then goes elsewhere.
        let mut event = event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha"]).access_in("alpha-ann", "evt-drill-red");
        for team in [Placement::Group(id("evt-drill-red")), Placement::Observer, Placement::Group(id("evt-drill"))] {
            event.team_placements.insert(id("alpha"), team);
            assert_eq!(event.access_placement(&access("alpha-ann")), Some(Placement::Group(id("evt-drill-red"))), "{team:?}");
        }
    }

    #[test]
    fn a_shared_access_always_follows_its_team() {
        let events = [event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha", "bravo"])
            .access_observes("alpha-shared")
            .access_in("bravo-shared", "evt-drill-red")];
        assert_eq!(groups("alpha-shared", &events, 10), ["alpha", "evt-drill"], "a placement of the shared access is ignored");
        assert_eq!(groups("bravo-shared", &events, 10), ["bravo", "evt-drill"]);
        assert_eq!(events[0].access_placement(&access("alpha-shared")), events[0].team_placement(id("alpha")));
    }

    #[test]
    fn an_access_of_a_team_that_does_not_take_part_gets_nothing_from_its_placement() {
        // Charlie left the event, or has not accepted yet: what was decided for it waits.
        let events = [event(&["evt-drill", "evt-drill-red"], 0, 100, &["alpha"])
            .team_in("charlie", "evt-drill-red")
            .access_observes("charlie-ann")
            .access_in("charlie-bob", "evt-drill")];
        for username in ["charlie-shared", "charlie-ann", "charlie-bob"] {
            assert_eq!(groups(username, &events, 10), ["charlie"], "{username}");
            assert_eq!(events[0].access_placement(&access(username)), None);
        }
    }

    #[test]
    fn observing_one_event_and_playing_in_another() {
        let events = [
            event(&["evt-one", "evt-one-red"], 0, 100, &["alpha", "bravo"]).access_observes("alpha-ann"),
            event(&["evt-two"], 50, 200, &["alpha", "charlie"]),
        ];
        assert_eq!(groups("alpha-ann", &events, 10), ["alpha", "evt-one-observers_READ", "evt-one-red_READ", "evt-one_READ"]);
        assert_eq!(
            groups("alpha-ann", &events, 60),
            ["alpha", "evt-one-observers_READ", "evt-one-red_READ", "evt-one_READ", "evt-two"],
            "hidden from the first event, seen in the second and by its team"
        );
        assert_eq!(groups("alpha-ann", &events, 150), ["alpha", "evt-two"], "the first event is over: seen by its team again");
        assert_eq!(groups("alpha-ann", &events, 200), ["alpha"]);
        assert_eq!(groups("alpha-shared", &events, 60), ["alpha", "evt-one", "evt-two"]);
    }

    #[test]
    fn a_name_used_by_an_ended_event_does_not_serve_again() {
        use crate::names::event_channel;
        use time::macros::date;
        // Two events with the same name, one after the other: each gets its own channel, so
        // the teams of the second never get the channel of the first, with what was left on
        // it. The same name the same day gives the same channel, and the registry of channel
        // names refuses it (`event_name_taken`).
        let first = event_channel("Drill", date!(2026 - 11 - 20)).unwrap();
        let second = event_channel("Drill", date!(2026 - 11 - 21)).unwrap();
        assert_ne!(first, second);
        let events =
            [event(&[first.as_str()], 0, 60, &["alpha", "bravo"]), event(&[second.as_str()], 60, 120, &["alpha", "charlie"])];
        assert_eq!(groups("bravo-shared", &events, 30), ["bravo", first.as_str()]);
        assert_eq!(groups("bravo-shared", &events, 60), ["bravo"], "bravo is out the instant the first one ends");
        assert_eq!(groups("charlie-shared", &events, 60), ["charlie", second.as_str()]);
        assert_eq!(
            groups("alpha-shared", &events, 60),
            ["alpha", second.as_str()],
            "and alpha is not handed the first channel again"
        );
    }

    #[test]
    fn next_boundary_is_the_next_start_or_end() {
        let mut cancelled = event(&["evt-off"], 5, 15, &["alpha"]);
        cancelled.cancelled_at = Some(at(1));
        let events = [event(&["evt-one"], 60, 120, &["alpha"]), event(&["evt-two"], 90, 100, &["bravo"]), cancelled];
        assert_eq!(next_boundary(&events, at(0)), Some(at(60)), "a cancelled event has no boundary");
        assert_eq!(next_boundary(&events, at(60)), Some(at(90)), "strictly after");
        assert_eq!(next_boundary(&events, at(95)), Some(at(100)));
        assert_eq!(next_boundary(&events, at(100)), Some(at(120)));
        assert_eq!(next_boundary(&events, at(120)), None);
        assert_eq!(next_boundary(&[], at(0)), None);
    }

    #[test]
    fn groups_due_names_what_the_schedule_changed_between_two_passes() {
        let events = [event(&["evt-one", "evt-one-red"], 60, 120, &["alpha"]), event(&["evt-two"], 90, 300, &["bravo"])];
        let due = |since, until| groups_due(&events, at(since), at(until)).into_iter().collect::<Vec<_>>();
        assert!(due(0, 59).is_empty());
        assert_eq!(due(59, 60), ["evt-one", "evt-one-red"], "every channel of the event");
        assert!(due(60, 80).is_empty(), "already applied by the pass run at the start");
        // The platform was stopped from 80 to 130: one event started, the other ended.
        assert_eq!(due(80, 130), ["evt-one", "evt-one-red", "evt-two"]);
    }

    #[test]
    fn memberships_due_are_what_the_clock_alone_changes_for_an_access() {
        let events = [
            event(&["evt-one", "evt-one-red"], 60, 120, &["alpha", "bravo"])
                .team_in("bravo", "evt-one-red")
                .access_observes("alpha-ann"),
            event(&["evt-two"], 90, 300, &["bravo"]),
        ];
        let due = |username: &str, since, until| {
            memberships_due(&access(username), &events, at(since), at(until)).into_iter().collect::<Vec<_>>()
        };
        assert!(due("alpha-shared", 0, 59).is_empty());
        assert_eq!(due("alpha-shared", 59, 60), ["evt-one"], "a player enters its group's channel, and that one only");
        assert_eq!(due("bravo-shared", 59, 60), ["evt-one-red"]);
        assert!(due("alpha-shared", 60, 80).is_empty(), "already applied by the pass run at the start");
        assert_eq!(due("alpha-shared", 80, 120), ["evt-one"], "and leaves it at the end");
        // An observer enters every channel read-only at the start, and leaves them at the
        // end; its team's group is not the schedule's to touch.
        let watched = ["evt-one-observers_READ", "evt-one-red_READ", "evt-one_READ"];
        assert_eq!(due("alpha-ann", 59, 60), watched);
        assert_eq!(due("alpha-ann", 100, 120), watched);
        // The platform was stopped from 80 to 130: one event ended, the other started.
        assert_eq!(due("bravo-shared", 80, 130), ["evt-one-red", "evt-two"]);
        // An event that came and went while the platform was stopped changed nothing.
        assert!(due("alpha-shared", 50, 130).is_empty());
        assert!(due("charlie-shared", 0, 500).is_empty(), "a team outside the events");
        let suspended = TakAccess { team_is_active: false, ..access("alpha-ann") };
        assert!(memberships_due(&suspended, &events, at(59), at(60)).is_empty(), "nothing is due to a team without groups");
    }

    #[test]
    fn stored_placements_round_trip() {
        let group = id("evt-drill-red");
        for placement in [Placement::Group(group), Placement::Observer] {
            let group_id = match placement {
                Placement::Group(id) => Some(id),
                Placement::Observer => None,
            };
            assert_eq!(Placement::from_row(placement.role(), group_id), Some(placement));
        }
        assert_eq!(Placement::from_row("player", None), None);
        assert_eq!(Placement::from_row("observer", Some(group)), None);
        assert_eq!(Placement::from_row("beacon", None), None);
    }

    #[test]
    fn dates_of_a_new_event() {
        let now = at(0);
        // No start, or a start already past: the event starts now.
        assert_eq!(new_event_dates(None, at(60), now), Ok((now, at(60))));
        assert_eq!(new_event_dates(Some(at(-5)), at(60), now), Ok((now, at(60))));
        assert_eq!(new_event_dates(Some(at(30)), at(60), now), Ok((at(30), at(60))));
        // End before the start, already past, or not even a minute after the start.
        assert_eq!(new_event_dates(Some(at(60)), at(30), now), Err(EventError::InvalidDates));
        assert_eq!(new_event_dates(None, at(-1), now), Err(EventError::InvalidDates));
        assert_eq!(new_event_dates(Some(at(30)), at(30), now), Err(EventError::InvalidDates));
        assert_eq!(new_event_dates(None, now + Duration::seconds(30), now), Err(EventError::InvalidDates));
        // Too long, too far ahead.
        assert_eq!(new_event_dates(None, now + MAX_EVENT_DURATION + Duration::minutes(1), now), Err(EventError::InvalidDates));
        assert!(new_event_dates(None, now + MAX_EVENT_DURATION, now).is_ok());
        let far = now + MAX_EVENT_LEAD + Duration::days(1);
        assert_eq!(new_event_dates(Some(far), far + Duration::hours(1), now), Err(EventError::InvalidDates));
    }

    #[test]
    fn changing_the_dates() {
        let current = (at(60), at(120));
        // Scheduled: both dates move; one alone keeps the other.
        assert_eq!(changed_event_dates(current, None, Some(at(30)), Some(at(90)), at(0)), Ok((at(30), at(90))));
        assert_eq!(changed_event_dates(current, None, None, Some(at(300)), at(0)), Ok((at(60), at(300))));
        assert_eq!(changed_event_dates(current, None, Some(at(100)), None, at(0)), Ok((at(100), at(120))));
        assert_eq!(changed_event_dates(current, None, Some(at(-10)), None, at(0)), Ok((at(0), at(120))), "a past start means now");
        assert_eq!(changed_event_dates(current, None, Some(at(130)), None, at(0)), Err(EventError::InvalidDates));
        // Running: the start is history, the end can still move, but not into the past.
        assert_eq!(changed_event_dates(current, None, None, Some(at(240)), at(90)), Ok((at(60), at(240))));
        assert_eq!(changed_event_dates(current, None, Some(at(60)), Some(at(240)), at(90)), Ok((at(60), at(240))));
        assert_eq!(changed_event_dates(current, None, Some(at(100)), None, at(90)), Err(EventError::InvalidDates));
        assert_eq!(changed_event_dates(current, None, None, Some(at(80)), at(90)), Err(EventError::InvalidDates));
        // Over: nothing moves.
        assert_eq!(changed_event_dates(current, None, None, Some(at(240)), at(120)), Err(EventError::Closed));
        assert_eq!(changed_event_dates(current, Some(at(10)), None, Some(at(240)), at(20)), Err(EventError::Closed));
    }

    #[test]
    fn dates_are_returned_as_the_database_stores_them() {
        let now = at(0);
        // What a client whose clock counts nanoseconds sends, and what is read back.
        let sent = |seconds| at(seconds) + Duration::nanoseconds(123_456_789);
        let stored = |seconds| at(seconds) + Duration::microseconds(123_456);
        assert_eq!(new_event_dates(Some(sent(30)), sent(90), now), Ok((stored(30), stored(90))));
        assert_eq!(new_event_dates(None, sent(90), now), Ok((now, stored(90))));
        let current = (stored(60), stored(120));
        assert_eq!(changed_event_dates(current, None, Some(sent(30)), Some(sent(90)), now), Ok((stored(30), stored(90))));
        // The dates already stored, sent again, change nothing; nor is the start of a running
        // event refused as another one.
        assert_eq!(changed_event_dates(current, None, Some(sent(60)), Some(sent(120)), now), Ok(current));
        assert_eq!(changed_event_dates(current, None, Some(sent(60)), Some(sent(240)), at(90)), Ok((stored(60), stored(240))));
        // Dropping what is below a microsecond refuses no event that is just long enough.
        let late = at(30) + Duration::nanoseconds(999);
        assert_eq!(new_event_dates(Some(late), late + MIN_EVENT_DURATION, now), Ok((at(30), at(30) + MIN_EVENT_DURATION)));
    }

    #[test]
    fn ending_early() {
        assert_eq!(end_now(at(60), at(120), None, at(90)), Ok(at(90)));
        assert_eq!(end_now(at(60), at(120), None, at(10)), Err(EventError::NotRunning), "a scheduled event is cancelled, not ended");
        assert_eq!(end_now(at(60), at(120), None, at(120)), Err(EventError::Closed));
        assert_eq!(end_now(at(60), at(120), Some(at(70)), at(90)), Err(EventError::Closed));
        // Once ended early, the event is over from that instant.
        let ended = end_now(at(60), at(120), None, at(90)).unwrap();
        assert_eq!(phase(at(60), ended, None, at(90)), EventPhase::Ended);
    }

    #[test]
    fn participation_transitions() {
        use Participation::*;
        use ParticipationChange as C;
        let open = EventPhase::Running;
        // The path of an invitation.
        assert_eq!(next_participation(open, None, C::Invite), Ok(Invited));
        assert_eq!(next_participation(open, Some(Invited), C::Accept), Ok(Accepted));
        assert_eq!(next_participation(open, Some(Invited), C::Decline), Ok(Declined));
        assert_eq!(next_participation(open, Some(Accepted), C::Leave), Ok(Left));
        assert_eq!(next_participation(open, Some(Invited), C::Remove), Ok(Removed), "the host withdraws an invitation");
        assert_eq!(next_participation(open, Some(Accepted), C::Remove), Ok(Removed));
        // A team that said no, left or was removed can be invited again; it must answer again.
        for previous in [Declined, Left, Removed] {
            assert_eq!(next_participation(open, Some(previous), C::Invite), Ok(Invited));
            assert_eq!(next_participation(open, Some(previous), C::Accept), Err(EventError::NotInvited), "{previous:?}");
            assert_eq!(next_participation(open, Some(previous), C::Leave), Err(EventError::NotParticipating));
            assert_eq!(next_participation(open, Some(previous), C::Remove), Err(EventError::NotParticipating));
        }
        // No double invitation, no answer without an invitation, no leaving before accepting.
        assert_eq!(next_participation(open, Some(Invited), C::Invite), Err(EventError::AlreadyInEvent));
        assert_eq!(next_participation(open, Some(Accepted), C::Invite), Err(EventError::AlreadyInEvent));
        assert_eq!(next_participation(open, None, C::Accept), Err(EventError::NotInvited));
        assert_eq!(next_participation(open, Some(Accepted), C::Accept), Err(EventError::NotInvited));
        assert_eq!(next_participation(open, Some(Accepted), C::Decline), Err(EventError::NotInvited));
        assert_eq!(next_participation(open, Some(Invited), C::Leave), Err(EventError::NotParticipating));
        assert_eq!(next_participation(open, None, C::Remove), Err(EventError::NotParticipating));
        // Before the start everything works the same.
        assert_eq!(next_participation(EventPhase::Scheduled, Some(Invited), C::Accept), Ok(Accepted));
    }

    #[test]
    fn a_team_put_in_an_event_by_an_administrator_takes_part_at_once() {
        use Participation::*;
        use ParticipationChange as C;
        for phase in [EventPhase::Scheduled, EventPhase::Running] {
            // Whatever happened before, even a team that left: the administrator decides.
            for previous in [None, Some(Invited), Some(Declined), Some(Left), Some(Removed)] {
                assert_eq!(next_participation(phase, previous, C::Assign), Ok(Accepted), "{phase:?} {previous:?}");
            }
            assert_eq!(next_participation(phase, Some(Accepted), C::Assign), Err(EventError::AlreadyInEvent));
        }
        // Once in, the team can leave and the administrator can take it out, as in any event.
        assert_eq!(next_participation(EventPhase::Running, Some(Accepted), C::Leave), Ok(Left));
        assert_eq!(next_participation(EventPhase::Running, Some(Accepted), C::Remove), Ok(Removed));
    }

    #[test]
    fn nothing_moves_once_the_event_is_over() {
        use ParticipationChange as C;
        for closed in [EventPhase::Ended, EventPhase::Cancelled] {
            for current in [None, Some(Participation::Invited), Some(Participation::Accepted), Some(Participation::Declined)] {
                for change in [C::Invite, C::Accept, C::Decline, C::Leave, C::Remove, C::Assign] {
                    assert_eq!(next_participation(closed, current, change), Err(EventError::Closed), "{closed:?} {current:?} {change:?}");
                }
            }
        }
    }

    #[test]
    fn the_clock_has_the_precision_of_the_database() {
        let now = clock_now();
        assert_eq!(now.nanosecond() % 1_000, 0);
        assert!((OffsetDateTime::now_utc() - now).abs() < Duration::seconds(1));
    }

    #[test]
    fn participation_names_round_trip() {
        use Participation::*;
        for p in [Invited, Accepted, Declined, Left, Removed] {
            assert_eq!(Participation::parse(p.as_str()), Some(p));
        }
        assert_eq!(Participation::parse("host"), None);
    }
}
