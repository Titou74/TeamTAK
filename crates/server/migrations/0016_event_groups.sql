-- TeamTAK: several groups per event, observers, and channel names that are never given twice.
--
-- An event has one or more groups (factions). Each group has a channel, its TAK group name,
-- set for good when the group is created: Data Sync missions, points and files hang on it.
-- The organisers place each participating team, or a single access, in a group or among the
-- observers; the reconciliation turns that into LDAP groups (teamtak_core::events).

-- Every TAK group name ever given: the channels of the events and the slugs of the teams
-- that are or were active. A name in it is never given again, even once its event is over
-- or its team deleted: whoever got it would get the missions and files left on it.
CREATE TABLE channel_names (
    name          text PRIMARY KEY,
    registered_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE event_groups (
    id         uuid PRIMARY KEY,
    event_id   uuid NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    -- Shown on the platform; can change.
    name       text NOT NULL,
    -- The TAK group: cn of the LDAP group, channel name in ATAK. Never changes. Not unique
    -- here: events that ended before this table existed may share one. New ones are unique
    -- because the name is written to channel_names first.
    channel    text NOT NULL REFERENCES channel_names (name),
    -- The group with the lowest position is the first one: its channel is the event's, and
    -- a team nobody placed is in it.
    position   integer NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (event_id, position) DEFERRABLE INITIALLY IMMEDIATE,
    -- For the placements, which name a group of their own event.
    UNIQUE (event_id, id)
);
CREATE INDEX event_groups_channel_idx ON event_groups (channel);

-- Where a team, or a single access apart from its team, stands in an event: a player of one
-- group, or an observer of all of them. A team without a row is a player of the first
-- group; an access without a row follows its team. A shared access is never placed apart:
-- it is its team. Deleting a group (only possible before the event starts) removes the
-- placements in it, which puts those teams back in the first group.
CREATE TABLE event_placements (
    id        uuid PRIMARY KEY,
    event_id  uuid NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    team_id   uuid REFERENCES teams (id) ON DELETE CASCADE,
    access_id uuid REFERENCES tak_accesses (id) ON DELETE CASCADE,
    role      text NOT NULL CHECK (role IN ('player', 'observer')),
    group_id  uuid,
    placed_by uuid REFERENCES accounts (id) ON DELETE SET NULL,
    placed_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (event_id, group_id) REFERENCES event_groups (event_id, id) ON DELETE CASCADE,
    CHECK ((team_id IS NULL) <> (access_id IS NULL)),
    CHECK ((role = 'player') = (group_id IS NOT NULL))
);
CREATE UNIQUE INDEX event_placements_team_idx ON event_placements (event_id, team_id) WHERE team_id IS NOT NULL;
CREATE UNIQUE INDEX event_placements_access_idx ON event_placements (event_id, access_id) WHERE access_id IS NOT NULL;
CREATE INDEX event_placements_group_idx ON event_placements (group_id);

-- Existing events keep their channel as it is, without a date. Distinct names: events that
-- are over may share one. Teams that are or were in TAK Server keep their slug for good;
-- those deleted before this migration are unknown and are not covered.
INSERT INTO channel_names (name)
SELECT DISTINCT group_name FROM events
UNION
SELECT slug FROM teams WHERE status IN ('active', 'suspended');

-- The first group of each existing event: the event's own channel, under the event's name.
INSERT INTO event_groups (id, event_id, name, channel, position, created_at)
SELECT gen_random_uuid(), id, name, group_name, 0, created_at FROM events;

-- events.group_name stays the channel of the event's first group (what video, maps and
-- files read); it is no longer what makes a name unique.
