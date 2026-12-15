-- CloudTAK (optional service, CLOUDTAK=on): a TAK client in the browser, which the platform
-- opens with one of its accesses.

-- One row once the platform has configured CloudTAK on this installation. It stays when
-- CloudTAK is turned off: its data does too, and what it must forget is still noted below.
CREATE TABLE cloudtak_status (
    id smallint PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    configured_at timestamptz NOT NULL DEFAULT now()
);

-- What CloudTAK must still forget of an access. It keeps its own sessions and data for each
-- TAK username, which outlive the access's password and certificates: without this, a session
-- opened before an access was regenerated would work again as soon as somebody opens CloudTAK
-- with the new password. A row goes once CloudTAK has done it.
CREATE TABLE cloudtak_cleanups (
    username text PRIMARY KEY,
    -- true: the access is gone, CloudTAK deletes the user and everything it keeps of them.
    -- false: the access was regenerated, CloudTAK closes its sessions.
    erase boolean NOT NULL,
    requested_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

-- The account and the certificate the platform gives CloudTAK: no access may take that name.
INSERT INTO retired_usernames (username) VALUES ('teamtak-cloudtak') ON CONFLICT DO NOTHING;
