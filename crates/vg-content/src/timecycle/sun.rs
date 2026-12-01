//! Where the sun and the moon are at an hour. The title computes its
//! sun (the cycles' `sun_direction_override` is 0 in every weather); here
//! it is the textbook solar position for a latitude and a day of the
//! year, the world's +x east, +y north and +z up.

/// The latitude the world is placed at, in degrees north: the title's
/// state is modelled on southern Florida (about 26 degrees north).
pub const LATITUDE: f32 = 26.0;
/// The day of the year the sun is placed for: mid-July, when the sun of
/// [`LATITUDE`] rises at about 06:20 and sets at about 19:40 by the clock.
pub const SUMMER_DAY: f32 = 200.0;
/// The clock's hour of the sun's highest point (summer time, a little
/// west of the time zone's meridian).
const SOLAR_NOON: f32 = 13.0;

/// The sun's declination on `day` of the year, in radians.
fn declination(day: f32) -> f32 {
    (-23.44f32).to_radians() * (std::f32::consts::TAU * (day + 10.0) / 365.0).cos()
}

/// The unit direction toward the sun at the clock's `hour` on `day` of
/// the year at `latitude` degrees north: x east, y north, z up.
pub fn sun_direction(hour: f32, day: f32, latitude: f32) -> [f32; 3] {
    let hour_angle = (hour - SOLAR_NOON) * 15f32.to_radians();
    let (latitude, tilt) = (latitude.to_radians(), declination(day));
    let east = -tilt.cos() * hour_angle.sin();
    let north = latitude.cos() * tilt.sin() - latitude.sin() * tilt.cos() * hour_angle.cos();
    let up = latitude.sin() * tilt.sin() + latitude.cos() * tilt.cos() * hour_angle.cos();
    [east, north, up]
}

/// The moon taken full: opposite the sun, never lower than a little above
/// the horizon while it lights the night.
pub fn moon_direction(sun: [f32; 3]) -> [f32; 3] {
    let [x, y, z] = [-sun[0], -sun[1], (-sun[2]).max(0.15)];
    let length = (x * x + y * y + z * z).sqrt();
    [x / length, y / length, z / length]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elevation(d: [f32; 3]) -> f32 {
        d[2].asin().to_degrees()
    }

    #[test]
    fn the_sun_rises_in_the_east_and_peaks_in_the_south() {
        let noon = sun_direction(SOLAR_NOON, SUMMER_DAY, LATITUDE);
        // High summer at 26 degrees north: about 85 degrees up.
        assert!(elevation(noon) > 80.0, "{noon:?}");
        let morning = sun_direction(8.0, SUMMER_DAY, LATITUDE);
        assert!(morning[0] > 0.5 && elevation(morning) > 10.0, "{morning:?}");
        let evening = sun_direction(19.0, SUMMER_DAY, LATITUDE);
        assert!(evening[0] < -0.5 && (0.0..15.0).contains(&elevation(evening)), "{evening:?}");
        // Down at night, up between about 06:20 and 19:40.
        assert!(elevation(sun_direction(0.0, SUMMER_DAY, LATITUDE)) < -30.0);
        assert!(elevation(sun_direction(6.0, SUMMER_DAY, LATITUDE)) < 0.0);
        assert!(elevation(sun_direction(6.7, SUMMER_DAY, LATITUDE)) > 0.0);
        assert!(elevation(sun_direction(19.5, SUMMER_DAY, LATITUDE)) > 0.0);
        assert!(elevation(sun_direction(20.0, SUMMER_DAY, LATITUDE)) < 0.0);
        // In winter the noon sun stands in the south.
        let winter = sun_direction(SOLAR_NOON, 355.0, LATITUDE);
        assert!(winter[1] < -0.5 && elevation(winter) < 45.0);
        for hour in [0.0, 5.5, 12.0, 17.25] {
            let d = sun_direction(hour, SUMMER_DAY, LATITUDE);
            assert!(((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn the_full_moon_is_up_when_the_sun_is_down() {
        let sun = sun_direction(0.0, SUMMER_DAY, LATITUDE);
        let moon = moon_direction(sun);
        assert!(moon[2] > 0.5);
        assert!(moon_direction([0.0, 0.0, 1.0])[2] > 0.1);
    }
}
