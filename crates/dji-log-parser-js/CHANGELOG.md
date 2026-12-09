# Changelog

Changes of the `dji-log-parser-js` package, the JavaScript bindings of `dji-log-parser`. Each version binds the `dji-log-parser` of the same version: the changes of the records, frames and details are in [its changelog](../dji-log-parser/CHANGELOG.md).

## [Unreleased]

## [0.8.0] - 2026-12-03

### Added

- `fetchKeychains` tries the departments of the DJI apps when the DJI API rejects the department of the log.
- `isTruncated` tells the logs that end before their details, read up to the end of the file.

## [0.6.0] - 2026-11-28

### Breaking changes

- The package is built from the web target of wasm-pack, with the wasm inlined: its file is `dji_log_parser_js.js` instead of `.mjs`, and it has no default export anymore.
- Errors are `Error` objects instead of strings, and invalid keychains throw an error instead of panicking.
- The types use `Symbol.dispose`: TypeScript needs the `esnext` library or `skipLibCheck`.

## [0.5.2] - 2024-08-01

### Added

- The JS bindings work in browsers.

## [0.5.0] - 2024-07-15

First release, on npm: https://www.npmjs.com/package/dji-log-parser-js

### Added

- NodeJS bindings.
