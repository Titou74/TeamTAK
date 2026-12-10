//! Who may do what. Every authorisation decision of the API goes through [`can`], so the
//! rules are in one place and unit-tested.

use crate::names::AccessKind;

/// What the caller is on the platform and, when the action concerns a team, in that team.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Actor {
    pub is_admin: bool,
    pub team_role: Option<TeamRole>,
    /// True when the team the action concerns is a virtual one: a team the administrators
    /// created for people who have no account. Nobody is a member of it.
    pub virtual_team: bool,
}

impl Actor {
    /// The caller outside any team: what they may do on the platform itself.
    pub const fn on_platform(is_admin: bool) -> Self {
        Self { is_admin, team_role: None, virtual_team: false }
    }

    /// The caller in an ordinary team, with the role they have in it, if any.
    pub const fn in_team(is_admin: bool, team_role: Option<TeamRole>) -> Self {
        Self { is_admin, team_role, virtual_team: false }
    }

    /// The caller in front of a virtual team, where nobody has a role.
    pub const fn before_virtual_team(is_admin: bool) -> Self {
        Self { is_admin, team_role: None, virtual_team: true }
    }

    /// A virtual team holds one shared access, and the administrators are the ones who hand
    /// it out: on it, they stand where the leaders of an ordinary team do.
    fn keeps_virtual_access(self, access: AccessRef) -> bool {
        self.is_admin && self.virtual_team && access.kind == AccessKind::Shared
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamRole {
    Leader,
    Member,
}

impl TeamRole {
    pub fn as_str(self) -> &'static str {
        match self {
            TeamRole::Leader => "leader",
            TeamRole::Member => "member",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "leader" => Some(TeamRole::Leader),
            "member" => Some(TeamRole::Member),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamStatus {
    /// Requested, waiting for an administrator.
    Pending,
    /// Approved: members and TAK accesses are live.
    Active,
    /// Turned down by an administrator.
    Rejected,
    /// Frozen by an administrator: accounts stay but lose their group and their sessions.
    Suspended,
}

impl TeamStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TeamStatus::Pending => "pending",
            TeamStatus::Active => "active",
            TeamStatus::Rejected => "rejected",
            TeamStatus::Suspended => "suspended",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(TeamStatus::Pending),
            "active" => Some(TeamStatus::Active),
            "rejected" => Some(TeamStatus::Rejected),
            "suspended" => Some(TeamStatus::Suspended),
            _ => None,
        }
    }
}

/// How the access looked at relates to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessRef {
    pub kind: AccessKind,
    /// True when it is the caller's own individual access.
    pub owned_by_actor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Approve, reject, suspend, set the member cap, see every team and the drift report.
    AdministerPlatform,
    ViewTeam,
    /// Invite, cancel an invitation, remove a member, change a role.
    ManageMembers,
    /// Change the connection mode or delete the team.
    ManageTeam,
    /// See the credentials, QR codes and zips of an access.
    UseAccess(AccessRef),
    CreateAccess(AccessRef),
    /// Regenerate or remove an access.
    ManageAccess(AccessRef),
    /// See the events a team takes part in: name, dates, participating teams, state.
    ViewEvents,
    /// See the invitations to events waiting for the team's answer.
    ViewEventInvitations,
    /// Create an event hosted by the team.
    CreateEvent,
    /// List the names of the other active teams, for the sole purpose of inviting them.
    ListInvitableTeams,
    /// On an event the team hosts: invite a team, withdraw an invitation, remove a
    /// participating team, change the dates, end it early; add, rename and delete its groups;
    /// place each participating team, and any single access of one, in a group or among the
    /// observers.
    ManageEvent,
    /// See the whole composition of an event: every group, the team placed in each, and the
    /// accesses placed apart from their team, observers included. The actor is looked at in
    /// the host team. A participating team only sees where it stands itself.
    ViewEventComposition,
    /// Call an event off. The actor is looked at in the host team.
    CancelEvent,
    /// Create an event organised by the administrators, which no team hosts; put active
    /// teams in it and take them out, change its dates, end it early; run its groups and its
    /// placements as the leaders of a host team do for theirs.
    OrganizeEvent,
    /// On an event the team is invited to: accept, decline, or leave after accepting.
    AnswerEventInvitation,
    /// See the devices connected to TAK Server with the accesses of the team: which access,
    /// which callsign, since when. With a shared identity this is the only way to know how
    /// many devices use it.
    ViewTeamDevices,
    /// See every connected device of the platform, whatever its team, with the address it
    /// connects from.
    ViewAllDevices,
    /// See the machine, the services, the certificates, the alerts and the audit log.
    ViewMonitoring,
    /// Restart a service, run a backup, hand over the Let's Encrypt certificate, change the
    /// monitoring settings: everything that goes through the host agent.
    OperatePlatform,
    /// Declare a video stream for the team's channel, or for the channel of an event the
    /// team takes part in.
    CreateVideoStream,
    /// See the addresses and keys of one of the team's video streams.
    UseVideoStream,
    /// Regenerate the keys of a video stream of the team, or delete it.
    ManageVideoStream(VideoStreamRef),
    /// Add, replace and remove the map sources of the catalogue.
    ManageMapCatalogue,
    /// Pick the maps of the team's channel from the catalogue.
    ChooseTeamMaps,
    /// See the maps of the team's channel and of its events, and download them as a data
    /// package (for a device that does not take TAK Server's profiles).
    ViewTeamMaps,
    /// See, download and send the TAK Server files of the team's channels: data packages and
    /// the files of Data Sync missions. Removing one takes more ([`crate::files::may_remove`]).
    UseTeamFiles,
}

/// How the video stream looked at relates to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoStreamRef {
    /// True when the caller declared it.
    pub declared_by_actor: bool,
}

/// The single authorisation rule of the platform.
///
/// - An administrator runs the platform but does not get a team's TAK credentials by that
///   role alone: they are a secret of the team.
/// - A leader manages the team and every access of it.
/// - A member sees the team, uses the shared access, and handles their own individual access.
/// - An account outside the team can do nothing with it.
///
/// A virtual team is the exception to the first point. The administrators create it to give
/// a TAK access to people who have no account on the platform; it has no member, so nobody
/// but them could hold its credentials. They create, see, regenerate and remove its one
/// shared access, and nothing else exists in it: no member, no invitation, no other access,
/// no event of its own, no video stream, no map choice, no file. It only takes part in the
/// events the administrators organise.
///
/// Cross-team events follow the same pattern, the team being the one the caller acts for:
/// - a leader creates events for their team, runs the ones it hosts, and answers the
///   invitations it receives; a leader also sees the names of the other teams, to invite them;
/// - a member sees the events of their team but manages nothing, and does not see the
///   invitations still waiting for an answer;
/// - an administrator sees every event and can cancel one: events need no approval, and
///   inviting or answering belongs to the teams. An administrator can also organise an
///   event of their own, which no team hosts, and put teams in it directly; such a team
///   takes part without answering, and its leaders can still make it leave.
///
/// An event has groups, and its organisers (the leaders of the host team, or the
/// administrators for an event they organise) decide who is in which, down to a single access
/// of another team made an observer. Organisers see the whole composition, and so do the
/// administrators, in the administration area; a participating team sees its own group and
/// where its own accesses stand, and nothing of the other groups: who plays against whom,
/// and who observes, is the organisers' to tell. The page of a team that takes part shows
/// that and no more, to an administrator too.
///
/// Video streams belong to the team, like its accesses: every leader and member declares
/// streams (a phone, a drone) and sees the keys of the team's streams; a member manages the
/// streams they declared, a leader every stream of the team. An administrator sees that they
/// exist, not their keys.
///
/// Maps: the administrators keep the catalogue of map sources (the providers and their terms
/// are a matter for whoever runs the platform); a team's leaders pick the team's maps from it,
/// and the organisers of an event its maps (`ManageEvent` on the host team, or
/// `OrganizeEvent`). Every member sees the maps of the team and can download them.
///
/// The TAK Server files of a team (data packages, mission files) are the team's, like its
/// credentials: its leaders and members see, download and send them; an administrator does not
/// by that role alone.
///
/// Monitoring belongs to the administrators: the machine, the services, the alerts, the
/// audit log and the actions on the stack. One part of it is shared with team leaders, for
/// their own team only: the list of devices connected with the team's accesses. Members do
/// not see it.
pub fn can(actor: Actor, action: Action) -> bool {
    use TeamRole::*;
    match action {
        Action::AdministerPlatform => actor.is_admin,
        Action::ViewTeam => actor.is_admin || actor.team_role.is_some(),
        Action::ManageMembers => actor.team_role == Some(Leader),
        Action::ManageTeam => actor.is_admin || actor.team_role == Some(Leader),
        Action::UseAccess(a) => match actor.team_role {
            Some(Leader) => true,
            Some(Member) => a.kind == AccessKind::Shared || (a.kind == AccessKind::Individual && a.owned_by_actor),
            None => actor.keeps_virtual_access(a),
        },
        Action::CreateAccess(a) | Action::ManageAccess(a) => match actor.team_role {
            Some(Leader) => true,
            Some(Member) => a.kind == AccessKind::Individual && a.owned_by_actor,
            None => actor.keeps_virtual_access(a),
        },
        Action::ViewEvents => actor.is_admin || actor.team_role.is_some(),
        Action::ViewEventInvitations => actor.is_admin || actor.team_role == Some(Leader),
        Action::CancelEvent | Action::ViewEventComposition => actor.is_admin || actor.team_role == Some(Leader),
        Action::OrganizeEvent => actor.is_admin,
        Action::CreateEvent | Action::ListInvitableTeams | Action::ManageEvent | Action::AnswerEventInvitation => {
            actor.team_role == Some(Leader)
        }
        Action::ViewTeamDevices => actor.is_admin || actor.team_role == Some(Leader),
        Action::ViewAllDevices | Action::ViewMonitoring | Action::OperatePlatform => actor.is_admin,
        Action::CreateVideoStream | Action::UseVideoStream => actor.team_role.is_some(),
        Action::ManageVideoStream(v) => match actor.team_role {
            Some(Leader) => true,
            Some(Member) => v.declared_by_actor,
            None => false,
        },
        Action::ManageMapCatalogue => actor.is_admin,
        Action::ChooseTeamMaps => actor.team_role == Some(Leader),
        Action::ViewTeamMaps => actor.is_admin || actor.team_role.is_some(),
        Action::UseTeamFiles => actor.team_role.is_some(),
    }
}

/// A team connects with a shared identity or with individual accounts. External accesses are
/// not a mode of their own: they can be added in either mode.
pub fn is_team_mode(kind: AccessKind) -> bool {
    kind != AccessKind::External
}

/// Which kinds of access a team may hold, given its connection mode. External accesses are
/// allowed in both modes: a guest never shares the team's identity.
pub fn kind_allowed_in_mode(mode: AccessKind, kind: AccessKind) -> bool {
    match kind {
        AccessKind::External => true,
        other => other == mode,
    }
}

/// Which kinds of access a team may hold. A virtual team holds its shared access and no
/// other: an external access is a guest of a team's members, and it has none.
pub fn kind_allowed_in_team(mode: AccessKind, is_virtual: bool, kind: AccessKind) -> bool {
    if is_virtual {
        kind == AccessKind::Shared
    } else {
        kind_allowed_in_mode(mode, kind)
    }
}

/// A team's member cap covers its members and its pending invitations, so a leader cannot
/// promise more seats than the team has.
pub fn seats_left(member_cap: i64, members: i64, pending_invitations: i64) -> i64 {
    (member_cap - members - pending_invitations).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMIN: Actor = Actor::on_platform(true);
    const LEADER: Actor = Actor::in_team(false, Some(TeamRole::Leader));
    const MEMBER: Actor = Actor::in_team(false, Some(TeamRole::Member));
    const OUTSIDER: Actor = Actor::on_platform(false);

    fn access(kind: AccessKind, own: bool) -> AccessRef {
        AccessRef { kind, owned_by_actor: own }
    }

    #[test]
    fn an_account_with_no_team_can_do_nothing() {
        for action in [
            Action::AdministerPlatform,
            Action::ViewTeam,
            Action::ManageMembers,
            Action::ManageTeam,
            Action::UseAccess(access(AccessKind::Shared, false)),
            Action::CreateAccess(access(AccessKind::Individual, true)),
            Action::ManageAccess(access(AccessKind::External, false)),
            Action::ViewEvents,
            Action::ViewEventInvitations,
            Action::CreateEvent,
            Action::ListInvitableTeams,
            Action::ManageEvent,
            Action::ViewEventComposition,
            Action::CancelEvent,
            Action::OrganizeEvent,
            Action::AnswerEventInvitation,
            Action::ViewTeamDevices,
            Action::ViewAllDevices,
            Action::ViewMonitoring,
            Action::OperatePlatform,
            Action::CreateVideoStream,
            Action::UseVideoStream,
            Action::ManageVideoStream(VideoStreamRef { declared_by_actor: true }),
            Action::ManageMapCatalogue,
            Action::ChooseTeamMaps,
            Action::ViewTeamMaps,
            Action::UseTeamFiles,
        ] {
            assert!(!can(OUTSIDER, action), "{action:?}");
        }
    }

    #[test]
    fn administrators_keep_the_map_catalogue_and_leaders_pick_the_team_maps() {
        assert!(can(ADMIN, Action::ManageMapCatalogue));
        for actor in [LEADER, MEMBER, OUTSIDER] {
            assert!(!can(actor, Action::ManageMapCatalogue), "{actor:?}");
        }
        assert!(can(LEADER, Action::ChooseTeamMaps));
        for actor in [ADMIN, MEMBER, OUTSIDER] {
            assert!(!can(actor, Action::ChooseTeamMaps), "{actor:?}");
        }
        for actor in [ADMIN, LEADER, MEMBER] {
            assert!(can(actor, Action::ViewTeamMaps), "{actor:?}");
        }
    }

    #[test]
    fn team_files_are_the_teams() {
        assert!(can(LEADER, Action::UseTeamFiles) && can(MEMBER, Action::UseTeamFiles));
        assert!(!can(ADMIN, Action::UseTeamFiles), "an administrator outside the team does not see them");
        assert!(!can(OUTSIDER, Action::UseTeamFiles));
    }

    #[test]
    fn video_streams_belong_to_the_team() {
        let mine = Action::ManageVideoStream(VideoStreamRef { declared_by_actor: true });
        let someone_elses = Action::ManageVideoStream(VideoStreamRef { declared_by_actor: false });
        for actor in [LEADER, MEMBER] {
            assert!(can(actor, Action::CreateVideoStream), "{actor:?}");
            assert!(can(actor, Action::UseVideoStream), "{actor:?}");
            assert!(can(actor, mine), "{actor:?}");
        }
        assert!(can(LEADER, someone_elses), "a leader manages every stream of the team");
        assert!(!can(MEMBER, someone_elses), "a member, only the ones they declared");
        for action in [Action::CreateVideoStream, Action::UseVideoStream, mine, someone_elses] {
            assert!(!can(ADMIN, action), "an administrator holds no key of a team: {action:?}");
        }
    }

    #[test]
    fn connected_devices_are_for_administrators_and_for_the_leaders_of_the_team() {
        assert!(can(ADMIN, Action::ViewAllDevices));
        assert!(can(ADMIN, Action::ViewTeamDevices));
        assert!(can(LEADER, Action::ViewTeamDevices), "a leader counts the devices on their team's accesses");
        assert!(!can(LEADER, Action::ViewAllDevices), "but not those of the other teams");
        assert!(!can(MEMBER, Action::ViewTeamDevices));
        assert!(!can(MEMBER, Action::ViewAllDevices));
        // An administrator who also leads a team keeps both views.
        let both = Actor::in_team(true, Some(TeamRole::Leader));
        assert!(can(both, Action::ViewAllDevices) && can(both, Action::ViewTeamDevices));
    }

    #[test]
    fn monitoring_and_the_actions_on_the_stack_are_for_administrators_only() {
        for action in [Action::ViewMonitoring, Action::OperatePlatform] {
            assert!(can(ADMIN, action), "{action:?}");
            assert!(!can(LEADER, action), "{action:?}");
            assert!(!can(MEMBER, action), "{action:?}");
        }
    }

    #[test]
    fn a_leader_runs_the_events_of_their_team() {
        for action in [
            Action::ViewEvents,
            Action::ViewEventInvitations,
            Action::CreateEvent,
            Action::ListInvitableTeams,
            Action::ManageEvent,
            Action::ViewEventComposition,
            Action::CancelEvent,
            Action::AnswerEventInvitation,
        ] {
            assert!(can(LEADER, action), "{action:?}");
        }
    }

    #[test]
    fn a_member_sees_the_events_and_manages_nothing() {
        assert!(can(MEMBER, Action::ViewEvents));
        for action in [
            Action::ViewEventInvitations,
            Action::CreateEvent,
            Action::ListInvitableTeams,
            Action::ManageEvent,
            Action::ViewEventComposition,
            Action::CancelEvent,
            Action::OrganizeEvent,
            Action::AnswerEventInvitation,
        ] {
            assert!(!can(MEMBER, action), "{action:?}");
        }
    }

    #[test]
    fn an_administrator_cancels_any_event_and_runs_the_ones_they_organise() {
        assert!(can(ADMIN, Action::ViewEvents));
        assert!(can(ADMIN, Action::ViewEventInvitations));
        assert!(can(ADMIN, Action::CancelEvent));
        assert!(can(ADMIN, Action::OrganizeEvent));
        // No approval of events, and no acting in a team's name.
        for action in [Action::CreateEvent, Action::ListInvitableTeams, Action::ManageEvent, Action::AnswerEventInvitation] {
            assert!(!can(ADMIN, action), "{action:?}");
        }
        // Organising an event without a host is not for team leaders.
        assert!(!can(LEADER, Action::OrganizeEvent));
    }

    #[test]
    fn the_composition_of_an_event_is_for_its_organisers_and_the_administrators() {
        assert!(can(LEADER, Action::ViewEventComposition), "a leader of the host team");
        assert!(can(ADMIN, Action::ViewEventComposition), "an administrator sees every event whole");
        assert!(!can(ADMIN, Action::ManageEvent), "and still places nobody in a team's event");
        assert!(!can(MEMBER, Action::ViewEventComposition), "a member sees where their own team stands, no more");
        assert!(!can(OUTSIDER, Action::ViewEventComposition));
    }

    #[test]
    fn administrator_runs_the_platform_but_holds_no_team_secret() {
        assert!(can(ADMIN, Action::AdministerPlatform));
        assert!(can(ADMIN, Action::ViewTeam));
        assert!(can(ADMIN, Action::ManageTeam));
        assert!(!can(ADMIN, Action::ManageMembers));
        assert!(!can(ADMIN, Action::UseAccess(access(AccessKind::Shared, false))));
        assert!(!can(ADMIN, Action::ManageAccess(access(AccessKind::Shared, false))));
    }

    #[test]
    fn administrators_hold_the_one_access_of_a_virtual_team_and_nothing_else_exists_in_it() {
        let admin = Actor::before_virtual_team(true);
        let shared = access(AccessKind::Shared, false);
        assert!(can(admin, Action::ViewTeam));
        assert!(can(admin, Action::ManageTeam), "an administrator deletes it");
        for action in [Action::CreateAccess(shared), Action::UseAccess(shared), Action::ManageAccess(shared)] {
            assert!(can(admin, action), "{action:?}");
        }
        for kind in [AccessKind::External, AccessKind::Individual] {
            for owned in [false, true] {
                let other = access(kind, owned);
                for action in [Action::CreateAccess(other), Action::UseAccess(other), Action::ManageAccess(other)] {
                    assert!(!can(admin, action), "one shared access, no other: {action:?}");
                }
            }
        }
        // What a team's members do has nobody to do it.
        for action in [
            Action::ManageMembers,
            Action::CreateEvent,
            Action::ListInvitableTeams,
            Action::ManageEvent,
            Action::AnswerEventInvitation,
            Action::CreateVideoStream,
            Action::UseVideoStream,
            Action::ManageVideoStream(VideoStreamRef { declared_by_actor: true }),
            Action::ChooseTeamMaps,
            Action::UseTeamFiles,
        ] {
            assert!(!can(admin, action), "{action:?}");
        }
        // It takes part in the events the administrators organise, and they see its devices.
        for action in [Action::ViewEvents, Action::OrganizeEvent, Action::ViewTeamDevices] {
            assert!(can(admin, action), "{action:?}");
        }
        // Whoever is not an administrator has nothing to do with it.
        let other = Actor::before_virtual_team(false);
        for action in [Action::ViewTeam, Action::ManageTeam, Action::UseAccess(shared), Action::CreateAccess(shared), Action::ViewEvents] {
            assert!(!can(other, action), "{action:?}");
        }
    }

    #[test]
    fn leader_manages_team_and_all_accesses() {
        assert!(!can(LEADER, Action::AdministerPlatform));
        assert!(can(LEADER, Action::ManageMembers));
        assert!(can(LEADER, Action::ManageTeam));
        for kind in [AccessKind::Shared, AccessKind::Individual, AccessKind::External] {
            assert!(can(LEADER, Action::UseAccess(access(kind, false))));
            assert!(can(LEADER, Action::CreateAccess(access(kind, false))));
            assert!(can(LEADER, Action::ManageAccess(access(kind, false))));
        }
    }

    #[test]
    fn member_uses_shared_access_and_owns_their_individual_one() {
        assert!(can(MEMBER, Action::ViewTeam));
        assert!(!can(MEMBER, Action::ManageMembers));
        assert!(!can(MEMBER, Action::ManageTeam));
        assert!(can(MEMBER, Action::UseAccess(access(AccessKind::Shared, false))));
        assert!(!can(MEMBER, Action::ManageAccess(access(AccessKind::Shared, false))), "only a leader regenerates");
        assert!(can(MEMBER, Action::UseAccess(access(AccessKind::Individual, true))));
        assert!(can(MEMBER, Action::CreateAccess(access(AccessKind::Individual, true))));
        assert!(can(MEMBER, Action::ManageAccess(access(AccessKind::Individual, true))));
        assert!(!can(MEMBER, Action::UseAccess(access(AccessKind::Individual, false))), "another member's access");
        assert!(!can(MEMBER, Action::UseAccess(access(AccessKind::External, false))));
        assert!(!can(MEMBER, Action::CreateAccess(access(AccessKind::External, false))));
    }

    #[test]
    fn external_is_not_a_team_mode() {
        assert!(is_team_mode(AccessKind::Shared));
        assert!(is_team_mode(AccessKind::Individual));
        assert!(!is_team_mode(AccessKind::External));
    }

    #[test]
    fn kinds_per_mode() {
        assert!(kind_allowed_in_mode(AccessKind::Shared, AccessKind::Shared));
        assert!(!kind_allowed_in_mode(AccessKind::Shared, AccessKind::Individual));
        assert!(!kind_allowed_in_mode(AccessKind::Individual, AccessKind::Shared));
        assert!(kind_allowed_in_mode(AccessKind::Individual, AccessKind::External));
        assert!(kind_allowed_in_mode(AccessKind::Shared, AccessKind::External));
    }

    #[test]
    fn a_virtual_team_holds_a_shared_access_only() {
        assert!(kind_allowed_in_team(AccessKind::Shared, true, AccessKind::Shared));
        assert!(!kind_allowed_in_team(AccessKind::Shared, true, AccessKind::External));
        assert!(!kind_allowed_in_team(AccessKind::Shared, true, AccessKind::Individual));
        // An ordinary team follows its mode.
        assert!(kind_allowed_in_team(AccessKind::Shared, false, AccessKind::External));
        assert!(kind_allowed_in_team(AccessKind::Individual, false, AccessKind::Individual));
        assert!(!kind_allowed_in_team(AccessKind::Individual, false, AccessKind::Shared));
    }

    #[test]
    fn member_cap_counts_pending_invitations() {
        assert_eq!(seats_left(10, 3, 2), 5);
        assert_eq!(seats_left(10, 8, 2), 0);
        assert_eq!(seats_left(5, 8, 0), 0, "cap lowered below the current size");
    }
}
