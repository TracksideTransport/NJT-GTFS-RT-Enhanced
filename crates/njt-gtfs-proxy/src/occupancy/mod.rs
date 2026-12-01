//! Car-level crowding from TrainData station boards.
//!
//! `GET /rail/vehicle-positions.pb` gains `occupancy_status` and, when the car
//! positions are contiguous, `multi_carriage_details`. The source is `CAPACITY`
//! on `getTrainSchedule19Rec`. Polling is off until `NJT_OCCUPANCY=on`.
//!
//! The percentage thresholds and the assumption that `CAR_POSITION` 1 is the
//! front of the train are unverified. See [`EMPTY_MAX_PERCENTAGE`] and
//! [`CRUSHED_MIN_PERCENTAGE`].
//!
//! # Module map
//!
//! - `color` — green, yellow, and red to `OccupancyStatus`.
//! - `parse` — `CAPACITY` JSON to [`TrainReading`].
//! - `merge` — join those readings onto an existing vehicle-position feed.
//! - `hub` — per-station cache and the poll loop.
//!
//! # Examples
//!
//! ```
//! use njt_gtfs_proxy::occupancy::{parse_capacity, OCCUPANCY_HEADER, OCCUPANCY_PASSTHROUGH};
//!
//! assert_eq!(OCCUPANCY_HEADER, "x-njt-occupancy");
//! assert_eq!(OCCUPANCY_PASSTHROUGH, "passthrough");
//! assert!(parse_capacity(br##"{"ITEMS":[]}"##).is_empty());
//! ```

mod color;
mod hub;
mod merge;
mod parse;

pub use color::{map_car, map_train, TrainLoad, CRUSHED_MIN_PERCENTAGE, EMPTY_MAX_PERCENTAGE};
pub use hub::OccupancyHub;
pub use merge::merge_vehicle_positions;
pub use parse::{parse_capacity, parse_created_time, TrainReading};

/// Response header on `GET /rail/vehicle-positions.pb`.
pub const OCCUPANCY_HEADER: &str = "x-njt-occupancy";

/// [`OCCUPANCY_HEADER`] value when at least one vehicle changed.
pub const OCCUPANCY_ADDED: &str = "added";

/// [`OCCUPANCY_HEADER`] value when the upstream bytes were not rewritten.
pub const OCCUPANCY_PASSTHROUGH: &str = "passthrough";

/// Which board loop [`crate::run`] starts.
///
/// Crowding and track boards must not each call `fetch_station_board` for the
/// same station. When crowding is on, its loop owns every board fetch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoardPoller {
    /// Occupancy loop, which also feeds track boards for shared stations.
    Occupancy,
    /// The existing track-only loop.
    Tracks,
    /// Neither feature polls.
    None,
}

/// Picks the single board poller.
///
/// # Arguments
///
/// * `occupancy` — Crowding hub is enabled.
/// * `track_boards` — Track-board hub is enabled.
///
/// # Returns
///
/// [`BoardPoller::Occupancy`] when crowding is on, even if track boards are
/// also on. [`BoardPoller::Tracks`] when only track boards are on.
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
/// use njt_gtfs_proxy::occupancy::OCCUPANCY_ADDED;
///
/// assert_eq!(OCCUPANCY_ADDED, "added");
/// ```
pub(crate) fn board_poller(occupancy: bool, track_boards: bool) -> BoardPoller {
    if occupancy {
        BoardPoller::Occupancy
    } else if track_boards {
        BoardPoller::Tracks
    } else {
        BoardPoller::None
    }
}

#[cfg(test)]
#[allow(clippy::missing_panics_doc, clippy::missing_errors_doc)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use bytes::Bytes;
    use chrono::{TimeZone, Utc};
    use gtfs_realtime::vehicle_position::OccupancyStatus;
    use gtfs_realtime::{
        FeedEntity, FeedHeader, FeedMessage, TripDescriptor, VehicleDescriptor, VehiclePosition,
    };
    use njt_client::{Error, ManualClock};
    use prost::Message;

    use super::hub::{plan_slots, poll_round, BoardFetcher};
    use super::{
        board_poller, parse_capacity, parse_created_time, BoardPoller, OccupancyHub, TrainReading,
    };
    use crate::tracks::{station, ScheduledTrip, StaticIndex, TrackHub};

    const YELLOW_RED_GREY: &str = include_str!("../../fixtures/synthetic-yellow-red-grey.json");

    fn capacity_board(capacity: &str) -> Vec<u8> {
        format!(r##"{{"ITEMS":[{{"CAPACITY":[{capacity}]}}]}}"##).into_bytes()
    }

    fn reading(capacity: &str) -> TrainReading {
        let readings = parse_capacity(&capacity_board(capacity));
        assert_eq!(readings.len(), 1, "{capacity}");
        readings.into_iter().next().expect("reading")
    }

    fn feed(entity_id: &str, vehicle: VehiclePosition) -> Vec<u8> {
        FeedMessage {
            header: FeedHeader {
                gtfs_realtime_version: "2.0".to_string(),
                incrementality: None,
                timestamp: Some(1),
                feed_version: None,
            },
            entity: vec![FeedEntity {
                id: entity_id.to_string(),
                vehicle: Some(vehicle),
                ..FeedEntity::default()
            }],
        }
        .encode_to_vec()
    }

    fn only_vehicle(bytes: &[u8]) -> VehiclePosition {
        FeedMessage::decode(bytes)
            .expect("feed")
            .entity
            .into_iter()
            .next()
            .and_then(|entity| entity.vehicle)
            .expect("vehicle")
    }

    struct Recorder {
        calls: Mutex<Vec<String>>,
        fail: Mutex<bool>,
    }

    impl BoardFetcher for Recorder {
        async fn fetch_station_board<'a>(&'a self, station: &'a str) -> Result<Bytes, Error> {
            self.calls.lock().expect("calls").push(station.to_string());
            if *self.fail.lock().expect("fail") {
                Err(Error::NullBody)
            } else {
                Ok(Bytes::from_static(
                    br##"{"ITEMS":[{"TRAIN_ID":"1","TRACK":"2","SCHED_DEP_DATE":"01-Dec-2026 03:05:25 PM","CAPACITY":[]}]}"##,
                ))
            }
        }
    }

    #[test]
    fn empty_capacity_and_bad_json_yield_nothing() {
        assert!(parse_capacity(br##"{"ITEMS":[{"CAPACITY":[]}]}"##).is_empty());
        assert!(parse_capacity(b"not-json").is_empty());
        assert!(parse_capacity(br##"{"ITEMS":[{"CAPACITY":[null]}]}"##).is_empty());
    }

    #[test]
    fn colours_use_the_unverified_cuts_and_ignore_previous_fields() {
        let empty = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":" #0b6623","CUR_PERCENTAGE":"5","PREV_CAPACITY_COLOR":"#FF0000","PREV_PERCENTAGE":"140"}"##,
        );
        assert_eq!(empty.status, Some(OccupancyStatus::Empty as i32));
        assert_eq!(empty.percentage, Some(5));

        let many = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"6"}"##,
        );
        assert_eq!(
            many.status,
            Some(OccupancyStatus::ManySeatsAvailable as i32)
        );

        let green_without_number = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#0B6623"}"##,
        );
        assert_eq!(
            green_without_number.status,
            Some(OccupancyStatus::ManySeatsAvailable as i32)
        );
        assert_eq!(green_without_number.percentage, None);

        let yellow = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#ffd300","CUR_PERCENTAGE":"200"}"##,
        );
        assert_eq!(
            yellow.status,
            Some(OccupancyStatus::FewSeatsAvailable as i32)
        );
        assert_eq!(yellow.percentage, Some(200));

        let standing = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#FF0000","CUR_PERCENTAGE":"129"}"##,
        );
        assert_eq!(
            standing.status,
            Some(OccupancyStatus::StandingRoomOnly as i32)
        );

        let crushed = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#FF0000","CUR_PERCENTAGE":"130"}"##,
        );
        assert_eq!(
            crushed.status,
            Some(OccupancyStatus::CrushedStandingRoomOnly as i32)
        );

        let red_without_number = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#FF0000"}"##,
        );
        assert_eq!(
            red_without_number.status,
            Some(OccupancyStatus::StandingRoomOnly as i32)
        );

        let grey = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#000000","CUR_PERCENTAGE":"10"}"##,
        );
        assert_eq!(grey.status, None);
        assert_eq!(grey.percentage, None);
    }

    #[test]
    fn cars_are_sorted_and_a_gap_drops_the_list() {
        let sorted = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"10","SECTIONS":[
                {"CUR_PERCENTAGE":"99","CARS":[
                    {"CAR_NO":"C","CAR_POSITION":"3","CAR_REST":true,"CUR_CAPACITY_COLOR":"#FFD300","CUR_PERCENTAGE":"62"},
                    {"CAR_NO":"A","CAR_POSITION":"1","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"0"}
                ]},
                {"CARS":[
                    {"CAR_NO":"B","CAR_POSITION":"2","CUR_CAPACITY_COLOR":"#FF0000","CUR_PERCENTAGE":"121"},
                    {"CAR_NO":"","CAR_POSITION":"9","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"1"}
                ]}
            ]}"##,
        );
        let cars = sorted.carriages.expect("contiguous");
        assert_eq!(
            cars.iter().map(|car| car.id.as_str()).collect::<Vec<_>>(),
            vec!["A", "B", "C"]
        );
        assert_eq!(cars[0].label, "A");
        assert_eq!(cars[0].sequence, 1);
        assert_eq!(cars[0].status, OccupancyStatus::Empty as i32);
        assert_eq!(cars[1].status, OccupancyStatus::StandingRoomOnly as i32);
        assert_eq!(cars[1].percentage, 121);
        assert_eq!(cars[2].status, OccupancyStatus::FewSeatsAvailable as i32);
        assert_eq!(cars[2].label, "C");

        let gapped = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#FF0000","CUR_PERCENTAGE":"10","SECTIONS":[{"CARS":[
                {"CAR_NO":"A","CAR_POSITION":"1","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"1"},
                {"CAR_NO":"C","CAR_POSITION":"3","CUR_CAPACITY_COLOR":"#000000","CUR_PERCENTAGE":"0"}
            ]}]}"##,
        );
        assert!(gapped.carriages.is_none());
        assert_eq!(
            gapped.status,
            Some(OccupancyStatus::StandingRoomOnly as i32)
        );

        let grey_car = reading(
            r##"{"VEHICLE_NO":"1","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#000000","SECTIONS":[{"CARS":[
                {"CAR_NO":"Z","CAR_POSITION":"1","CUR_CAPACITY_COLOR":"#000000","CUR_PERCENTAGE":"4"}
            ]}]}"##,
        );
        let car = &grey_car.carriages.expect("one car")[0];
        assert_eq!(car.status, OccupancyStatus::NoDataAvailable as i32);
        assert_eq!(car.percentage, -1);
        assert_eq!(grey_car.status, None);
    }

    #[test]
    fn synthetic_yellow_red_grey_fixture_keeps_the_train_and_drops_gapped_cars() {
        let value: serde_json::Value = serde_json::from_str(YELLOW_RED_GREY).expect("fixture");
        let note = value["_note"].as_str().expect("note");
        assert!(note.contains("SYNTHETIC"));
        assert!(note.contains("Not an NJ Transit capture"));
        let wrapped = serde_json::json!({ "ITEMS": [value["ITEM"].clone()] });
        let readings = parse_capacity(&serde_json::to_vec(&wrapped).expect("json"));
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].vehicle_no, "3154");
        assert_eq!(readings[0].percentage, Some(118));
        assert_eq!(
            readings[0].status,
            Some(OccupancyStatus::StandingRoomOnly as i32)
        );
        assert!(readings[0].carriages.is_none());
    }

    #[test]
    fn created_time_is_eastern_and_handles_dst() {
        assert_eq!(
            parse_created_time("01-Dec-2026 03:05:25 PM"),
            Some(Utc.with_ymd_and_hms(2026, 12, 1, 20, 5, 25).unwrap())
        );
        assert_eq!(
            parse_created_time("01-Nov-2026 01:30:00 AM"),
            Some(Utc.with_ymd_and_hms(2026, 11, 1, 5, 30, 0).unwrap())
        );
        assert!(parse_created_time("08-Mar-2026 02:30:00 AM").is_none());
    }

    #[test]
    fn stale_readings_drop_and_the_boundary_is_kept() {
        let created = Utc.with_ymd_and_hms(2026, 12, 1, 20, 5, 25).unwrap();
        let clock = Arc::new(ManualClock::new(created));
        let hub = OccupancyHub::new(
            false,
            Vec::new(),
            Duration::from_secs(180),
            Duration::from_secs(1200),
            None,
            clock.clone(),
        );
        hub.store_board(
            "SE",
            &capacity_board(
                r##"{"VEHICLE_NO":"3154","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"3"}"##,
            ),
        );
        assert_eq!(hub.train_count(), 1);
        clock.set(Utc.with_ymd_and_hms(2026, 12, 1, 20, 25, 25).unwrap());
        assert_eq!(hub.train_count(), 1);
        clock.set(Utc.with_ymd_and_hms(2026, 12, 1, 20, 25, 26).unwrap());
        assert_eq!(hub.train_count(), 0);
        assert!(hub.last_success().is_some());
    }

    #[test]
    fn the_newer_station_replaces_the_same_train() {
        let clock = Arc::new(ManualClock::new(
            Utc.with_ymd_and_hms(2026, 12, 1, 20, 30, 0).unwrap(),
        ));
        let hub = OccupancyHub::new(
            false,
            Vec::new(),
            Duration::from_secs(180),
            Duration::from_secs(3600),
            None,
            clock,
        );
        hub.store_board(
            "SE",
            &capacity_board(
                r##"{"VEHICLE_NO":"03154","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"3"}"##,
            ),
        );
        hub.store_board(
            "NP",
            &capacity_board(
                r##"{"VEHICLE_NO":"3154","CREATED_TIME":"01-Dec-2026 03:20:25 PM","CUR_CAPACITY_COLOR":"#FF0000","CUR_PERCENTAGE":"140"}"##,
            ),
        );
        let fresh = hub.fresh();
        assert_eq!(fresh.len(), 1);
        assert_eq!(
            fresh[0].status,
            Some(OccupancyStatus::CrushedStandingRoomOnly as i32)
        );
    }

    #[test]
    fn merge_matches_train_numbers_and_refuses_to_invent_or_overwrite() {
        let train = reading(
            r##"{"VEHICLE_NO":"3154","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"3","SECTIONS":[{"CARS":[
                {"CAR_NO":"A","CAR_POSITION":"1","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"0"},
                {"CAR_NO":"B","CAR_POSITION":"2","CUR_CAPACITY_COLOR":"#FFD300","CUR_PERCENTAGE":"40"}
            ]}]}"##,
        );
        let index = StaticIndex::default();
        let readings = [train];

        assert!(super::merge_vehicle_positions(b"not-a-feed", &readings, &index).is_none());
        let unmatched = feed("9999", VehiclePosition::default());
        assert!(super::merge_vehicle_positions(&unmatched, &readings, &index).is_none());

        let matched = super::merge_vehicle_positions(
            &feed("03154", VehiclePosition::default()),
            &readings,
            &index,
        )
        .expect("matched");
        let vehicle = only_vehicle(&matched);
        assert_eq!(
            vehicle.occupancy_status,
            Some(OccupancyStatus::Empty as i32)
        );
        assert_eq!(vehicle.occupancy_percentage, Some(3));
        assert_eq!(vehicle.multi_carriage_details.len(), 2);
        assert_eq!(vehicle.multi_carriage_details[0].id.as_deref(), Some("A"));
        assert_eq!(
            vehicle.multi_carriage_details[0].label.as_deref(),
            Some("A")
        );
        assert_eq!(vehicle.multi_carriage_details[0].carriage_sequence, Some(1));
        assert_eq!(
            vehicle.multi_carriage_details[1].occupancy_percentage,
            Some(40)
        );

        let by_label = VehiclePosition {
            vehicle: Some(VehicleDescriptor {
                label: Some("3154".to_string()),
                ..VehicleDescriptor::default()
            }),
            ..VehiclePosition::default()
        };
        assert!(
            super::merge_vehicle_positions(&feed("entity", by_label), &readings, &index).is_some()
        );

        let indexed = StaticIndex {
            trips: vec![ScheduledTrip {
                trip_id: "9".to_string(),
                service_id: "1".to_string(),
                train: "3154".to_string(),
            }],
            ..StaticIndex::default()
        };
        let by_trip = VehiclePosition {
            trip: Some(TripDescriptor {
                trip_id: Some("9".to_string()),
                ..TripDescriptor::default()
            }),
            ..VehiclePosition::default()
        };
        assert!(
            super::merge_vehicle_positions(&feed("entity", by_trip), &readings, &indexed).is_some()
        );

        let raw_trip_id = VehiclePosition {
            trip: Some(TripDescriptor {
                trip_id: Some("3154".to_string()),
                ..TripDescriptor::default()
            }),
            ..VehiclePosition::default()
        };
        assert!(
            super::merge_vehicle_positions(&feed("entity", raw_trip_id), &readings, &index)
                .is_none()
        );

        let occupied = VehiclePosition {
            occupancy_status: Some(OccupancyStatus::Full as i32),
            ..VehiclePosition::default()
        };
        assert!(
            super::merge_vehicle_positions(&feed("3154", occupied), &readings, &index).is_none()
        );
    }

    #[test]
    fn crowding_owns_the_board_poll_when_both_features_are_on() {
        assert_eq!(board_poller(true, true), BoardPoller::Occupancy);
        assert_eq!(board_poller(false, true), BoardPoller::Tracks);
        assert_eq!(board_poller(false, false), BoardPoller::None);
    }

    #[test]
    fn a_shared_station_is_planned_once() {
        let se = station("SE").expect("se");
        let ny = station("NY").expect("ny");
        let slots = plan_slots(
            &[se],
            Duration::from_secs(180),
            &[se, ny],
            Duration::from_secs(600),
            true,
        );
        assert_eq!(slots.len(), 2);
        assert!(slots[0].feed_occupancy && slots[0].feed_tracks);
        assert_eq!(slots[0].every, Duration::from_secs(180));
        assert!(slots[1].feed_tracks && !slots[1].feed_occupancy);
        assert_eq!(slots[1].every, Duration::from_secs(600));
        assert_eq!(
            plan_slots(
                &[se],
                Duration::from_secs(180),
                &[se],
                Duration::from_secs(600),
                false
            )
            .len(),
            1
        );
    }

    #[tokio::test]
    async fn the_poll_round_calls_only_fetch_station_board() {
        let se = station("SE").expect("se");
        let ny = station("NY").expect("ny");
        let slots = plan_slots(
            &[se],
            Duration::from_secs(180),
            &[se, ny],
            Duration::from_secs(600),
            true,
        );
        let recorder = Recorder {
            calls: Mutex::new(Vec::new()),
            fail: Mutex::new(false),
        };
        let clock = Arc::new(njt_client::SystemClock);
        let tracks = TrackHub::new(
            true,
            true,
            vec![se, ny],
            Duration::from_secs(600),
            None,
            clock.clone(),
        );
        let occupancy = OccupancyHub::new(
            false,
            vec![se],
            Duration::from_secs(180),
            Duration::from_secs(1200),
            None,
            clock,
        );
        poll_round(&recorder, &slots, &tracks, &occupancy).await;
        assert_eq!(
            recorder.calls.lock().expect("calls").as_slice(),
            ["SE", "NY"]
        );

        *recorder.fail.lock().expect("fail") = true;
        poll_round(&recorder, &slots, &tracks, &occupancy).await;
        assert_eq!(recorder.calls.lock().expect("calls").len(), 4);
        assert!(occupancy.last_success().is_some());
    }

    struct Scripted {
        calls: Mutex<Vec<String>>,
        step: Mutex<u32>,
        body: Bytes,
    }

    impl BoardFetcher for Scripted {
        async fn fetch_station_board<'a>(&'a self, station: &'a str) -> Result<Bytes, Error> {
            self.calls.lock().expect("calls").push(station.to_string());
            let step = {
                let mut step = self.step.lock().expect("step");
                let current = *step;
                *step += 1;
                current
            };
            if step == 0 {
                Ok(self.body.clone())
            } else {
                Err(Error::NullBody)
            }
        }
    }

    #[tokio::test]
    async fn a_failed_poll_keeps_the_previous_reading() {
        let se = station("SE").expect("se");
        let clock = Arc::new(ManualClock::new(
            Utc.with_ymd_and_hms(2026, 12, 1, 20, 10, 0).unwrap(),
        ));
        let tracks = TrackHub::new(
            true,
            false,
            Vec::new(),
            Duration::from_secs(600),
            None,
            clock.clone(),
        );
        let occupancy = OccupancyHub::new(
            false,
            vec![se],
            Duration::from_secs(180),
            Duration::from_secs(1200),
            None,
            clock,
        );
        let body = capacity_board(
            r##"{"VEHICLE_NO":"42","CREATED_TIME":"01-Dec-2026 03:05:25 PM","CUR_CAPACITY_COLOR":"#0B6623","CUR_PERCENTAGE":"4"}"##,
        );
        let scripted = Scripted {
            calls: Mutex::new(Vec::new()),
            step: Mutex::new(0),
            body: Bytes::from(body),
        };
        let slots = plan_slots(
            &[se],
            Duration::from_secs(180),
            &[],
            Duration::from_secs(600),
            false,
        );
        poll_round(&scripted, &slots, &tracks, &occupancy).await;
        assert_eq!(occupancy.train_count(), 1);
        poll_round(&scripted, &slots, &tracks, &occupancy).await;
        assert_eq!(
            scripted.calls.lock().expect("calls").as_slice(),
            ["SE", "SE"]
        );
        assert_eq!(occupancy.train_count(), 1);
        assert_eq!(
            occupancy.fresh()[0].status,
            Some(OccupancyStatus::Empty as i32)
        );
    }
}
