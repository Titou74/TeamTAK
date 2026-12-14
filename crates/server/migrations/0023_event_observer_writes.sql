-- TeamTAK: the organisers of an event say whether its observers may write to its groups.
--
-- An observer gets the channel of every group of its event read-only. From TeamTAK, a team
-- that observes sends a file to a group, or adds one to a Data Sync mission, only when this
-- is on. TAK Server has no such setting, for an event or for an account: what an observer
-- sends from its device reaches the groups either way, and the pages say so.

ALTER TABLE events
    -- Off until the organisers choose it, for the events that exist too: until now TeamTAK
    -- refused what a team that observes sent to an event.
    ADD COLUMN observers_may_write boolean NOT NULL DEFAULT false;
