-- TeamTAK: the observers of an event get a channel of their own.
--
-- Until now an observer had the channels of the event's groups read-only and nothing else
-- from the event: two observers did not see each other, and an observer that switched its
-- team's channel off on the device to hide from its team was left with no channel to be in.
-- Each event now has one more TAK group, the observers' channel. The observers are in it in
-- both directions (they see each other and work there), and nobody else is: the groups of
-- the event do not see it. Like every channel, its name is set for good and never given
-- again (channel_names).

ALTER TABLE events
    -- NULL for the events that were over before this column existed: nobody observes them
    -- any more.
    ADD COLUMN observer_channel text REFERENCES channel_names (name);

-- Every event that is not over gets its observers' channel: `<channel>-observers`, with a
-- number after it in the unlikely case where that name was given before (a group that an
-- organiser named "Observers", or an old event without a date in its channel).
DO $$
DECLARE
    event     record;
    candidate text;
    attempt   integer;
BEGIN
    FOR event IN
        SELECT id, group_name FROM events WHERE cancelled_at IS NULL AND ends_at > now() ORDER BY created_at, id
    LOOP
        candidate := event.group_name || '-observers';
        attempt := 1;
        WHILE EXISTS (SELECT 1 FROM channel_names WHERE name = candidate) LOOP
            attempt := attempt + 1;
            candidate := event.group_name || '-observers-' || attempt;
        END LOOP;
        INSERT INTO channel_names (name) VALUES (candidate);
        UPDATE events SET observer_channel = candidate WHERE id = event.id;
    END LOOP;
END $$;
