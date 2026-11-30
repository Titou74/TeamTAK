-- TeamTAK: the video streams of an event that has several groups.
--
-- TAK Server lists a stream to the channel of the group its team plays in (every channel of
-- the event for a team that observes), and to every group when the organisers of the event
-- say so. The path of a stream does not move for that: only the groups its feed is
-- registered for do.

ALTER TABLE video_streams
    -- The organisers of the event show the stream to every group, not only to its team's.
    ADD COLUMN every_group boolean NOT NULL DEFAULT false,
    -- The TAK groups the feed was last registered for in TAK Server, which does not give the
    -- groups of a feed back and never changes them: a feed registered for other groups than
    -- it must have is removed and registered again. NULL: nothing is remembered.
    ADD COLUMN listed_groups text[];

-- Until now a feed was registered for the one group of its stream's path.
UPDATE video_streams SET listed_groups = ARRAY[group_name];
