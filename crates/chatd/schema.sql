-- PostgreSQL 18+. Apply to a dedicated database in a single transaction.
SELECT pg_advisory_xact_lock(64473910);

CREATE TABLE IF NOT EXISTS accounts (
    id uuid PRIMARY KEY DEFAULT uuidv7() CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    username text COLLATE "C" NOT NULL CHECK (username ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$'),
    email text,
    vault bytea NOT NULL,
    identity bytea,
    profile bytea,
    profile_serial bigint NOT NULL DEFAULT 1 CHECK (profile_serial > 0),
    head bytea,
    revision bigint NOT NULL DEFAULT 0,
    delivered bigint NOT NULL DEFAULT 0
);

-- Preserve v0.1.0 accounts and leave retired reservations inert. A new
-- registration can reuse an unclaimed name without taking its old ID.
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS email text;
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS auth_epoch uuid NOT NULL DEFAULT uuidv7();
CREATE UNIQUE INDEX IF NOT EXISTS active_usernames ON accounts(username) WHERE vault IS NOT NULL;
ALTER TABLE accounts DROP CONSTRAINT IF EXISTS accounts_username_key;
CREATE UNIQUE INDEX IF NOT EXISTS account_emails ON accounts(lower(email)) WHERE email IS NOT NULL;

CREATE TABLE IF NOT EXISTS registration_invites (
    id uuid PRIMARY KEY DEFAULT uuidv7() CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    digest bytea NOT NULL UNIQUE,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '24 hours',
    used_by uuid REFERENCES accounts(id)
);

CREATE TABLE IF NOT EXISTS devices (
    id uuid PRIMARY KEY CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    account uuid NOT NULL REFERENCES accounts(id),
    public bytea NOT NULL,
    active boolean NOT NULL DEFAULT true,
    fallback bytea NOT NULL,
    fallback_used boolean NOT NULL DEFAULT false,
    fallback_updated timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS devices_active ON devices(account) WHERE active;

-- At most one independent online unlock per device. A replacement always
-- gets a fresh ID so even previously issued HTTP tokens stop working.
CREATE TABLE IF NOT EXISTS device_sessions (
    id uuid PRIMARY KEY DEFAULT uuidv7() CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    device uuid NOT NULL UNIQUE REFERENCES devices(id) ON DELETE CASCADE,
    selector_hash bytea NOT NULL CHECK (octet_length(selector_hash) = 64),
    wrapped bytea NOT NULL,
    signed_in_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz
);

CREATE TABLE IF NOT EXISTS prekeys (
    id uuid PRIMARY KEY CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    device uuid NOT NULL REFERENCES devices(id),
    signed_key bytea NOT NULL
);
CREATE INDEX IF NOT EXISTS prekeys_device ON prekeys(device, id);

-- Private account grants and room distribution parcels use the same upload path.
CREATE TABLE IF NOT EXISTS batches (
    id uuid PRIMARY KEY CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    owner_device uuid NOT NULL,
    purpose smallint NOT NULL,
    committed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS parts (
    id uuid PRIMARY KEY DEFAULT uuidv7() CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    batch uuid NOT NULL REFERENCES batches(id) ON DELETE CASCADE,
    ordinal bigint NOT NULL,
    target uuid NOT NULL,
    per_device boolean NOT NULL,
    part bytea NOT NULL,
    UNIQUE (batch, ordinal),
    UNIQUE (batch, target, per_device)
);
CREATE TABLE IF NOT EXISTS device_events (
    id uuid PRIMARY KEY REFERENCES batches(id) CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    account uuid NOT NULL REFERENCES accounts(id),
    revision bigint NOT NULL,
    head bytea NOT NULL,
    event bytea NOT NULL,
    UNIQUE (account, revision),
    UNIQUE (account, head)
);
CREATE TABLE IF NOT EXISTS rooms (
    id uuid PRIMARY KEY CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    state bytea NOT NULL,
    direct_low uuid REFERENCES accounts(id),
    direct_high uuid REFERENCES accounts(id),
    sent bigint NOT NULL DEFAULT 0,
    CHECK (direct_low IS NULL AND direct_high IS NULL OR direct_low < direct_high),
    UNIQUE (direct_low, direct_high)
);
CREATE INDEX IF NOT EXISTS rooms_direct_high ON rooms(direct_high) WHERE direct_high IS NOT NULL;
CREATE TABLE IF NOT EXISTS room_events (
    id uuid PRIMARY KEY DEFAULT uuidv7() CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    room uuid NOT NULL REFERENCES rooms(id),
    revision bigint NOT NULL,
    head bytea NOT NULL,
    event bytea NOT NULL,
    UNIQUE (room, revision)
);
CREATE TABLE IF NOT EXISTS room_access (
    id uuid PRIMARY KEY DEFAULT uuidv7() CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    account uuid NOT NULL REFERENCES accounts(id),
    room uuid NOT NULL REFERENCES rooms(id),
    through_revision bigint NOT NULL,
    head bytea NOT NULL,
    UNIQUE (account, room)
);
CREATE TABLE IF NOT EXISTS periods (
    id uuid PRIMARY KEY REFERENCES batches(id) CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    room uuid NOT NULL REFERENCES rooms(id),
    device uuid NOT NULL REFERENCES devices(id),
    certificate bytea NOT NULL,
    next_index integer NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS messages (
    id uuid PRIMARY KEY CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    room uuid NOT NULL REFERENCES rooms(id),
    room_position bigint NOT NULL,
    period uuid NOT NULL REFERENCES periods(id),
    packet bytea NOT NULL,
    UNIQUE (room, room_position)
);
CREATE INDEX IF NOT EXISTS messages_period ON messages(period);
CREATE TABLE IF NOT EXISTS deliveries (
    id uuid PRIMARY KEY DEFAULT uuidv7() CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    account uuid NOT NULL REFERENCES accounts(id),
    position bigint NOT NULL,
    message uuid NOT NULL REFERENCES messages(id),
    UNIQUE (account, position),
    UNIQUE (account, message)
);

-- The upload ID is the eventual message ID. An unfinished upload has no
-- delivery, expires after a day of inactivity and is never downloadable.
CREATE TABLE IF NOT EXISTS uploads (
    id uuid PRIMARY KEY CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    room uuid NOT NULL REFERENCES rooms(id),
    device uuid NOT NULL REFERENCES devices(id),
    size_bytes bigint NOT NULL CHECK (size_bytes BETWEEN 0 AND 68719476736),
    next_index integer NOT NULL DEFAULT 0 CHECK (next_index >= 0),
    committed boolean NOT NULL DEFAULT false,
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS unfinished_uploads ON uploads(updated_at) WHERE NOT committed;
CREATE TABLE IF NOT EXISTS attachment_chunks (
    id uuid PRIMARY KEY DEFAULT uuidv7() CHECK (uuid_extract_version(id) IS NOT DISTINCT FROM 7),
    upload uuid NOT NULL REFERENCES uploads(id) ON DELETE CASCADE,
    ordinal integer NOT NULL CHECK (ordinal >= 0),
    digest bytea NOT NULL CHECK (octet_length(digest) = 64),
    ciphertext bytea NOT NULL CHECK (octet_length(ciphertext) <= 2097216),
    UNIQUE (upload, ordinal)
);
