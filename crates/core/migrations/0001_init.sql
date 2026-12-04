-- Surratt Auto Inventory Manager: initial schema.
-- Conventions: STRICT tables, UUIDv7 text ids, money as TEXT decimals, times as UTC ISO-8601 text.
-- Shipped migrations are never edited; add a new file instead.

CREATE TABLE schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
) STRICT;

CREATE TABLE dealership_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE integration_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE application_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;

CREATE TABLE users (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL COLLATE NOCASE UNIQUE,
    display_name TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('admin', 'manager', 'employee', 'viewer')),
    -- JSON object of permission -> true/false, overriding the role's defaults.
    permissions TEXT NOT NULL DEFAULT '{}',
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    must_change_password INTEGER NOT NULL DEFAULT 0 CHECK (must_change_password IN (0, 1)),
    created_at TEXT NOT NULL,
    last_login_at TEXT
) STRICT;

CREATE TABLE user_sessions (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    remember INTEGER NOT NULL DEFAULT 0,
    ip TEXT NOT NULL DEFAULT '',
    user_agent TEXT NOT NULL DEFAULT '',
    revoked_at TEXT
) STRICT;
CREATE INDEX user_sessions_user ON user_sessions(user_id);

CREATE TABLE vehicles (
    id TEXT PRIMARY KEY,
    stock_number TEXT NOT NULL,
    vin TEXT NOT NULL DEFAULT '',
    year INTEGER,
    make TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    trim TEXT NOT NULL DEFAULT '',
    vehicle_type TEXT NOT NULL DEFAULT '',
    body_style TEXT NOT NULL DEFAULT '',
    mileage INTEGER CHECK (mileage IS NULL OR mileage >= 0),
    exterior_color TEXT NOT NULL DEFAULT '',
    interior_color TEXT NOT NULL DEFAULT '',
    transmission TEXT NOT NULL DEFAULT '',
    drivetrain TEXT NOT NULL DEFAULT '',
    engine TEXT NOT NULL DEFAULT '',
    fuel_type TEXT NOT NULL DEFAULT '',
    doors INTEGER,
    condition TEXT NOT NULL DEFAULT '',
    -- Public
    asking_price TEXT,
    -- Private: never published (see publish.rs allowlist)
    purchase_price TEXT,
    recon_cost TEXT,
    other_expenses TEXT,
    notes TEXT NOT NULL DEFAULT '',
    sold_price TEXT,
    -- Listing text
    listing_title TEXT NOT NULL DEFAULT '',
    short_description TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    promo_text TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'available', 'reserved', 'sold')),
    -- Wanted on the website (only while status = 'available').
    published INTEGER NOT NULL DEFAULT 0 CHECK (published IN (0, 1)),
    web_state TEXT NOT NULL DEFAULT 'saved_locally' CHECK (web_state IN
        ('saved_locally', 'pending_sync', 'uploading_photos', 'synced', 'awaiting_refresh', 'live', 'failed', 'unpublished')),
    web_error TEXT,
    page_slug TEXT,
    synced_vin TEXT,
    synced_at TEXT,
    verified_live_at TEXT,
    drive_folder_id TEXT,
    archived_at TEXT,
    deleted_at TEXT,
    sold_at TEXT,
    created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    in_stock_since TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1
) STRICT;
-- Duplicate prevention among vehicles still on the lot (a sold car can come back later).
CREATE UNIQUE INDEX vehicles_vin_active ON vehicles(vin) WHERE vin <> '' AND deleted_at IS NULL AND status <> 'sold';
CREATE UNIQUE INDEX vehicles_stock_active ON vehicles(stock_number COLLATE NOCASE) WHERE deleted_at IS NULL;
CREATE INDEX vehicles_status ON vehicles(status, archived_at, deleted_at);
CREATE INDEX vehicles_make ON vehicles(make, model);

CREATE TABLE vehicle_specifications (
    vehicle_id TEXT NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    unit TEXT,
    source TEXT NOT NULL CHECK (source IN ('nhtsa', 'manual')),
    verified INTEGER NOT NULL DEFAULT 0 CHECK (verified IN (0, 1)),
    lookup_id TEXT,
    PRIMARY KEY (vehicle_id, key)
) STRICT;

-- Fields an employee typed over a decoded value; never overwritten by a later VIN lookup.
CREATE TABLE manual_overrides (
    vehicle_id TEXT NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    field TEXT NOT NULL,
    value TEXT NOT NULL,
    user_id TEXT REFERENCES users(id) ON DELETE SET NULL,
    at TEXT NOT NULL,
    PRIMARY KEY (vehicle_id, field)
) STRICT;

CREATE TABLE vehicle_features (
    id TEXT PRIMARY KEY,
    vehicle_id TEXT NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    feature TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX vehicle_features_vehicle ON vehicle_features(vehicle_id, position);

CREATE TABLE vehicle_photos (
    id TEXT PRIMARY KEY,
    vehicle_id TEXT NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    position INTEGER NOT NULL DEFAULT 0,
    sha256 TEXT NOT NULL,
    original_name TEXT NOT NULL DEFAULT '',
    original_file TEXT NOT NULL,
    web_file TEXT NOT NULL,
    web_sha256 TEXT NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    rotation INTEGER NOT NULL DEFAULT 0 CHECK (rotation IN (0, 90, 180, 270)),
    crop TEXT,
    drive_original_id TEXT,
    drive_web_id TEXT,
    uploaded_web_sha256 TEXT,
    public_url TEXT,
    url_verified_at TEXT,
    created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL
) STRICT;
CREATE INDEX vehicle_photos_vehicle ON vehicle_photos(vehicle_id, position);
CREATE UNIQUE INDEX vehicle_photos_dedupe ON vehicle_photos(vehicle_id, sha256);

CREATE TABLE document_templates (
    id TEXT PRIMARY KEY,
    form TEXT NOT NULL,
    language TEXT NOT NULL,
    version TEXT NOT NULL,
    source_url TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    file TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('approved', 'pending', 'retired')),
    approved_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    approved_at TEXT,
    created_at TEXT NOT NULL
) STRICT;
CREATE UNIQUE INDEX document_templates_approved ON document_templates(form, language) WHERE status = 'approved';

CREATE TABLE vehicle_documents (
    id TEXT PRIMARY KEY,
    vehicle_id TEXT NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('buyers_guide', 'buyers_guide_signed', 'vin_report', 'other')),
    language TEXT NOT NULL DEFAULT 'en',
    version INTEGER NOT NULL,
    file TEXT NOT NULL,
    file_name TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    template_id TEXT REFERENCES document_templates(id) ON DELETE SET NULL,
    -- Values filled in and the confirmed warranty terms, as JSON.
    data TEXT NOT NULL DEFAULT '{}',
    drive_file_id TEXT,
    created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL
) STRICT;
CREATE INDEX vehicle_documents_vehicle ON vehicle_documents(vehicle_id, kind, version);

CREATE TABLE vehicle_price_history (
    id TEXT PRIMARY KEY,
    vehicle_id TEXT NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    old_price TEXT,
    new_price TEXT,
    changed_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    changed_at TEXT NOT NULL
) STRICT;
CREATE INDEX vehicle_price_history_vehicle ON vehicle_price_history(vehicle_id, changed_at);

CREATE TABLE vehicle_status_history (
    id TEXT PRIMARY KEY,
    vehicle_id TEXT NOT NULL REFERENCES vehicles(id) ON DELETE CASCADE,
    old_status TEXT,
    new_status TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    changed_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    changed_at TEXT NOT NULL
) STRICT;
CREATE INDEX vehicle_status_history_vehicle ON vehicle_status_history(vehicle_id, changed_at);

CREATE TABLE vin_raw_responses (
    id TEXT PRIMARY KEY,
    sha256 TEXT NOT NULL UNIQUE,
    body TEXT NOT NULL,
    received_at TEXT NOT NULL
) STRICT;

CREATE TABLE vin_lookup_history (
    id TEXT PRIMARY KEY,
    vin TEXT NOT NULL,
    vehicle_id TEXT REFERENCES vehicles(id) ON DELETE SET NULL,
    requested_at TEXT NOT NULL,
    endpoint TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('ok', 'warning', 'error', 'offline', 'cached')),
    http_status INTEGER,
    error_codes TEXT NOT NULL DEFAULT '',
    error_text TEXT NOT NULL DEFAULT '',
    normalized TEXT NOT NULL DEFAULT '[]',
    raw_response_id TEXT REFERENCES vin_raw_responses(id),
    user_id TEXT REFERENCES users(id) ON DELETE SET NULL
) STRICT;
CREATE INDEX vin_lookup_history_vin ON vin_lookup_history(vin, requested_at);

CREATE TABLE sync_jobs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'done', 'failed', 'cancelled')),
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TEXT NOT NULL,
    last_error TEXT,
    depends_on TEXT REFERENCES sync_jobs(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;
-- At most one open job per (kind, target): new requests coalesce into it.
CREATE UNIQUE INDEX sync_jobs_open ON sync_jobs(kind, target_id) WHERE status IN ('queued', 'running', 'failed');
CREATE INDEX sync_jobs_due ON sync_jobs(status, next_attempt_at);

CREATE TABLE sync_history (
    id TEXT PRIMARY KEY,
    job_id TEXT,
    kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('ok', 'retry', 'failed', 'cancelled')),
    message TEXT NOT NULL DEFAULT '',
    at TEXT NOT NULL
) STRICT;
CREATE INDEX sync_history_at ON sync_history(at);

CREATE TABLE google_drive_files (
    drive_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    parent_id TEXT,
    vehicle_id TEXT REFERENCES vehicles(id) ON DELETE SET NULL,
    local_ref TEXT,
    public INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
) STRICT;

-- Application field -> Google Sheets column header.
CREATE TABLE spreadsheet_mappings (
    field TEXT PRIMARY KEY,
    column_name TEXT NOT NULL
) STRICT;

CREATE TABLE audit_logs (
    id TEXT PRIMARY KEY,
    at TEXT NOT NULL,
    user_id TEXT,
    username TEXT NOT NULL DEFAULT '',
    action TEXT NOT NULL,
    vehicle_id TEXT,
    summary TEXT NOT NULL,
    before TEXT,
    after TEXT,
    ip TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX audit_logs_at ON audit_logs(at);
CREATE INDEX audit_logs_vehicle ON audit_logs(vehicle_id, at);

CREATE TABLE backup_history (
    id TEXT PRIMARY KEY,
    at TEXT NOT NULL,
    reason TEXT NOT NULL,
    file_name TEXT NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    sha256 TEXT NOT NULL DEFAULT '',
    destination TEXT NOT NULL CHECK (destination IN ('local', 'drive')),
    drive_file_id TEXT,
    ok INTEGER NOT NULL,
    error TEXT
) STRICT;
