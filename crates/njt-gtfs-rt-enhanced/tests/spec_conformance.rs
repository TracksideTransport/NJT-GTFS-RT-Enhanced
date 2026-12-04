//! GTFS and GTFS-Realtime spec checks on the proxy's enriched rail output.
//!
//! **Every input here is SYNTHETIC.** The upstream zip, trip updates, and
//! vehicle positions are written by hand in this file. The crowding boards are
//! the synthetic fixtures under `docs/fixtures/` and `fixtures/`. Stop ids,
//! stop codes, and train numbers follow the public shapes the proxy already
//! keys on, so the enrichments fire. None of it is an NJ Transit capture, and
//! nothing here contacts NJ Transit: the router talks to a local mock.
//!
//! The router builds `GET /rail/gtfs.zip` and `GET /rail/trip-updates.pb` the
//! way it does in production: fares, platform stops, `stop_areas.txt`,
//! `wheelchair_boarding`, `assigned_stop_id`, and `trip_id` fill.
//! `GET /rail/vehicle-positions.pb` adds crowding through
//! [`merge_vehicle_positions`], the function `OccupancyHub::apply` calls, with
//! the fixtures as board bodies.
//!
//! # Module map
//!
//! - [`synthetic_upstream_zip`] — the hand-written upstream rail GTFS zip.
//! - [`synthetic_trip_updates`] — upstream trip updates with `Track:` headsigns.
//! - [`synthetic_vehicle_positions`] — upstream vehicle positions without crowding.
//! - [`build`] — runs everything through the proxy and returns [`Served`].
//! - [`StaticStops`] — the served `stops.txt` and `trips.txt` the checks read.
//! - The `#[test]` functions check the rules third-party GTFS frontends rely on.
//!
//! # Running the MobilityData validators
//!
//! Set `NJT_SPEC_OUTPUT_DIR` and the
//! [`writes_outputs_for_the_mobilitydata_validators`] test writes `gtfs.zip` and
//! the realtime files there. `scripts/validate_spec.sh` does that and then runs
//! both validators.
//!
//! # Examples
//!
//! ```text
//! NJT_SPEC_OUTPUT_DIR=target/spec cargo test -p njt-gtfs-rt-enhanced --test spec_conformance --locked
//! scripts/validate_spec.sh
//! ```

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::America::New_York;
use gtfs_realtime::feed_header::Incrementality;
use gtfs_realtime::trip_descriptor::ScheduleRelationship;
use gtfs_realtime::trip_update::stop_time_update::StopTimeProperties;
use gtfs_realtime::trip_update::{StopTimeEvent, StopTimeUpdate};
use gtfs_realtime::{
    FeedEntity, FeedHeader, FeedMessage, Position, TripDescriptor, TripUpdate, VehicleDescriptor,
    VehiclePosition,
};
use http_body_util::BodyExt;
use njt_client::ManualClock;
use njt_gtfs_rt_enhanced::occupancy::{merge_vehicle_positions, parse_capacity};
use njt_gtfs_rt_enhanced::tracks::StaticIndex;
use njt_gtfs_rt_enhanced::Config;
use prost::Message;
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Environment variable naming the directory the validator inputs are written to.
const OUTPUT_DIR_VAR: &str = "NJT_SPEC_OUTPUT_DIR";

/// Synthetic service date of every trip update and vehicle position, `YYYYMMDD`.
const SERVICE_DATE: &str = "20261203";

/// `TripDescriptor.ScheduleRelationship.ADDED`.
///
/// The spec deprecates `ADDED`, so the generated enum warns on use. NJ Transit
/// still sends it for extra trips, so the synthetic feed does too.
const ADDED: i32 = 1;

/// Synthetic crowding boards: file name for the validator, then the JSON body.
const BOARDS: &[(&str, &str)] = &[
    (
        "gapped-and-duplicate-positions",
        include_str!("../../../docs/fixtures/synthetic-gapped-and-duplicate-positions.json"),
    ),
    (
        "colour-observed-ranges",
        include_str!("../../../docs/fixtures/synthetic-colour-observed-ranges.json"),
    ),
    (
        "yellow-red-grey",
        include_str!("../fixtures/synthetic-yellow-red-grey.json"),
    ),
];

/// Synthetic stations: `stop_id`, `stop_code`, `stop_name`, latitude, longitude.
///
/// Ids and codes match the proxy's track catalog and checked-in fare and
/// accessibility tables. Coordinates are rounded public station locations.
const STOPS: &[(&str, &str, &str, f64, f64)] = &[
    ("105", "NY", "NEW YORK PENN STATION", 40.7506, -73.9935),
    ("38187", "SE", "SECAUCUS UPPER LEVEL", 40.7612, -74.0758),
    ("38174", "TS", "SECAUCUS LOWER LEVEL", 40.7609, -74.0761),
    ("107", "NP", "NEWARK PENN STATION", 40.7342, -74.1646),
    ("83", "MP", "METROPARK", 40.5683, -74.3294),
    ("148", "TR", "TRENTON TRANSIT CENTER", 40.2185, -74.7539),
    ("11", "AV", "AVENEL", 40.5776, -74.2775),
    ("63", "HB", "HOBOKEN", 40.7348, -74.0280),
    ("106", "ND", "NEWARK BROAD ST", 40.7476, -74.1719),
    ("145", "ST", "SUMMIT", 40.7165, -74.3578),
    (
        "26326",
        "",
        "PENN STATION LIGHT RAIL DEPARTURE",
        40.7339,
        -74.1641,
    ),
    (
        "6900",
        "",
        "MILITARY PARK LIGHT RAIL STATION",
        40.7413,
        -74.1714,
    ),
];

/// Synthetic routes: `route_id`, `route_short_name`, `route_long_name`, `route_type`.
const ROUTES: &[(&str, &str, &str, &str)] = &[
    ("10", "NEC", "Northeast Corridor", "2"),
    ("9", "NJCL", "North Jersey Coast Line", "2"),
    ("6", "MNE", "Morris and Essex Line", "2"),
    ("5", "MNBN", "Main Line", "2"),
    ("13", "NLR", "Newark Light Rail", "0"),
];

/// Stops and minutes after departure, New York to Trenton.
const NEC_SOUTH: &[(&str, u32)] = &[
    ("105", 0),
    ("38187", 8),
    ("107", 18),
    ("83", 38),
    ("148", 73),
];

/// Stops and minutes after departure, Trenton to New York.
const NEC_NORTH: &[(&str, u32)] = &[
    ("148", 0),
    ("83", 35),
    ("107", 55),
    ("38187", 65),
    ("105", 73),
];

/// Stops and minutes after departure, New York to Avenel.
const NJCL_SOUTH: &[(&str, u32)] = &[("105", 0), ("38187", 8), ("107", 18), ("11", 40)];

/// Stops and minutes after departure, Hoboken to Summit.
const MNE_WEST: &[(&str, u32)] = &[("63", 0), ("106", 14), ("145", 35)];

/// Stops and minutes after departure, Hoboken to Secaucus Lower Level.
const MNBN_NORTH: &[(&str, u32)] = &[("63", 0), ("38174", 7)];

/// Stops and minutes after departure on Newark Light Rail.
const NLR_NORTH: &[(&str, u32)] = &[("26326", 0), ("6900", 4)];

/// One synthetic scheduled trip.
struct SyntheticTrip {
    /// `trips.trip_id`.
    trip_id: &'static str,
    /// `trips.route_id`.
    route_id: &'static str,
    /// `trips.trip_short_name`, the train number. Empty for light rail.
    train: &'static str,
    /// `trips.trip_headsign`.
    headsign: &'static str,
    /// `trips.direction_id`.
    direction: u8,
    /// First departure, minutes after midnight.
    start: u32,
    /// Stops and minutes after `start`.
    pattern: &'static [(&'static str, u32)],
}

/// Every synthetic trip. Train numbers cover the trip-update and crowding cases.
const TRIPS: &[SyntheticTrip] = &[
    SyntheticTrip {
        trip_id: "1001",
        route_id: "10",
        train: "3846",
        headsign: "TRENTON",
        direction: 0,
        start: 17 * 60 + 10,
        pattern: NEC_SOUTH,
    },
    SyntheticTrip {
        trip_id: "1002",
        route_id: "10",
        train: "3855",
        headsign: "NEW YORK",
        direction: 1,
        start: 16 * 60 + 20,
        pattern: NEC_NORTH,
    },
    SyntheticTrip {
        trip_id: "1003",
        route_id: "10",
        train: "3154",
        headsign: "NEW YORK",
        direction: 1,
        start: 15 * 60,
        pattern: NEC_NORTH,
    },
    SyntheticTrip {
        trip_id: "1004",
        route_id: "10",
        train: "66",
        headsign: "NEW YORK",
        direction: 1,
        start: 16 * 60,
        pattern: NEC_NORTH,
    },
    SyntheticTrip {
        trip_id: "1005",
        route_id: "10",
        train: "1625",
        headsign: "TRENTON",
        direction: 0,
        start: 16 * 60 + 30,
        pattern: NEC_SOUTH,
    },
    SyntheticTrip {
        trip_id: "1006",
        route_id: "10",
        train: "1165",
        headsign: "NEW YORK",
        direction: 1,
        start: 16 * 60 + 40,
        pattern: NEC_NORTH,
    },
    SyntheticTrip {
        trip_id: "1007",
        route_id: "10",
        train: "1122",
        headsign: "TRENTON",
        direction: 0,
        start: 16 * 60 + 50,
        pattern: NEC_SOUTH,
    },
    SyntheticTrip {
        trip_id: "1008",
        route_id: "10",
        train: "6242",
        headsign: "NEW YORK",
        direction: 1,
        start: 16 * 60 + 10,
        pattern: NEC_NORTH,
    },
    SyntheticTrip {
        trip_id: "1009",
        route_id: "10",
        train: "1632",
        headsign: "TRENTON",
        direction: 0,
        start: 16 * 60 + 35,
        pattern: NEC_SOUTH,
    },
    SyntheticTrip {
        trip_id: "2001",
        route_id: "9",
        train: "3247",
        headsign: "AVENEL",
        direction: 0,
        start: 17 * 60 + 5,
        pattern: NJCL_SOUTH,
    },
    SyntheticTrip {
        trip_id: "3001",
        route_id: "6",
        train: "6631",
        headsign: "SUMMIT",
        direction: 0,
        start: 17 * 60,
        pattern: MNE_WEST,
    },
    SyntheticTrip {
        trip_id: "4001",
        route_id: "5",
        train: "1150",
        headsign: "SECAUCUS LOWER LEVEL",
        direction: 0,
        start: 17 * 60 + 2,
        pattern: MNBN_NORTH,
    },
    SyntheticTrip {
        trip_id: "5001",
        route_id: "13",
        train: "",
        headsign: "MILITARY PARK",
        direction: 0,
        start: 17 * 60,
        pattern: NLR_NORTH,
    },
];

/// One synthetic trip update: which trip, how upstream sends it, and its headsigns.
struct SyntheticUpdate {
    /// Trip in [`TRIPS`] this update describes.
    trip_id: &'static str,
    /// Whether upstream leaves `trip_id` blank so the proxy must fill it.
    blank_trip_id: bool,
    /// Upstream `stop_headsign` by stop id. Stops not listed get no update.
    headsigns: &'static [(&'static str, &'static str)],
    /// Seconds late at every listed stop.
    delay: i32,
}

/// The track-headsign cases: plain, lettered, translated, `Single`, and unknown tracks.
const UPDATES: &[SyntheticUpdate] = &[
    SyntheticUpdate {
        trip_id: "1001",
        blank_trip_id: true,
        headsigns: &[
            ("105", "Track:11"),
            ("38187", "Track:3"),
            ("107", "Track:A"),
        ],
        delay: 60,
    },
    SyntheticUpdate {
        trip_id: "1002",
        blank_trip_id: false,
        headsigns: &[
            ("107", "Track:1"),
            ("38187", "Track:B"),
            ("105", "Track:99"),
        ],
        delay: 120,
    },
    SyntheticUpdate {
        trip_id: "1007",
        blank_trip_id: false,
        headsigns: &[("107", "Track:H"), ("83", "Track:2"), ("148", "Track:5")],
        delay: 0,
    },
    SyntheticUpdate {
        trip_id: "2001",
        blank_trip_id: true,
        headsigns: &[("105", "Track:1"), ("107", "Track:4"), ("11", "Track:1")],
        delay: 30,
    },
    SyntheticUpdate {
        trip_id: "3001",
        blank_trip_id: false,
        headsigns: &[
            ("63", "Track:5"),
            ("106", "Track:2"),
            ("145", "Track:Single"),
        ],
        delay: 0,
    },
    SyntheticUpdate {
        trip_id: "4001",
        blank_trip_id: false,
        headsigns: &[("38174", "Track:1")],
        delay: 0,
    },
];

/// What the proxy served for the synthetic inputs.
struct Served {
    /// `GET /rail/gtfs.zip`.
    gtfs: Vec<u8>,
    /// `GET /rail/trip-updates.pb`.
    trip_updates: Vec<u8>,
    /// Vehicle positions with crowding, one per entry in [`BOARDS`].
    vehicle_positions: Vec<(&'static str, Vec<u8>)>,
}

/// Rows of the served static zip that the realtime checks look up.
struct StaticStops {
    /// `stop_id` to `(location_type, parent_station)`.
    stops: HashMap<String, (String, String)>,
    /// Every `trips.trip_id`.
    trips: HashSet<String>,
}

impl StaticStops {
    /// Reads `stops.txt` and `trips.txt` from a served zip.
    ///
    /// # Arguments
    ///
    /// * `zip` — The served `/rail/gtfs.zip`.
    ///
    /// # Returns
    ///
    /// The stop and trip lookups.
    ///
    /// # Errors
    ///
    /// This function does not return an error.
    ///
    /// # Panics
    ///
    /// Panics when the zip, either file, or a needed column is missing.
    ///
    /// # Examples
    ///
    /// See [`assigned_stop_ids_exist_and_share_the_scheduled_station`].
    fn from_zip(zip: &[u8]) -> Self {
        let stops_csv = read_named(zip, "stops.txt");
        let mut reader = csv::Reader::from_reader(stops_csv.as_bytes());
        let header = reader.headers().expect("stops header").clone();
        let col = |name: &str| header.iter().position(|value| value == name);
        let id = col("stop_id").expect("stop_id");
        let location = col("location_type");
        let parent = col("parent_station");
        let mut stops = HashMap::new();
        for row in reader.records() {
            let row = row.expect("stops row");
            let field = |index: Option<usize>| {
                index
                    .and_then(|index| row.get(index))
                    .unwrap_or("")
                    .to_string()
            };
            stops.insert(
                row.get(id).unwrap_or("").to_string(),
                (field(location), field(parent)),
            );
        }
        let trips_csv = read_named(zip, "trips.txt");
        let mut reader = csv::Reader::from_reader(trips_csv.as_bytes());
        let header = reader.headers().expect("trips header").clone();
        let id = header
            .iter()
            .position(|value| value == "trip_id")
            .expect("trip_id");
        let trips = reader
            .records()
            .map(|row| row.expect("trips row").get(id).unwrap_or("").to_string())
            .collect();
        Self { stops, trips }
    }
}

/// The instant the synthetic feeds describe: 17:05 in New York on [`SERVICE_DATE`].
///
/// # Arguments
///
/// This function takes no arguments.
///
/// # Returns
///
/// 2026-12-03 22:05:00 UTC.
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
/// See [`build`].
fn feed_time() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 3, 22, 5, 0).unwrap()
}

/// Formats minutes after midnight as GTFS `HH:MM:SS`.
///
/// # Arguments
///
/// * `minutes` — Minutes after midnight. Values past 24 hours keep counting.
///
/// # Returns
///
/// The GTFS time text.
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
/// See [`synthetic_upstream_zip`].
fn gtfs_time(minutes: u32) -> String {
    format!("{:02}:{:02}:00", minutes / 60, minutes % 60)
}

/// POSIX seconds for minutes after midnight on [`SERVICE_DATE`] in New York.
///
/// # Arguments
///
/// * `minutes` — Minutes after local midnight.
///
/// # Returns
///
/// POSIX seconds.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics if local midnight on the service date is ambiguous, which it is not.
///
/// # Examples
///
/// See [`synthetic_trip_updates`].
fn service_seconds(minutes: u32) -> i64 {
    let midnight = New_York
        .with_ymd_and_hms(2026, 12, 3, 0, 0, 0)
        .single()
        .expect("midnight");
    midnight.timestamp() + i64::from(minutes) * 60
}

/// Looks up a synthetic trip by id.
///
/// # Arguments
///
/// * `trip_id` — A `trips.trip_id` in [`TRIPS`].
///
/// # Returns
///
/// The trip.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when `trip_id` is not in [`TRIPS`].
///
/// # Examples
///
/// See [`synthetic_trip_updates`].
fn trip(trip_id: &str) -> &'static SyntheticTrip {
    TRIPS
        .iter()
        .find(|trip| trip.trip_id == trip_id)
        .unwrap_or_else(|| panic!("no synthetic trip {trip_id}"))
}

/// Writes the hand-made upstream rail GTFS zip.
///
/// It has the files the NJ Transit rail feed has (`agency`, `stops`, `routes`,
/// `trips`, `stop_times`, `calendar_dates`) plus a `feed_info.txt` that says it
/// is synthetic. Service runs every day of December 2026.
///
/// # Arguments
///
/// This function takes no arguments.
///
/// # Returns
///
/// Zip bytes.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics if the in-memory zip cannot be written.
///
/// # Examples
///
/// See [`build`].
fn synthetic_upstream_zip() -> Vec<u8> {
    let agency = "agency_id,agency_name,agency_url,agency_timezone,agency_lang\n\
NJT,NJ TRANSIT,https://www.njtransit.com,America/New_York,en\n"
        .to_string();
    let feed_info = "feed_publisher_name,feed_publisher_url,feed_lang,feed_start_date,feed_end_date,feed_version\n\
SYNTHETIC test fixture - not NJ Transit data,https://github.com/TracksideTransport/NJT-GTFS-RT-Enhanced,en,20261201,20261231,synthetic-1\n"
        .to_string();
    let mut stops =
        String::from("stop_id,stop_code,stop_name,stop_desc,stop_lat,stop_lon,zone_id\n");
    for (id, code, name, lat, lon) in STOPS {
        stops.push_str(&format!("{id},{code},{name},,{lat},{lon},{id}\n"));
    }
    let mut routes = String::from(
        "route_id,agency_id,route_short_name,route_long_name,route_type,route_color,route_text_color\n",
    );
    for (id, short, long, kind) in ROUTES {
        routes.push_str(&format!("{id},NJT,{short},{long},{kind},EF3E42,FFFFFF\n"));
    }
    let mut trips = String::from(
        "route_id,service_id,trip_id,trip_headsign,direction_id,block_id,trip_short_name\n",
    );
    let mut stop_times = String::from(
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence,pickup_type,drop_off_type\n",
    );
    for trip in TRIPS {
        trips.push_str(&format!(
            "{},1,{},{},{},{},{}\n",
            trip.route_id, trip.trip_id, trip.headsign, trip.direction, trip.train, trip.train
        ));
        for (sequence, (stop_id, offset)) in trip.pattern.iter().enumerate() {
            let time = gtfs_time(trip.start + offset);
            stop_times.push_str(&format!(
                "{},{time},{time},{stop_id},{},0,0\n",
                trip.trip_id,
                sequence + 1
            ));
        }
    }
    let mut dates = String::from("service_id,date,exception_type\n");
    for day in 1..=31 {
        dates.push_str(&format!("1,202612{day:02},1\n"));
    }
    let files = [
        ("agency.txt", agency),
        ("feed_info.txt", feed_info),
        ("stops.txt", stops),
        ("routes.txt", routes),
        ("trips.txt", trips),
        ("stop_times.txt", stop_times),
        ("calendar_dates.txt", dates),
    ];
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, contents) in files {
        writer.start_file(name, options).expect("start file");
        writer.write_all(contents.as_bytes()).expect("write file");
    }
    writer.finish().expect("finish zip").into_inner()
}

/// A full-dataset feed header at `timestamp`.
///
/// # Arguments
///
/// * `timestamp` — POSIX seconds.
///
/// # Returns
///
/// A GTFS-Realtime 2.0 header.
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
/// See [`synthetic_trip_updates`].
fn header(timestamp: i64) -> FeedHeader {
    FeedHeader {
        gtfs_realtime_version: "2.0".to_string(),
        incrementality: Some(Incrementality::FullDataset as i32),
        timestamp: Some(u64::try_from(timestamp).expect("positive")),
        feed_version: None,
    }
}

/// Writes upstream trip updates that carry tracks only in `stop_headsign`.
///
/// Updates listed as `blank_trip_id` have no `trip_id` and are marked `ADDED`,
/// with the train number as the entity id, the way the proxy's docs describe
/// NJ Transit's extra trips.
///
/// # Arguments
///
/// This function takes no arguments.
///
/// # Returns
///
/// Protobuf bytes.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when [`UPDATES`] names a trip or stop that [`TRIPS`] lacks.
///
/// # Examples
///
/// See [`build`].
fn synthetic_trip_updates() -> Vec<u8> {
    let now = feed_time().timestamp();
    let entity = UPDATES
        .iter()
        .map(|update| {
            let trip = trip(update.trip_id);
            let stop_time_update = trip
                .pattern
                .iter()
                .enumerate()
                .filter_map(|(index, (stop_id, offset))| {
                    let headsign = update
                        .headsigns
                        .iter()
                        .find(|(listed, _)| listed == stop_id)?
                        .1;
                    let event = StopTimeEvent {
                        delay: Some(update.delay),
                        time: Some(service_seconds(trip.start + offset) + i64::from(update.delay)),
                        ..StopTimeEvent::default()
                    };
                    Some(StopTimeUpdate {
                        stop_sequence: Some(u32::try_from(index + 1).expect("sequence")),
                        stop_id: Some((*stop_id).to_string()),
                        arrival: (index > 0).then_some(event),
                        departure: (index + 1 < trip.pattern.len()).then_some(event),
                        stop_time_properties: Some(StopTimeProperties {
                            stop_headsign: Some(headsign.to_string()),
                            ..StopTimeProperties::default()
                        }),
                        ..StopTimeUpdate::default()
                    })
                })
                .collect();
            let (trip_id, relationship) = if update.blank_trip_id {
                (None, ADDED)
            } else {
                (
                    Some(trip.trip_id.to_string()),
                    ScheduleRelationship::Scheduled as i32,
                )
            };
            FeedEntity {
                id: trip.train.to_string(),
                trip_update: Some(TripUpdate {
                    trip: TripDescriptor {
                        trip_id,
                        route_id: Some(trip.route_id.to_string()),
                        direction_id: Some(u32::from(trip.direction)),
                        start_time: Some(gtfs_time(trip.start)),
                        start_date: Some(SERVICE_DATE.to_string()),
                        schedule_relationship: Some(relationship),
                        ..TripDescriptor::default()
                    },
                    stop_time_update,
                    timestamp: Some(u64::try_from(now - 20).expect("positive")),
                    ..TripUpdate::default()
                }),
                ..FeedEntity::default()
            }
        })
        .collect();
    FeedMessage {
        header: header(now),
        entity,
    }
    .encode_to_vec()
}

/// Writes upstream vehicle positions for every train a crowding board names.
///
/// Positions sit between Newark Penn and Metropark. Upstream sends no
/// crowding, so the proxy adds all of it.
///
/// # Arguments
///
/// * `timestamp` — Header time, POSIX seconds.
///
/// # Returns
///
/// Protobuf bytes.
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
/// See [`build`].
fn synthetic_vehicle_positions(timestamp: i64) -> Vec<u8> {
    let entity = TRIPS
        .iter()
        .filter(|trip| trip.route_id == "10" && trip.trip_id != "1001" && trip.trip_id != "1002")
        .enumerate()
        .map(|(index, trip)| {
            let step = f32::from(u8::try_from(index).expect("few trips")) * 0.01;
            FeedEntity {
                id: trip.train.to_string(),
                vehicle: Some(VehiclePosition {
                    trip: Some(TripDescriptor {
                        trip_id: Some(trip.trip_id.to_string()),
                        route_id: Some(trip.route_id.to_string()),
                        direction_id: Some(u32::from(trip.direction)),
                        start_time: Some(gtfs_time(trip.start)),
                        start_date: Some(SERVICE_DATE.to_string()),
                        schedule_relationship: Some(ScheduleRelationship::Scheduled as i32),
                        ..TripDescriptor::default()
                    }),
                    vehicle: Some(VehicleDescriptor {
                        id: Some(trip.train.to_string()),
                        label: Some(trip.train.to_string()),
                        ..VehicleDescriptor::default()
                    }),
                    position: Some(Position {
                        latitude: 40.65 - step,
                        longitude: -74.25 + step,
                        ..Position::default()
                    }),
                    timestamp: Some(u64::try_from(timestamp - 15).expect("positive")),
                    ..VehiclePosition::default()
                }),
                ..FeedEntity::default()
            }
        })
        .collect();
    FeedMessage {
        header: header(timestamp),
        entity,
    }
    .encode_to_vec()
}

/// Reads one file from a zip as text.
///
/// # Arguments
///
/// * `zip` — Zip bytes.
/// * `name` — Entry name.
///
/// # Returns
///
/// The entry's text.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when the zip or entry is missing or not UTF-8.
///
/// # Examples
///
/// See [`StaticStops::from_zip`].
fn read_named(zip: &[u8], name: &str) -> String {
    let mut archive = ZipArchive::new(Cursor::new(zip)).expect("zip");
    let mut file = archive.by_name(name).unwrap_or_else(|_| panic!("{name}"));
    let mut text = String::new();
    file.read_to_string(&mut text).expect("utf-8");
    text
}

/// Sends `GET uri` to the router and returns the body.
///
/// # Arguments
///
/// * `router` — The proxy router.
/// * `uri` — Request path.
///
/// # Returns
///
/// The response body.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when the request fails or the status is not 200.
///
/// # Examples
///
/// See [`build`].
async fn get(router: axum::Router, uri: &str) -> Vec<u8> {
    let response = router
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec()
}

/// Runs the synthetic inputs through the proxy.
///
/// A local mock stands in for the rail API. The router uses its defaults, so
/// fares and tracks are on, and a manual clock pinned to [`feed_time`].
///
/// # Arguments
///
/// This function takes no arguments.
///
/// # Returns
///
/// The served static zip, trip updates, and crowded vehicle positions.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when the router cannot be built or a feed is not served.
///
/// # Examples
///
/// See [`writes_outputs_for_the_mobilitydata_validators`].
async fn build() -> Served {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/GTFSRT/getToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Authenticated": "True",
            "UserToken": "placeholder-token"
        })))
        .mount(&server)
        .await;
    Mock::given(path("/api/GTFSRT/getGTFS"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(synthetic_upstream_zip()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/GTFSRT/getTripUpdates"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(synthetic_trip_updates()))
        .mount(&server)
        .await;
    let clock = Arc::new(ManualClock::new(feed_time()));
    let router = Config::from_vars([
        ("NJT_ENV", "test"),
        ("NJT_RAIL_USERNAME", "username"),
        ("NJT_RAIL_PASSWORD", "password"),
        ("NJT_RAIL_BASE_URL", server.uri().as_str()),
    ])
    .expect("config")
    .router_with_clock(clock)
    .expect("router");
    let gtfs = get(router.clone(), "/rail/gtfs.zip").await;
    let trip_updates = get(router, "/rail/trip-updates.pb").await;
    let index = StaticIndex::from_zip(&gtfs).expect("index");
    let vehicle_positions = BOARDS
        .iter()
        .zip(1..)
        .map(|((name, board), offset)| {
            let raw = synthetic_vehicle_positions(feed_time().timestamp() + 10 * offset);
            let merged = merge_vehicle_positions(&raw, &parse_capacity(&board_body(board)), &index)
                .unwrap_or_else(|| panic!("{name} added no crowding"));
            (*name, merged)
        })
        .collect();
    Served {
        gtfs,
        trip_updates,
        vehicle_positions,
    }
}

/// Returns a board body `parse_capacity` reads, wrapping a single `ITEM` in `ITEMS`.
///
/// The yellow-red-grey fixture stores one train as `ITEM`, the way its unit
/// test in `occupancy` wraps it.
///
/// # Arguments
///
/// * `board` — Fixture JSON.
///
/// # Returns
///
/// JSON bytes with an `ITEMS` array.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when `board` is not JSON.
///
/// # Examples
///
/// See [`build`].
fn board_body(board: &str) -> Vec<u8> {
    let value: serde_json::Value = serde_json::from_str(board).expect("fixture json");
    if value.get("ITEMS").is_some() {
        return board.as_bytes().to_vec();
    }
    let wrapped = serde_json::json!({ "ITEMS": [value["ITEM"].clone()] });
    serde_json::to_vec(&wrapped).expect("json")
}

/// Decodes a GTFS-Realtime feed.
///
/// # Arguments
///
/// * `bytes` — Protobuf bytes.
///
/// # Returns
///
/// The message.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when `bytes` is not a feed message.
///
/// # Examples
///
/// See [`carriage_sequence_is_contiguous_from_one`].
fn decode(bytes: &[u8]) -> FeedMessage {
    FeedMessage::decode(bytes).expect("feed message")
}

/// Formats a feed time as the file-name suffix the GTFS-Realtime validator parses.
///
/// # Arguments
///
/// * `message` — A feed with a header timestamp.
///
/// # Returns
///
/// Text such as `2026-12-03T22-05-00Z`.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when the header has no valid timestamp.
///
/// # Examples
///
/// See [`writes_outputs_for_the_mobilitydata_validators`].
fn file_stamp(message: &FeedMessage) -> String {
    let seconds = i64::try_from(message.header.timestamp.expect("timestamp")).expect("seconds");
    DateTime::<Utc>::from_timestamp(seconds, 0)
        .expect("time")
        .format("%Y-%m-%dT%H-%M-%SZ")
        .to_string()
}

/// Writes `bytes` to `dir/name`, creating `dir`.
///
/// # Arguments
///
/// * `dir` — Output directory.
/// * `name` — File name.
/// * `bytes` — Contents.
///
/// # Returns
///
/// The written path.
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics when the directory or file cannot be written.
///
/// # Examples
///
/// See [`writes_outputs_for_the_mobilitydata_validators`].
fn write_output(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    std::fs::create_dir_all(dir).expect("output dir");
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("output file");
    path
}

/// Writes the served feeds for `scripts/validate_spec.sh` when [`OUTPUT_DIR_VAR`] is set.
///
/// The static zip goes to `gtfs.zip`. Realtime files go to `realtime/`. Each
/// name ends with the header time, which the GTFS-Realtime validator's
/// `-sort name` mode uses as "now". Vehicle-position names carry their order so
/// sorting by name keeps header times increasing.
#[tokio::test]
async fn writes_outputs_for_the_mobilitydata_validators() {
    let served = build().await;
    assert!(served.gtfs.starts_with(b"PK"));
    let Some(dir) = std::env::var_os(OUTPUT_DIR_VAR).map(PathBuf::from) else {
        return;
    };
    write_output(&dir, "gtfs.zip", &served.gtfs);
    let realtime = dir.join("realtime");
    if realtime.exists() {
        std::fs::remove_dir_all(&realtime).expect("clear realtime dir");
    }
    let trips = decode(&served.trip_updates);
    write_output(
        &realtime,
        &format!("TripUpdates-{}.pb", file_stamp(&trips)),
        &served.trip_updates,
    );
    for (order, (name, bytes)) in served.vehicle_positions.iter().enumerate() {
        let message = decode(bytes);
        write_output(
            &realtime,
            &format!(
                "VehiclePositions-{}-{name}-{}.pb",
                order + 1,
                file_stamp(&message)
            ),
            bytes,
        );
    }
}

/// Every input this file reads from disk says it is synthetic.
#[test]
fn every_board_fixture_is_labelled_synthetic() {
    for (name, board) in BOARDS {
        let value: serde_json::Value = serde_json::from_str(board).expect("json");
        let note = value["_note"].as_str().unwrap_or_else(|| panic!("{name}"));
        assert!(note.contains("SYNTHETIC"), "{name}");
        assert!(note.contains("Not an NJ Transit capture"), "{name}");
    }
}

/// Every `assigned_stop_id` names a served stop or platform in the same station.
///
/// The GTFS-Realtime reference says the assigned stop must belong to the same
/// station as the scheduled stop. Here that means a `location_type` 0 stop
/// whose `parent_station` matches the scheduled stop's.
#[tokio::test]
async fn assigned_stop_ids_exist_and_share_the_scheduled_station() {
    let served = build().await;
    let static_stops = StaticStops::from_zip(&served.gtfs);
    let mut assigned = 0;
    let mut problems = Vec::new();
    for entity in decode(&served.trip_updates).entity {
        let Some(update) = entity.trip_update else {
            continue;
        };
        for stop in update.stop_time_update {
            let Some(target) = stop
                .stop_time_properties
                .and_then(|properties| properties.assigned_stop_id)
            else {
                continue;
            };
            assigned += 1;
            let scheduled = stop.stop_id.unwrap_or_default();
            let Some((location, parent)) = static_stops.stops.get(&target) else {
                problems.push(format!("{}: {target} is not in stops.txt", entity.id));
                continue;
            };
            if !location.is_empty() && location != "0" {
                problems.push(format!(
                    "{}: {target} has location_type {location}",
                    entity.id
                ));
            }
            let scheduled_parent = static_stops
                .stops
                .get(&scheduled)
                .map(|(_, parent)| parent.clone())
                .unwrap_or_default();
            if parent.is_empty() || *parent != scheduled_parent {
                problems.push(format!(
                    "{}: {target} (parent {parent:?}) is not in the station of {scheduled} (parent {scheduled_parent:?})",
                    entity.id
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(
        assigned >= 10,
        "only {assigned} assignments; enrichment did not run"
    );
}

/// A `trip_id` the proxy fills names a served trip, and so does every other.
///
/// A filled trip is in the static schedule, so it must not stay `ADDED`:
/// the GTFS-Realtime reference reserves `ADDED` for trips absent from GTFS.
#[tokio::test]
async fn filled_trip_ids_exist_in_trips_txt() {
    let served = build().await;
    let static_stops = StaticStops::from_zip(&served.gtfs);
    let message = decode(&served.trip_updates);
    let mut problems = Vec::new();
    for entity in &message.entity {
        let Some(update) = &entity.trip_update else {
            continue;
        };
        let trip_id = update.trip.trip_id.clone().unwrap_or_default();
        if trip_id.trim().is_empty() {
            problems.push(format!("{}: trip_id was not filled", entity.id));
            continue;
        }
        if !static_stops.trips.contains(&trip_id) {
            problems.push(format!("{}: {trip_id} is not in trips.txt", entity.id));
        }
        if update.trip.schedule_relationship == Some(ADDED) {
            problems.push(format!(
                "{}: {trip_id} is in trips.txt but still ADDED",
                entity.id
            ));
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
    for (train, trip_id) in [("3846", "1001"), ("3247", "2001")] {
        let filled = message
            .entity
            .iter()
            .find(|entity| entity.id == train)
            .and_then(|entity| entity.trip_update.as_ref())
            .and_then(|update| update.trip.trip_id.as_deref());
        assert_eq!(filled, Some(trip_id), "train {train}");
    }
}

/// `carriage_sequence` runs 1, 2, 3, … with no gap or repeat on every vehicle.
#[tokio::test]
async fn carriage_sequence_is_contiguous_from_one() {
    let served = build().await;
    let mut with_cars = 0;
    let mut problems = Vec::new();
    for (name, bytes) in &served.vehicle_positions {
        for entity in decode(bytes).entity {
            let Some(vehicle) = entity.vehicle else {
                continue;
            };
            if vehicle.multi_carriage_details.is_empty() {
                continue;
            }
            with_cars += 1;
            let sequence: Vec<Option<u32>> = vehicle
                .multi_carriage_details
                .iter()
                .map(|car| car.carriage_sequence)
                .collect();
            let expected: Vec<Option<u32>> = (1..).take(sequence.len()).map(Some).collect();
            if sequence != expected {
                problems.push(format!("{name} {}: {sequence:?}", entity.id));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(with_cars >= 3, "only {with_cars} vehicles with carriages");
}

/// `occupancy_percentage` is -1 (unknown) or at least 0 on every carriage.
///
/// The vehicle-level field is unsigned, so only carriages can go wrong.
#[tokio::test]
async fn carriage_occupancy_percentage_is_minus_one_or_non_negative() {
    let served = build().await;
    let mut checked = 0;
    let mut problems = Vec::new();
    for (name, bytes) in &served.vehicle_positions {
        for entity in decode(bytes).entity {
            let Some(vehicle) = entity.vehicle else {
                continue;
            };
            for car in &vehicle.multi_carriage_details {
                checked += 1;
                let value = car.occupancy_percentage.unwrap_or(-1);
                if value < -1 {
                    problems.push(format!(
                        "{name} {} car {:?}: {value}",
                        entity.id, car.carriage_sequence
                    ));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(checked > 0, "no carriages were checked");
}
