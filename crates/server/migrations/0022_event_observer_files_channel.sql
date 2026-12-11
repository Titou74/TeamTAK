-- TeamTAK: the observers of an event get a channel for the files meant for them alone.
--
-- The data packages of an event belong to its groups: each group has its own, stored for
-- its channel (event_files). The observers hold the channel of every group read-only, so
-- they get every group's packages, but nothing could be sent to them alone: a file stored
-- for a group's channel reaches the teams of that group. Each event now has one more TAK
-- group, the observers' channel, that the observers hold read-only and nobody else has.
-- Nobody holds it the other way, so no position passes through it and nobody is seen there:
-- it carries files. (The observers' channel of 0018, held both ways so that the observers
-- saw each other, was removed by 0019; this one is not that.) Like every channel, its name
-- is set for good and never given again (channel_names).

ALTER TABLE events
    -- NULL for the events that were over before this column existed: nobody observes them
    -- any more.
    ADD COLUMN observer_channel text REFERENCES channel_names (name);

-- Every event that is not over gets its observers' channel: `<channel>-observers`, with a
-- number after it where that name was given before (to the observers' channel of 0018, to a
-- group an organiser named "Observers", or to an old event without a date in its channel).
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
