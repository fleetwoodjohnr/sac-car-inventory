# The website (PitStop / BOLT ON)

The dealership website's inventory page reads a Google Sheet through a PitStop/Duda dynamic
collection (`sac-car-inventory`) and draws it with the inventory widget. The app writes that
sheet.

## The inventory widget

[website/pitstop-inventory-widget.html](../website/pitstop-inventory-widget.html) is the widget
(v4.3): paste the whole file into **one** PitStop HTML widget on the inventory page, replacing
any older copy. It reads the collection, shows only rows whose `Status` is "Available", and shows
up to 20 photos per car (MainPhoto, Photo2…Photo20, or a `Gallery` column). Settings are in its
`CONFIG` line (collection name, phone number, finance link). Add `?sacdebug=1` to the page address
to see a diagnostics box listing the fields PitStop passes in.

PitStop (Duda) Google Sheets collections read **only the first tab**, at most **100 columns**,
and skip a column that's empty in the first 10 rows. After the app adds columns, refresh the
collection in PitStop → CMS → Collections so it picks them up.

## Switching the website to the app's sheet

1. Let the app create its sheet (Settings → Google → Website inventory sheet).
2. Import the current inventory (Inventory → Import; a CSV download of today's sheet works) and
   publish the vehicles that should be listed. Wait for Synchronization to show nothing waiting.
3. Compare the app's sheet with the old one.
4. In PitStop, point the `sac-car-inventory` collection at the new sheet (same tab name and
   columns), then refresh the collection.
5. Keep the old sheet untouched for a while in case you need to point back.

The app never edits a sheet it didn't create (it can't even see one).

## The column contract

Fixed by the production widget. The app writes these, in this order
([templates/inventory-template.csv](../templates/inventory-template.csv)):

`PageSlug, VIN, Year, Make, Model, Trim, Title, Price, Mileage, StockNumber, BodyStyle, Engine,
Transmission, Drivetrain, FuelType, ExteriorColor, InteriorColor, Description, MainPhoto, Photo2,
Photo3, Photo4, Photo5, Photo6, Status, ImagePreview`, then (since 0.3.1)
`Photo7, Photo8, … Photo20`, then (since 0.3.3) the rest of each car's details:
`Doors, Condition, VehicleType, Features, ShortDescription, PromoText, PhotoCount, DateAdded,
PageLink`. 49 columns, one tab ("Inventory"), well under PitStop's 100.

The first 26 columns are the production widget's and never move. Photo7…Photo20 come after
them; a sheet made by an earlier version gets them added at the end on its first sync. **The
website only shows them once the PitStop collection and the inventory widget are set up to use
Photo7…Photo20**: that's a change on the website, not in the app.

What the widget does with them, and what the app does about it:

| Widget rule | App |
| --- | --- |
| Shows a row only when `Status` is "available" (any case) | Writes `Available` for published, available vehicles. Reserved, sold, unpublished, archived and deleted vehicles have their row **removed**. |
| Drops rows without `VIN` or `Title`; removes duplicate VINs | Requires a VIN to publish; `Title` = Year Make Model Trim (or the listing title). Rows are matched by VIN, and a corrected VIN updates the right row. |
| Accepts only https photo links (not `drive.google.com/file/d/…`) | Writes Drive image links that serve the picture directly, checked without signing in before publishing. |
| `ImagePreview` is another main-photo column | Writes `=IMAGE("…")` so staff see a thumbnail in the sheet. |
| No per-vehicle page | "Verified live" is confirmed by staff ("I see it on the site"), unless a vehicle-page pattern is set in Settings → Website. |

- `PageSlug` is `year-make-model-stock`, set when first published and then never changed.
- The first 20 photos (in the app's order) are written to MainPhoto and Photo2…Photo20. If the
  widget's optional `Gallery` column is added to the sheet and mapped, all photos are.
- Private fields (costs, profit, notes, customer details) can't be mapped to any column; the
  sync code refuses them.
- Each sync is one sheet update: changed rows are rewritten in place, new rows appended, removed
  rows deleted. Other columns, formatting and rows the app didn't write are left alone.
- People can still edit the sheet, but the app overwrites its own columns on the next sync of
  that vehicle. Make changes in the app.
- The website spreadsheet has one tab. NHTSA's data (recalls, safety ratings and every VIN decode
  value, for every vehicle) is in a separate, private spreadsheet, "Surratt Auto Inventory
  (NHTSA)", in the same Drive folder; the website doesn't read it. Updating to 0.3.3 removes the
  old "All inventory" tab from the website spreadsheet.

## How quickly the website changes

The website reads the sheet on its own schedule, not when the app writes. Until a vehicle is seen
on the site it shows **Awaiting website refresh**. The refresh interval of the PitStop
collection hasn't been measured yet (it needs the live site pointed at the app's sheet); record it
here when it is.
