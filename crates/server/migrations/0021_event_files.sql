-- TeamTAK: the data packages the organisers of an event send to its groups.
--
-- Until now a file reached an event team by team: a member sent it to the channel of the
-- group their own team plays in. The organisers (the leaders of the host team, or the
-- administrators for an event they organise) now send one package to several groups at
-- once, from the event's page: one upload in TAK Server's Enterprise Sync, stored for the
-- channel of every group picked. TAK Server records it as sent by the platform's own
-- account: this table says which event it belongs to and who sent it, so that the
-- organisers find it again and remove it, and so that a team is told who it comes from.

CREATE TABLE event_files (
    id          uuid PRIMARY KEY,
    event_id    uuid NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    account_id  uuid REFERENCES accounts (id) ON DELETE SET NULL,
    hash        text NOT NULL,
    -- The upload in Enterprise Sync; NULL when TAK Server's listing did not show it at once.
    primary_key bigint,
    name        text NOT NULL,
    size        bigint NOT NULL,
    -- The TAK groups it was stored for: channels of the event's groups, as they were then.
    -- A package can be sent before the event starts, so a channel named here has something
    -- in TAK Server: it is not given back when its group is deleted (see channel_names).
    channels    text[] NOT NULL,
    uploaded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX event_files_event_idx ON event_files (event_id);
CREATE INDEX event_files_key_idx ON event_files (primary_key);
CREATE INDEX event_files_channels_idx ON event_files USING gin (channels);
