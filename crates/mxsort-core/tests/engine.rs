//! End-to-end test: run the real detector + recognizer on a small fixture JPEG
//! (a synthetic number plate showing "18" and "42") through the public API.

use std::path::PathBuf;

use mxsort_core::ocr::{load_image_oriented, OcrEngine, OcrOptions};

fn models_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models")
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

#[test]
fn reads_both_numbers_on_the_fixture_plate() {
    let models = models_dir();
    if !models.join(mxsort_core::ocr::DEFAULT_DET_MODEL).exists() {
        eprintln!("skipping: models not found in {}", models.display());
        return;
    }
    let mut engine = OcrEngine::from_models_dir(&models, OcrOptions::default()).expect("engine");
    let img = load_image_oriented(fixture("plate_18_42.jpg")).expect("fixture");
    // A photo-sized canvas (the plate digits are ~9 % of the height, like a real front
    // board): text much taller than that is a banner to the scorer and would be ignored.
    assert_eq!((img.width(), img.height()), (1600, 1067));

    let hits = engine.recognize(&img).expect("recognize");
    let texts: Vec<&str> = hits.iter().map(|h| h.text.trim()).collect();
    assert!(texts.contains(&"18"), "expected '18' in {texts:?}");
    assert!(texts.contains(&"42"), "expected '42' in {texts:?}");
    for h in &hits {
        assert!(h.conf > 0.8, "low confidence for {:?}", h);
        assert!(h.det_score > 0.5);
        // quads are inside the image and ordered top-left first (reading order)
        for p in h.quad {
            assert!(p[0] >= 0.0 && p[0] < 1600.0 && p[1] >= 0.0 && p[1] < 1067.0, "{:?}", h.quad);
        }
        assert!(h.quad[0][0] < h.quad[1][0] && h.quad[0][1] < h.quad[3][1]);
    }
    // "18" is left of "42": reading order puts it first.
    let i18 = texts.iter().position(|t| *t == "18").unwrap();
    let i42 = texts.iter().position(|t| *t == "42").unwrap();
    assert!(i18 < i42);

    // A tight crop can be fed straight to the recognizer, skipping detection.
    let crop = img.crop_imm(530, 445, 180, 140);
    let r = engine.recognize_crop(&crop).expect("rec");
    assert_eq!(r.text.trim(), "18");
}

#[test]
fn recognizer_loads_dictionary_from_model_metadata() {
    let models = models_dir();
    if !models.join(mxsort_core::ocr::DEFAULT_REC_MODEL).exists() {
        return;
    }
    use mxsort_core::ocr::{RecOptions, Recognizer};
    let from_file = Recognizer::new(
        models.join(mxsort_core::ocr::DEFAULT_REC_MODEL),
        Some(&models.join(mxsort_core::ocr::DEFAULT_REC_DICT)),
        RecOptions::default(),
    )
    .unwrap();
    let embedded =
        Recognizer::new(models.join(mxsort_core::ocr::DEFAULT_REC_MODEL), None, RecOptions::default()).unwrap();
    assert_eq!(from_file.characters(), embedded.characters());
    assert_eq!(from_file.characters().len(), 97);
    assert_eq!(from_file.characters()[0], "blank");
    assert_eq!(from_file.characters()[1], "0");
}
