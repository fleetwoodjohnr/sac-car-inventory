-- 0.3.4: phones use the app over https only. Their sign-ins so far went over the Wi-Fi as plain
-- http, where they could be read, so phones sign in again. This computer stays signed in.
UPDATE user_sessions SET revoked_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE revoked_at IS NULL AND ip NOT IN ('127.0.0.1', '::1');
