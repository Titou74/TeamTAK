//! Names derived from user input: team slugs and event channels (the TAK group names), TAK
//! usernames, e-mails.

use time::{Date, Duration, OffsetDateTime, UtcOffset};

/// Longest team slug. The slug is the `cn` of the LDAP group and the channel name in ATAK.
pub const MAX_SLUG_LEN: usize = 32;
/// Longest channel of an event: `evt-`, the event's part, the date, the group's part.
pub const MAX_CHANNEL_LEN: usize = 48;
/// Longest part of an event's channel that comes from the event's name.
pub const MAX_EVENT_PART_LEN: usize = 24;
/// Longest part of a channel that comes from the name of a group added to an event.
pub const MAX_GROUP_PART_LEN: usize = 12;
/// Longest TAK username; it is also the CN of the client certificate (64 characters at most).
pub const MAX_USERNAME_LEN: usize = 48;

/// Prefix of the channels (TAK groups) of a cross-team event. No team slug can start with it,
/// so an event's channel never collides with a team's group.
pub const EVENT_CHANNEL_PREFIX: &str = "evt-";
/// Group name prefixes a team cannot use.
pub const RESERVED_SLUG_PREFIXES: &[&str] = &[EVENT_CHANNEL_PREFIX];
/// Group names TAK Server gives a meaning to.
pub const RESERVED_SLUGS: &[&str] = &["anon", "tak-admins", "admin", "administrators"];

/// TAK Server's default `readGroupSuffix`: the members of the LDAP group `cn=X_READ` have the
/// TAK group `X` in the OUT direction only. They receive what the group sends and the group
/// receives nothing from them: they see, and are not seen. No slug and no channel holds an
/// underscore, so none ends in this suffix by accident.
pub const READ_GROUP_SUFFIX: &str = "_READ";
/// TAK Server's default `writeGroupSuffix`: `cn=X_WRITE` gives `X` in the IN direction only
/// (seen, and seeing nothing). The platform gives it to nobody yet.
pub const WRITE_GROUP_SUFFIX: &str = "_WRITE";

/// The LDAP group whose members see the TAK group `group` without being seen in it.
pub fn read_only_group(group: &str) -> String {
    format!("{group}{READ_GROUP_SUFFIX}")
}

fn fold_char(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => "a",
        'ç' | 'Ç' => "c",
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => "i",
        'ñ' | 'Ñ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => "o",
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => "u",
        'ý' | 'ÿ' | 'Ý' => "y",
        'œ' | 'Œ' => "oe",
        'æ' | 'Æ' => "ae",
        'ß' => "ss",
        _ => return None,
    })
}

/// Lowercase ASCII letters, digits and single dashes; accents are folded, anything else
/// becomes a dash. Returns an empty string when nothing usable is left.
pub fn slugify(input: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in input.trim().chars() {
        let folded: String = match fold_char(c) {
            Some(s) => s.to_string(),
            None if c.is_ascii_alphanumeric() => c.to_ascii_lowercase().to_string(),
            None => String::new(),
        };
        if folded.is_empty() {
            dash = !out.is_empty();
        } else {
            if dash {
                out.push('-');
                dash = false;
            }
            out.push_str(&folded);
        }
    }
    if out.len() > max_len {
        out.truncate(max_len);
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

/// A slug is accepted as the TAK group name of a team: 2 to 32 characters, `[a-z0-9-]`, not starting or
/// ending with a dash, not reserved.
pub fn is_valid_slug(slug: &str) -> bool {
    let shape = (2..=MAX_SLUG_LEN).contains(&slug.len())
        && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--");
    shape && !RESERVED_SLUGS.contains(&slug) && !RESERVED_SLUG_PREFIXES.iter().any(|p| slug.starts_with(p))
}

/// The channel of an event, which is the channel of its first group: `evt-`, the slug of the
/// event's name cut to [`MAX_EVENT_PART_LEN`], and the date `YYMMDD`. The date is the day the
/// event starts as its organiser entered it; it stays when the dates move. `None` when the
/// name leaves fewer than two usable characters.
pub fn event_channel(event_name: &str, date: Date) -> Option<String> {
    let slug = slugify(event_name, MAX_EVENT_PART_LEN);
    let (year, month, day) = (date.year().rem_euclid(100), u8::from(date.month()), date.day());
    let channel = format!("{EVENT_CHANNEL_PREFIX}{slug}-{year:02}{month:02}{day:02}");
    (slug.len() >= 2 && is_valid_event_channel(&channel)).then_some(channel)
}

/// The channel of a group added to an event: the event's channel, then the slug of the
/// group's name cut to [`MAX_GROUP_PART_LEN`]. `None` when the name leaves nothing usable.
pub fn group_channel(event_channel: &str, group_name: &str) -> Option<String> {
    let slug = slugify(group_name, MAX_GROUP_PART_LEN);
    let channel = format!("{event_channel}-{slug}");
    (!slug.is_empty() && is_valid_event_channel(event_channel) && is_valid_event_channel(&channel)).then_some(channel)
}

/// What follows an event's channel in the channel of its observers.
pub const OBSERVER_CHANNEL_PART: &str = "observers";

/// The channel of the observers of an event: the event's channel, then `-observers`. The
/// observers hold it read-only and nobody else has it: the data packages meant for them
/// alone are stored for it. `None` for a name that is not an event's channel.
pub fn observer_channel(event_channel: &str) -> Option<String> {
    group_channel(event_channel, OBSERVER_CHANNEL_PART)
}

/// The channel of an event from the name part its organiser confirmed in the form (what stands
/// between `evt-` and the date), instead of the slug of the event's name. The part must
/// already be what [`slugify`] gives, [`MAX_EVENT_PART_LEN`] characters at most: the channel
/// is the one the organiser read, or none.
pub fn event_channel_of_part(part: &str, date: Date) -> Option<String> {
    is_channel_part(part, MAX_EVENT_PART_LEN).then(|| event_channel(part, date)).flatten()
}

/// The channel of a group added to an event from the name part its organiser confirmed (what
/// follows the event's channel). Same rule as [`event_channel_of_part`], cut to
/// [`MAX_GROUP_PART_LEN`].
pub fn group_channel_of_part(event_channel: &str, part: &str) -> Option<String> {
    is_channel_part(part, MAX_GROUP_PART_LEN).then(|| group_channel(event_channel, part)).flatten()
}

/// True for a name part that is already a slug: lowercase letters, digits and single dashes,
/// `max_len` at most. Nothing is folded or cut here: what was typed is what is kept.
fn is_channel_part(part: &str, max_len: usize) -> bool {
    !part.is_empty() && slugify(part, max_len) == part
}

/// Reads the day a browser sends for an event's channel: `YYYY-MM-DD`, its local date.
pub fn parse_channel_date(text: &str) -> Option<Date> {
    let format = time::format_description::well_known::Iso8601::DATE;
    // Ten characters exactly: the well-known format also reads week and ordinal dates.
    (text.len() == 10 && text.as_bytes()[4] == b'-' && text.as_bytes()[7] == b'-')
        .then(|| Date::parse(text, &format).ok())
        .flatten()
}

/// True for a well-formed channel of an event: the prefix, then 2 characters or more of
/// `[a-z0-9-]` without a leading, trailing or double dash, [`MAX_CHANNEL_LEN`] at most in all.
/// The channels of the events created before channels carried a date are valid too.
pub fn is_valid_event_channel(channel: &str) -> bool {
    let Some(slug) = channel.strip_prefix(EVENT_CHANNEL_PREFIX) else { return false };
    channel.len() <= MAX_CHANNEL_LEN
        && slug.len() >= 2
        && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--")
}

/// True when `date` can be the day an event starting at `starts_at` begins somewhere on
/// Earth: the organiser's browser sends its local date for the channel, and a local date is
/// never more than a day away from the UTC one.
pub fn channel_date_fits(date: Date, starts_at: OffsetDateTime) -> bool {
    (date - starts_at.to_offset(UtcOffset::UTC).date()).abs() <= Duration::days(1)
}

/// The three ways a team hands out TAK access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    /// One TAK account for the whole team.
    Shared,
    /// One TAK account per member of the team.
    Individual,
    /// A TAK account for a person who has no account on the platform.
    External,
}

impl AccessKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AccessKind::Shared => "shared",
            AccessKind::Individual => "individual",
            AccessKind::External => "external",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "shared" => Some(AccessKind::Shared),
            "individual" => Some(AccessKind::Individual),
            "external" => Some(AccessKind::External),
            _ => None,
        }
    }
}

/// Builds the TAK username of an access. `hint` is the member's e-mail for an individual
/// access and the label typed by the team leader for an external one. `attempt` starts at 0
/// and is raised by the caller while the result is already taken.
pub fn access_username(team_slug: &str, kind: AccessKind, hint: &str, attempt: u32) -> String {
    let suffix = match kind {
        AccessKind::Shared => "shared".to_string(),
        AccessKind::Individual => {
            let local = hint.split('@').next().unwrap_or(hint);
            let s = slugify(local, 20);
            if s.is_empty() {
                "member".into()
            } else {
                s
            }
        }
        AccessKind::External => {
            let s = slugify(hint, 18);
            format!("x-{}", if s.is_empty() { "guest" } else { &s })
        }
    };
    let mut name = format!("{team_slug}-{suffix}");
    name.truncate(MAX_USERNAME_LEN - 4);
    while name.ends_with('-') {
        name.pop();
    }
    if attempt > 0 {
        name.push_str(&format!("-{}", attempt + 1));
    }
    name
}

/// Trims and lowercases an e-mail address and checks its general shape. Deliverability is
/// proven by the login code itself, so the check stays simple.
pub fn normalize_email(input: &str) -> Option<String> {
    let email = input.trim().to_lowercase();
    if email.len() > 254 || email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (local, domain) = email.split_once('@')?;
    if local.is_empty() || local.len() > 64 || domain.contains('@') {
        return None;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    let domain_ok = labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    let local_ok = local.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~.-".contains(c));
    (domain_ok && local_ok).then_some(email)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, datetime};

    #[test]
    fn slug_folds_accents_and_collapses_separators() {
        assert_eq!(slugify("  Équipe  Montagne n°2 ", 32), "equipe-montagne-n-2");
        assert_eq!(slugify("Sauveteurs_de l'Œil", 32), "sauveteurs-de-l-oeil");
        assert_eq!(slugify("---", 32), "");
        assert_eq!(slugify("日本", 32), "");
    }

    #[test]
    fn slug_is_truncated_without_trailing_dash() {
        let s = slugify("abcdefghij klmnopqrst uvwxyzabcd efgh", 21);
        assert_eq!(s, "abcdefghij-klmnopqrst");
        assert!(is_valid_slug(&s));
    }

    #[test]
    fn slug_validation() {
        assert!(is_valid_slug("alpha"));
        assert!(is_valid_slug("team-42"));
        assert!(!is_valid_slug("a"));
        assert!(!is_valid_slug("Alpha"));
        assert!(!is_valid_slug("-alpha"));
        assert!(!is_valid_slug("al--pha"));
        assert!(!is_valid_slug("evt-exercise"), "prefix kept for events");
        assert!(!is_valid_slug("tak-admins"));
        assert!(!is_valid_slug(&"a".repeat(33)));
    }

    #[test]
    fn event_channels_carry_the_event_and_its_date() {
        let day = date!(2026 - 12 - 05);
        assert_eq!(event_channel("Exercice Mont-Blanc", day).as_deref(), Some("evt-exercice-mont-blanc-261205"));
        assert_eq!(event_channel("  Fête de l'Été  ", date!(2027 - 01 - 09)).as_deref(), Some("evt-fete-de-l-ete-270109"));
        assert_eq!(event_channel("A", day), None, "one character is not a name");
        assert_eq!(event_channel("日本", day), None);
        assert_eq!(event_channel("!!!", day), None);
        // The event's part is cut to 24 characters, without a trailing dash.
        let long = event_channel("abcdefghij klmnopqrst uvwxyz-abcdef ghij", day).unwrap();
        assert_eq!(long, "evt-abcdefghij-klmnopqrst-uv-261205");
        let cut_on_a_dash = event_channel("abcdefghij klmnopqrst u wxyz", day).unwrap();
        assert_eq!(cut_on_a_dash, "evt-abcdefghij-klmnopqrst-u-261205");
        assert_eq!(event_channel(&"x".repeat(60), day).unwrap().len(), 4 + MAX_EVENT_PART_LEN + 7);
        // The same name another day is another channel.
        assert_ne!(event_channel("Drill", day), event_channel("Drill", day.next_day().unwrap()));
    }

    #[test]
    fn the_observers_of_an_event_have_a_channel_named_after_it() {
        let event = event_channel("Exercice Mont-Blanc", date!(2026 - 12 - 05)).unwrap();
        assert_eq!(observer_channel(&event).as_deref(), Some("evt-exercice-mont-blanc-261205-observers"));
        // The longest channel an event can have leaves room for it, an old one without a date too.
        let longest = event_channel(&"x".repeat(60), date!(2026 - 12 - 05)).unwrap();
        assert!(observer_channel(&longest).is_some_and(|c| is_valid_event_channel(&c)));
        assert_eq!(observer_channel(&format!("evt-{}", "x".repeat(28))).map(|c| c.len()), Some(42));
        assert_eq!(observer_channel("alpha"), None, "only an event has observers");
        // A group an organiser names "Observers" asks for the same channel: the registry of
        // channel names refuses it, as any name given before.
        assert_eq!(group_channel(&event, "Observers"), observer_channel(&event));
        assert!(OBSERVER_CHANNEL_PART.len() <= MAX_GROUP_PART_LEN);
    }

    #[test]
    fn group_channels_extend_the_channel_of_their_event() {
        let event = event_channel("Exercice Mont-Blanc", date!(2026 - 12 - 05)).unwrap();
        assert_eq!(group_channel(&event, "Red force").as_deref(), Some("evt-exercice-mont-blanc-261205-red-force"));
        assert_eq!(group_channel(&event, "Équipe B").as_deref(), Some("evt-exercice-mont-blanc-261205-equipe-b"));
        assert_eq!(
            group_channel(&event, "B").as_deref(),
            Some("evt-exercice-mont-blanc-261205-b"),
            "one character names a group"
        );
        assert_eq!(group_channel(&event, "Opposing forces").as_deref(), Some("evt-exercice-mont-blanc-261205-opposing-for"));
        assert_eq!(group_channel(&event, "!!!"), None);
        assert_eq!(group_channel("alpha", "Red"), None, "only an event has groups");
        // The longest of each part fits exactly, and so does a group of an event created
        // before channels carried a date (32 characters at most).
        let longest = group_channel(&event_channel(&"x".repeat(60), date!(2026 - 12 - 05)).unwrap(), &"y".repeat(60)).unwrap();
        assert_eq!(longest.len(), MAX_CHANNEL_LEN);
        assert!(is_valid_event_channel(&longest));
        let old = format!("evt-{}", "a".repeat(28));
        assert_eq!(group_channel(&old, &"y".repeat(60)).unwrap().len(), 45);
    }

    #[test]
    fn a_channel_takes_the_name_part_its_organiser_confirmed() {
        let day = date!(2026 - 12 - 05);
        assert_eq!(event_channel_of_part("mont-blanc", day).as_deref(), Some("evt-mont-blanc-261205"));
        assert_eq!(event_channel_of_part("mb", day).as_deref(), Some("evt-mb-261205"));
        assert_eq!(event_channel_of_part(&"x".repeat(MAX_EVENT_PART_LEN), day).unwrap().len(), 4 + MAX_EVENT_PART_LEN + 7);
        // Nothing is folded or cut: a part that is not a slug already is refused.
        for bad in ["", "m", "Mont-Blanc", "mont blanc", "mont--blanc", "-mont", "mont-", "été", "a_b", &"x".repeat(25)] {
            assert_eq!(event_channel_of_part(bad, day), None, "{bad:?}");
        }
        let event = event_channel("Exercice Mont-Blanc", day).unwrap();
        assert_eq!(group_channel_of_part(&event, "red").as_deref(), Some("evt-exercice-mont-blanc-261205-red"));
        assert_eq!(group_channel_of_part(&event, "b").as_deref(), Some("evt-exercice-mont-blanc-261205-b"));
        assert_eq!(group_channel_of_part(&event, &"y".repeat(MAX_GROUP_PART_LEN)).unwrap().len(), 31 + MAX_GROUP_PART_LEN);
        for bad in ["", "Red", "red force", "red-", "-red", "r--d", "a_READ", &"y".repeat(13)] {
            assert_eq!(group_channel_of_part(&event, bad), None, "{bad:?}");
        }
        assert_eq!(group_channel_of_part("alpha", "red"), None, "only an event has groups");
        // The longest parts still fit.
        let longest = group_channel_of_part(&event_channel_of_part(&"x".repeat(24), day).unwrap(), &"y".repeat(12)).unwrap();
        assert_eq!(longest.len(), MAX_CHANNEL_LEN);
    }

    #[test]
    fn the_day_of_a_channel_is_read_as_the_browser_sends_it() {
        assert_eq!(parse_channel_date("2026-12-05"), Some(date!(2026 - 12 - 05)));
        assert_eq!(parse_channel_date("2028-02-29"), Some(date!(2028 - 02 - 29)));
        for bad in [
            "",
            "2026-13-01",
            "2026-02-30",
            "05/12/2026",
            "2026-12-5",
            "2026-W49-6",
            "2026-339",
            "20261205",
            "2026-12-05T10:00:00Z",
        ] {
            assert_eq!(parse_channel_date(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn event_channels_and_team_groups_never_collide() {
        let day = date!(2026 - 12 - 05);
        // A team cannot take an event's name...
        for name in ["Exercise", "evt", "Evt Exercise", "EVT-exercise"] {
            let channel = event_channel(name, day).unwrap();
            assert!(is_valid_event_channel(&channel), "{channel}");
            assert!(!is_valid_slug(&channel), "{channel} must not be a valid team slug");
        }
        assert!(!is_valid_slug(&slugify("Evt Exercise", MAX_SLUG_LEN)), "a team named like an event's channel is refused");
        // ...and an event's channel is never a team's slug.
        for slug in ["alpha", "team-42", "event", "evtx"] {
            assert!(is_valid_slug(slug));
            assert!(!is_valid_event_channel(slug), "{slug}");
        }
        assert!(is_valid_event_channel("evt-exercise"), "a channel given before channels carried a date");
        assert!(is_valid_event_channel(&format!("evt-{}", "a".repeat(44))));
        for bad in
            ["evt-", "evt-a", "evt--ab", "evt-ab-", "evt-Ab", "evt-ab cd", "evt-ab_READ", &format!("evt-{}", "a".repeat(45))]
        {
            assert!(!is_valid_event_channel(bad), "{bad}");
        }
    }

    #[test]
    fn no_name_ends_in_a_direction_suffix_by_accident() {
        assert_eq!(read_only_group("evt-drill-261205"), "evt-drill-261205_READ");
        // TAK Server compares the suffixes without regard to case; neither a slug nor a
        // channel can hold the underscore they start with.
        for name in ["alpha_read", "alpha_READ", "alpha_write", "a_b"] {
            assert!(!is_valid_slug(name), "{name}");
            assert!(!is_valid_event_channel(&format!("evt-{name}")), "{name}");
            assert!(!slugify(name, MAX_SLUG_LEN).contains('_'));
        }
    }

    #[test]
    fn the_date_of_a_channel_is_the_local_day_of_the_start() {
        let starts_at = datetime!(2026-12-05 23:30 UTC);
        assert!(channel_date_fits(date!(2026 - 12 - 05), starts_at));
        assert!(channel_date_fits(date!(2026 - 12 - 06), starts_at), "already the 6th east of Greenwich");
        assert!(channel_date_fits(date!(2026 - 12 - 04), datetime!(2026-12-05 03:00 UTC)), "still the 4th in America");
        assert!(channel_date_fits(date!(2026 - 12 - 05), datetime!(2026-12-06 00:30 +02:00)), "compared in UTC");
        assert!(!channel_date_fits(date!(2026 - 12 - 07), starts_at));
        assert!(!channel_date_fits(date!(2026 - 12 - 03), starts_at));
    }

    #[test]
    fn usernames_by_kind() {
        assert_eq!(access_username("alpha", AccessKind::Shared, "", 0), "alpha-shared");
        assert_eq!(access_username("alpha", AccessKind::Individual, "Jean.Dupont@example.org", 0), "alpha-jean-dupont");
        assert_eq!(access_username("alpha", AccessKind::External, "Pilote Hélico", 0), "alpha-x-pilote-helico");
        assert_eq!(access_username("alpha", AccessKind::External, "Pilote Hélico", 1), "alpha-x-pilote-helico-2");
        assert_eq!(access_username("alpha", AccessKind::Individual, "@", 0), "alpha-member");
    }

    #[test]
    fn usernames_fit_a_certificate_cn() {
        let slug = "a".repeat(MAX_SLUG_LEN);
        for kind in [AccessKind::Shared, AccessKind::Individual, AccessKind::External] {
            let u = access_username(&slug, kind, &"x".repeat(80), 12);
            assert!(u.len() <= MAX_USERNAME_LEN, "{u}");
            assert!(u.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
        }
    }

    #[test]
    fn emails() {
        assert_eq!(normalize_email("  Jean.Dupont@Example.ORG "), Some("jean.dupont@example.org".into()));
        assert_eq!(normalize_email("a+tag@sub.example.fr"), Some("a+tag@sub.example.fr".into()));
        for bad in ["", "a", "a@", "@b.fr", "a@b", "a b@c.fr", "a@b..fr", "a@-b.fr", "a@b@c.fr", "é@b.fr"] {
            assert_eq!(normalize_email(bad), None, "{bad}");
        }
    }
}
