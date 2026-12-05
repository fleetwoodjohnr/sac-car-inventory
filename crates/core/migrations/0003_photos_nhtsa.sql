-- 0.3.1: NHTSA recalls and safety ratings per vehicle (NHTSA's answers, kept whole).
CREATE TABLE vehicle_nhtsa (
    vehicle_id TEXT PRIMARY KEY REFERENCES vehicles(id) ON DELETE CASCADE,
    recalls TEXT NOT NULL,
    ratings TEXT NOT NULL,
    fetched_at TEXT NOT NULL
) STRICT;

-- 0.3.1: the website sheet carries 20 photos. A saved column mapping that has the 6 photo
-- columns gains Photo7…Photo20 (unless those fields or column names are already used); an
-- unsaved mapping uses the new defaults by itself.
WITH RECURSIVE n(i) AS (SELECT 7 UNION ALL SELECT i + 1 FROM n WHERE i < 20)
INSERT INTO spreadsheet_mappings (field, column_name)
SELECT 'photo_' || i, 'Photo' || i FROM n
WHERE EXISTS (SELECT 1 FROM spreadsheet_mappings WHERE field = 'photo_6')
  AND NOT EXISTS (
      SELECT 1 FROM spreadsheet_mappings m
      WHERE m.field = 'photo_' || n.i OR lower(replace(m.column_name, ' ', '')) = 'photo' || n.i
  );
