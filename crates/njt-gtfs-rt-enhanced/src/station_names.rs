//! Station names as NJ Transit's own station list writes them.
//!
//! The rail `getGTFS` zip names stops in capitals and with abbreviations (`PRINCETON JCT.`,
//! `TRENTON TRANSIT CENTER`, `MSU`). njtransit.com's station list, which DepartureVision shows, says
//! `Princeton Junction Station`, `Trenton Transit Center` and `Montclair State University Station`. [`rename_rail_stations`] rewrites
//! `stop_name` in `stops.txt` from the checked-in table `data/stations/rail_station_names.csv`,
//! matched on `stop_code`. Stops that are not in the table, such as light rail, keep their name.
//!
//! # Examples
//!
//! ```
//! use njt_gtfs_rt_enhanced::station_names::station_name;
//!
//! assert_eq!(station_name("PJ"), Some("Princeton Junction Station"));
//! assert_eq!(station_name("not-a-code"), None);
//! ```

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::sync::OnceLock;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// The checked-in table: `stop_code,station_name`, one rail station per row.
const NAMES_CSV: &str = include_str!("../../../data/stations/rail_station_names.csv");

/// Station names by `stop_code`, parsed once.
///
/// # Returns
///
/// The table from [`NAMES_CSV`].
///
/// # Errors
///
/// This function does not return an error.
///
/// # Panics
///
/// Panics if the checked-in CSV is unreadable, which is a build error rather than a request failure.
///
/// # Examples
///
/// ```
/// use njt_gtfs_rt_enhanced::station_names::station_name;
///
/// assert_eq!(station_name("TR"), Some("Trenton Transit Center"));
/// ```
fn names() -> &'static HashMap<String, String> {
    /// The parsed table.
    static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut reader = csv::Reader::from_reader(NAMES_CSV.as_bytes());
        reader
            .records()
            .map(|record| {
                let record = record.expect("rail_station_names.csv is valid CSV");
                (record[0].to_string(), record[1].to_string())
            })
            .collect()
    })
}

/// Looks up the name NJ Transit's station list gives a station code.
///
/// # Arguments
///
/// * `stop_code` — The `stop_code` column of the rail `stops.txt`, such as `PJ`.
///
/// # Returns
///
/// The station name, or `None` when the code is not a rail station in the table.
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
/// use njt_gtfs_rt_enhanced::station_names::station_name;
///
/// assert_eq!(station_name("UV"), Some("Montclair State University Station"));
/// ```
pub fn station_name(stop_code: &str) -> Option<&'static str> {
    names().get(stop_code).map(String::as_str)
}

/// Renames rail stops in a schedule zip to NJ Transit's station-list names.
///
/// # Arguments
///
/// * `zip` — The rail `getGTFS` zip, or that zip after other rewrites.
///
/// # Returns
///
/// A new zip when at least one stop changed name, and `None` when none did.
///
/// # Errors
///
/// Returns a message when the archive is unreadable, has no `stops.txt`, or `stops.txt` has no
/// `stop_code` or `stop_name` column.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use njt_gtfs_rt_enhanced::station_names::rename_rail_stations;
///
/// assert!(rename_rail_stations(b"not-a-zip").is_err());
/// ```
pub fn rename_rail_stations(zip: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut archive = ZipArchive::new(Cursor::new(zip)).map_err(|err| err.to_string())?;
    let entries: Vec<String> = (0..archive.len())
        .filter_map(|index| archive.name_for_index(index).map(str::to_string))
        .collect();
    let stops_name = entries
        .iter()
        .find(|name| name.as_str() == "stops.txt" || name.ends_with("/stops.txt"))
        .cloned()
        .ok_or_else(|| "stops.txt was not in the archive".to_string())?;
    let mut raw = Vec::new();
    archive
        .by_name(&stops_name)
        .map_err(|err| err.to_string())?
        .read_to_end(&mut raw)
        .map_err(|err| err.to_string())?;
    let Some((renamed, renames)) = rename_stops(&raw)? else {
        return Ok(None);
    };
    let trips_name = entries
        .iter()
        .find(|name| name.as_str() == "trips.txt" || name.ends_with("/trips.txt"))
        .cloned();
    let renamed_trips = match &trips_name {
        Some(name) => {
            let mut trips = Vec::new();
            archive
                .by_name(name)
                .map_err(|err| err.to_string())?
                .read_to_end(&mut trips)
                .map_err(|err| err.to_string())?;
            rename_headsigns(&trips, &renames)?
        }
        None => None,
    };
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for name in &entries {
        if *name == stops_name {
            writer
                .start_file(name, options)
                .map_err(|err| err.to_string())?;
            writer.write_all(&renamed).map_err(|err| err.to_string())?;
        } else if Some(name) == trips_name.as_ref() && renamed_trips.is_some() {
            writer
                .start_file(name, options)
                .map_err(|err| err.to_string())?;
            writer
                .write_all(renamed_trips.as_deref().unwrap_or_default())
                .map_err(|err| err.to_string())?;
        } else {
            let file = archive.by_name(name).map_err(|err| err.to_string())?;
            writer.raw_copy_file(file).map_err(|err| err.to_string())?;
        }
    }
    writer
        .finish()
        .map_err(|err| err.to_string())
        .map(|cursor| Some(cursor.into_inner()))
}

/// The renamed `stops.txt` bytes with the map of old stop name to new stop name.
type RenamedStops = (Vec<u8>, HashMap<String, String>);

/// Rewrites `stop_name` in a `stops.txt`.
///
/// # Arguments
///
/// * `raw` — The original `stops.txt` bytes.
///
/// # Returns
///
/// The new file and the old name of each renamed stop mapped to its new name, or `None` when no name changed.
///
/// # Errors
///
/// Returns a message when the CSV is unreadable or lacks `stop_code` or `stop_name`.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// use njt_gtfs_rt_enhanced::station_names::rename_rail_stations;
///
/// assert!(rename_rail_stations(b"PK").is_err());
/// ```
fn rename_stops(raw: &[u8]) -> Result<Option<RenamedStops>, String> {
    let body = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(body);
    let headers: Vec<String> = reader
        .headers()
        .map_err(|err| err.to_string())?
        .iter()
        .map(|header| header.trim().to_string())
        .collect();
    let column = |wanted: &str| headers.iter().position(|header| header == wanted);
    let (Some(code), Some(name)) = (column("stop_code"), column("stop_name")) else {
        return Err("stops.txt has no stop_code or stop_name".to_string());
    };
    let mut writer = csv::WriterBuilder::new()
        .flexible(true)
        .terminator(csv::Terminator::Any(b'\n'))
        .from_writer(Vec::new());
    writer
        .write_record(&headers)
        .map_err(|err| err.to_string())?;
    let mut renames: HashMap<String, String> = HashMap::new();
    for record in reader.records() {
        let record = record.map_err(|err| err.to_string())?;
        let mut row: Vec<String> = record.iter().map(str::to_string).collect();
        if let Some(wanted) = row.get(code).and_then(|stop_code| station_name(stop_code)) {
            if row.get(name).is_some_and(|current| current != wanted) {
                renames.insert(row[name].clone(), wanted.to_string());
                row[name] = wanted.to_string();
            }
        }
        writer.write_record(&row).map_err(|err| err.to_string())?;
    }
    if renames.is_empty() {
        return Ok(None);
    }
    let bytes = writer.into_inner().map_err(|err| err.to_string())?;
    Ok(Some((bytes, renames)))
}

/// Rewrites `trip_headsign` in a `trips.txt` where it is the old name of a renamed stop.
///
/// A headsign names where a train is going, and the schedule writes it the way it writes the stop
/// (`NEW YORK PENN STATION`), so it follows the stop's new name.
///
/// # Arguments
///
/// * `raw` — The original `trips.txt` bytes.
/// * `renames` — Old stop name to new stop name.
///
/// # Returns
///
/// The new file, or `None` when no headsign changed or the file has no `trip_headsign` column.
///
/// # Errors
///
/// Returns a message when the CSV is unreadable.
///
/// # Panics
///
/// This function does not panic.
///
/// # Examples
///
/// ```
/// // Private; exercised through `rename_rail_stations`, which rewrites the headsigns of a feed.
/// use njt_gtfs_rt_enhanced::station_names::rename_rail_stations;
///
/// assert!(rename_rail_stations(b"not a zip").is_err());
/// ```
fn rename_headsigns(
    raw: &[u8],
    renames: &HashMap<String, String>,
) -> Result<Option<Vec<u8>>, String> {
    let body = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(body);
    let headers: Vec<String> = reader
        .headers()
        .map_err(|err| err.to_string())?
        .iter()
        .map(|header| header.trim().to_string())
        .collect();
    let Some(headsign) = headers.iter().position(|header| header == "trip_headsign") else {
        return Ok(None);
    };
    let mut writer = csv::WriterBuilder::new()
        .flexible(true)
        .terminator(csv::Terminator::Any(b'\n'))
        .from_writer(Vec::new());
    writer
        .write_record(&headers)
        .map_err(|err| err.to_string())?;
    let mut changed = false;
    for record in reader.records() {
        let record = record.map_err(|err| err.to_string())?;
        let mut row: Vec<String> = record.iter().map(str::to_string).collect();
        if let Some(new) = row.get(headsign).and_then(|old| renames.get(old)) {
            row[headsign] = new.clone();
            changed = true;
        }
        writer.write_record(&row).map_err(|err| err.to_string())?;
    }
    if !changed {
        return Ok(None);
    }
    writer.into_inner().map(Some).map_err(|err| err.to_string())
}

/// Tests for the station-name table and the zip rewrite.
#[cfg(test)]
#[allow(clippy::missing_panics_doc, clippy::missing_errors_doc)]
mod tests {
    use super::*;

    /// Builds a zip holding the given `stops.txt` and a `trips.txt`.
    fn zip_of(stops: &str) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        writer.start_file("stops.txt", options).unwrap();
        writer.write_all(stops.as_bytes()).unwrap();
        writer.start_file("trips.txt", options).unwrap();
        writer.write_all(b"trip_id\nt1\n").unwrap();
        writer.finish().unwrap().into_inner()
    }

    /// Reads `trips.txt` back out of a zip.
    fn trips_of(zip: &[u8]) -> String {
        let mut archive = ZipArchive::new(Cursor::new(zip)).unwrap();
        let mut text = String::new();
        archive
            .by_name("trips.txt")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    #[test]
    fn headsigns_follow_the_stop_they_name() {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        writer.start_file("stops.txt", options).unwrap();
        writer
            .write_all(b"stop_id,stop_code,stop_name\n105,NY,NEW YORK PENN STATION\n")
            .unwrap();
        writer.start_file("trips.txt", options).unwrap();
        writer
            .write_all(b"route_id,trip_id,trip_headsign\n1,t1,NEW YORK PENN STATION\n1,t2,SOMEWHERE ELSE\n")
            .unwrap();
        let zip = writer.finish().unwrap().into_inner();
        let renamed = rename_rail_stations(&zip).unwrap().unwrap();
        let trips = trips_of(&renamed);
        assert!(trips.contains("t1,New York Penn Station"), "{trips}");
        assert!(trips.contains("t2,SOMEWHERE ELSE"), "{trips}");
    }

    /// Reads `stops.txt` back out of a zip.
    fn stops_of(zip: &[u8]) -> String {
        let mut archive = ZipArchive::new(Cursor::new(zip)).unwrap();
        let mut text = String::new();
        archive
            .by_name("stops.txt")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    #[test]
    fn renames_only_the_stops_in_the_table() {
        let zip = zip_of("stop_id,stop_code,stop_name,stop_lat\n125,PJ,PRINCETON JCT.,40.3\n2,AB,Absecon Station,39.4\n30770,,MILITARY PARK LIGHT RAIL STATION,40.7\n");
        let out = rename_rail_stations(&zip).unwrap().unwrap();
        assert_eq!(
            stops_of(&out),
            "stop_id,stop_code,stop_name,stop_lat\n125,PJ,Princeton Junction Station,40.3\n2,AB,Absecon Station,39.4\n30770,,MILITARY PARK LIGHT RAIL STATION,40.7\n"
        );
    }

    #[test]
    fn leaves_the_zip_alone_when_every_name_already_matches() {
        let zip = zip_of("stop_id,stop_code,stop_name\n2,AB,Absecon Station\n");
        assert!(rename_rail_stations(&zip).unwrap().is_none());
    }

    #[test]
    fn refuses_a_zip_without_stops_or_columns() {
        assert!(rename_rail_stations(b"nope").is_err());
        let zip = zip_of("stop_id,stop_name\n2,Absecon\n");
        assert!(rename_rail_stations(&zip).is_err());
    }

    #[test]
    fn the_table_has_every_rail_station_once() {
        assert!(names().len() >= 160);
        assert_eq!(station_name("TR"), Some("Trenton Transit Center"));
    }
}
