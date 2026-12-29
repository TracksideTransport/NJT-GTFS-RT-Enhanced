//! `CAPACITY` objects from a TrainData `getTrainSchedule19Rec` body.
//!
//! Two `CAPACITY` shapes are read.
//!
//! 1. **Implemented, shape seen in earlier exploration:** `CAPACITY[0]` is one
//!    train object with `CUR_CAPACITY_COLOR`, `CUR_PERCENTAGE`, and
//!    `SECTIONS[].CARS[]`.
//! 2. **Reported, unconfirmed:** `CAPACITY[]` has one entry per car (issue #15,
//!    3 Dec 2026). No real payload has been seen, so this is read only through
//!    keys the parser already knows: `VEHICLE_NO`, `CREATED_TIME`, `CAR_NO`,
//!    `CAR_POSITION`, `CUR_CAPACITY_COLOR`, and `CUR_PERCENTAGE`.
//!    `CUR_PASSENGER_COUNT` is deliberately not read.
//!    TODO(#15): decide how a passenger count maps to `occupancy_percentage`
//!    once a real payload shows the field and its scale.
//!
//! Section percentages and `PREV_*` fields are ignored. `CAR_REST` is not
//! copied: carriage labels are the car number only. `CAR_POSITION` is assumed
//! to count from the front of the train in its direction of travel. That
//! assumption is not published by NJ Transit.

use chrono::{DateTime, LocalResult, NaiveDateTime, TimeZone, Utc};
use chrono_tz::America::New_York;

use super::color::{map_car, map_train};

/// Highest `CAR_POSITION` read. No NJ Transit train is near this long, and the
/// cap stops a bad value from producing a huge list of filled positions.
const MAX_CAR_POSITION: u32 = 32;

/// One train's crowding reading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrainReading {
    /// `VEHICLE_NO`, the join key.
    pub vehicle_no: String,
    /// `CREATED_TIME` as UTC. The board prints America/New_York with no offset.
    pub created_at: DateTime<Utc>,
    /// Train `occupancy_status`. `None` omits the field (colour was not data).
    pub status: Option<i32>,
    /// Train `occupancy_percentage`. `None` omits the field.
    pub percentage: Option<u32>,
    /// Cars in `carriage_sequence` order, numbered 1..N with gaps filled. `None`
    /// when no car is usable or a position repeats.
    pub carriages: Option<Vec<CarriageReading>>,
}

/// One car that can become a `CarriageDetails`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarriageReading {
    /// `CAR_NO`. Also used as `label`. `None` for a position NJ Transit skipped.
    pub id: Option<String>,
    /// Passenger-facing label. This is `CAR_NO`, not a restroom note. `None` for
    /// a position NJ Transit skipped.
    pub label: Option<String>,
    /// `CAR_POSITION`. Position 1 is treated as the front of the train.
    pub sequence: u32,
    /// Car `occupancy_status`, including `NO_DATA_AVAILABLE`.
    pub status: i32,
    /// Car `occupancy_percentage`. `-1` when the car has no percentage.
    pub percentage: i32,
}

/// Reads every `ITEMS[].CAPACITY` that has a train number and a timestamp.
///
/// # Arguments
///
/// * `bytes` — A station-board JSON object. A synthetic fixture is enough.
///
/// # Returns
///
/// One reading per item that has a usable `CAPACITY`. The first element is the
/// train object, unless it carries `CAR_NO` and `CAR_POSITION` and no `SECTIONS`.
/// Then the whole array is read as one entry per car (reported, unconfirmed;
/// see the module docs). An empty
/// `CAPACITY`, bad JSON, or a missing timestamp yields nothing for that item.
/// When one board repeats a train, the later `CREATED_TIME` wins.
///
/// # Errors
///
/// This function does not return an error. Malformed JSON is an empty list.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// let raw = br##"{"ITEMS":[{"TRAIN_ID":"1","CAPACITY":[]}]}"##;
/// assert!(parse_capacity(raw).is_empty());
/// ```
pub fn parse_capacity(bytes: &[u8]) -> Vec<TrainReading> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Vec::new();
    };
    let Some(items) = value.get("ITEMS").and_then(|items| items.as_array()) else {
        return Vec::new();
    };
    let mut readings = Vec::new();
    for item in items {
        if let Some(reading) = reading_from_item(item) {
            upsert(&mut readings, reading);
        }
    }
    readings
}

/// Parses `01-Dec-2026 03:05:25 PM` as America/New_York.
///
/// # Arguments
///
/// * `text` — `CREATED_TIME` from a capacity object.
///
/// # Returns
///
/// The instant in UTC. A blank or unrecognised string is `None`. A civil time
/// that does not exist (spring forward) is `None`. An ambiguous civil time
/// (fall back) uses the earlier offset.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// let raw = br##"{"ITEMS":[{"CAPACITY":[{
///   "VEHICLE_NO":"1",
///   "CREATED_TIME":"not-a-time",
///   "CUR_CAPACITY_COLOR":"#0B6623",
///   "CUR_PERCENTAGE":"1"
/// }]}]}"##;
/// assert!(parse_capacity(raw).is_empty());
/// ```
pub fn parse_created_time(text: &str) -> Option<DateTime<Utc>> {
    let naive = parse_naive(text.trim())?;
    match New_York.from_local_datetime(&naive) {
        LocalResult::Single(local) => Some(local.with_timezone(&Utc)),
        LocalResult::Ambiguous(earliest, _) => Some(earliest.with_timezone(&Utc)),
        LocalResult::None => None,
    }
}

/// Builds a reading from one `ITEMS` element.
///
/// # Arguments
///
/// * `item` — One departure object.
///
/// # Returns
///
/// A reading from the first `CAPACITY` element, or from every element when the
/// first one looks like a per-car entry. `None` when it is missing or incomplete.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// assert!(parse_capacity(b"{}").is_empty());
/// ```
fn reading_from_item(item: &serde_json::Value) -> Option<TrainReading> {
    let capacity = item.get("CAPACITY").and_then(|value| value.as_array())?;
    let first = capacity.first()?;
    if is_car_entry(first) {
        return reading_from_car_entries(capacity);
    }
    let vehicle_no = text(first, "VEHICLE_NO")?.to_string();
    let created_at = text(first, "CREATED_TIME").and_then(parse_created_time)?;
    let load = map_train(
        text(first, "CUR_CAPACITY_COLOR"),
        text(first, "CUR_PERCENTAGE"),
    );
    Some(TrainReading {
        vehicle_no,
        created_at,
        status: load.status,
        percentage: load.percentage,
        carriages: carriages_from(first),
    })
}

/// Tells the reported one-entry-per-car form from the train object.
///
/// # Arguments
///
/// * `entry` — The first `CAPACITY` element.
///
/// # Returns
///
/// `true` when the entry has `CAR_NO` and `CAR_POSITION` at its top level and
/// no `SECTIONS`. The train object seen so far never has those keys there, so
/// it keeps its existing behaviour.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// assert!(parse_capacity(br##"{"ITEMS":[{"CAPACITY":[{"CAR_NO":"1"}]}]}"##).is_empty());
/// ```
fn is_car_entry(entry: &serde_json::Value) -> bool {
    entry.get("SECTIONS").is_none()
        && text(entry, "CAR_NO").is_some()
        && text(entry, "CAR_POSITION").is_some()
}

/// Builds a reading from a `CAPACITY` array with one entry per car.
///
/// Reported by the owner, not confirmed by a payload. Train-level status and
/// percentage are left unset: no train-level key is known for this form and
/// they are not computed from the cars. `CREATED_TIME` is the oldest among the
/// cars, so one stale car makes the whole reading age out early.
///
/// # Arguments
///
/// * `entries` — The `CAPACITY` array.
///
/// # Returns
///
/// A reading with carriages (gaps filled, repeats rejected), or `None` when
/// the first entry has no `VEHICLE_NO` or no entry has a usable `CREATED_TIME`.
/// Entries for a different `VEHICLE_NO`, or without `CAR_NO`, `CAR_POSITION`, or
/// `CREATED_TIME`, are skipped.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// let raw = br##"{"ITEMS":[{"CAPACITY":[
///   {"VEHICLE_NO":"7","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CAR_NO":"A","CAR_POSITION":"1","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"4"}
/// ]}]}"##;
/// let reading = &parse_capacity(raw)[0];
/// assert_eq!(reading.status, None);
/// assert_eq!(reading.carriages.as_ref().map(Vec::len), Some(1));
/// ```
fn reading_from_car_entries(entries: &[serde_json::Value]) -> Option<TrainReading> {
    let vehicle_no = text(entries.first()?, "VEHICLE_NO")?.to_string();
    let mut created_at: Option<DateTime<Utc>> = None;
    let mut cars = Vec::new();
    for entry in entries {
        let same_vehicle = text(entry, "VEHICLE_NO")
            .is_some_and(|value| crate::tracks::same_train(value, &vehicle_no));
        let Some(time) = text(entry, "CREATED_TIME").and_then(parse_created_time) else {
            continue;
        };
        if !same_vehicle {
            continue;
        }
        if let Some(car) = car_from(entry) {
            created_at = Some(created_at.map_or(time, |oldest| oldest.min(time)));
            cars.push(car);
        }
    }
    Some(TrainReading {
        vehicle_no,
        created_at: created_at?,
        status: None,
        percentage: None,
        carriages: fill_gaps(cars),
    })
}

/// Reads one car object. Shared by both `CAPACITY` shapes.
///
/// # Arguments
///
/// * `car` — An object with `CAR_NO`, `CAR_POSITION`, and optional colour fields.
///
/// # Returns
///
/// The car, or `None` when `CAR_NO` is blank or `CAR_POSITION` is not a
/// positive integer.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// assert!(parse_capacity(br##"{"ITEMS":[{"CAPACITY":[{"VEHICLE_NO":"1"}]}]}"##).is_empty());
/// ```
fn car_from(car: &serde_json::Value) -> Option<CarriageReading> {
    let id = text(car, "CAR_NO")?;
    let sequence = text(car, "CAR_POSITION")?
        .parse::<u32>()
        .ok()
        .filter(|sequence| *sequence != 0)?;
    let (status, percentage) =
        map_car(text(car, "CUR_CAPACITY_COLOR"), text(car, "CUR_PERCENTAGE"));
    Some(CarriageReading {
        id: Some(id.to_string()),
        label: Some(id.to_string()),
        sequence,
        status,
        percentage,
    })
}

/// Sorts cars by position and fills each missing position with a no-data car.
///
/// NJ Transit often lists only some of a train's cars. GTFS-Realtime consumers
/// discard a sequence with a hole, so every position from 1 to the highest one
/// reported gets a carriage. Reported cars keep their `CAR_POSITION`. Cars
/// missing behind the last reported one cannot be detected.
///
/// # Arguments
///
/// * `cars` — Cars in any order. A position above [`MAX_CAR_POSITION`] is ignored.
///
/// # Returns
///
/// Carriages numbered 1..N, or `None` when no car is usable or two cars share
/// a position. A shared position does not say which car is where.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// let raw = br##"{"ITEMS":[{"CAPACITY":[{
///   "VEHICLE_NO":"9",
///   "CREATED_TIME":"01-Dec-2026 03:05:25 PM",
///   "SECTIONS":[{"CARS":[{"CAR_NO":"A","CAR_POSITION":"2"}]}]
/// }]}]}"##;
/// let cars = parse_capacity(raw)[0].carriages.clone().expect("cars");
/// assert_eq!((cars[0].sequence, cars[0].id.as_deref()), (1, None));
/// assert_eq!((cars[1].sequence, cars[1].id.as_deref()), (2, Some("A")));
/// ```
fn fill_gaps(mut cars: Vec<CarriageReading>) -> Option<Vec<CarriageReading>> {
    cars.retain(|car| car.sequence <= MAX_CAR_POSITION);
    cars.sort_by_key(|car| car.sequence);
    if cars
        .windows(2)
        .any(|pair| pair[0].sequence == pair[1].sequence)
    {
        return None;
    }
    let last = cars.last()?.sequence;
    let mut reported = cars.into_iter().peekable();
    let filled = (1..=last)
        .map(|sequence| {
            reported
                .next_if(|car| car.sequence == sequence)
                .unwrap_or_else(|| no_data_car(sequence))
        })
        .collect();
    Some(filled)
}

/// Builds the carriage for a position NJ Transit did not report.
///
/// # Arguments
///
/// * `sequence` — The missing `CAR_POSITION`.
///
/// # Returns
///
/// A carriage with no `id` or `label`, `NO_DATA_AVAILABLE`, and `-1`.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// let raw = br##"{"ITEMS":[{"CAPACITY":[{
///   "VEHICLE_NO":"9",
///   "CREATED_TIME":"01-Dec-2026 03:05:25 PM",
///   "SECTIONS":[{"CARS":[{"CAR_NO":"A","CAR_POSITION":"2"}]}]
/// }]}]}"##;
/// let cars = parse_capacity(raw)[0].carriages.clone().expect("cars");
/// let missing = &cars[0];
/// assert_eq!(missing.status, OccupancyStatus::NoDataAvailable as i32);
/// assert_eq!(missing.percentage, -1);
/// ```
fn no_data_car(sequence: u32) -> CarriageReading {
    let (status, percentage) = map_car(None, None);
    CarriageReading {
        id: None,
        label: None,
        sequence,
        status,
        percentage,
    }
}

/// Flattens every section's cars into one carriage list, filling gaps.
///
/// # Arguments
///
/// * `capacity` — The first `CAPACITY` object.
///
/// # Returns
///
/// Carriages numbered 1..N, or `None` when there are no usable cars or a
/// position repeats. The train-level fields are unaffected.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// let raw = br##"{"ITEMS":[{"CAPACITY":[{
///   "VEHICLE_NO":"9",
///   "CREATED_TIME":"01-Dec-2026 03:05:25 PM",
///   "CUR_CAPACITY_COLOR":"#0B6623",
///   "CUR_PERCENTAGE":"10",
///   "SECTIONS":[{"CARS":[
///     {"CAR_NO":"B","CAR_POSITION":"2","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"10"},
///     {"CAR_NO":"A","CAR_POSITION":"1","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"1"}
///   ]}]
/// }]}]}"##;
/// let cars = parse_capacity(raw)[0].carriages.clone().expect("cars");
/// assert_eq!(cars[0].id.as_deref(), Some("A"));
/// assert_eq!(cars[1].sequence, 2);
/// ```
fn carriages_from(capacity: &serde_json::Value) -> Option<Vec<CarriageReading>> {
    let sections = capacity.get("SECTIONS")?.as_array()?;
    let mut cars = Vec::new();
    for section in sections {
        let Some(list) = section.get("CARS").and_then(|value| value.as_array()) else {
            continue;
        };
        cars.extend(list.iter().filter_map(car_from));
    }
    fill_gaps(cars)
}

/// Keeps the newer reading when `VEHICLE_NO` matches, ignoring leading zeros.
///
/// # Arguments
///
/// * `readings` — Readings already accepted from this body.
/// * `reading` — The next reading.
///
/// # Returns
///
/// Nothing. `readings` is updated in place.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// assert!(parse_capacity(br##"{"ITEMS":[]}"##).is_empty());
/// ```
fn upsert(readings: &mut Vec<TrainReading>, reading: TrainReading) {
    if let Some(existing) = readings
        .iter_mut()
        .find(|existing| crate::tracks::same_train(&existing.vehicle_no, &reading.vehicle_no))
    {
        if reading.created_at >= existing.created_at {
            *existing = reading;
        }
        return;
    }
    readings.push(reading);
}

/// Reads a trimmed string field.
///
/// # Arguments
///
/// * `value` — JSON object.
/// * `key` — Field name.
///
/// # Returns
///
/// The trimmed text, or `None` when the field is missing, not a string, or blank.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_capacity;
///
/// assert!(parse_capacity(br##"{"ITEMS":[{"CAPACITY":[{}]}]}"##).is_empty());
/// ```
fn text<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(|field| field.as_str())
        .map(str::trim)
        .filter(|field| !field.is_empty())
}

/// Parses the two board datetime shapes into a naive civil time.
///
/// # Arguments
///
/// * `text` — Trimmed `CREATED_TIME`.
///
/// # Returns
///
/// The civil time, or `None` when neither format matches.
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
/// use njt_gtfs_rt_enhanced::occupancy::parse_created_time;
///
/// assert!(parse_created_time("01-Dec-2026 03:05 PM").is_some());
/// ```
fn parse_naive(text: &str) -> Option<NaiveDateTime> {
    for format in ["%d-%b-%Y %I:%M:%S %p", "%d-%b-%Y %I:%M %p"] {
        if let Ok(parsed) = NaiveDateTime::parse_from_str(text, format) {
            return Some(parsed);
        }
    }
    None
}
