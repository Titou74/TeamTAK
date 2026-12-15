//! Errors returned by the API: a stable code and an HTTP status, never a sentence. The UI
//! translates the code (`errors.<code>` in its resource files).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

macro_rules! api_errors {
    ($( $(#[$doc:meta])* $variant:ident => ($code:literal, $status:ident) ),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ApiError {
            $( $(#[$doc])* $variant ),+
        }

        impl ApiError {
            /// Every error the API can return, for the check that each one is translated.
            #[cfg_attr(not(test), allow(dead_code))]
            pub const ALL: &'static [ApiError] = &[ $( ApiError::$variant ),+ ];

            pub fn code(self) -> &'static str {
                match self { $( ApiError::$variant => $code ),+ }
            }

            pub fn status(self) -> StatusCode {
                match self { $( ApiError::$variant => StatusCode::$status ),+ }
            }
        }
    };
}

api_errors! {
    /// No valid session.
    Unauthenticated => ("unauthenticated", UNAUTHORIZED),
    /// Signed in, but not allowed to do this.
    Forbidden => ("forbidden", FORBIDDEN),
    NotFound => ("not_found", NOT_FOUND),
    /// The request body or a parameter is not what the API expects.
    InvalidInput => ("invalid_input", BAD_REQUEST),
    InvalidEmail => ("invalid_email", BAD_REQUEST),
    /// A team name that yields no usable TAK group name, or a reserved one.
    InvalidTeamName => ("invalid_team_name", BAD_REQUEST),
    /// Too many login codes or attempts; try again later.
    RateLimited => ("rate_limited", TOO_MANY_REQUESTS),
    /// A login code was sent to this address moments ago; the answer says when another one
    /// can be (`retry_after`).
    ResendTooSoon => ("resend_too_soon", TOO_MANY_REQUESTS),
    /// The anti-bot challenge is missing, wrong, expired or already used.
    ChallengeFailed => ("challenge_failed", BAD_REQUEST),
    /// Wrong, expired or already used login code.
    InvalidCode => ("invalid_code", BAD_REQUEST),
    /// The e-mail could not be handed to the mail server.
    MailUnavailable => ("mail_unavailable", SERVICE_UNAVAILABLE),
    /// Sign-ups are by invitation only, and no invitation waits for this address.
    SignupsClosed => ("signups_closed", FORBIDDEN),
    /// The terms of use in force were not accepted: missing, or an older version (a page
    /// loaded before they changed).
    TermsNotAccepted => ("terms_not_accepted", BAD_REQUEST),
    /// An administrator invited an address that already has an account.
    AccountExists => ("account_exists", CONFLICT),
    TeamNameTaken => ("team_name_taken", CONFLICT),
    /// The account already has the maximum number of requests waiting for approval.
    TooManyPendingRequests => ("too_many_pending_requests", CONFLICT),
    /// The team is pending, rejected or suspended.
    TeamNotActive => ("team_not_active", CONFLICT),
    /// The request was already approved or rejected.
    TeamAlreadyDecided => ("team_already_decided", CONFLICT),
    /// Members and pending invitations have reached the team's cap.
    TeamFull => ("team_full", CONFLICT),
    AlreadyMember => ("already_member", CONFLICT),
    AlreadyInvited => ("already_invited", CONFLICT),
    InvitationNotPending => ("invitation_not_pending", CONFLICT),
    /// A team must keep at least one leader.
    LastLeader => ("last_leader", CONFLICT),
    /// The platform must keep at least one administrator.
    LastAdmin => ("last_admin", CONFLICT),
    AccessExists => ("access_exists", CONFLICT),
    /// This kind of access does not fit the team's connection mode.
    AccessKindNotAllowed => ("access_kind_not_allowed", CONFLICT),
    /// TAK Server could not be reached or refused; nothing was changed, try again.
    TakUnavailable => ("tak_unavailable", SERVICE_UNAVAILABLE),
    DirectoryUnavailable => ("directory_unavailable", SERVICE_UNAVAILABLE),
    /// An event name that yields no usable TAK group name.
    InvalidEventName => ("invalid_event_name", BAD_REQUEST),
    /// End before the start, already past, too short, too long, or a start moved after the
    /// event began.
    InvalidEventDates => ("invalid_event_dates", BAD_REQUEST),
    /// Another event that is not over has the same TAK group name.
    EventNameTaken => ("event_name_taken", CONFLICT),
    /// The team already hosts the maximum number of events that are not over.
    TooManyEvents => ("too_many_events", CONFLICT),
    /// The event has ended or was cancelled: nothing about it can change.
    EventClosed => ("event_closed", CONFLICT),
    /// Only a running event can be ended early.
    EventNotRunning => ("event_not_running", CONFLICT),
    /// The team is already invited to the event, or already takes part in it.
    TeamAlreadyInEvent => ("team_already_in_event", CONFLICT),
    /// No invitation to this event is waiting for the team's answer.
    EventInvitationNotPending => ("event_invitation_not_pending", CONFLICT),
    /// The name part of a channel is not lowercase letters, digits and single dashes, or is
    /// too short or too long.
    InvalidChannelName => ("invalid_channel_name", BAD_REQUEST),
    /// The day sent for an event's channel is not a date, or not the day the event starts.
    InvalidChannelDate => ("invalid_channel_date", BAD_REQUEST),
    /// The channel was given before, to a group of this event or to another event: a channel
    /// is never given twice.
    ChannelNameTaken => ("channel_name_taken", CONFLICT),
    /// The display name of a group is empty or longer than 40 characters.
    InvalidGroupName => ("invalid_group_name", BAD_REQUEST),
    /// Another group of the event has this display name.
    GroupNameTaken => ("group_name_taken", CONFLICT),
    /// The event already has the maximum number of groups.
    TooManyEventGroups => ("too_many_event_groups", CONFLICT),
    /// The first group of an event cannot be deleted.
    FirstEventGroup => ("first_event_group", CONFLICT),
    /// A shared access is its team: it cannot be placed apart from it.
    SharedAccessFollowsTeam => ("shared_access_follows_team", CONFLICT),
    /// The team observes the event, whose organisers do not let the observers write to its
    /// groups.
    ObserversMayNotWrite => ("observers_may_not_write", FORBIDDEN),
    /// The host agent is not installed or does not answer: nothing was done.
    AgentUnavailable => ("agent_unavailable", SERVICE_UNAVAILABLE),
    /// The host agent is in the middle of another action (a backup, a restart).
    AgentBusy => ("agent_busy", CONFLICT),
    /// Not a service of this stack that can be restarted from the web UI.
    ServiceNotAllowed => ("service_not_allowed", BAD_REQUEST),
    /// The host agent, or the webhook, tried and failed; the server's log has the reason.
    ActionFailed => ("action_failed", BAD_GATEWAY),
    /// No webhook address is set.
    WebhookNotSet => ("webhook_not_set", CONFLICT),
    /// No mail server is set (`SMTP_HOST` is empty): no e-mail can be sent.
    MailNotConfigured => ("mail_not_configured", CONFLICT),
    /// The video server is turned off on this installation (`VIDEO=off`).
    VideoOff => ("video_off", CONFLICT),
    /// A stream label that yields no usable name.
    InvalidStreamName => ("invalid_stream_name", BAD_REQUEST),
    /// Another stream of the same channel has this name.
    StreamNameTaken => ("stream_name_taken", CONFLICT),
    /// The team already has the maximum number of streams in this channel.
    TooManyVideoStreams => ("too_many_video_streams", CONFLICT),
    /// The map catalogue holds the maximum number of sources.
    TooManyMapSources => ("too_many_map_sources", CONFLICT),
    /// More maps than one channel may have.
    TooManyMaps => ("too_many_maps", BAD_REQUEST),
    /// A file larger than the setting allows.
    FileTooLarge => ("file_too_large", PAYLOAD_TOO_LARGE),
    /// The mission is protected by a password or open on invitation: nothing of it is shown.
    MissionLocked => ("mission_locked", FORBIDDEN),
    /// The mission's default role only reads: no file can be added or taken out.
    MissionReadOnly => ("mission_read_only", CONFLICT),
    /// CloudTAK is not installed (`CLOUDTAK=off`).
    CloudTakOff => ("cloudtak_off", CONFLICT),
    /// CloudTAK does not answer, or is not configured yet: it starts, or TAK Server does.
    CloudTakUnavailable => ("cloudtak_unavailable", SERVICE_UNAVAILABLE),
    /// CloudTAK refused the access: TAK Server does not accept it.
    CloudTakRefused => ("cloudtak_refused", BAD_GATEWAY),
    Internal => ("internal", INTERNAL_SERVER_ERROR),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status(), Json(json!({ "error": self.code() }))).into_response()
    }
}

/// An `ApiError` that may tell when the same request will be accepted: in seconds, in the
/// `Retry-After` header and as `retry_after` in the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    pub error: ApiError,
    pub retry_after: Option<i64>,
}

impl Refusal {
    pub fn retry_after(error: ApiError, secs: i64) -> Self {
        Self { error, retry_after: Some(secs) }
    }
}

impl From<ApiError> for Refusal {
    fn from(error: ApiError) -> Self {
        Self { error, retry_after: None }
    }
}

impl From<sqlx::Error> for Refusal {
    fn from(e: sqlx::Error) -> Self {
        ApiError::from(e).into()
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        match self.retry_after {
            None => self.error.into_response(),
            Some(secs) => (
                self.error.status(),
                [(axum::http::header::RETRY_AFTER, secs.to_string())],
                Json(json!({ "error": self.error.code(), "retry_after": secs })),
            )
                .into_response(),
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        match e {
            sqlx::Error::RowNotFound => ApiError::NotFound,
            other => {
                tracing::error!(error = %other, "database error");
                ApiError::Internal
            }
        }
    }
}

impl From<teamtak_core::secret::SecretError> for ApiError {
    fn from(e: teamtak_core::secret::SecretError) -> Self {
        tracing::error!(error = %e, "stored secret unreadable");
        ApiError::Internal
    }
}

impl From<teamtak_core::package::PackageError> for ApiError {
    fn from(e: teamtak_core::package::PackageError) -> Self {
        tracing::error!(error = %e, "connection package");
        ApiError::Internal
    }
}

impl From<teamtak_core::tak::TakError> for ApiError {
    fn from(e: teamtak_core::tak::TakError) -> Self {
        tracing::warn!(error = %e, "TAK Server call failed");
        ApiError::TakUnavailable
    }
}

impl From<teamtak_core::events::EventError> for ApiError {
    fn from(e: teamtak_core::events::EventError) -> Self {
        use teamtak_core::events::EventError;
        match e {
            EventError::Closed => ApiError::EventClosed,
            EventError::InvalidDates => ApiError::InvalidEventDates,
            EventError::NotRunning => ApiError::EventNotRunning,
            EventError::AlreadyInEvent => ApiError::TeamAlreadyInEvent,
            EventError::NotInvited => ApiError::EventInvitationNotPending,
            // A team that does not take part is not in the event for the caller.
            EventError::NotParticipating => ApiError::NotFound,
            EventError::FirstGroup => ApiError::FirstEventGroup,
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// True when a database error is a violation of the named unique index or constraint.
pub fn is_unique_violation(e: &sqlx::Error, constraint: &str) -> bool {
    match e {
        sqlx::Error::Database(db) => db.is_unique_violation() && db.constraint() == Some(constraint),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn codes_are_unique_snake_case() {
        let codes: BTreeSet<&str> = ApiError::ALL.iter().map(|e| e.code()).collect();
        assert_eq!(codes.len(), ApiError::ALL.len());
        for code in codes {
            assert!(code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'), "{code}");
        }
    }

    /// Section 6 of the plan: the API returns codes, the UI translates them. Every code must
    /// have a sentence in every language of the UI.
    #[test]
    fn every_error_code_is_translated_in_every_language() {
        let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/locales");
        let mut languages = 0;
        for entry in std::fs::read_dir(&locales).unwrap() {
            let file = entry.unwrap().path().join("translation.json");
            if !file.is_file() {
                continue;
            }
            languages += 1;
            let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            for error in ApiError::ALL {
                let text = json.get("errors").and_then(|e| e.get(error.code())).and_then(|v| v.as_str());
                assert!(text.is_some_and(|t| !t.trim().is_empty()), "errors.{} missing in {}", error.code(), file.display());
            }
        }
        assert!(languages >= 2, "expected at least English and French in {}", locales.display());
    }

    /// Same rule for what the reconciliation reports to the administrator.
    #[test]
    fn every_reconciliation_change_is_translated_in_every_language() {
        let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/locales");
        for entry in std::fs::read_dir(&locales).unwrap() {
            let file = entry.unwrap().path().join("translation.json");
            if !file.is_file() {
                continue;
            }
            let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            for kind in teamtak_core::reconcile::CHANGE_KINDS {
                let text = json.pointer(&format!("/reconcile/kinds/{kind}")).and_then(|v| v.as_str());
                assert!(text.is_some_and(|t| !t.trim().is_empty()), "reconcile.kinds.{kind} missing in {}", file.display());
            }
            // And for the origin of each pass, shown next to it.
            for trigger in crate::reconciler::Trigger::ALL {
                let name = trigger.as_str();
                let text = json.pointer(&format!("/reconcile/triggers/{name}")).and_then(|v| v.as_str());
                assert!(text.is_some_and(|t| !t.trim().is_empty()), "reconcile.triggers.{name} missing in {}", file.display());
            }
        }
    }
}
