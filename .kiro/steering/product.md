# Product

njt-gtfs-rt-enhanced is a local process that turns NJ Transit’s token-authenticated rail and bus GTFS calls into plain GET URLs. GTFS clients only know how to GET a static zip and three GTFS-Realtime protobufs. The proxy holds the operator’s portal credentials, caches the token, and serves the feeds.

It is also the place that adds data the developer feeds do not carry. Today that is rail fares and, for rail trip updates, platform stops in the MBTA commuter-rail shape. Car-level crowding is the next addition: per-car passenger load from the station board, written onto rail vehicle positions.

## Who it is for

The operator runs one process for their own portal account. Downstream tools such as gtfs-mcp only perform GET. They never see the portal username, password, or token.

## What crowding adds

When the operator turns it on, `GET /rail/vehicle-positions.pb` gains:

- a train-level `occupancy_status` and, when the reading has a number, `occupancy_percentage`
- `multi_carriage_details`, one carriage per car, with a no-data carriage at each position NJ Transit skips

The source is `CAPACITY` on TrainData `getTrainSchedule19Rec`, the same station-board call the optional track-board poller already uses. The proxy does not add a new NJ Transit endpoint for this feature.

Crowding and consist are on by default when rail credentials are set. `NJT_OCCUPANCY=off` (or `false` or `0`) turns polling and the vehicle-position rewrite off. Station-board track polling stays off until `NJT_TRACK_BOARDS=on`.

## What this product does not do

- It does not call `SignData/getTrainMap` or `GetData/GetClosestStation`. Those responses are not a consist and not a GTFS field.
- It does not merge content advisories. That work is on hold (issue #12) until the operator decides, because `content.njtransit.com/robots.txt` disallows all agents.
- It does not use the Android app’s embedded credentials, MyTix, payments, the trip planner for this feature, or Bustime.
- It does not mint extra TrainData tokens. Rail and TrainData each keep the existing cap of 10 token calls per America/New_York day. The proxy never calls `isValidToken`.
- Agents do not merge, tag, or publish this repository unless the operator’s task for that run says otherwise. They do not deploy it.
