// Shapes of the API's JSON answers (crates/server).

import type { Theme } from "./theme";

export type AccessKind = "shared" | "individual" | "external";
/** How a team connects to TAK Server. External accesses can be added in either mode. */
export type TeamMode = Exclude<AccessKind, "external">;
export type TeamStatus = "pending" | "active" | "rejected" | "suspended";
export type TeamRole = "leader" | "member";

export interface Account {
  id: string;
  email: string;
  display_name: string;
  language: string;
  theme: Theme;
  is_admin: boolean;
}

export interface MyTeam {
  id: string;
  name: string;
  slug: string;
  status: TeamStatus;
  mode: TeamMode;
  role: TeamRole;
  decision_note: string;
  /** Invitations to events waiting for an answer; counted for the team's leaders only. */
  event_invitations: number;
}

export interface MyInvitation {
  id: string;
  team_id: string;
  team_name: string;
  invited_by: string;
  created_at: string;
}

export interface Me {
  account: Account;
  teams: MyTeam[];
  invitations: MyInvitation[];
  /** TAK Server's own administration pages, behind the platform's sign-in: administrators only, null when turned off. */
  tak_admin_url: string | null;
  /** Where an access's username and password open CloudTAK, a TAK client in the browser; null when it is not installed. */
  cloudtak_url: string | null;
  /** The terms of use in force, and when the account accepted them: null until it does,
   *  and the UI then shows them and nothing else. */
  terms: { version: string; accepted_at: string | null };
}

export interface PublicConfig {
  languages: string[];
  default_language: string;
  code_ttl_minutes: number;
  /** Seconds before another code can be sent to the same address. */
  resend_cooldown_seconds: number;
  /** Name an administrator gave this server, to tell it from others; empty for none. */
  server_name: string;
  /** Version of TeamTAK that runs ("1.3.0"), shown in the footer. */
  version: string;
  /** An address gets an account only with an invitation waiting for it. */
  invitation_only: boolean;
  /** False: a team asked for is active at once, without an administrator. */
  team_approval: boolean;
  /** A code made by the rescue command waits to be used: the sign-in page offers to type it. */
  rescue_code_pending: boolean;
}

/** Anti-bot challenge solved before asking for a login code (lib/login-proof.ts). */
export interface LoginChallenge {
  algorithm: string;
  salt: string;
  challenge: string;
  max_number: number;
  signature: string;
  /** Seconds it can be used from now. */
  expires_in: number;
}

/** A solved challenge, sent with the request for a code. */
export interface LoginProof {
  salt: string;
  challenge: string;
  number: number;
  signature: string;
}

export interface Team {
  id: string;
  name: string;
  slug: string;
  status: TeamStatus;
  mode: TeamMode;
  member_cap: number;
  request_message: string;
  decision_note: string;
  requested_by: string;
  /** A team the administrators created for people who have no account: no member, one shared access. */
  is_virtual: boolean;
  created_at: string;
}

export interface Member {
  account_id: string;
  email: string;
  display_name: string;
  role: TeamRole;
  joined_at: string;
}

export interface PendingInvitation {
  id: string;
  email: string;
  created_at: string;
}

export interface AccessSummary {
  id: string;
  kind: AccessKind;
  username: string;
  label: string;
  account_id: string | null;
  generation: number;
  created_at: string;
  regenerated_at: string | null;
  active_certificates: number;
  next_expiry: string | null;
  can_use: boolean;
  can_manage: boolean;
}

export interface TeamDetail {
  team: Team;
  my_role: TeamRole | null;
  members: Member[];
  invitations: PendingInvitation[];
  accesses: AccessSummary[];
  seats_left: number;
  permissions: {
    manage_members: boolean;
    manage_team: boolean;
    create_shared_access: boolean;
    create_external_access: boolean;
    create_own_access: boolean;
    create_member_access: boolean;
    /** Leaders (and administrators) see the devices connected with the team's accesses. */
    view_devices: boolean;
  };
}

export type EventPhase = "scheduled" | "running" | "ended" | "cancelled";
/** Where a team stands in an event; "host" is the team that created it. An event organised by the administrators has no host. */
export type EventTeamStatus = "host" | "accepted" | "invited" | "declined" | "left" | "removed";

/**
 * Where a team or an access stands in an event: a player of one of its groups, or an observer,
 * who sees every group and is seen by nobody.
 */
export type Placement = { role: "player"; group_id: string } | { role: "observer"; group_id: null };

/** A group of an event: a display name, which can change, and a channel (its TAK group), which cannot. */
export interface EventGroup {
  id: string;
  name: string;
  channel: string;
  position: number;
  /** The viewer may delete it: before the start only, and never the first group. */
  deletable: boolean;
}

/** An individual or external access, as much of it as recognises it. */
export interface PlacedAccess {
  id: string;
  kind: AccessKind;
  /** The label of an external access, the member's display name for an individual one; may be empty. */
  name: string;
  username: string;
  /** Null while the access follows its team. */
  placement: Placement | null;
}

export interface EventTeam {
  /** Given only to those who run the event (leaders of the host) and to administrators. */
  team_id: string | null;
  name: string;
  status: EventTeamStatus;
  /** Null for a team that declined, left or was removed. */
  placement: Placement | null;
}

export interface TeamEvent {
  id: string;
  name: string;
  /** Name of the TAK group: the channel shown in ATAK and iTAK while the event runs. */
  group_name: string;
  /**
   * The channel only the observers of the event have, read-only: the data packages meant for
   * them alone are there, and nobody is seen through it. Given to those who see the whole
   * event and to a team that observes or has an access the viewer may use that does; null for
   * everyone else, and for an event that was over before it existed.
   */
  observer_channel: string | null;
  /**
   * The organisers let the observers write to the groups: what TeamTAK accepts from a team that
   * observes. TAK Server takes what a device sends either way. Null for whoever is not given
   * `observer_channel`.
   */
  observers_may_write: boolean | null;
  starts_at: string;
  ends_at: string;
  cancelled_at: string | null;
  cancel_reason: "host" | "admin" | "host_deleted" | null;
  phase: EventPhase;
  /** "admin": organised by the administrators, with no host team; they put the teams in it directly. */
  organizer: "team" | "admin";
  /** Null when the administrators organise the event. */
  host_team_name: string | null;
  /** How the team the list was asked for relates to the event; null in the administration area. */
  relation: "host" | "invited" | "accepted" | null;
  /**
   * Those who run the event and the administrators get every team; a participating team gets
   * the teams that play in its own group.
   */
  teams: EventTeam[];
  /**
   * In order, the first group first. Every group for those who run the event and for the
   * administrators; for a participating team, its own group and those its accesses play in.
   */
  groups: EventGroup[];
  /** Where the team the list was asked for stands; null in the administration area. */
  placement: Placement | null;
  /** The accesses of that team placed apart from it, those the viewer may use. */
  access_placements: PlacedAccess[];
  permissions: {
    manage: boolean;
    end: boolean;
    cancel: boolean;
    answer: boolean;
    leave: boolean;
    /** The viewer may read the whole composition (groups, every team, accesses, streams), also once the event is over. */
    composition: boolean;
    /** The viewer runs the event: the data packages sent to its groups are theirs to see, also once it is over. */
    files: boolean;
  };
}

/** A team in the composition of an event, with its individual and external accesses. */
export interface CompositionTeam {
  team_id: string;
  name: string;
  status: "host" | "accepted" | "invited";
  placement: Placement | null;
  /** None for an invited team: it has not said yes. */
  accesses: PlacedAccess[];
}

/** The whole composition of an event, for its organisers and the administrators. */
/** A video stream a team declared for an event, as its organisers see it: no key, no address. */
export interface EventStream {
  id: string;
  label: string;
  path: string;
  team_id: string;
  team_name: string;
  /** The organisers show it to every group, not only to its team's. */
  every_group: boolean;
  /** Its team observes: it is listed to every group whatever is chosen. */
  team_observes: boolean;
  /** The groups TAK Server lists it to. */
  group_ids: string[];
}

export interface EventComposition {
  groups: EventGroup[];
  /** The channel only the observers have, for their own data packages; null for an event that was over before it existed. */
  observer_channel: string | null;
  teams: CompositionTeam[];
  /** Empty while the video server is off. */
  streams: EventStream[];
  permissions: { manage: boolean; add_group: boolean };
}

/**
 * A channel as a team has it: its own, or what it has of an event, which is the channel of the
 * group it plays in, or every channel of the event when it observes.
 */
export interface TeamChannel {
  /** The TAK group: the team's slug, or the channel of its group (the event's first for observers). */
  group: string;
  /** Every TAK group the team's devices have through it. */
  groups: string[];
  /** The team takes part in the event as an observer. */
  observes: boolean;
  kind: "team" | "event";
  name: string;
  event_id: string | null;
}

export interface TeamEvents {
  events: TeamEvent[];
  permissions: { create: boolean };
}

export interface InvitableTeam {
  id: string;
  name: string;
  /** Said next to its name where an administrator picks teams; a team never sees a virtual team to invite. */
  is_virtual?: boolean;
}

export interface CertificateView {
  fingerprint: string;
  source: "package" | "device";
  issued_at: string | null;
  expires_at: string | null;
}

export interface AccessDetail {
  id: string;
  team: { id: string; name: string; slug: string; status: TeamStatus };
  kind: AccessKind;
  label: string;
  owner: { email: string; display_name: string } | null;
  username: string;
  password: string;
  generation: number;
  created_at: string;
  regenerated_at: string | null;
  /** `port` is the main one of `ports`, the ports TAK clients may connect to. */
  server: { host: string; port: number; ports: number[]; enroll_port: number; name: string };
  /** `itak`: one string per client port, keyed by the port. */
  qr: { itak: Record<string, string>; atak: string };
  certificates: CertificateView[];
  can_manage: boolean;
}

export interface AdminTeam {
  id: string;
  name: string;
  slug: string;
  status: TeamStatus;
  mode: TeamMode;
  member_cap: number;
  is_virtual: boolean;
  request_message: string;
  decision_note: string;
  created_at: string;
  requester_email: string;
  requester_name: string;
  members: number;
  pending_invitations: number;
  accesses: number;
}

export interface AdminTeams {
  teams: AdminTeam[];
  default_member_cap: number;
  max_member_cap: number;
}

export interface AdminAccount {
  id: string;
  email: string;
  display_name: string;
  language: string;
  is_admin: boolean;
  created_at: string;
  last_login_at: string | null;
  teams: number;
  /** Active or suspended teams it is the only leader of: it cannot be deleted while there is one. */
  sole_leader_of: string[];
}

export interface ReconcileEvent {
  id: number;
  occurred_at: string;
  trigger: "change" | "periodic" | "manual" | "startup" | "schedule";
  kind: string;
  subject: string;
  group_name: string | null;
  is_drift: boolean;
}

export interface Reconciliation {
  last_run_at: string | null;
  last_ok_at: string | null;
  directory_reachable: boolean;
  tak_reachable: boolean;
  errors: string[];
  interval_seconds: number;
  expected_accounts: number;
  expected_groups: number;
  drift_last_7_days: number;
  events: ReconcileEvent[];
}

// Video streams (crates/server/src/video.rs).

/** What the video server says of a stream someone publishes to or watches. */
export interface VideoLive {
  /** A device publishes to it. */
  ready: boolean;
  since: string | null;
  readers: number;
  tracks: string[];
  protocol: string | null;
}

/** A stream in the team's list: no key in it. */
export interface VideoStreamSummary {
  id: string;
  label: string;
  name: string;
  path: string;
  team_name: string;
  /** Declared by this team; otherwise another team of the event declared it. */
  own: boolean;
  declared_by_me: boolean;
  created_at: string;
  regenerated_at: string | null;
  /** Its channel exists now: the video server takes its keys and ATAK lists it. */
  valid: boolean;
  /** The organisers of its event show it to every group. */
  every_group: boolean;
  live: VideoLive | null;
  can_use: boolean;
  can_manage: boolean;
}

export interface VideoServerAddress {
  host: string;
  rtsp_port: number;
  rtmp_port: number;
  /** UDP. */
  srt_port: number;
}

export interface VideoChannel extends TeamChannel {
  phase: EventPhase | null;
  streams: VideoStreamSummary[];
}

export type TeamVideo =
  | { enabled: false }
  | {
      enabled: true;
      /** The video server answered: the live state is known. */
      reachable: boolean;
      server: VideoServerAddress;
      channels: VideoChannel[];
      permissions: { create: boolean };
    };

export interface StreamUrls {
  rtsp: string;
  rtmp: string;
  srt: string;
}

export interface VideoStreamDetail {
  id: string;
  label: string;
  name: string;
  path: string;
  /** The channels of its team that TAK Server lists it to. */
  channel: { group: string; groups: string[]; observes: boolean; kind: "team" | "event"; name: string; phase: EventPhase | null };
  /** Listed to every group of its event, the others included. */
  every_group: boolean;
  valid: boolean;
  live: VideoLive | null;
  server: VideoServerAddress;
  publish: { user: string; key: string; urls: StreamUrls };
  view: { user: string; key: string; urls: StreamUrls };
  created_at: string;
  regenerated_at: string | null;
  can_manage: boolean;
}

// Maps for ATAK (crates/server/src/maps.rs).

/** What the provider of a map's tiles allows, as far as TeamTAK knows (`maps.terms.<code>`). */
export type MapTerms = "open" | "light_use" | "no_offline" | "restricted" | "unknown";

/** A map source of the catalogue. Its file stays on the server: TAK Server hands it to devices. */
export interface MapSource {
  id: string;
  /** Name of the file on the devices. */
  file_name: string;
  /** The name ATAK lists. */
  name: string;
  url: string;
  host: string;
  terms: MapTerms;
  min_zoom: number | null;
  max_zoom: number | null;
  tile_type: string | null;
  /** The team that added it, which alone sees it; null for the administrators' catalogue. */
  team_id: string | null;
  team_name: string | null;
  /** The zone it covers (`lib/regions.ts`); null for a team's source, or when it is still to be told. */
  region: string | null;
  checked_at: string;
  /** Why the latest check failed; null when it worked. */
  problem: MapProblem | null;
  /** Held back from the devices: it failed twice in a row. */
  broken: boolean;
  updated_at: string;
}

/** Why a file is not a map source, or why a source does not work (`maps.problem.<code>`). */
export interface MapProblem {
  code: string;
  /** The HTTP status, for `http_status`. */
  status: number | null;
}

export interface AdminMapSource extends MapSource {
  /** Teams whose channel has it. */
  teams: number;
  /** Events not over whose channel has it. */
  events: number;
}

export interface MapSuggestion {
  key: string;
  region: string;
  name: string;
  file_name: string;
  host: string;
  terms: MapTerms;
  /** A source with the same file name is in the catalogue. */
  present: boolean;
}

export interface MapCatalogue {
  sources: AdminMapSource[];
  suggestions: MapSuggestion[];
  /** The zones a source can be given. */
  regions: string[];
  limits: { upload_bytes: number; files: number; per_channel: number };
}

export interface MapUploadResult {
  /** The file as uploaded, or as named in the zip. */
  file: string;
  outcome: "added" | "updated" | "unchanged" | "rejected";
  /** Why it was rejected. */
  problem?: MapProblem;
  id?: string;
  file_name?: string;
  name?: string;
  host?: string;
  terms?: MapTerms;
}

export interface MapChannel extends TeamChannel {
  phase: EventPhase | null;
  maps: MapSource[];
  can_edit: boolean;
}

export interface TeamMaps {
  channels: MapChannel[];
  /** The catalogue and the team's own sources, for whoever can change a channel's maps; empty otherwise. */
  catalogue: MapSource[];
  per_channel: number;
  permissions: { add_sources: boolean };
  limits: { upload_bytes: number; files: number };
}

/** The maps of one event, for its organisers. */
export interface ChannelMaps {
  maps: MapSource[];
  catalogue: MapSource[];
  per_channel: number;
}

// TAK Server files of a team (crates/server/src/files.rs).

/** Who sent a file: through TeamTAK (a member), with a TAK access of the team, or another device. */
export interface FileSender {
  /** `event`: the organisers of an event sent it to the event's groups. */
  kind: "teamtak" | "access" | "device" | "event";
  /** A member's name, a TAK username, a device's, or the event's name. */
  name: string | null;
  /** Sent by this team. */
  team: boolean;
}

export interface TeamDataPackage {
  /** TAK Server's key of this upload. */
  key: number;
  name: string;
  size: number;
  submitted_at: string | null;
  /** The team's channels it is stored for. */
  channels: string[];
  /** Stored for channels the team does not have as well: a device that observes sent it. */
  elsewhere: boolean;
  sender: FileSender;
  can_delete: boolean;
}

export interface TeamMissionFile {
  hash: string;
  name: string;
  size: number;
  added_at: string | null;
  sender: FileSender;
  can_remove: boolean;
}

export interface TeamMission {
  name: string;
  description: string;
  channels: string[];
  /** Protected by a password (or on invitation): nothing of it is shown. */
  locked: boolean;
  /** Files can be added and taken out. */
  writable: boolean;
  /** The team may add a file from TeamTAK: not to a mission of an event it observes whose organisers do not let the observers write. */
  can_add: boolean;
  created_at: string | null;
  /** Null for a locked mission. */
  files: TeamMissionFile[] | null;
}

/** A data package the organisers of an event sent to one of its groups, or to its observers, from the event's page. */
export interface EventDataPackage {
  /** TAK Server's key of this upload. */
  key: number;
  name: string;
  size: number;
  submitted_at: string | null;
  /** Who sent it; null once that account is gone. */
  sender: string | null;
  /** Stored for another group of the event as well (sent with 1.8.0): removing it removes it there too. */
  shared: boolean;
}

export interface EventFiles {
  /** Each group of the event with its own data packages. */
  groups: { id: string; name: string; channel: string; packages: EventDataPackage[] }[];
  /** The data packages meant for the observers alone, and the channel only they have; null for an event that was over before it existed. */
  observers: { channel: string; packages: EventDataPackage[] } | null;
  /** Sent to groups that were all deleted since: no device of the event gets them any more. */
  orphaned: EventDataPackage[];
  /** Until the event is over, before its start too. */
  can_send: boolean;
  max_bytes: number;
  max_mb: number;
}

export interface TeamFiles {
  /**
   * The team's channel and what it has of the events running. `send_to`: the groups a file can
   * be sent to, one at a time (several for an event the team observes, none when its organisers
   * do not let the observers write).
   */
  channels: (TeamChannel & { send_to: string[] })[];
  /** The team, or an access the viewer may use, observes a running event. */
  observing: boolean;
  data_packages: TeamDataPackage[];
  missions: TeamMission[];
  max_bytes: number;
  /** The same limit, as the setting gives it. */
  max_mb: number;
}
