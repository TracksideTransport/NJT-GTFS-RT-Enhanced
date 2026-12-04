//! Synthetic reconstructions of live gapped and duplicate CAR_POSITION lists (#26).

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

#[test]
fn missing_position_1_or_duplicate_position_drops_carriages_and_keeps_train_level() {
    let train_1625 = merged("1625");
    assert!(train_1625.multi_carriage_details.is_empty());
    assert_eq!(
        train_1625.occupancy_status,
        Some(OccupancyStatus::StandingRoomOnly as i32)
    );
    assert_eq!(train_1625.occupancy_percentage, Some(67));

    let train_1165 = merged("1165");
    assert!(train_1165.multi_carriage_details.is_empty());
    assert_eq!(
        train_1165.occupancy_status,
        Some(OccupancyStatus::Empty as i32)
    );
    assert_eq!(train_1165.occupancy_percentage, Some(5));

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
