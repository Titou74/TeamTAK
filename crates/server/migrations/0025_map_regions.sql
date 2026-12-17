-- TeamTAK: the zone each map of the administrators' catalogue covers.
--
-- A region code of teamtak_core::regions: 001 for the world, three digits for a continent, two
-- letters for a country. The administrators give it when they add a source; the maps are listed
-- by zone. NULL for a team's own source, which is listed with the team's, and for a source of
-- the catalogue added before this migration whose zone cannot be told from its provider.

ALTER TABLE map_sources ADD COLUMN region text CHECK (region ~ '^([0-9]{3}|[A-Z]{2})$');

UPDATE map_sources SET region = 'FR' WHERE team_id IS NULL AND url_host = 'data.geopf.fr';
UPDATE map_sources SET region = '001'
 WHERE team_id IS NULL
   AND url_host ~ '(^|\.)(opentopomap\.org|tile\.openstreetmap\.org|google\.com|googleapis\.com|virtualearth\.net)$';
