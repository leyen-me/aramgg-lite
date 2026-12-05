use anyhow::{Context, Result, anyhow};
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;

use crate::image_raw::RawImage;
use crate::ocr::preprocess;

pub struct Recognition {
    pub text: String,
}

pub struct RecEngine {
    _environment: ort::environment::Environment,
    session: Session,
    dictionary: Vec<String>,
    warned_class_mismatch: bool,
}

impl RecEngine {
    pub fn new(model_path: impl AsRef<Path>, config_path: impl AsRef<Path>) -> Result<Self> {
        let environment = ort::init()
            .with_name("aramgg-lite")
            .build()
            .map_err(|error| anyhow!("failed to create ONNX Runtime environment: {error}"))?;
        let session = Session::builder(&environment)
            .map_err(|error| anyhow!("failed to create OCR session builder: {error}"))?
            .with_intra_threads(2)
            .map_err(|error| anyhow!("failed to set OCR intra-op threads: {error}"))?
            .with_inter_threads(1)
            .map_err(|error| anyhow!("failed to set OCR inter-op threads: {error}"))?
            .commit_from_file(model_path.as_ref())
            .map_err(|error| {
                anyhow!(
                    "failed to load OCR model {}: {error}",
                    model_path.as_ref().display()
                )
            })?;
        let dictionary = load_dictionary(config_path.as_ref())?;
        Ok(Self {
            _environment: environment,
            session,
            dictionary,
            warned_class_mismatch: false,
        })
    }

    /// Run one dummy inference so the first real augment screen is not delayed
    /// by ONNX Runtime's first-run initialization.
    pub fn warmup(&mut self) -> Result<()> {
        let row = RawImage::from_rgb(320, 48, vec![128; 320 * 48 * 3]);
        self.recognize(&row)?;
        Ok(())
    }

    pub fn recognize(&mut self, row: &RawImage) -> Result<Recognition> {
        let input = preprocess::to_rec_tensor(row);
        let shape = vec![1usize, 3, input.height, input.width];
        let tensor = Tensor::from_array((shape.clone(), input.data))
            .map_err(|error| anyhow!("failed to create input tensor: {error}"))?;
        let outputs = self
            .session
            .run(ort::inputs![tensor])
            .map_err(|error| anyhow!("OCR inference failed: {error}"))?;
        let (output_shape, logits) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|error| anyhow!("OCR output is not an f32 tensor: {error}"))?;

        let dims: Vec<usize> = output_shape.iter().map(|dim| *dim as usize).collect();
        let (time_steps, classes) = match dims.as_slice() {
            [1, time, classes] => (*time, *classes),
            [time, classes] => (*time, *classes),
            _ => return Err(anyhow!("unexpected OCR output shape {dims:?}")),
        };
        // PP-OCRv5 appends a space class after the character dictionary, so the
        // model usually has dict + blank + space classes. Accept both shapes.
        let space_class = self.dictionary.len() + 1;
        let has_space_class = classes == self.dictionary.len() + 2;
        if classes != self.dictionary.len() + 1 && !has_space_class && !self.warned_class_mismatch {
            self.warned_class_mismatch = true;
            crate::logging::write(&format!(
                "warning: OCR output classes ({classes}) do not match dictionary ({} entries)",
                self.dictionary.len()
            ));
        }

        let mut text = String::new();
        let mut previous = usize::MAX;
        for step in 0..time_steps {
            let row_logits = &logits[step * classes..(step + 1) * classes];
            let mut best_index = 0usize;
            let mut best_value = f32::NEG_INFINITY;
            for (index, value) in row_logits.iter().enumerate() {
                if *value > best_value {
                    best_value = *value;
                    best_index = index;
                }
            }
            if best_index != 0 && best_index != previous {
                if has_space_class && best_index == space_class {
                    text.push(' ');
                } else if let Some(character) = self.dictionary.get(best_index - 1) {
                    text.push_str(character);
                }
            }
            previous = best_index;
        }

        Ok(Recognition { text })
    }
}

fn load_dictionary(path: &Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read OCR config {}", path.display()))?;
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.trim() == "character_dict:")
        .ok_or_else(|| anyhow!("character_dict not found in {}", path.display()))?;

    let mut characters = Vec::new();
    for line in lines.iter().skip(start + 1) {
        if !line.starts_with(char::is_whitespace) {
            break;
        }
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix('-') else {
            break;
        };
        let value = rest.trim_start().trim_end();
        characters.push(strip_yaml_scalar(value));
    }
    if characters.is_empty() {
        return Err(anyhow!("character_dict is empty in {}", path.display()));
    }
    Ok(characters)
}

fn strip_yaml_scalar(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return value[1..value.len() - 1].replace("''", "'");
    }
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        return value[1..value.len() - 1].replace("\\\"", "\"");
    }
    value.to_string()
}
