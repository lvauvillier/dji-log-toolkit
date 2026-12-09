# Changelog

Changes of the `dji-log` CLI. Each version reads the logs with the `dji-log-parser` of the same version: the changes of the records, frames and details it exports are in [its changelog](../../crates/dji-log-parser/CHANGELOG.md).

## [Unreleased]

## [0.8.0] - 2026-12-03

### Changed

- The KML track leaves out the positions without GNSS fix (0, 0), and the positions before the first Home record take its altitude instead of 0, as the GeoJSON and GPX tracks.
- The GeoJSON track leaves out the positions without GNSS fix (0, 0), and the positions before the first Home record take its altitude instead of 0. Its properties have `coordTimes`, the date and time of each position, `startTime` in ISO 8601 and `productType` without extra quotes, and no longer the internal values of the details (`isFavorite`, `isNew`, `needsUpload`, `recordLineCount`, `detailInfoChecksum` and the sizes and positions of the moment pictures). Without two positions, the feature has no geometry.

### Added

- The Rerun timeline uses the time of the frames, `custom.time`.
- `--gpx <FILE>`, the flight track in GPX 1.1 with the altitude, the date and time and the speed over the ground (in the Garmin `TrackPointExtension`) of each point, for the photo geotagging, mapping and video overlay tools. The points without GNSS position are left out, and those before the first Home record take its altitude.
- Warns about the logs that end before their details, read up to the end of the file.

## [0.7.0] - 2026-11-29

This release adds a [Rerun](https://rerun.io) export to the CLI, to explore a flight in 3D, on a map and in plots: try the [demos](https://github.com/lvauvillier/dji-log-toolkit#try-it-in-your-browser) in your browser. A [step-by-step guide](https://github.com/lvauvillier/dji-log-toolkit/blob/master/docs/getting-started.md) goes from the log on the phone to the flight in the viewer.

### Changed

- Without `--output`, the JSON is written to stdout only when no other export is given (or with `--raw`): `dji-log --csv frames.csv log.txt` no longer floods the terminal with the JSON.

### Added

- `--rrd` writes a [Rerun](https://rerun.io) recording of the flight, and `--rerun` opens it in a Rerun viewer, with a layout of the views in a tab per topic: the track on a map and in 3D with the attitude of the aircraft, the direction of its camera and the obstacles detected around it, the sticks, the states of the aircraft (flight mode, automatic actions, return to home, video, RTK, wind…), the events of the app, plots of the frames with the height and battery limits, each battery of the drones with two batteries, the RTK precision of enterprise drones, and the photos of the log in the cameras that took them.

## [0.6.0] - 2026-11-28

### Breaking changes

#### CSV export

- The columns of the separate batteries, of the RTK, of the sticks and position of the app, of the serial numbers and of the firmware versions are written only when the log has them.
- `OSD.isGPDUsed` and `OSD.isAcceletorOverRange` are renamed `OSD.isGPSUsed` and `OSD.isAccelerometerOverRange`.

### Added

- `--keychains` reads the keychains from a file, and `--save-keychains` writes the fetched ones, to read a log again offline.
- The Api Key can be given in the `DJI_API_KEY` environment variable.
- When the DJI API rejects the department of the log, the departments of the DJI apps are tried.
- Errors are reported with a message and an exit code instead of a panic.

## [0.5.7] - 2025-04-26

### Added

- `--api-custom-department` and `--api-custom-version` set the department and the version of the keychain request (#24).

## [0.5.6] - 2025-03-20

### Changed

- The KML altitude mode is absolute (#23).

## [0.5.4] - 2024-11-03

### Fixed

- Typo in a column header of the CSV export.
- Invalid date format of `CUSTOM.dateTime`.

## [0.5.3] - 2024-09-10

### Fixed

- Flipped coordinates of the KML export (#13).

## [0.5.0] - 2024-07-15

### Added

- CSV export.

## [0.3.1] - 2024-03-27

### Added

- KML export.
- A fallback GPS position from the flight track for the extracted images.

### Fixed

- Latitude and longitude conversion of the EXIF metadata of the images (#6).
- NaN values serialized as null in the GeoJSON export (#5).

## [0.3.0] - 2024-03-20

### Added

- EXIF data in the extracted images, and separate paths for images and thumbnails.

## [0.2.0] - 2024-03-15

### Added

- GeoJSON export (`--geojson`).

## [0.1.1] - 2024-01-26

### Added

- Release workflow, with the binaries of the CLI.

## [0.1.0] - 2024-01-25

First release: a CLI to parse DJI txt logs of all versions, with the JSON export and the extraction of the images.
