//! Synthetic reconstructions of live gapped and duplicate CAR_POSITION lists (#26, #28).

use gtfs_realtime::vehicle_position::OccupancyStatus;
use gtfs_realtime::{FeedEntity, FeedHeader, FeedMessage, VehiclePosition};
use njt_gtfs_rt_enhanced::occupancy::{merge_vehicle_positions, parse_capacity};
use njt_gtfs_rt_enhanced::tracks::StaticIndex;
use prost::Message;

const FIXTURE: &str =
    include_str!("../../../docs/fixtures/synthetic-gapped-and-duplicate-positions.json");

fn feed(id: &str) -> Vec<u8> {
    FeedMessage {
        header: FeedHeader {
            gtfs_realtime_version: "2.0".to_string(),
            incrementality: None,
            timestamp: Some(1),
            feed_version: None,
        },
        entity: vec![FeedEntity {
            id: id.to_string(),
            vehicle: Some(VehiclePosition::default()),
            ..FeedEntity::default()
        }],
    }
    .encode_to_vec()
}

fn merged(id: &str) -> VehiclePosition {
    let readings = parse_capacity(FIXTURE.as_bytes());
    let wanted: Vec<_> = readings
        .into_iter()
        .filter(|reading| reading.vehicle_no.trim_start_matches('0') == id.trim_start_matches('0'))
        .collect();
    let bytes =
        merge_vehicle_positions(&feed(id), &wanted, &StaticIndex::default()).expect("merged");
    let message = FeedMessage::decode(bytes.as_slice()).expect("decode");
    message
        .entity
        .into_iter()
        .find_map(|entity| entity.vehicle)
        .expect("vehicle")
}

#[test]
fn fixture_is_labelled_synthetic() {
    let value: serde_json::Value = serde_json::from_str(FIXTURE).expect("json");
    let note = value["_note"].as_str().expect("note");
    assert!(note.contains("SYNTHETIC"));
    assert!(note.contains("Not an NJ Transit capture"));
}

/// `(carriage_sequence, id, label, occupancy_status, occupancy_percentage)` per carriage.
type Row = (u32, Option<String>, Option<String>, i32, i32);

fn rows(vehicle: &VehiclePosition) -> Vec<Row> {
    vehicle
        .multi_carriage_details
        .iter()
        .map(|car| {
            (
                car.carriage_sequence.expect("sequence"),
                car.id.clone(),
                car.label.clone(),
                car.occupancy_status.expect("status"),
                car.occupancy_percentage.expect("percentage"),
            )
        })
        .collect()
}

fn car(sequence: u32, number: &str, status: OccupancyStatus, percentage: i32) -> Row {
    let number = Some(number.to_string());
    (sequence, number.clone(), number, status as i32, percentage)
}

fn no_data(sequence: u32) -> Row {
    (
        sequence,
        None,
        None,
        OccupancyStatus::NoDataAvailable as i32,
        -1,
    )
}

#[test]
fn a_missing_position_1_is_a_no_data_carriage() {
    let train_1625 = merged("1625");
    assert_eq!(
        rows(&train_1625),
        vec![
            no_data(1),
            car(2, "6514", OccupancyStatus::FewSeatsAvailable, 63),
            car(3, "6770", OccupancyStatus::StandingRoomOnly, 71),
        ]
    );
    assert_eq!(
        train_1625.occupancy_status,
        Some(OccupancyStatus::StandingRoomOnly as i32)
    );
    assert_eq!(train_1625.occupancy_percentage, Some(67));

    let train_1165 = merged("1165");
    assert_eq!(
        rows(&train_1165),
        vec![
            no_data(1),
            car(2, "6751", OccupancyStatus::Empty, 0),
            car(3, "6581", OccupancyStatus::ManySeatsAvailable, 20),
            car(4, "6797", OccupancyStatus::Empty, 0),
            car(5, "6763", OccupancyStatus::Empty, 0),
            car(6, "6706", OccupancyStatus::Empty, 0),
        ]
    );
}

#[test]
fn a_duplicate_position_drops_carriages_and_keeps_train_level() {
    let train_1122 = merged("1122");
    assert!(train_1122.multi_carriage_details.is_empty());
    assert_eq!(
        train_1122.occupancy_status,
        Some(OccupancyStatus::ManySeatsAvailable as i32)
    );
    assert_eq!(train_1122.occupancy_percentage, Some(26));
}

#[test]
fn contiguous_positions_keep_official_sequence_numbers() {
    let train = merged("66");
    let cars: Vec<_> = train
        .multi_carriage_details
        .iter()
        .map(|car| (car.carriage_sequence, car.id.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        cars,
        vec![
            (Some(1), "6015".to_string()),
            (Some(2), "6572".to_string()),
            (Some(3), "6753".to_string()),
        ]
    );
    assert_eq!(
        train
            .vehicle
            .as_ref()
            .and_then(|descriptor| descriptor.id.as_deref()),
        Some("0066")
    );
}
