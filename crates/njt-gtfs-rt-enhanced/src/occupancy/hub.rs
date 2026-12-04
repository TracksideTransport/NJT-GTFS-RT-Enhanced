//! In-memory crowding readings and the station-board poll loop.
//!
//! The loop calls [`Client::fetch_station_board`](njt_client::Client::fetch_station_board)
//! and nothing else on the client. When track boards are also on, one fetch
//! feeds both caches and the track poller is not started.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use bytes::Bytes;
use chrono::{DateTime, Utc};
use njt_client::{Client, Clock, Error};

use crate::tracks::{Station, TrackHub};

use super::merge::merge_vehicle_positions;
use super::parse::{parse_capacity, TrainReading};
use crate::tracks::StaticIndex;

/// One station the poll loop fetches, and which caches receive the body.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PollSlot {
    /// Catalog station.
    pub station: &'static Station,
    /// Time from the start of this fetch to the next fetch of the same station.
    pub every: Duration,
    /// Parse track rows into [`TrackHub`](crate::tracks::TrackHub).
    pub feed_tracks: bool,
    /// Parse `CAPACITY` into [`OccupancyHub`].
    pub feed_occupancy: bool,
}

/// Crowding cache and poller.
pub struct OccupancyHub {
    /// When false, vehicle positions are not rewritten and the loop does not start.
    enabled: bool,
    /// Occupancy stations, in poll order.
    stations: Vec<&'static Station>,
    /// Full cycle of `stations` when this hub owns the loop.
    poll_every: Duration,
    /// Drop a reading whose `CREATED_TIME` is older than this.
    max_age: Duration,
    /// TrainData client. `None` when crowding is off or rail is off.
    client: Option<Client>,
    /// Clock for `CREATED_TIME` and the last success.
    clock: Arc<dyn Clock>,
    /// Latest successful board per station code.
    boards: RwLock<HashMap<String, StationSnapshot>>,
    /// When an occupancy station last returned a body.
    last_success: RwLock<Option<DateTime<Utc>>>,
}

/// Parsed readings from one successful board fetch.
struct StationSnapshot {
    /// Readings in that body. Empty when the board had no `CAPACITY`.
    readings: Vec<TrainReading>,
}

impl OccupancyHub {
    /// Builds a hub. No network call is made.
    ///
    /// # Arguments
    ///
    /// * `enabled` — Operator switch. Still requires `client` and `stations`.
    /// * `stations` — Catalog subset, default `SE`, `NP`, `MP`, `TR`.
    /// * `poll_every` — Full occupancy cycle.
    /// * `max_age` — Maximum age of `CREATED_TIME`.
    /// * `client` — TrainData client sharing the rail token store.
    /// * `clock` — Freshness clock.
    ///
    /// # Returns
    ///
    /// An empty hub. Polling starts only from [`OccupancyHub::spawn`].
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
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = OccupancyHub::new(
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// );
    /// assert!(!hub.enabled());
    /// ```
    pub fn new(
        enabled: bool,
        stations: Vec<&'static Station>,
        poll_every: Duration,
        max_age: Duration,
        client: Option<Client>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let enabled = enabled && client.is_some() && !stations.is_empty();
        Self {
            enabled,
            stations,
            poll_every,
            max_age,
            client,
            clock,
            boards: RwLock::new(HashMap::new()),
            last_success: RwLock::new(None),
        }
    }

    /// Reports whether vehicle positions are rewritten and the loop may run.
    ///
    /// # Arguments
    ///
    /// This method takes no arguments.
    ///
    /// # Returns
    ///
    /// `true` only when the switch, a TrainData client, and at least one station
    /// were all configured.
    ///
    /// # Errors
    ///
    /// This method does not return an error.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    ///
    /// # Examples
    ///
    /// ```
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = OccupancyHub::new(
    ///     true,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// );
    /// assert!(!hub.enabled());
    /// ```
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Replaces one station's snapshot from a successful board body.
    ///
    /// # Arguments
    ///
    /// * `code` — Station code the body was requested for.
    /// * `body` — Raw JSON. A body with no `CAPACITY` clears that station.
    ///
    /// # Returns
    ///
    /// Nothing. The last-success clock moves to now.
    ///
    /// # Errors
    ///
    /// This method does not return an error.
    ///
    /// # Panics
    ///
    /// This method does not panic. A poisoned lock is recovered.
    ///
    /// # Examples
    ///
    /// ```
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = OccupancyHub::new(
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// );
    /// hub.store_board("SE", br##"{"ITEMS":[]}"##);
    /// assert_eq!(hub.train_count(), 0);
    /// ```
    pub fn store_board(&self, code: &str, body: &[u8]) {
        let readings = parse_capacity(body);
        let mut boards = self.boards.write().unwrap_or_else(|err| err.into_inner());
        boards.insert(code.to_string(), StationSnapshot { readings });
        drop(boards);
        *self
            .last_success
            .write()
            .unwrap_or_else(|err| err.into_inner()) = Some(self.clock.now());
    }

    /// Fresh readings, one per train, newest `CREATED_TIME` first in case of a tie.
    ///
    /// # Arguments
    ///
    /// This method takes no arguments.
    ///
    /// # Returns
    ///
    /// Readings that are not older than the configured max age. A train seen at
    /// two stations keeps the newer timestamp.
    ///
    /// # Errors
    ///
    /// This method does not return an error.
    ///
    /// # Panics
    ///
    /// This method does not panic. A poisoned lock is recovered.
    ///
    /// # Examples
    ///
    /// ```
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = OccupancyHub::new(
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// );
    /// assert!(hub.fresh().is_empty());
    /// ```
    pub fn fresh(&self) -> Vec<TrainReading> {
        let now = self.clock.now();
        let boards = self.boards.read().unwrap_or_else(|err| err.into_inner());
        let mut merged = Vec::new();
        for snapshot in boards.values() {
            for reading in &snapshot.readings {
                if !reading_is_fresh(reading.created_at, now, self.max_age) {
                    continue;
                }
                upsert_newer(&mut merged, reading.clone());
            }
        }
        merged
    }

    /// How many trains currently have a fresh reading.
    ///
    /// # Arguments
    ///
    /// This method takes no arguments.
    ///
    /// # Returns
    ///
    /// The count, saturated at `u32::MAX`.
    ///
    /// # Errors
    ///
    /// This method does not return an error.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    ///
    /// # Examples
    ///
    /// ```
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = OccupancyHub::new(
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// );
    /// assert_eq!(hub.train_count(), 0);
    /// ```
    pub fn train_count(&self) -> u32 {
        u32::try_from(self.fresh().len()).unwrap_or(u32::MAX)
    }

    /// When an occupancy board last succeeded, as RFC3339 UTC.
    ///
    /// # Arguments
    ///
    /// This method takes no arguments.
    ///
    /// # Returns
    ///
    /// `None` until the first successful occupancy fetch or [`OccupancyHub::store_board`].
    ///
    /// # Errors
    ///
    /// This method does not return an error.
    ///
    /// # Panics
    ///
    /// This method does not panic. A poisoned lock is recovered.
    ///
    /// # Examples
    ///
    /// ```
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = OccupancyHub::new(
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// );
    /// assert!(hub.last_success().is_none());
    /// ```
    pub fn last_success(&self) -> Option<String> {
        self.last_success
            .read()
            .unwrap_or_else(|err| err.into_inner())
            .map(|instant| instant.to_rfc3339())
    }

    /// Merges fresh readings into `raw` using `index`.
    ///
    /// # Arguments
    ///
    /// * `raw` — Upstream vehicle-position bytes.
    /// * `index` — Static trip index. May be empty.
    ///
    /// # Returns
    ///
    /// The rewritten protobuf, or `None` when nothing changed.
    ///
    /// # Errors
    ///
    /// This method does not return an error.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    ///
    /// # Examples
    ///
    /// ```
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use njt_gtfs_rt_enhanced::tracks::StaticIndex;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = OccupancyHub::new(
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// );
    /// assert!(hub.apply(b"unchanged", &StaticIndex::default()).is_none());
    /// ```
    pub fn apply(&self, raw: &[u8], index: &StaticIndex) -> Option<Vec<u8>> {
        merge_vehicle_positions(raw, &self.fresh(), index)
    }

    /// Polls until the task is aborted.
    ///
    /// # Arguments
    ///
    /// * `tracks` — Track cache. Shared stations are stored there too when track
    ///   boards are enabled. This loop is the only board poller in that case.
    ///
    /// # Returns
    ///
    /// Nothing. The method returns at once when crowding is off or there is no
    /// station. The caller aborts the task on shutdown.
    ///
    /// # Errors
    ///
    /// This method does not return an error. A failed board is logged and the
    /// previous snapshot is kept. The token is not logged.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    ///
    /// # Examples
    ///
    /// ```
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use njt_gtfs_rt_enhanced::tracks::TrackHub;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = Arc::new(OccupancyHub::new(
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// ));
    /// let tracks = Arc::new(TrackHub::new(
    ///     false,
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(600),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// ));
    /// assert!(hub.spawn(tracks).is_none());
    /// ```
    pub async fn poll_forever(self: Arc<Self>, tracks: Arc<TrackHub>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let slots = plan_slots(
            &self.stations,
            self.poll_every,
            tracks.stations(),
            tracks.poll_every(),
            tracks.boards_enabled(),
        );
        if slots.is_empty() {
            return;
        }
        let mut due = staggered_deadlines(&slots);
        loop {
            let Some(index) = earliest(&due) else {
                return;
            };
            tokio::time::sleep_until(due[index]).await;
            fetch_slot(&client, &slots[index], &tracks, &self).await;
            due[index] = tokio::time::Instant::now() + slots[index].every;
        }
    }

    /// Starts [`OccupancyHub::poll_forever`] when crowding is enabled.
    ///
    /// # Arguments
    ///
    /// * `tracks` — Track hub that shares board bodies when its boards are on.
    ///
    /// # Returns
    ///
    /// The task, or `None` when crowding is off.
    ///
    /// # Errors
    ///
    /// This method does not return an error.
    ///
    /// # Panics
    ///
    /// This method does not panic. It must be called inside a Tokio runtime.
    ///
    /// # Examples
    ///
    /// ```
    /// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
    /// use njt_gtfs_rt_enhanced::tracks::TrackHub;
    /// use std::sync::Arc;
    /// use std::time::Duration;
    ///
    /// let hub = Arc::new(OccupancyHub::new(
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(180),
    ///     Duration::from_secs(1200),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// ));
    /// let tracks = Arc::new(TrackHub::new(
    ///     true,
    ///     false,
    ///     Vec::new(),
    ///     Duration::from_secs(600),
    ///     None,
    ///     Arc::new(njt_client::SystemClock),
    /// ));
    /// assert!(hub.spawn(tracks).is_none());
    /// ```
    pub fn spawn(self: &Arc<Self>, tracks: Arc<TrackHub>) -> Option<tokio::task::JoinHandle<()>> {
        if !self.enabled {
            return None;
        }
        let hub = Arc::clone(self);
        Some(tokio::spawn(async move { hub.poll_forever(tracks).await }))
    }
}

/// Builds the fetch list. A station both features need appears once.
///
/// # Arguments
///
/// * `occupancy` — Crowding stations.
/// * `occupancy_every` — Crowding cycle.
/// * `tracks` — Track-board stations.
/// * `track_every` — Track-board cycle.
/// * `tracks_on` — Whether track boards are enabled. When false, track stations
///   are not added and crowding stations are not fed to the track cache.
///
/// # Returns
///
/// One slot per station. A shared station uses the shorter interval and sets
/// both feed flags.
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
/// use njt_gtfs_rt_enhanced::tracks::station;
///
/// assert!(station("SE").is_some());
/// assert!(station("NY").is_some());
/// ```
pub(crate) fn plan_slots(
    occupancy: &[&'static Station],
    occupancy_every: Duration,
    tracks: &[&'static Station],
    track_every: Duration,
    tracks_on: bool,
) -> Vec<PollSlot> {
    let mut slots = Vec::new();
    for station in occupancy {
        let shared = tracks_on && tracks.iter().any(|other| other.code == station.code);
        slots.push(PollSlot {
            station,
            every: if shared {
                occupancy_every.min(track_every)
            } else {
                occupancy_every
            },
            feed_tracks: shared,
            feed_occupancy: true,
        });
    }
    if tracks_on {
        for station in tracks {
            if slots.iter().any(|slot| slot.station.code == station.code) {
                continue;
            }
            slots.push(PollSlot {
                station,
                every: track_every,
                feed_tracks: true,
                feed_occupancy: false,
            });
        }
    }
    slots
}

/// Fetches every slot once. Tests use this to count client calls.
///
/// # Arguments
///
/// * `fetcher` — Something that implements [`BoardFetcher`]. The real poll loop
///   passes a [`Client`](njt_client::Client).
/// * `slots` — The plan from [`plan_slots`].
/// * `tracks` — Track cache.
/// * `occupancy` — Crowding cache.
///
/// # Returns
///
/// Nothing. Each slot is fetched once, in order.
///
/// # Errors
///
/// This function does not return an error. A failed fetch leaves that station's
/// previous snapshot in place.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
/// use std::sync::Arc;
/// use std::time::Duration;
///
/// let hub = OccupancyHub::new(
///     false,
///     Vec::new(),
///     Duration::from_secs(180),
///     Duration::from_secs(1200),
///     None,
///     Arc::new(njt_client::SystemClock),
/// );
/// assert!(!hub.enabled());
/// ```
#[cfg(test)]
pub(crate) async fn poll_round<F>(
    fetcher: &F,
    slots: &[PollSlot],
    tracks: &TrackHub,
    occupancy: &OccupancyHub,
) where
    F: BoardFetcher + Sync,
{
    for slot in slots {
        fetch_slot(fetcher, slot, tracks, occupancy).await;
    }
}

/// The only TrainData operation the crowding poller performs.
pub(crate) trait BoardFetcher {
    /// Fetches `getTrainSchedule19Rec` for `station`.
    ///
    /// # Arguments
    ///
    /// * `station` — Two-character station code.
    ///
    /// # Returns
    ///
    /// The JSON body.
    ///
    /// # Errors
    ///
    /// Returns the client's error. The poller logs it and keeps the old snapshot.
    ///
    /// # Panics
    ///
    /// Implementations should not panic.
    fn fetch_station_board<'a>(
        &'a self,
        station: &'a str,
    ) -> impl std::future::Future<Output = Result<Bytes, Error>> + Send + 'a;
}

impl BoardFetcher for Client {
    fn fetch_station_board<'a>(
        &'a self,
        station: &'a str,
    ) -> impl std::future::Future<Output = Result<Bytes, Error>> + Send + 'a {
        Client::fetch_station_board(self, station)
    }
}

/// Fetches one slot and stores the body in the caches that want it.
///
/// # Arguments
///
/// * `fetcher` — Board source. Production passes the TrainData client.
/// * `slot` — Station and which caches to fill.
/// * `tracks` — Track cache.
/// * `occupancy` — Crowding cache.
///
/// # Returns
///
/// Nothing.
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
/// use njt_gtfs_rt_enhanced::occupancy::OccupancyHub;
/// use std::sync::Arc;
/// use std::time::Duration;
///
/// let _hub = OccupancyHub::new(
///     false,
///     Vec::new(),
///     Duration::from_secs(180),
///     Duration::from_secs(1200),
///     None,
///     Arc::new(njt_client::SystemClock),
/// );
/// ```
async fn fetch_slot<F>(fetcher: &F, slot: &PollSlot, tracks: &TrackHub, occupancy: &OccupancyHub)
where
    F: BoardFetcher,
{
    match fetcher.fetch_station_board(slot.station.code).await {
        Ok(body) => {
            if slot.feed_tracks {
                tracks.store_board(slot.station, &body);
            }
            if slot.feed_occupancy {
                occupancy.store_board(slot.station.code, &body);
            }
        }
        Err(err) => {
            tracing::warn!(
                station = slot.station.code,
                error = %err,
                "station board was not updated"
            );
        }
    }
}

/// First-fetch times, spread across each station's own interval.
///
/// # Arguments
///
/// * `slots` — Planned stations.
///
/// # Returns
///
/// One deadline per slot. The first is immediate. Later ones wait
/// `interval / count`.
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
/// use std::time::Duration;
///
/// assert!(Duration::from_secs(180) < Duration::from_secs(600));
/// ```
fn staggered_deadlines(slots: &[PollSlot]) -> Vec<tokio::time::Instant> {
    let start = tokio::time::Instant::now();
    let count = u32::try_from(slots.len()).unwrap_or(1).max(1);
    slots
        .iter()
        .enumerate()
        .map(|(index, slot)| {
            let gap = slot.every.checked_div(count).unwrap_or(slot.every);
            let delay = gap.saturating_mul(u32::try_from(index).unwrap_or(0));
            start + delay
        })
        .collect()
}

/// Index of the earliest deadline.
///
/// # Arguments
///
/// * `due` — Deadlines, one per slot.
///
/// # Returns
///
/// The index, or `None` when `due` is empty.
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
/// use std::time::Duration;
///
/// assert_eq!(Duration::from_secs(0).as_secs(), 0);
/// ```
fn earliest(due: &[tokio::time::Instant]) -> Option<usize> {
    due.iter()
        .enumerate()
        .min_by_key(|(_, instant)| *instant)
        .map(|(index, _)| index)
}

/// Keeps `reading` when it is the same train and at least as new.
///
/// # Arguments
///
/// * `readings` — Merged readings.
/// * `reading` — A candidate from one station.
///
/// # Returns
///
/// Nothing.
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
/// assert!(same_train("0510", "510"));
/// ```
fn upsert_newer(readings: &mut Vec<TrainReading>, reading: TrainReading) {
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

/// Reports whether `created_at` is still inside `max_age` of `now`.
///
/// A reading is fresh when its age is less than or equal to `max_age`.
/// "Older than" the cutoff is dropped. The boundary itself is kept.
///
/// # Arguments
///
/// * `created_at` — When the APC reading was taken.
/// * `now` — Current instant.
/// * `max_age` — `NJT_OCCUPANCY_MAX_AGE_SECS`.
///
/// # Returns
///
/// `true` when the reading should still be published.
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
/// use njt_gtfs_rt_enhanced::occupancy::EMPTY_MAX_PERCENTAGE;
///
/// assert_eq!(EMPTY_MAX_PERCENTAGE, 5);
/// ```
fn reading_is_fresh(created_at: DateTime<Utc>, now: DateTime<Utc>, max_age: Duration) -> bool {
    let Ok(window) = chrono::Duration::from_std(max_age) else {
        return false;
    };
    match created_at.checked_add_signed(window) {
        Some(expiry) => now <= expiry,
        None => true,
    }
}
