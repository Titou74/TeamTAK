-- TeamTAK: the observers' channel of an event is removed (the user's decision of 2026-12-05,
-- the day it was introduced by 0018_event_observer_channel.sql and released in 1.7.0).
--
-- An observer holds again the channels of the event's groups read-only, the group of its own
-- team, and nothing else: its position reaches its own team only, and nobody once the person
-- has switched the team's channel off on the device. The observers leave the TAK groups of
-- the observers' channels at the first pass after this migration, and those groups go with
-- their last member.

ALTER TABLE events DROP CONSTRAINT events_observer_channel_fkey;

-- The name of an observers' channel that never existed in TAK Server is given back: its event
-- has not started, or was cancelled before it did. The others stay taken for good, like any
-- channel that was live (an observer may have left files under it).
DELETE FROM channel_names c
USING events e
WHERE c.name = e.observer_channel
  AND (e.starts_at > now() OR (e.cancelled_at IS NOT NULL AND e.cancelled_at <= e.starts_at))
  AND NOT EXISTS (SELECT 1 FROM event_groups g WHERE g.channel = c.name);

ALTER TABLE events DROP COLUMN observer_channel;
