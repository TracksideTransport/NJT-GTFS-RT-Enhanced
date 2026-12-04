//! Writes crowding and consist onto an existing vehicle-position feed.
//!
//! The join key is the train number. NJ Transit leaves `trip_id` empty and
//! puts that number on the feed entity id. `vehicle.id`, `vehicle.label`, and
//! a static trip's train number are extra keys. A reading that matches nothing
//! is dropped. This module never inserts a [`FeedEntity`](gtfs_realtime::FeedEntity).

use gtfs_realtime::{FeedMessage, VehicleDescriptor, VehiclePosition};
use prost::Message;

use crate::tracks::{same_train, StaticIndex, TripLookup};

use super::parse::TrainReading;

/// Applies `readings` to vehicles already in `bytes`.
///
/// # Arguments
///
/// * `bytes` — Upstream `VehiclePositions` protobuf.
/// * `readings` — Fresh train readings. The caller has already dropped stale ones.
/// * `index` — Static trips. Empty when the rail zip has not been read yet.
///
/// # Returns
///
/// `None` when `bytes` is not a feed, `readings` is empty, or no vehicle
/// changed. `Some` is the re-encoded feed. Position, trip, stop, and timestamp
/// fields are not modified. A vehicle that already has `occupancy_percentage`
/// or `multi_carriage_details` is left as sent. An upstream `occupancy_status`
/// on its own is replaced by the reading: NJ Transit's feed sends a coarse
/// status on every train, with no percentage and no cars.
///
/// # Errors
///
/// This function does not return an error. An undecodable body is `None`.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use gtfs_realtime::{FeedEntity, FeedHeader, FeedMessage, VehiclePosition};
/// use njt_gtfs_rt_enhanced::occupancy::merge_vehicle_positions;
/// use njt_gtfs_rt_enhanced::tracks::StaticIndex;
/// use prost::Message;
///
/// let message = FeedMessage {
///     header: FeedHeader {
///         gtfs_realtime_version: "2.0".to_string(),
///         incrementality: None,
///         timestamp: Some(1),
///         feed_version: None,
///     },
///     entity: vec![FeedEntity {
///         id: "100".to_string(),
///         vehicle: Some(VehiclePosition::default()),
///         ..FeedEntity::default()
///     }],
/// };
/// let bytes = message.encode_to_vec();
/// assert!(merge_vehicle_positions(&bytes, &[], &StaticIndex::default()).is_none());
/// ```
pub fn merge_vehicle_positions(
    bytes: &[u8],
    readings: &[TrainReading],
    index: &StaticIndex,
) -> Option<Vec<u8>> {
    if readings.is_empty() {
        return None;
    }
    let mut message = FeedMessage::decode(bytes).ok()?;
    let lookup = TripLookup::new(index);
    let mut changed = false;
    for entity in &mut message.entity {
        let Some(vehicle) = entity.vehicle.as_mut() else {
            continue;
        };
        if upstream_occupancy(vehicle) {
            continue;
        }
        let Some(reading) = find_reading(readings, &entity.id, vehicle, &lookup) else {
            continue;
        };
        if write_reading(vehicle, reading) {
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    Some(message.encode_to_vec())
}

/// Reports whether NJ Transit already sent detailed crowding for a vehicle.
///
/// # Arguments
///
/// * `vehicle` — One vehicle position.
///
/// # Returns
///
/// `true` when `occupancy_percentage` or `multi_carriage_details` is present.
/// Those vehicles are not rewritten. A status alone does not count: NJ Transit's
/// vehicle feed sends a coarse `occupancy_status` on every train (seen live on
/// 3 Dec 2026 as `EMPTY`, `MANY_SEATS_AVAILABLE` or `NO_DATA_AVAILABLE`, with no
/// percentage and no cars), and a TrainData reading is more detailed.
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
/// use gtfs_realtime::VehiclePosition;
/// use njt_gtfs_rt_enhanced::occupancy::merge_vehicle_positions;
/// use njt_gtfs_rt_enhanced::tracks::StaticIndex;
///
/// assert!(merge_vehicle_positions(b"not-a-feed", &[], &StaticIndex::default()).is_none());
/// let _ = VehiclePosition::default();
/// ```
fn upstream_occupancy(vehicle: &VehiclePosition) -> bool {
    vehicle.occupancy_percentage.is_some() || !vehicle.multi_carriage_details.is_empty()
}

/// Finds the reading whose train number matches this vehicle.
///
/// # Arguments
///
/// * `readings` — Fresh readings.
/// * `entity_id` — Feed entity id. This is the train number on NJ Transit's feed.
/// * `vehicle` — The vehicle position already on the entity.
/// * `lookup` — Static trips by `trip_id`.
///
/// # Returns
///
/// The matching reading. Candidates are the entity id, `vehicle.id`,
/// `vehicle.label`, and the indexed `trip_short_name` when `trip_id` resolves.
/// A raw `trip_id` is not itself a train number.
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
/// use njt_gtfs_rt_enhanced::tracks::same_train;
///
/// assert!(same_train("03154", "3154"));
/// ```
fn find_reading<'a>(
    readings: &'a [TrainReading],
    entity_id: &str,
    vehicle: &VehiclePosition,
    lookup: &TripLookup<'_>,
) -> Option<&'a TrainReading> {
    readings.iter().find(|reading| {
        same_train(&reading.vehicle_no, entity_id)
            || vehicle_keys(vehicle).any(|key| same_train(&reading.vehicle_no, key))
            || indexed_train(vehicle, lookup)
                .is_some_and(|train| same_train(&reading.vehicle_no, train))
    })
}

/// Yields `vehicle.id` and `vehicle.label` when they are set.
///
/// # Arguments
///
/// * `vehicle` — The vehicle position.
///
/// # Returns
///
/// Zero, one, or two borrowed strings.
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
/// use gtfs_realtime::VehiclePosition;
///
/// assert!(VehiclePosition::default().vehicle.is_none());
/// ```
fn vehicle_keys(vehicle: &VehiclePosition) -> impl Iterator<Item = &str> {
    let descriptor = vehicle.vehicle.as_ref();
    let id = descriptor.and_then(|descriptor| descriptor.id.as_deref());
    let label = descriptor.and_then(|descriptor| descriptor.label.as_deref());
    id.into_iter().chain(label)
}

/// Resolves `trip.trip_id` through the static index.
///
/// # Arguments
///
/// * `vehicle` — The vehicle position.
/// * `lookup` — Static trips.
///
/// # Returns
///
/// The scheduled train number, or `None` when the trip id is blank or unknown.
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
/// use njt_gtfs_rt_enhanced::tracks::{ScheduledTrip, StaticIndex, TripLookup};
///
/// let index = StaticIndex {
///     trips: vec![ScheduledTrip {
///         trip_id: "9".to_string(),
///         service_id: "1".to_string(),
///         train: "3846".to_string(),
///     }],
///     ..StaticIndex::default()
/// };
/// assert_eq!(TripLookup::new(&index).trip("9").map(|trip| trip.train.as_str()), Some("3846"));
/// ```
fn indexed_train<'a>(vehicle: &VehiclePosition, lookup: &TripLookup<'a>) -> Option<&'a str> {
    let trip_id = vehicle.trip.as_ref()?.trip_id.as_deref()?;
    let trip_id = trip_id.trim();
    if trip_id.is_empty() {
        return None;
    }
    Some(lookup.trip(trip_id)?.train.as_str())
}

/// Copies occupancy and consist fields that the reading actually has.
///
/// # Arguments
///
/// * `vehicle` — Vehicle to edit.
/// * `reading` — The matched train.
///
/// # Returns
///
/// `true` when at least one field was written.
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
/// use njt_gtfs_rt_enhanced::occupancy::merge_vehicle_positions;
/// use njt_gtfs_rt_enhanced::tracks::StaticIndex;
///
/// assert!(merge_vehicle_positions(&[], &[], &StaticIndex::default()).is_none());
/// ```
fn write_reading(vehicle: &mut VehiclePosition, reading: &TrainReading) -> bool {
    let mut changed = false;
    if let Some(status) = reading.status {
        vehicle.occupancy_status = Some(status);
        changed = true;
    }
    if let Some(percentage) = reading.percentage {
        vehicle.occupancy_percentage = Some(percentage);
        changed = true;
    }
    if let Some(cars) = &reading.carriages {
        vehicle.multi_carriage_details = cars
            .iter()
            .map(|car| gtfs_realtime::vehicle_position::CarriageDetails {
                id: Some(car.id.clone()),
                label: Some(car.label.clone()),
                occupancy_status: Some(car.status),
                occupancy_percentage: Some(car.percentage),
                carriage_sequence: Some(car.sequence),
            })
            .collect();
        changed = true;
    }
    if fill_vehicle_descriptor(vehicle, &reading.vehicle_no) {
        changed = true;
    }
    changed
}

/// Fills empty `vehicle.id` and `vehicle.label` with the official train number.
///
/// # Arguments
///
/// * `vehicle` — Vehicle to edit.
/// * `vehicle_no` — `VEHICLE_NO` from TrainData `CAPACITY`.
///
/// # Returns
///
/// `true` when at least one empty field was written. Existing values are left
/// as the upstream feed sent them. License plate and wheelchair fields are not
/// set; TrainData does not provide those.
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
/// use gtfs_realtime::VehiclePosition;
///
/// assert!(VehiclePosition::default().vehicle.is_none());
/// ```
fn fill_vehicle_descriptor(vehicle: &mut VehiclePosition, vehicle_no: &str) -> bool {
    let vehicle_no = vehicle_no.trim();
    if vehicle_no.is_empty() {
        return false;
    }
    let descriptor = vehicle
        .vehicle
        .get_or_insert_with(VehicleDescriptor::default);
    let mut changed = false;
    if descriptor
        .id
        .as_ref()
        .map(|value| value.trim().is_empty())
        .unwrap_or(true)
    {
        descriptor.id = Some(vehicle_no.to_string());
        changed = true;
    }
    if descriptor
        .label
        .as_ref()
        .map(|value| value.trim().is_empty())
        .unwrap_or(true)
    {
        descriptor.label = Some(vehicle_no.to_string());
        changed = true;
    }
    changed
}
