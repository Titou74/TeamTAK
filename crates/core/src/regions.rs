//! The zones a map covers: the world, a continent or a country.
//!
//! A zone is a region code of Unicode's CLDR: `001` is the world, three digits a continent (UN
//! M49), two letters a country or territory (ISO 3166-1, and `XK` for Kosovo). The browser names
//! the countries in the reader's language (`Intl.DisplayNames`); the world and the continents,
//! which Chrome does not name, are in the translations (`maps.region.names.<code>`).
//!
//! Each has one point that its maps cover, its capital for a country: a national map has no
//! tile elsewhere, so that is where a map source is checked
//! ([`crate::maps::sample_tiles`]).

/// A zone, and a point on its ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub code: &'static str,
    pub lat: f64,
    pub lon: f64,
}

const fn at(code: &'static str, lat: f64, lon: f64) -> Region {
    Region { code, lat, lon }
}

/// The whole world.
pub const WORLD: &str = "001";
pub const EUROPE: &str = "150";

/// The zone with this code.
pub fn region(code: &str) -> Option<&'static Region> {
    REGIONS.iter().find(|r| r.code == code)
}

/// Every zone a map can be given.
#[rustfmt::skip]
pub const REGIONS: &[Region] = &[
    at(WORLD, 46.6, 2.4), at(EUROPE, 50.1, 8.7), at("003", 40.7, -74.0), at("005", -15.8, -47.9),
    at("002", 30.0, 31.2), at("142", 35.7, 139.7), at("009", -33.9, 151.2),
    at("AD", 42.5, 1.5), at("AE", 24.5, 54.4), at("AF", 34.5, 69.2), at("AG", 17.1, -61.8), at("AI", 18.2, -63.1),
    at("AL", 41.3, 19.8), at("AM", 40.2, 44.5), at("AO", -8.8, 13.2), at("AQ", -77.8, 166.7), at("AR", -34.6, -58.4),
    at("AS", -14.3, -170.7), at("AT", 48.2, 16.4), at("AU", -35.3, 149.1), at("AW", 12.5, -70.0), at("AX", 60.1, 19.9),
    at("AZ", 40.4, 49.9), at("BA", 43.9, 18.4), at("BB", 13.1, -59.6), at("BD", 23.8, 90.4), at("BE", 50.8, 4.4),
    at("BF", 12.4, -1.5), at("BG", 42.7, 23.3), at("BH", 26.2, 50.6), at("BI", -3.4, 29.4), at("BJ", 6.5, 2.6),
    at("BL", 17.9, -62.8), at("BM", 32.3, -64.8), at("BN", 4.9, 114.9), at("BO", -16.5, -68.1), at("BQ", 12.2, -68.3),
    at("BR", -15.8, -47.9), at("BS", 25.0, -77.4), at("BT", 27.5, 89.6), at("BV", -54.4, 3.4), at("BW", -24.7, 25.9),
    at("BY", 53.9, 27.6), at("BZ", 17.2, -88.8), at("CA", 45.4, -75.7), at("CC", -12.2, 96.8), at("CD", -4.3, 15.3),
    at("CF", 4.4, 18.6), at("CG", -4.3, 15.2), at("CH", 46.9, 7.4), at("CI", 6.8, -5.3), at("CK", -21.2, -159.8),
    at("CL", -33.5, -70.7), at("CM", 3.9, 11.5), at("CN", 39.9, 116.4), at("CO", 4.7, -74.1), at("CR", 9.9, -84.1),
    at("CU", 23.1, -82.4), at("CV", 14.9, -23.5), at("CW", 12.1, -68.9), at("CX", -10.5, 105.7), at("CY", 35.2, 33.4),
    at("CZ", 50.1, 14.4), at("DE", 52.5, 13.4), at("DJ", 11.6, 43.1), at("DK", 55.7, 12.5), at("DM", 15.3, -61.4),
    at("DO", 18.5, -69.9), at("DZ", 36.7, 3.1), at("EC", -0.2, -78.5), at("EE", 59.4, 24.7), at("EG", 30.0, 31.2),
    at("EH", 27.1, -13.2), at("ER", 15.3, 38.9), at("ES", 40.4, -3.7), at("ET", 9.0, 38.7), at("FI", 60.2, 24.9),
    at("FJ", -18.1, 178.4), at("FK", -51.7, -57.9), at("FM", 6.9, 158.2), at("FO", 62.0, -6.8), at("FR", 48.9, 2.4),
    at("GA", 0.4, 9.5), at("GB", 51.5, -0.1), at("GD", 12.1, -61.7), at("GE", 41.7, 44.8), at("GF", 4.9, -52.3),
    at("GG", 49.5, -2.6), at("GH", 5.6, -0.2), at("GI", 36.1, -5.3), at("GL", 64.2, -51.7), at("GM", 13.4, -16.7),
    at("GN", 9.6, -13.6), at("GP", 16.0, -61.7), at("GQ", 3.7, 8.8), at("GR", 38.0, 23.7), at("GS", -54.3, -36.5),
    at("GT", 14.6, -90.5), at("GU", 13.5, 144.8), at("GW", 11.9, -15.6), at("GY", 6.8, -58.2), at("HK", 22.4, 114.1),
    at("HM", -53.1, 73.5), at("HN", 14.1, -87.2), at("HR", 45.8, 16.0), at("HT", 18.5, -72.3), at("HU", 47.5, 19.0),
    at("ID", -6.2, 106.8), at("IE", 53.3, -6.3), at("IL", 31.8, 35.2), at("IM", 54.2, -4.5), at("IN", 28.6, 77.2),
    at("IO", -7.3, 72.4), at("IQ", 33.3, 44.4), at("IR", 35.7, 51.4), at("IS", 64.1, -21.9), at("IT", 41.9, 12.5),
    at("JE", 49.2, -2.1), at("JM", 18.0, -76.8), at("JO", 31.9, 35.9), at("JP", 35.7, 139.7), at("KE", -1.3, 36.8),
    at("KG", 42.9, 74.6), at("KH", 11.6, 104.9), at("KI", 1.3, 173.0), at("KM", -11.7, 43.3), at("KN", 17.3, -62.7),
    at("KP", 39.0, 125.8), at("KR", 37.6, 127.0), at("KW", 29.4, 48.0), at("KY", 19.3, -81.4), at("KZ", 51.2, 71.4),
    at("LA", 18.0, 102.6), at("LB", 33.9, 35.5), at("LC", 14.0, -61.0), at("LI", 47.1, 9.5), at("LK", 6.9, 79.9),
    at("LR", 6.3, -10.8), at("LS", -29.3, 27.5), at("LT", 54.7, 25.3), at("LU", 49.6, 6.1), at("LV", 56.9, 24.1),
    at("LY", 32.9, 13.2), at("MA", 34.0, -6.8), at("MC", 43.7, 7.4), at("MD", 47.0, 28.9), at("ME", 42.4, 19.3),
    at("MF", 18.1, -63.1), at("MG", -18.9, 47.5), at("MH", 7.1, 171.4), at("MK", 42.0, 21.4), at("ML", 12.6, -8.0),
    at("MM", 19.8, 96.1), at("MN", 47.9, 106.9), at("MO", 22.2, 113.5), at("MP", 15.2, 145.7), at("MQ", 14.6, -61.0),
    at("MR", 18.1, -15.9), at("MS", 16.7, -62.2), at("MT", 35.9, 14.5), at("MU", -20.2, 57.5), at("MV", 4.2, 73.5),
    at("MW", -14.0, 33.8), at("MX", 19.4, -99.1), at("MY", 3.1, 101.7), at("MZ", -25.9, 32.6), at("NA", -22.6, 17.1),
    at("NC", -22.2, 166.5), at("NE", 13.5, 2.1), at("NF", -29.0, 168.0), at("NG", 9.1, 7.4), at("NI", 12.1, -86.2),
    at("NL", 52.1, 5.1), at("NO", 59.9, 10.8), at("NP", 27.7, 85.3), at("NR", -0.5, 166.9), at("NU", -19.1, -169.9),
    at("NZ", -41.3, 174.8), at("OM", 23.6, 58.4), at("PA", 9.0, -79.5), at("PE", -12.0, -77.0), at("PF", -17.6, -149.5),
    at("PG", -9.4, 147.2), at("PH", 14.6, 121.0), at("PK", 33.7, 73.0), at("PL", 52.2, 21.0), at("PM", 46.8, -56.2),
    at("PN", -25.1, -130.1), at("PR", 18.4, -66.1), at("PS", 31.9, 35.2), at("PT", 38.7, -9.1), at("PW", 7.5, 134.6),
    at("PY", -25.3, -57.6), at("QA", 25.3, 51.5), at("RE", -21.1, 55.5), at("RO", 44.4, 26.1), at("RS", 44.8, 20.5),
    at("RU", 55.8, 37.6), at("RW", -1.9, 30.1), at("SA", 24.7, 46.7), at("SB", -9.4, 160.0), at("SC", -4.7, 55.5),
    at("SD", 15.6, 32.5), at("SE", 59.3, 18.1), at("SG", 1.3, 103.8), at("SH", -15.9, -5.7), at("SI", 46.1, 14.5),
    at("SJ", 78.2, 15.6), at("SK", 48.1, 17.1), at("SL", 8.5, -13.2), at("SM", 43.9, 12.4), at("SN", 14.7, -17.4),
    at("SO", 2.0, 45.3), at("SR", 5.8, -55.2), at("SS", 4.9, 31.6), at("ST", 0.3, 6.7), at("SV", 13.7, -89.2),
    at("SX", 18.0, -63.1), at("SY", 33.5, 36.3), at("SZ", -26.3, 31.1), at("TC", 21.8, -72.3), at("TD", 12.1, 15.0),
    at("TF", -49.3, 70.2), at("TG", 6.2, 1.2), at("TH", 13.8, 100.5), at("TJ", 38.6, 68.8), at("TK", -9.2, -171.8),
    at("TL", -8.6, 125.6), at("TM", 37.9, 58.4), at("TN", 36.8, 10.2), at("TO", -21.1, -175.2), at("TR", 39.9, 32.8),
    at("TT", 10.6, -61.4), at("TV", -8.5, 179.2), at("TW", 25.0, 121.5), at("TZ", -6.2, 35.7), at("UA", 50.4, 30.5),
    at("UG", 0.3, 32.6), at("UM", 19.3, 166.6), at("US", 38.9, -77.0), at("UY", -34.9, -56.2), at("UZ", 41.3, 69.3),
    at("VA", 41.9, 12.5), at("VC", 13.2, -61.2), at("VE", 10.5, -66.9), at("VG", 18.4, -64.6), at("VI", 18.3, -64.9),
    at("VN", 21.0, 105.8), at("VU", -17.7, 168.3), at("WF", -13.3, -176.2), at("WS", -13.8, -171.8), at("XK", 42.7, 21.2),
    at("YE", 15.4, 44.2), at("YT", -12.8, 45.2), at("ZA", -25.7, 28.2), at("ZM", -15.4, 28.3), at("ZW", -17.8, 31.0),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_zone_has_one_code_and_a_point_on_the_map() {
        let codes: std::collections::BTreeSet<&str> = REGIONS.iter().map(|r| r.code).collect();
        assert_eq!(codes.len(), REGIONS.len(), "a code is there twice");
        // The world and six continents; the 249 countries and territories of ISO 3166-1, and Kosovo.
        assert_eq!(codes.iter().filter(|c| c.bytes().all(|b| b.is_ascii_digit())).count(), 7);
        assert_eq!(codes.iter().filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase())).count(), 250);
        // Web Mercator, which tiles use, stops at 85°.
        assert!(REGIONS.iter().all(|r| r.lat.abs() < 85.0 && r.lon.abs() <= 180.0));
        assert_eq!(region("FR").map(|r| r.code), Some("FR"));
        assert!(region("fr").is_none() && region("").is_none() && region("ZZ").is_none());
    }
}
