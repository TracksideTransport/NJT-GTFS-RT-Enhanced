//! NJ Transit crowding colours as GTFS-Realtime [`OccupancyStatus`](gtfs_realtime::vehicle_position::OccupancyStatus).
//!
//! Green, yellow, and red are the colours the rider app treats as data.
//! Anything else, including black, is no data. NJ Transit does not publish
//! the percentage cuts. [`EMPTY_MAX_PERCENTAGE`] and [`CRUSHED_MIN_PERCENTAGE`]
//! are unverified guesses: the colour wins except for those two cuts.
//!
//! # Examples
//!
//! ```
//! use njt_gtfs_rt_enhanced::occupancy::map_train;
//!
//! let load = map_train(Some("#0B6623"), Some("3"));
//! assert!(load.status.is_some());
//! assert_eq!(load.percentage, Some(3));
//! ```

use gtfs_realtime::vehicle_position::OccupancyStatus;

/// Green readings at or below this percentage map to `EMPTY`.
///
/// Unverified. NJ Transit does not document the cut. A green reading above
/// this value is `MANY_SEATS_AVAILABLE`.
pub const EMPTY_MAX_PERCENTAGE: u32 = 5;

/// Red readings at or above this percentage map to `CRUSHED_STANDING_ROOM_ONLY`.
///
/// Unverified. NJ Transit does not document the cut. A red reading below this
/// value is `STANDING_ROOM_ONLY`. The number can exceed 100 because the source
/// percentage looks seat-based, not seated-plus-standing.
pub const CRUSHED_MIN_PERCENTAGE: u32 = 130;

/// App green. Compared after trim and ASCII upper-case.
pub const COLOR_GREEN: &str = "#0B6623";

/// App yellow. Compared after trim and ASCII upper-case.
pub const COLOR_YELLOW: &str = "#FFD300";

/// App red. Compared after trim and ASCII upper-case.
pub const COLOR_RED: &str = "#FF0000";

/// Train-level occupancy after the colour rules.
///
/// `status` is `None` when the colour is not green, yellow, or red. The train
/// fields are then omitted. `percentage` is the parsed integer, or `None` when
/// the text does not parse or the colour has no data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainLoad {
    /// `VehiclePosition.occupancy_status`, when the colour is known.
    pub status: Option<i32>,
    /// `VehiclePosition.occupancy_percentage`, when both the colour and the number are known.
    pub percentage: Option<u32>,
}

/// Maps a train colour and percentage.
///
/// # Arguments
///
/// * `color` — `CUR_CAPACITY_COLOR`. A leading space is ignored.
/// * `percentage` — `CUR_PERCENTAGE`. Not rescaled.
///
/// # Returns
///
/// The train fields to set. An unknown colour returns neither field, even when
/// the percentage parses.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use njt_gtfs_rt_enhanced::occupancy::{map_train, TrainLoad};
///
/// assert_eq!(
///     map_train(Some(" #ff0000 "), Some("130")),
///     TrainLoad {
///         status: Some(gtfs_realtime::vehicle_position::OccupancyStatus::CrushedStandingRoomOnly as i32),
///         percentage: Some(130),
///     }
/// );
/// assert_eq!(
///     map_train(Some("#000000"), Some("10")),
///     TrainLoad {
///         status: None,
///         percentage: None,
///     }
/// );
/// ```
pub fn map_train(color: Option<&str>, percentage: Option<&str>) -> TrainLoad {
    let percentage = parse_percentage(percentage);
    let Some(status) = status_for_color(color, percentage) else {
        return TrainLoad {
            status: None,
            percentage: None,
        };
    };
    TrainLoad {
        status: Some(status),
        percentage,
    }
}

/// Maps one car's colour and percentage.
///
/// # Arguments
///
/// * `color` — The car's `CUR_CAPACITY_COLOR`.
/// * `percentage` — The car's `CUR_PERCENTAGE`.
///
/// # Returns
///
/// `(occupancy_status, occupancy_percentage)`. Unknown colours use
/// `NO_DATA_AVAILABLE` and `-1`, which is the proto's "no percentage" value.
/// A known colour with an unparsable percentage keeps the status and uses `-1`.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use gtfs_realtime::vehicle_position::OccupancyStatus;
/// use njt_gtfs_rt_enhanced::occupancy::map_car;
///
/// assert_eq!(
///     map_car(Some("#000000"), Some("0")),
///     (OccupancyStatus::NoDataAvailable as i32, -1)
/// );
/// assert_eq!(
///     map_car(Some("#FFD300"), Some("nope")),
///     (OccupancyStatus::FewSeatsAvailable as i32, -1)
/// );
/// ```
pub fn map_car(color: Option<&str>, percentage: Option<&str>) -> (i32, i32) {
    let percentage = parse_percentage(percentage);
    match status_for_color(color, percentage) {
        Some(status) => (
            status,
            percentage
                .and_then(|value| i32::try_from(value).ok())
                .unwrap_or(-1),
        ),
        None => (OccupancyStatus::NoDataAvailable as i32, -1),
    }
}

/// Parses a non-negative integer percentage.
///
/// # Arguments
///
/// * `raw` — The board's percentage string.
///
/// # Returns
///
/// The integer, or `None` when the text is missing, blank, or not a `u32`.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use njt_gtfs_rt_enhanced::occupancy::map_train;
///
/// assert_eq!(map_train(Some("#0B6623"), Some(" 6 ")).percentage, Some(6));
/// assert_eq!(map_train(Some("#0B6623"), Some("-1")).percentage, None);
/// ```
fn parse_percentage(raw: Option<&str>) -> Option<u32> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    text.parse().ok()
}

/// Trims and upper-cases a colour.
///
/// # Arguments
///
/// * `raw` — Colour text from the board.
///
/// # Returns
///
/// The normalised colour, or `None` when it is missing or blank.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use gtfs_realtime::vehicle_position::OccupancyStatus;
/// use njt_gtfs_rt_enhanced::occupancy::map_train;
///
/// let load = map_train(Some(" #0b6623"), Some("1"));
/// assert_eq!(load.status, Some(OccupancyStatus::Empty as i32));
/// ```
fn normalize_color(raw: Option<&str>) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    Some(text.to_ascii_uppercase())
}

/// Picks a status from a normalised colour. `None` means the colour is not data.
///
/// # Arguments
///
/// * `color` — Raw colour text.
/// * `percentage` — Parsed percentage, when there is one.
///
/// # Returns
///
/// The proto enum as `i32`, or `None` when the colour is not green, yellow, or red.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use gtfs_realtime::vehicle_position::OccupancyStatus;
/// use njt_gtfs_rt_enhanced::occupancy::map_train;
///
/// assert_eq!(
///     map_train(Some("#FF0000"), None).status,
///     Some(OccupancyStatus::StandingRoomOnly as i32)
/// );
/// assert_eq!(
///     map_train(Some("#0B6623"), None).status,
///     Some(OccupancyStatus::ManySeatsAvailable as i32)
/// );
/// ```
fn status_for_color(color: Option<&str>, percentage: Option<u32>) -> Option<i32> {
    let color = normalize_color(color)?;
    let status = match color.as_str() {
        COLOR_GREEN => {
            if percentage.is_some_and(|value| value <= EMPTY_MAX_PERCENTAGE) {
                OccupancyStatus::Empty
            } else {
                OccupancyStatus::ManySeatsAvailable
            }
        }
        COLOR_YELLOW => OccupancyStatus::FewSeatsAvailable,
        COLOR_RED => {
            if percentage.is_some_and(|value| value >= CRUSHED_MIN_PERCENTAGE) {
                OccupancyStatus::CrushedStandingRoomOnly
            } else {
                OccupancyStatus::StandingRoomOnly
            }
        }
        _ => return None,
    };
    Some(status as i32)
}
