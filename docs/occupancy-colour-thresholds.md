# Colour thresholds versus the 3-icon crowding levels

Tracks #27 (sub-issue of #24, itself a sub-issue of #15).

## What the official fields are

The NJ TRANSIT Rail Data API tag descriptions for TrainData `getTrainSchedule` and `getTrainSchedule19Rec` document, on the train object, each section, and each car:

- `CUR_CAPACITY_COLOR`: colour code for current capacity
- `CUR_PERCENTAGE`: current capacity percentage
- `CUR_PASSENGER_COUNT`: current passenger count

The feed therefore has a **direct colour** and a **percentage**. It does not have an icon-count or level-code field. The published tag list does not define the hex values or the percentage cuts, and it does not mention the three person icons.

The official rider app (research reference only, not a data source) chooses the car graphic from `CUR_CAPACITY_COLOR` alone: `#0B6623` green, `#FFD300` yellow, `#FF0000` red, anything else grey. It does not use `CUR_PERCENTAGE` to choose that graphic.

A rider display for Pascack Valley train 1632 (3 Dec 2026) showed 1 of 3 person icons filled in green, and 2 of 3 filled in yellow. It did not show a 3-filled car or a percentage. 1632 was already off the official boards when they were read (5:01–5:02 PM America/New_York), so there is no live 1632 `CAPACITY` to pair with that shot.

## Observed ranges

Car-level `CUR_PERCENTAGE` versus `CUR_CAPACITY_COLOR`, from official TrainData responses read locally. Those responses are not committed, and synthetic files are excluded. No two colours share a percentage in that set.

| Colour | Icon fill | Observed percentage | Tightest evidence |
| --- | --- | --- | --- |
| Green `#0B6623` | 1 of 3 (seen on the 1632 display) | 0–32 | 32% still green: train 6242, car 5435, 1 Dec 2026 3:06:34 PM America/New_York. 29% green: train 66, car 6753, 3 Dec 2026 4:59:54 PM. |
| Yellow `#FFD300` | 2 of 3 (seen on the 1632 display) | 34–63 | 34% already yellow: train 1122, car 6543, 3 Dec 2026 5:00:39 PM. 63% still yellow: train 1625, car 6514, 3 Dec 2026 4:52:53 PM. |
| Red `#FF0000` | 3 of 3 (inferred; not on the 1632 display) | car 71; train-level 67 | Train 1625, car 6770, 71% red. Train 1625 itself 67% red. First live red. |

No official sample sits at 33%, or from 64% to 66%. Those exact boundaries are **unproven**.

**Inferred, not published:** the colour, and so the 3-icon graphic, follows thirds of 100.

- 1 of 3, green: 0–33%
- 2 of 3, yellow: 34–66%
- 3 of 3, red: 67% and above

The green/yellow cut is in (32, 34]. The yellow/red cut is in (63, 67].

## Relation to the 5 and 130 cuts

The proxy maps colour first:

- Green at or below 5% is `EMPTY`; any other green is `MANY_SEATS_AVAILABLE`.
- Yellow is `FEW_SEATS_AVAILABLE`.
- Red below 130% is `STANDING_ROOM_ONLY`; red at or above 130% is `CRUSHED_STANDING_ROOM_ONLY`.

Those 5 and 130 cuts are unverified subdivisions **inside** green and **inside** red for GTFS-Realtime. They are not the official 1/2/3 icon thresholds. A green car at 0% and a green car at 32% would both be one green icon; the proxy still calls the first `EMPTY` and the second `MANY_SEATS_AVAILABLE`. Live red at 67% and 71% is below 130, so it is `STANDING_ROOM_ONLY`, not `CRUSHED_STANDING_ROOM_ONLY`.

`occupancy_percentage` is the official `CUR_PERCENTAGE`, copied as an integer. When the percentage is missing, a car gets `-1`.

Use the **car** colour and percentage. On train 1625 the Middle section was labelled green 3% while its only car was red 71%. The train-level 67% red matched the two cars.

## Fixture

[`docs/fixtures/synthetic-colour-observed-ranges.json`](fixtures/synthetic-colour-observed-ranges.json) is synthetic. It is not a raw capture. Tests in `crates/njt-gtfs-rt-enhanced/tests/occupancy_colour_thresholds.rs` lock the mappings above. `CAR_POSITION` in that fixture is contiguous so the carriage list is kept; see the gapped-position note for live gaps.
