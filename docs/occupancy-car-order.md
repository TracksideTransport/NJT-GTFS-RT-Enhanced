# Car order versus direction of travel (PASC 1632)

Tracks #25 (sub-issue of #24, itself a sub-issue of #15). **Left open:** confirming the assumption needs a live inbound consist.

## Display

A rider crowding display for Pascack Valley train 1632, Towards Hoboken, draws four cars left to right:

| Left → right | Car | Icons |
| --- | --- | --- |
| 1 (rear in this shot) | 7723 | 1 green |
| 2 | 7746 | 2 yellow |
| 3 | 7018 | 1 green |
| 4 (rounded cab, arrow / Hoboken end) | 7637 | 2 yellow |

GTFS-Realtime `carriage_sequence` 1 is the first carriage in the **direction of travel**. For this display that leading car is **7637**, not the leftmost car 7723.

## Official positions were not captured for 1632

Official TrainData boards at 5:01–5:02 PM America/New_York on 3 Dec 2026 (WW, HB, SV, EX, TS, WR) no longer listed 1632. Static GTFS has the trip (trip `2740`, headsign HOBOKEN, `direction_id` 0) and stop times, and no car order. So we cannot say which `CAR_POSITION` 1632’s cab had.

## Assumption still open

The proxy sets `carriage_sequence` from `CAR_POSITION` and treats position 1 as the front in the direction of travel. NJ Transit does not publish that.

- Train 3852 (3 Dec 2026): positions 1–3 were in the Front group.
- Train 66 (3 Dec 2026): Front 1, Middle 2, Back 3.
- Train 1165 (3 Dec 2026): the Front group starts at position 2. There is no position 1. A Front label does not prove that the lowest returned number is the leading car.

Do not reverse the emitted order until a live inbound `CAPACITY`, ideally with a same-moment display, shows which end is `CAR_POSITION` 1.

There is no official cab field. If sequence 1 is the leading car, that is the cab end. Do not add a private extension.

## Contrast fixtures

Both files are **synthetic**. Neither is a live 1632 payload.

- [`docs/fixtures/synthetic-1632-direction-of-travel.json`](fixtures/synthetic-1632-direction-of-travel.json): position 1 = cab 7637, then 7018, 7746, 7723.
- [`docs/fixtures/synthetic-1632-display-order.json`](fixtures/synthetic-1632-display-order.json): position 1 = leftmost display car 7723, then 7746, 7018, cab 7637.

The parser follows `CAR_POSITION`. The test records both orders and does not mark either as confirmed.
