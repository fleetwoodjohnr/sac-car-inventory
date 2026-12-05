-- 0.2.0: phones open http://sac-car-inventory.local with no port number, so the network server
-- moves from 8080/8443 to the standard ports. Only installs still on the old defaults change.
UPDATE application_settings
SET value = json_set(value, '$.server.port', 80, '$.server.https_port', 443)
WHERE key = 'app'
  AND json_extract(value, '$.server.port') = 8080
  AND json_extract(value, '$.server.https_port') = 8443;
