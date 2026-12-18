//! Exact port of Vladimir Agafonkin's SunCalc formulas for sun times and moon illumination.

use std::f64::consts::PI;

const RAD: f64 = PI / 180.0;
const DAY_MS: f64 = 1000.0 * 60.0 * 60.0 * 24.0;
const J1970: f64 = 2440588.0;
const J2000: f64 = 2451545.0;
const OBLIQUITY: f64 = RAD * 23.4397;
const J0: f64 = 0.0009;

#[inline]
fn to_julian(ms: f64) -> f64 {
    ms / DAY_MS - 0.5 + J1970
}

#[inline]
fn from_julian(j: f64) -> f64 {
    (j + 0.5 - J1970) * DAY_MS
}

#[inline]
fn to_days(ms: f64) -> f64 {
    to_julian(ms) - J2000
}

#[inline]
fn right_ascension(l: f64, b: f64) -> f64 {
    (l.sin() * OBLIQUITY.cos() - b.tan() * OBLIQUITY.sin()).atan2(l.cos())
}

#[inline]
fn declination(l: f64, b: f64) -> f64 {
    (b.sin() * OBLIQUITY.cos() + b.cos() * OBLIQUITY.sin() * l.sin()).asin()
}

#[inline]
fn solar_mean_anomaly(d: f64) -> f64 {
    RAD * (357.5291 + 0.98560028 * d)
}

#[inline]
fn ecliptic_longitude(m: f64) -> f64 {
    let c = RAD * (1.9148 * m.sin() + 0.02 * (2.0 * m).sin() + 0.0003 * (3.0 * m).sin());
    let p = RAD * 102.9372;
    m + c + p + PI
}

#[inline]
fn sun_coords(d: f64) -> (f64, f64) {
    let m = solar_mean_anomaly(d);
    let l = ecliptic_longitude(m);
    (declination(l, 0.0), right_ascension(l, 0.0))
}

#[inline]
fn julian_cycle(d: f64, lw: f64) -> f64 {
    (d - J0 - lw / (2.0 * PI)).round()
}

#[inline]
fn approx_transit(ht: f64, lw: f64, n: f64) -> f64 {
    J0 + (ht + lw) / (2.0 * PI) + n
}

#[inline]
fn solar_transit_j(ds: f64, m: f64, l: f64) -> f64 {
    J2000 + ds + 0.0053 * m.sin() - 0.0069 * (2.0 * l).sin()
}

#[inline]
fn hour_angle(h: f64, phi: f64, dec: f64) -> f64 {
    ((h.sin() - phi.sin() * dec.sin()) / (phi.cos() * dec.cos())).acos()
}

#[inline]
fn get_set_j(h: f64, lw: f64, phi: f64, dec: f64, n: f64, m: f64, l: f64) -> f64 {
    let w = hour_angle(h, phi, dec);
    let a = approx_transit(w, lw, n);
    solar_transit_j(a, m, l)
}

#[derive(Clone, Copy, Debug)]
pub struct SunTimes {
    pub sunrise: f64,
    pub golden_hour_end: f64,
    pub golden_hour: f64,
    pub sunset: f64,
}

/// Computes sunrise, goldenHourEnd, goldenHour, and sunset timestamps (Unix ms)
/// matching `SunCalc.getTimes(date, lat, lng)`.
pub fn get_times(date_ms: f64, lat: f64, lng: f64) -> SunTimes {
    let lw = RAD * -lng;
    let phi = RAD * lat;

    let d = to_days(date_ms);
    let n = julian_cycle(d, lw);
    let ds = approx_transit(0.0, lw, n);

    let m = solar_mean_anomaly(ds);
    let l = ecliptic_longitude(m);
    let dec = declination(l, 0.0);

    let j_noon = solar_transit_j(ds, m, l);

    let calc_pair = |angle_deg: f64| -> (f64, f64) {
        let h0 = angle_deg * RAD;
        let j_set = get_set_j(h0, lw, phi, dec, n, m, l);
        let j_rise = j_noon - (j_set - j_noon);
        (from_julian(j_rise), from_julian(j_set))
    };

    let (sunrise, sunset) = calc_pair(-0.833);
    let (golden_hour_end, golden_hour) = calc_pair(6.0);

    SunTimes {
        sunrise,
        golden_hour_end,
        golden_hour,
        sunset,
    }
}

/// Returns the moon phase in `[0.0, 1.0)` matching `SunCalc.getMoonIllumination(date).phase`.
pub fn get_moon_phase(date_ms: f64) -> f64 {
    let d = to_days(date_ms);
    let (s_dec, s_ra) = sun_coords(d);

    let l_m = RAD * (218.316 + 13.176396 * d);
    let m_m = RAD * (134.963 + 13.064993 * d);
    let f_m = RAD * (93.272 + 13.229350 * d);

    let l = l_m + RAD * 6.289 * m_m.sin();
    let b = RAD * 5.128 * f_m.sin();
    let m_dist = 385001.0 - 20905.0 * m_m.cos();

    let m_ra = right_ascension(l, b);
    let m_dec = declination(l, b);

    let s_dist = 149_598_000.0;
    let phi = (s_dec.sin() * m_dec.sin() + s_dec.cos() * m_dec.cos() * (s_ra - m_ra).cos()).acos();
    let inc = (s_dist * phi.sin()).atan2(m_dist - s_dist * phi.cos());
    let angle = (s_dec.cos() * (s_ra - m_ra).sin())
        .atan2(s_dec.sin() * m_dec.cos() - s_dec.cos() * m_dec.sin() * (s_ra - m_ra).cos());

    0.5 + 0.5 * inc * (if angle < 0.0 { -1.0 } else { 1.0 }) / PI
}

#[derive(Clone, Copy, Debug)]
pub struct SunInfo {
    pub sun_rise_start: f64,
    pub sun_rise_peak: f64,
    pub sun_rise_end: f64,
    pub sun_set_start: f64,
    pub sun_set_peak: f64,
    pub sun_set_end: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayPeriod {
    SunriseStart,
    SunriseEnd,
    Day,
    SunsetStart,
    SunsetEnd,
    Night,
}

pub fn get_day_period(t: f64, day: &SunInfo) -> DayPeriod {
    if t >= day.sun_rise_start && t <= day.sun_rise_peak {
        DayPeriod::SunriseStart
    } else if t > day.sun_rise_peak && t < day.sun_rise_end {
        DayPeriod::SunriseEnd
    } else if t > day.sun_rise_end && t < day.sun_set_start {
        DayPeriod::Day
    } else if t >= day.sun_set_start && t <= day.sun_set_peak {
        DayPeriod::SunsetStart
    } else if t > day.sun_set_peak && t < day.sun_set_end {
        DayPeriod::SunsetEnd
    } else {
        DayPeriod::Night
    }
}

/// Computes local day index (days since 1970-01-01 in local time) and local midnight UTC ms.
#[inline]
pub fn local_day_and_midnight(unix_ms: f64, tz_offset_secs: i32) -> (i64, f64) {
    let offset_ms = (tz_offset_secs as f64) * 1000.0;
    let local_ms = unix_ms + offset_ms;
    let local_day = (local_ms / DAY_MS).floor() as i64;
    let midnight_utc_ms = (local_day as f64) * DAY_MS - offset_ms;
    (local_day, midnight_utc_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_js_suncalc_san_mateo_dec_17_2026() {
        // 2026-12-17 12:00:00 PST (UTC-8) = 2026-12-17T20:00:00Z
        let midday_ms = 1_797_537_600_000.0;
        let times = get_times(midday_ms, 37.563, -122.3255);
        // JS SunCalc reference values measured earlier:
        // goldenHour: 1797552788810, sunset: 1797555241832
        assert!(
            (times.golden_hour - 1_797_552_788_810.0).abs() < 2000.0,
            "golden_hour={}",
            times.golden_hour
        );
        assert!(
            (times.sunset - 1_797_555_241_832.0).abs() < 2000.0,
            "sunset={}",
            times.sunset
        );
        let phase = get_moon_phase(midday_ms);
        assert!((0.0..=1.0).contains(&phase), "phase={}", phase);
    }
}
