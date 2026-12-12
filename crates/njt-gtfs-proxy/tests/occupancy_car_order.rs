//! Contrast fixtures for PASC 1632 display order versus direction of travel (#25).

use gtfs_realtime::{FeedEntity, FeedHeader, FeedMessage, VehiclePosition};
use njt_gtfs_proxy::occupancy::{merge_vehicle_positions, parse_capacity};
use njt_gtfs_proxy::tracks::StaticIndex;
use prost::Message;

const DIRECTION: &str =
    include_str!("../../../docs/fixtures/synthetic-1632-direction-of-travel.json");
const DISPLAY: &str = include_str!("../../../docs/fixtures/synthetic-1632-display-order.json");

fn feed() -> Vec<u8> {
    FeedMessage {
        header: FeedHeader {
            gtfs_realtime_version: "2.0".to_string(),
            incrementality: None,
            timestamp: Some(1),
            feed_version: None,
        },
        entity: vec![FeedEntity {
            id: "1632".to_string(),
            vehicle: Some(VehiclePosition::default()),
            ..FeedEntity::default()
        }],
    }
    .encode_to_vec()
}

fn car_order(fixture: &str) -> Vec<(Option<u32>, String)> {
    let readings = parse_capacity(fixture.as_bytes());
    let bytes =
        merge_vehicle_positions(&feed(), &readings, &StaticIndex::default()).expect("merged");
    let message = FeedMessage::decode(bytes.as_slice()).expect("decode");
    let vehicle = message
        .entity
        .into_iter()
        .find_map(|entity| entity.vehicle)
        .expect("vehicle");
    vehicle
        .multi_carriage_details
        .iter()
        .map(|car| (car.carriage_sequence, car.id.clone().unwrap_or_default()))
        .collect()
}

#[test]
fn contrast_fixtures_are_labelled_synthetic() {
    for fixture in [DIRECTION, DISPLAY] {
        let value: serde_json::Value = serde_json::from_str(fixture).expect("json");
        let note = value["_note"].as_str().expect("note");
        assert!(note.contains("SYNTHETIC"));
        assert!(note.contains("Not an NJ Transit capture"));
    }
}

#[test]
fn parser_follows_car_position_in_both_contrast_orders() {
    assert_eq!(
        car_order(DIRECTION),
        vec![
            (Some(1), "7637".to_string()),
            (Some(2), "7018".to_string()),
            (Some(3), "7746".to_string()),
            (Some(4), "7723".to_string()),
        ]
    );
    assert_eq!(
        car_order(DISPLAY),
        vec![
            (Some(1), "7723".to_string()),
            (Some(2), "7746".to_string()),
            (Some(3), "7018".to_string()),
            (Some(4), "7637".to_string()),
        ]
    );
}
