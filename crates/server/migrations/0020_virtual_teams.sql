-- TeamTAK: virtual teams.
--
-- An administrator who runs an event alone needs teams to put in it for people who have no
-- account on the platform. A virtual team is such a team: the administrators create it, it
-- has no member, and it holds one thing, a single shared TAK access whose credentials the
-- administrators hand out. It is put in the events the administrators organise like any
-- other team.
--
-- A team is virtual from its creation and for good: nothing turns it into an ordinary team,
-- nor an ordinary team into a virtual one.
ALTER TABLE teams ADD COLUMN is_virtual boolean NOT NULL DEFAULT false;

-- Created by an administrator, it never waits for a decision; its one access is a shared one.
ALTER TABLE teams ADD CONSTRAINT teams_virtual_check
    CHECK (NOT is_virtual OR (mode = 'shared' AND status IN ('active', 'suspended')));
