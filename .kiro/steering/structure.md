# Structure

```
.
├── .github/workflows/ci.yml    # fmt, clippy, test, rustdoc
├── .kiro/steering/             # product, tech, structure
├── .kiro/specs/car-crowding/   # requirements, design, tasks for issue #11
├── crates/njt-client/          # token manager, rail/bus/TrainData client
├── crates/njt-gtfs-rt-enhanced/      # axum server, fares, tracks, crowding
│   ├── fixtures/               # synthetic JSON only
│   └── src/
│       ├── cache.rs            # response TTL in front of NJ Transit
│       ├── config.rs           # environment variables
│       ├── fares.rs            # Fares v2 files added to the rail zip
│       ├── http.rs             # GET routes, including vehicle positions
│       ├── light_rail.rs       # flat light-rail fares
│       ├── occupancy/          # CAPACITY parse, colour map, vehicle merge, poll
│       └── tracks/             # platform stops, headsign tracks, station boards
├── data/fares/                 # checked-in fare tables
├── docs/                       # website endpoints the fare refresh uses
├── AGENTS.md
└── README.md
```

## Crates

`njt-client` is the reusable client. A second binary can depend on it without the HTTP server. Station boards are `Client::fetch_station_board` on `ApiKind::TrainData`. Crowding does not add a method that mints tokens.

`njt-gtfs-rt-enhanced` is the GET server. Rail routes exist only when both rail username and password are set. Bus is the same with the bus variables.

## Crowding module

`crates/njt-gtfs-rt-enhanced/src/occupancy/` owns issue #11:

- colour and percentage to `OccupancyStatus`
- `CAPACITY` JSON to one reading per train
- merge of fresh readings into a vehicle-position `FeedMessage`
- in-memory readings per station, and the poll loop

The poll loop is the only caller of `fetch_station_board` for crowding. When `NJT_TRACK_BOARDS` is also on, that loop feeds the existing `TrackHub` board cache for shared stations so the track poller does not fetch them again.

`tracks::same_train` remains the train-number comparison. `StaticIndex` remains the `trip_id` to `trip_short_name` map. Crowding does not invent a second matcher.

## Feeds

| GET | Rewrite |
| --- | --- |
| `/rail/gtfs.zip` | fares, then platform stops when tracks are on |
| `/rail/trip-updates.pb` | `assigned_stop_id` and empty `trip_id` when tracks are on |
| `/rail/vehicle-positions.pb` | occupancy and consist, unless `NJT_OCCUPANCY=off` |
| `/rail/alerts.pb` | unchanged (advisories are on hold) |
| `/bus/*` | unchanged |
| `/healthz` | adds occupancy on/off, last successful board fetch, and fresh train count |

Upstream vehicle-position bytes stay in the realtime response cache (`NJT_RT_TTL_SECS`). Occupancy is applied on the way out, the same way trip updates are enriched after the cache.

## Out of this tree

Do not commit credentials, tokens, captured NJ Transit responses, or feed bytes. Do not commit NJ Transit API PDFs. Issue #12 (content advisories) is not a module in this change.
