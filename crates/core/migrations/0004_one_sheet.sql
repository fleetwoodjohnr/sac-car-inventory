-- 0.3.3: the website spreadsheet keeps one tab, Inventory, holding every car detail. A saved
-- column mapping that has the 20 photo columns gains the rest of the details after them (unless
-- those fields or column names are already used); an unsaved mapping uses the new defaults by
-- itself. NHTSA's data moves to its own private spreadsheet (no schema change needed).
WITH added(field, column_name) AS (VALUES
    ('doors', 'Doors'),
    ('condition', 'Condition'),
    ('vehicle_type', 'VehicleType'),
    ('features', 'Features'),
    ('short_description', 'ShortDescription'),
    ('promo_text', 'PromoText'),
    ('photo_count', 'PhotoCount'),
    ('date_added', 'DateAdded'),
    ('page_url', 'PageLink'))
INSERT INTO spreadsheet_mappings (field, column_name)
SELECT field, column_name FROM added
WHERE EXISTS (SELECT 1 FROM spreadsheet_mappings WHERE field = 'photo_20')
  AND NOT EXISTS (
      SELECT 1 FROM spreadsheet_mappings m
      WHERE m.field = added.field OR lower(replace(m.column_name, ' ', '')) = lower(added.column_name)
  );
