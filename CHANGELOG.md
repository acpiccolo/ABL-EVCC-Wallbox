# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0](https://github.com/acpiccolo/ABL-EVCC-Wallbox/compare/v0.1.0...v0.2.0) - 2026-12-28

### Added

- support sub-ampere resolution (f32 / 0.1A steps) for current and power control ([#5](https://github.com/acpiccolo/ABL-EVCC-Wallbox/pull/5))

### Other

- *(deps)* update rumqttc-v4-next requirement from 0.34 to 0.35
- *(deps)* bump crate-ci/typos from 1.52.2 to 1.53.0
- switch to fundu and restructure MQTT
- update to rumqttc-v4-next
- restructure optional dependencies
- migrate daemon to full async architecture
- *(deps)* update flexi_logger requirement from 0.31 to 0.32
- release v0.1.0

## [0.1.0](https://github.com/acpiccolo/ABL-EVCC-Wallbox/releases/tag/v0.1.0) - 2026-11-16

### Other

- add empty CHANGELOG.md
- *(deps)* bump crate-ci/typos from 1.52.0 to 1.52.2
- improve README.md
- add .typos.toml
- first commit
