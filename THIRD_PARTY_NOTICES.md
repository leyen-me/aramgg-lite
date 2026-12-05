# Third-party notices

This project includes third-party models, data and fixtures. They are **not**
covered by this repository's MIT license.

## PaddleOCR models

- `resources/ocr/rec.onnx`
- `resources/ocr/rec.yml`

Model: PaddleOCR `PP-OCRv5_mobile_rec`.
Project: https://github.com/PaddlePaddle/PaddleOCR
License: Apache License 2.0

## ARAMGG client data and fixtures

- `resources/augments.json`
- `tests/fixtures/augment-ocr/*`

Source: https://github.com/valkia/aramgg_client
These assets are used for compatibility and local regression testing. The
original repository does not publish a separate license for this data; check
the original project's terms before redistributing a modified data bundle.

## Riot Games

This is an unofficial fan tool. It is not endorsed by or affiliated with Riot
Games. League of Legends and related assets are trademarks or registered
trademarks of Riot Games, Inc.

## Rust dependencies

Runtime dependencies are listed in `Cargo.lock` and keep their own licenses
(for example ONNX Runtime via `ort`, egui/eframe, reqwest, xcap, image,
serde, sha2). Refer to each crate's license when redistributing binaries.
