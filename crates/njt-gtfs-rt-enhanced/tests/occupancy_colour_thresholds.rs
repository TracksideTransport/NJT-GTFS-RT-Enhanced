//! Synthetic colour/percentage pairs for the 3-icon crowding levels (#27).

use gtfs_realtime::vehicle_position::OccupancyStatus;
use gtfs_realtime::{FeedEntity, FeedHeader, FeedMessage, VehiclePosition};
use njt_gtfs_rt_enhanced::occupancy::{merge_vehicle_positions, parse_capacity};
use njt_gtfs_rt_enhanced::tracks::StaticIndex;
use prost::Message;

const FIXTURE: &str = include_str!("../../../docs/fixtures/synthetic-colour-observed-ranges.json");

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
fn green_32_is_many_seats_yellow_34_and_63_are_few_seats_red_67_and_71_are_standing() {
    let green = merged("6242");
    assert_eq!(
        green.multi_carriage_details[0].occupancy_status,
        Some(OccupancyStatus::ManySeatsAvailable as i32)
    );
    assert_eq!(
        green.multi_carriage_details[0].occupancy_percentage,
        Some(32)
    );
    assert_eq!(green.multi_carriage_details[0].id.as_deref(), Some("5435"));

    let yellow = merged("1122");
    let yellow_pcts: Vec<_> = yellow
        .multi_carriage_details
        .iter()
        .map(|car| (car.occupancy_status, car.occupancy_percentage))
        .collect();
    assert!(yellow_pcts
        .iter()
        .all(|(status, _)| { *status == Some(OccupancyStatus::FewSeatsAvailable as i32) }));
    let pcts: Vec<_> = yellow
        .multi_carriage_details
        .iter()
        .filter_map(|car| car.occupancy_percentage)
        .collect();
    assert!(pcts.contains(&34));
    assert!(pcts.contains(&43));

    let red = merged("1625");
    assert_eq!(
        red.occupancy_status,
        Some(OccupancyStatus::StandingRoomOnly as i32)
    );
    assert_eq!(red.occupancy_percentage, Some(67));
    let car_red = red
        .multi_carriage_details
        .iter()
        .find(|car| car.id.as_deref() == Some("6770"))
        .expect("red car");
    assert_eq!(
        car_red.occupancy_status,
        Some(OccupancyStatus::StandingRoomOnly as i32)
    );
    assert_eq!(car_red.occupancy_percentage, Some(71));
    let car_yellow = red
        .multi_carriage_details
        .iter()
        .find(|car| car.id.as_deref() == Some("6514"))
        .expect("yellow car");
    assert_eq!(
        car_yellow.occupancy_status,
        Some(OccupancyStatus::FewSeatsAvailable as i32)
    );
    assert_eq!(car_yellow.occupancy_percentage, Some(63));
}

/// The display shows green / yellow / green / yellow left to right. The fixture lists the
/// cab car 7637 as position 1, which is the unconfirmed direction-of-travel order from #25.
/// This test locks the colour mapping and the -1 percentage, not the car order.
#[test]
fn synthetic_1632_colours_without_percentages_use_minus_one() {
    let vehicle = merged("1632");
    assert_eq!(vehicle.occupancy_status, None);
    assert_eq!(vehicle.occupancy_percentage, None);
    let cars: Vec<_> = vehicle
        .multi_carriage_details
        .iter()
        .map(|car| {
            (
                car.carriage_sequence,
                car.id.clone().unwrap_or_default(),
                car.occupancy_status,
                car.occupancy_percentage,
            )
        })
        .collect();
    assert_eq!(
        cars,
        vec![
            (
                Some(1),
                "7637".to_string(),
                Some(OccupancyStatus::FewSeatsAvailable as i32),
                Some(-1),
            ),
            (
                Some(2),
                "7018".to_string(),
                Some(OccupancyStatus::ManySeatsAvailable as i32),
                Some(-1),
            ),
            (
                Some(3),
                "7746".to_string(),
                Some(OccupancyStatus::FewSeatsAvailable as i32),
                Some(-1),
            ),
            (
                Some(4),
                "7723".to_string(),
                Some(OccupancyStatus::ManySeatsAvailable as i32),
                Some(-1),
            ),
        ]
    );
}
